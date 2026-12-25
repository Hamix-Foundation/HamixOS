use super::{Backend, Fault, barrier, spin_until};
use crate::boot::BootParams;
use crate::boot::acpi::{Acpi, u16_at, u64_at};
use crate::drivers::mmio::Mmio;
use crate::mem::ptable::{Format, Perm};
use crate::mem::{PAGE_SIZE, frames, phys_ptr};
use crate::sync::Global;
use microhx_abi::object::{MAX_IO_DEVICES, io};

const DEV_TABLE: usize = 0x00;
const CMD_BASE: usize = 0x08;
const EVENT_BASE: usize = 0x10;
const CONTROL: usize = 0x18;
const CMD_HEAD: usize = 0x2000;
const CMD_TAIL: usize = 0x2008;
const EVENT_HEAD: usize = 0x2010;
const EVENT_TAIL: usize = 0x2018;
const STATUS: usize = 0x2020;
const MMIO_SIZE: usize = 0x4000;

const CTRL_ENABLE: u64 = 1;
const CTRL_EVENT_LOG: u64 = 1 << 2;
const CTRL_CMD_BUF: u64 = 1 << 12;

const DTE_V: u64 = 1;
const DTE_TV: u64 = 1 << 1;
const DTE_MODE_3: u64 = 3 << 9;
const DTE_IR: u64 = 1 << 61;
const DTE_IW: u64 = 1 << 62;
const DTE_BYTES: usize = 32;

const PTE_PR: u64 = 1;
const PTE_IR: u64 = 1 << 61;
const PTE_IW: u64 = 1 << 62;
const ADDR: u64 = 0x000f_ffff_ffff_f000;

const CMD_COMPLETION_WAIT: u32 = 1;
const CMD_INVALIDATE_DTE: u32 = 2;
const CMD_INVALIDATE_PAGES: u32 = 3;
const CMD_INVALIDATE_ALL: u32 = 8;
const EXTENDED_FEATURES: usize = 0x30;
const CAN_INVALIDATE_ALL: u64 = 1 << 6;
const QUEUE_BYTES: usize = PAGE_SIZE;
const EVENT_IO_PAGE_FAULT: u32 = 2;

pub struct AmdVi {
    regs: Mmio,
    devices: usize,
    commands: usize,
    events: usize,
    done: usize,
    tail: usize,
    head: usize,
    seq: u64,
}

static AMD: Global<Option<AmdVi>> = Global::new(None);

fn ivhd(ivrs: &[u8]) -> Option<usize> {
    let mut off = 48;
    while off + 24 <= ivrs.len() {
        let kind = ivrs[off];
        let len = u16_at(ivrs, off + 2)? as usize;
        if len < 24 {
            break;
        }
        if matches!(kind, 0x10 | 0x11 | 0x40) {
            return Some(u64_at(ivrs, off + 8)? as usize);
        }
        off += len;
    }
    None
}

pub fn probe(params: &BootParams) -> Option<&'static mut dyn Backend> {
    let acpi = Acpi::new(params.acpi_rsdp?)?;
    let base = ivhd(acpi.find(b"IVRS")?)?;
    let regs = Mmio(crate::mem::kspace::map_device(base, MMIO_SIZE));
    let table_bytes = MAX_IO_DEVICES * DTE_BYTES;
    let devices = frames::alloc(table_bytes, PAGE_SIZE)?;
    let commands = frames::alloc_page()?;
    let events = frames::alloc_page()?;
    let done = frames::alloc_page()?;
    for d in 0..MAX_IO_DEVICES {
        unsafe { phys_ptr::<u64>(devices + d * DTE_BYTES).write_volatile(DTE_V | DTE_TV) };
    }
    regs.write64(CONTROL, 0);
    regs.write64(DEV_TABLE, devices as u64 | (table_bytes / PAGE_SIZE - 1) as u64);
    regs.write64(CMD_BASE, commands as u64 | 8 << 56);
    regs.write64(EVENT_BASE, events as u64 | 8 << 56);
    regs.write64(CMD_HEAD, 0);
    regs.write64(CMD_TAIL, 0);
    regs.write64(EVENT_HEAD, 0);
    regs.write64(EVENT_TAIL, 0);
    regs.write64(STATUS, regs.read64(STATUS));
    barrier();
    regs.write64(CONTROL, CTRL_CMD_BUF | CTRL_EVENT_LOG | CTRL_ENABLE);
    let mut v = AmdVi {
        regs,
        devices,
        commands,
        events,
        done,
        tail: 0,
        head: 0,
        seq: 0,
    };
    match regs.read64(EXTENDED_FEATURES) & CAN_INVALIDATE_ALL != 0 {
        true => v.push(CMD_INVALIDATE_ALL, [0; 4]),
        false => {
            (0..MAX_IO_DEVICES).for_each(|d| v.push(CMD_INVALIDATE_DTE, [d as u32, 0, 0, 0]));
            v.invalidate_pages(0);
        }
    }
    v.wait();
    crate::kprintln!("iommu: amd-vi at {base:#x}, {} device table entries", MAX_IO_DEVICES);
    let slot = AMD.get();
    *slot = Some(v);
    slot.as_mut().map(|v| v as &mut dyn Backend)
}

impl AmdVi {
    fn push(&mut self, op: u32, w: [u32; 4]) {
        let next = (self.tail + 16) % QUEUE_BYTES;
        spin_until(
            || self.regs.read64(CMD_HEAD) as usize & (QUEUE_BYTES - 1) != next,
            "amd-vi command space",
        );
        let p = phys_ptr::<u32>(self.commands + self.tail);
        unsafe {
            p.write_volatile(w[0]);
            p.add(1).write_volatile(w[1] | op << 28);
            p.add(2).write_volatile(w[2]);
            p.add(3).write_volatile(w[3]);
        }
        self.tail = next;
        barrier();
        self.regs.write64(CMD_TAIL, self.tail as u64);
    }

    fn wait(&mut self) {
        self.seq += 1;
        let seq = self.seq;
        let addr = self.done as u64;
        self.push(
            CMD_COMPLETION_WAIT,
            [
                (addr as u32 & !7) | 1,
                (addr >> 32) as u32 & 0xf_ffff,
                seq as u32,
                (seq >> 32) as u32,
            ],
        );
        let word = phys_ptr::<u64>(self.done);
        spin_until(|| unsafe { word.read_volatile() } == seq, "amd-vi completion");
    }

    fn invalidate_pages(&mut self, domain: usize) {
        let all: u64 = 0x7fff_ffff_ffff_f000 | 3;
        self.push(
            CMD_INVALIDATE_PAGES,
            [0, domain as u32 & 0xffff, all as u32, (all >> 32) as u32],
        );
    }

    fn dte(&self, device: usize) -> *mut u64 {
        phys_ptr::<u64>(self.devices + device * DTE_BYTES)
    }
}

impl Format for AmdVi {
    fn table(&self, pa: usize, level: usize) -> u64 {
        pa as u64 | PTE_PR | PTE_IR | PTE_IW | ((crate::mem::ptable::LEVELS - 1 - level) as u64) << 9
    }

    fn leaf(&self, pa: usize, perm: Perm) -> u64 {
        let write = perm.write;
        pa as u64 | PTE_PR | PTE_IR | if write { PTE_IW } else { 0 }
    }

    fn valid(&self, e: u64) -> bool {
        e & PTE_PR != 0
    }

    fn entry_pa(&self, e: u64) -> usize {
        (e & ADDR) as usize
    }
}

impl Backend for AmdVi {
    fn name(&self) -> &'static str {
        "amd-vi, 3-level tables"
    }

    fn domains(&self) -> usize {
        1 << 16
    }

    fn attach(&mut self, device: usize, domain: usize, root: usize) {
        let e = self.dte(device);
        unsafe {
            e.add(1).write_volatile(domain as u64);
            barrier();
            e.write_volatile(DTE_V | DTE_TV | DTE_MODE_3 | root as u64 | DTE_IR | DTE_IW);
        }
        self.push(CMD_INVALIDATE_DTE, [device as u32, 0, 0, 0]);
        self.invalidate_pages(domain);
        self.wait();
    }

    fn detach(&mut self, device: usize, domain: usize) {
        let e = self.dte(device);
        unsafe {
            e.write_volatile(DTE_V | DTE_TV);
            e.add(1).write_volatile(0);
        }
        self.push(CMD_INVALIDATE_DTE, [device as u32, 0, 0, 0]);
        self.invalidate_pages(domain);
        self.wait();
    }

    fn flush(&mut self, domain: usize) {
        barrier();
        self.invalidate_pages(domain);
        self.wait();
    }

    fn fault(&mut self) -> Option<Fault> {
        loop {
            let tail = self.regs.read64(EVENT_TAIL) as usize & (QUEUE_BYTES - 1);
            if self.head == tail {
                return None;
            }
            let p = phys_ptr::<u32>(self.events + self.head);
            let w: [u32; 4] = core::array::from_fn(|i| unsafe { p.add(i).read_volatile() });
            self.head = (self.head + 16) % QUEUE_BYTES;
            self.regs.write64(EVENT_HEAD, self.head as u64);
            if w[1] >> 28 != EVENT_IO_PAGE_FAULT {
                continue;
            }
            let flags = w[1] >> 16;
            let present = flags & (1 << 4) != 0;
            let write = flags & (1 << 5) != 0;
            return Some(Fault {
                device: (w[0] & 0xffff) as usize,
                address: (w[2] as usize | (w[3] as usize) << 32) & !0xfff,
                flags: if present {
                    io::FAULT_PERMISSION
                } else {
                    io::FAULT_TRANSLATION
                } | if write { io::FAULT_WRITE } else { io::FAULT_READ },
            });
        }
    }
}
