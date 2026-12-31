use alloc::vec::Vec;
use microhx_boot::splash::Mode;

use hxproto::platform::{
    BOARD_BYTES, Error, Framebuffer, ISA_INTERRUPTS, Msi, PciHost, RTC_CMOS, RTC_GOLDFISH, RTC_PL031, Rtc, Server,
    Service, WallClock,
};
use hxproto::transport::Listener;
use hxproto::{Bytes, Caller, Cap};
use hxrt::ipc::Endpoint;
use hxrt::sys::abi::bootinfo::extra::{self, Framebuffer as BootFramebuffer, WallClock as BootWallClock};
use hxrt::sys::abi::bootinfo::{SLOT_IO_PORT_CONTROL, SLOT_IO_SPACE_CONTROL, SLOT_IRQ_CONTROL};
use hxrt::sys::abi::{BootInfo, CPtr, Error as KernelError};
use hxrt::sys::invoke::{
    io_port_control_issue, io_space_control_issue, irq_control_get, irq_control_get_msi,
    platform_control_release_screen,
};
use hxrt::{println, space, sys, thread};
use microhx_boot::fdt::Fdt;

use crate::devices::{DeviceError, DeviceMemory};
use crate::ration::{Rations, Resource};

const IRQ_SEARCH_LIMIT: usize = 1024 + 64;
const CPTR_DEPTH: usize = usize::BITS as usize;
const ECAM_BUS_BYTES: u64 = 1 << 20;
const ACPI_HEADER: usize = 36;
const MCFG_ENTRY: usize = 44;
const MCFG_ENTRY_BYTES: usize = 16;
const MAX_ROOT_ENTRIES: usize = 64;
const FADT_CENTURY: usize = 108;
const FADT_BOOT_ARCH: usize = 109;
const FADT_BYTES: usize = 512;
const BOOT_ARCH_NO_CMOS_RTC: u16 = 1 << 5;
const CMOS_PORT: u64 = 0x70;

struct IoPorts {
    first: u16,
    last: u16,
    cap: CPtr,
}

struct Platform {
    control: CPtr,
    devices: DeviceMemory,
    framebuffer: Option<Framebuffer>,
    pci: Option<PciHost>,
    rtc: Option<Rtc>,
    wall_clock: Option<WallClock>,
    io_ports: Vec<IoPorts>,
    isa_interrupts: Vec<(u8, CPtr)>,
    io_devices: Vec<(u16, CPtr)>,
    splash: Mode,
    rations: Rations,
    board: Option<Bytes<BOARD_BYTES>>,
    acpi_root: u64,
}

fn le32(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4)
        .and_then(|s| s.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}

fn le64(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 8)
        .and_then(|s| s.try_into().ok())
        .map_or(0, u64::from_le_bytes)
}

fn checksum_ok(table: &[u8]) -> bool {
    table.iter().fold(0u8, |a, &b| a.wrapping_add(b)) == 0
}

fn read_table(devices: &mut DeviceMemory, pa: usize, out: &mut [u8]) -> Option<usize> {
    devices.read(pa, &mut out[..ACPI_HEADER]).ok()?;
    let len = le32(out, 4) as usize;
    if !(ACPI_HEADER..=out.len()).contains(&len) {
        return None;
    }
    devices.read(pa, &mut out[..len]).ok()?;
    checksum_ok(&out[..len]).then_some(len)
}

fn acpi_table(devices: &mut DeviceMemory, rsdp: usize, signature: &[u8; 4], out: &mut [u8]) -> Option<usize> {
    let mut head = [0u8; 36];
    devices.read(rsdp, &mut head).ok()?;
    if &head[..8] != b"RSD PTR " {
        return None;
    }
    let (root, wide) = match (head[15] >= 2, le64(&head, 24)) {
        (true, xsdt) if xsdt != 0 => (xsdt as usize, true),
        _ => (le32(&head, 16) as usize, false),
    };
    let mut table = [0u8; ACPI_HEADER + MAX_ROOT_ENTRIES * 8];
    let len = read_table(devices, root, &mut table)?;
    let step = if wide { 8 } else { 4 };
    (ACPI_HEADER..len).step_by(step).find_map(|at| {
        let pa = if wide {
            le64(&table, at)
        } else {
            u64::from(le32(&table, at))
        };
        let mut sig = [0u8; 4];
        devices.read(pa as usize, &mut sig).ok()?;
        if &sig != signature {
            return None;
        }
        read_table(devices, pa as usize, out)
    })
}

fn acpi_pci(devices: &mut DeviceMemory, rsdp: usize) -> Option<PciHost> {
    let mut mcfg = [0u8; ACPI_HEADER + 8 + MCFG_ENTRY_BYTES * 4];
    let len = acpi_table(devices, rsdp, b"MCFG", &mut mcfg)?;
    (MCFG_ENTRY..len)
        .step_by(MCFG_ENTRY_BYTES)
        .map(|e| &mcfg[e..e + MCFG_ENTRY_BYTES])
        .find(|e| e.len() == MCFG_ENTRY_BYTES && e[8..10] == [0, 0])
        .map(|e| PciHost {
            ecam: le64(e, 0),
            first_bus: e[10],
            last_bus: e[11],
        })
}

fn cmos(century: u8) -> Rtc {
    Rtc {
        kind: RTC_CMOS,
        base: CMOS_PORT,
        century,
    }
}

fn acpi_cmos(devices: &mut DeviceMemory, rsdp: usize) -> Option<Rtc> {
    let mut fadt = [0u8; FADT_BYTES];
    let Some(len) = acpi_table(devices, rsdp, b"FACP", &mut fadt) else {
        return Some(cmos(0));
    };
    let byte = |at: usize| if at < len { fadt[at] } else { 0 };
    let boot_flags = u16::from_le_bytes([byte(FADT_BOOT_ARCH), byte(FADT_BOOT_ARCH + 1)]);
    (boot_flags & BOOT_ARCH_NO_CMOS_RTC == 0).then(|| cmos(byte(FADT_CENTURY)))
}

fn fdt_rtc(bi: &BootInfo) -> Option<Rtc> {
    let tree = boot_fdt(bi)?;
    [("arm,pl031", RTC_PL031), ("google,goldfish-rtc", RTC_GOLDFISH)]
        .into_iter()
        .find_map(|(compatible, kind)| {
            let (base, _) = tree.find_compatible(&[compatible])?.reg(0)?;
            Some(Rtc {
                kind,
                base: base as u64,
                century: 0,
            })
        })
}

fn find_rtc(devices: &mut DeviceMemory, bi: &BootInfo) -> Option<Rtc> {
    if !cfg!(target_arch = "x86_64") {
        return fdt_rtc(bi);
    }
    match bi.acpi_rsdp {
        0 => Some(cmos(0)),
        rsdp => acpi_cmos(devices, rsdp),
    }
}

pub fn boot_fdt(bi: &BootInfo) -> Option<Fdt<'static>> {
    if bi.fdt == 0 || bi.fdt_size == 0 {
        return None;
    }
    let bytes: &'static [u8] = unsafe { core::slice::from_raw_parts(bi.fdt as *const u8, bi.fdt_size) };
    Fdt::from_bytes(bytes)
}

fn board_name(bi: &BootInfo) -> Option<Bytes<BOARD_BYTES>> {
    let compatible = boot_fdt(bi)?.find_path("/")?.prop("compatible")?;
    Bytes::from_slice(compatible.strings().next()?.as_bytes())
}

fn fdt_pci(bi: &BootInfo) -> Option<PciHost> {
    let tree = boot_fdt(bi)?;
    let node = tree.find_compatible(&["pci-host-ecam-generic"])?;
    let (ecam, size) = node.reg(0)?;
    let buses = (size as u64 / ECAM_BUS_BYTES).clamp(1, 256);
    let (first, last) = match node.prop("bus-range") {
        Some(p) => (p.u32(0)?, p.u32(1)?),
        None => (0, buses as u32 - 1),
    };
    Some(PciHost {
        ecam: ecam as u64,
        first_bus: u8::try_from(first).ok()?,
        last_bus: u8::try_from(last).ok()?,
    })
}

fn device_error(e: DeviceError) -> Error {
    match e {
        DeviceError::NotDevice => Error::NotDevice,
        DeviceError::Kernel(_) => Error::NoMemory,
    }
}

impl Server for Platform {
    fn framebuffer(&mut self, _: &Caller) -> Result<Framebuffer, Error> {
        let framebuffer = self.framebuffer.ok_or(Error::Absent)?;
        platform_control_release_screen(self.control).map_err(|_| Error::Unsupported)?;
        Ok(framebuffer)
    }

    fn splash(&mut self, _: &Caller) -> Result<u8, Error> {
        Ok(self.splash.wire())
    }

    fn pci_host(&mut self, _: &Caller) -> Result<PciHost, Error> {
        self.pci.ok_or(Error::Absent)
    }

    fn device_page(&mut self, caller: &Caller, paddr: u64) -> Result<Cap, Error> {
        let pa = usize::try_from(paddr).map_err(|_| Error::NotDevice)?;
        if let Some(frame) = self.devices.issued(pa) {
            return Ok(Cap::Slot(frame));
        }
        let Self {
            devices,
            rations,
            framebuffer,
            ..
        } = self;
        let mut issue = || devices.page(pa).map(Cap::Slot).map_err(device_error);
        match framebuffer {
            Some(screen) if paddr >= screen.base && paddr - screen.base < screen.size => issue(),
            _ => rations.spend(caller.badge, Resource::Page, issue),
        }
    }

    fn msi(&mut self, caller: &Caller, requester: u16) -> Result<(Cap, Msi), Error> {
        self.rations
            .spend(caller.badge, Resource::Interrupt, || issue_msi(requester))
    }

    fn wall_clock(&mut self, _: &Caller) -> Result<WallClock, Error> {
        self.wall_clock.ok_or(Error::Absent)
    }

    fn rtc(&mut self, _: &Caller) -> Result<Rtc, Error> {
        self.rtc.ok_or(Error::Absent)
    }

    fn io_ports(&mut self, caller: &Caller, first: u16, last: u16) -> Result<Cap, Error> {
        if first > last {
            return Err(Error::NotDevice);
        }
        if let Some(issued) = self.io_ports.iter().find(|p| (p.first, p.last) == (first, last)) {
            return Ok(Cap::Slot(issued.cap));
        }
        self.io_ports.try_reserve(1).map_err(|_| Error::NoMemory)?;
        let cap = self
            .rations
            .spend(caller.badge, Resource::PortRange, || issue_io_ports(first, last))?;
        self.io_ports.push(IoPorts { first, last, cap });
        Ok(Cap::Slot(cap))
    }

    fn isa_interrupt(&mut self, caller: &Caller, line: u8) -> Result<Cap, Error> {
        if let Some(&(_, issued)) = self.isa_interrupts.iter().find(|&&(taken, _)| taken == line) {
            return Ok(Cap::Slot(issued));
        }
        self.isa_interrupts.try_reserve(1).map_err(|_| Error::NoMemory)?;
        let cap = self
            .rations
            .spend(caller.badge, Resource::Interrupt, || issue_isa_interrupt(line))?;
        self.isa_interrupts.push((line, cap));
        Ok(Cap::Slot(cap))
    }

    fn board(&mut self, _: &Caller) -> Result<Bytes<BOARD_BYTES>, Error> {
        self.board.ok_or(Error::Absent)
    }

    fn acpi_root(&mut self, _: &Caller) -> Result<u64, Error> {
        match self.acpi_root {
            0 => Err(Error::Absent),
            root => Ok(root),
        }
    }

    fn io_device(&mut self, caller: &Caller, requester: u16) -> Result<Cap, Error> {
        if let Some(&(_, issued)) = self.io_devices.iter().find(|&&(taken, _)| taken == requester) {
            return Ok(Cap::Slot(issued));
        }
        self.io_devices.try_reserve(1).map_err(|_| Error::NoMemory)?;
        let cap = self
            .rations
            .spend(caller.badge, Resource::IoDevice, || issue_io_device(requester))?;
        self.io_devices.push((requester, cap));
        Ok(Cap::Slot(cap))
    }
}

fn issue_isa_interrupt(line: u8) -> Result<CPtr, Error> {
    if !cfg!(target_arch = "x86_64") {
        return Err(Error::Unsupported);
    }
    if line >= ISA_INTERRUPTS {
        return Err(Error::Absent);
    }
    let slot = space::alloc_slot().map_err(|_| Error::NoMemory)?;
    irq_control_get(SLOT_IRQ_CONTROL, line.into(), space::cnode(), slot, CPTR_DEPTH)
        .map(|()| slot)
        .map_err(|_| {
            space::free_slot(slot);
            Error::Exhausted
        })
}

fn issue_io_device(requester: u16) -> Result<CPtr, Error> {
    let slot = space::alloc_slot().map_err(|_| Error::NoMemory)?;
    io_space_control_issue(
        SLOT_IO_SPACE_CONTROL,
        usize::from(requester),
        space::cnode(),
        slot,
        CPTR_DEPTH,
    )
    .map(|()| slot)
    .map_err(|e| {
        space::free_slot(slot);
        match e {
            KernelError::RangeError => Error::Exhausted,
            _ => Error::Unsupported,
        }
    })
}

fn issue_msi(requester: u16) -> Result<(Cap, Msi), Error> {
    let slot = space::alloc_slot().map_err(|_| Error::NoMemory)?;
    let issued = (0..IRQ_SEARCH_LIMIT).find_map(|irq| {
        match irq_control_get_msi(
            SLOT_IRQ_CONTROL,
            irq,
            usize::from(requester),
            space::cnode(),
            slot,
            CPTR_DEPTH,
        ) {
            Ok((address, data)) => Some(Ok(Msi {
                address: address as u64,
                data: data as u32,
            })),
            Err(KernelError::RangeError | KernelError::RevokeFirst) => None,
            Err(KernelError::IllegalOperation) => Some(Err(Error::Unsupported)),
            Err(_) => Some(Err(Error::NoMemory)),
        }
    });
    match issued.unwrap_or(Err(Error::Exhausted)) {
        Ok(msi) => Ok((Cap::Slot(slot), msi)),
        Err(e) => {
            space::free_slot(slot);
            Err(e)
        }
    }
}

fn issue_io_ports(first: u16, last: u16) -> Result<CPtr, Error> {
    if !cfg!(target_arch = "x86_64") {
        return Err(Error::Unsupported);
    }
    let slot = space::alloc_slot().map_err(|_| Error::NoMemory)?;
    match io_port_control_issue(SLOT_IO_PORT_CONTROL, first, last, space::cnode(), slot, CPTR_DEPTH) {
        Ok(()) => Ok(slot),
        Err(e) => {
            space::free_slot(slot);
            Err(match e {
                KernelError::NotEnoughMemory => Error::NoMemory,
                KernelError::IllegalOperation => Error::Unsupported,
                _ => Error::Exhausted,
            })
        }
    }
}

fn boot_wall_clock(bi: &'static BootInfo) -> Option<WallClock> {
    let clock = BootWallClock::from_bytes(sys::boot_records(bi).record(extra::WALL_CLOCK)?)?;
    Some(WallClock {
        unix_ns: clock.unix_ns,
        ticks: clock.counter,
    })
}

fn boot_framebuffer(bi: &'static BootInfo) -> Option<Framebuffer> {
    let fb = BootFramebuffer::from_bytes(sys::boot_records(bi).record(extra::FRAMEBUFFER)?)?;
    Some(Framebuffer {
        base: fb.base,
        size: fb.size,
        width: fb.width,
        height: fb.height,
        stride: fb.stride,
        format: fb.format,
    })
}

pub fn serve(endpoint: Endpoint, bi: &'static BootInfo) -> Result<(), KernelError> {
    let mut devices = DeviceMemory::new(bi)?;
    let pci = match bi.acpi_rsdp {
        0 => None,
        rsdp => acpi_pci(&mut devices, rsdp),
    }
    .or_else(|| fdt_pci(bi));
    let rtc = find_rtc(&mut devices, bi);
    let platform = Platform {
        control: bi.platform_control,
        devices,
        framebuffer: boot_framebuffer(bi),
        pci,
        rtc,
        wall_clock: boot_wall_clock(bi),
        io_ports: Vec::new(),
        isa_interrupts: Vec::new(),
        io_devices: Vec::new(),
        splash: Mode::from_cmdline(crate::cmdline(bi)),
        rations: Rations::new(),
        board: board_name(bi),
        acpi_root: bi.acpi_rsdp as u64,
    };
    let handle = thread::spawn(move || match Listener::new(endpoint) {
        Ok(mut listener) => listener.serve(&mut Service(platform), |_| false),
        Err(e) => println!("hxroot: platform listener: {e:?}"),
    })?;
    drop(handle);
    Ok(())
}
