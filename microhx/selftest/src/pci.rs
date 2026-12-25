use microhx_sys::abi::Rights;
use microhx_sys::abi::bootinfo::{SLOT_CNODE, SLOT_IO_SPACE_CONTROL, SLOT_IRQ_CONTROL, SLOT_VSPACE};
use microhx_sys::abi::object::{MAX_IO_DEVICES, io};
use microhx_sys::abi::{Error, ObjectType};
use microhx_sys::invoke::*;
use microhx_sys::println;

use crate::{Env, le32, le64, phys_read, phys_va};
use microhx_sys::abi::CPtr;

const EDU: u32 = 0x11e8_1234;
const CMD_MEMORY: u32 = 1 << 1;
const CMD_MASTER: u32 = 1 << 2;
const CMD_NO_INTX: u32 = 1 << 10;
const CAP_MSI: u8 = 0x05;
const EDU_RAISE: usize = 0x60;
const EDU_ACK: usize = 0x64;
const EDU_STATUS: usize = 0x24;
const EDU_LIVE: usize = 0x04;
const ROUNDS: usize = 8;

#[cfg(target_arch = "x86_64")]
const MSI_IRQ: usize = 65;
#[cfg(target_arch = "aarch64")]
const MSI_IRQ: usize = 1025;
#[cfg(target_arch = "riscv64")]
const MSI_IRQ: usize = 201;

struct Host {
    ecam: usize,
    mem32: Option<(usize, usize, usize)>,
}

struct Config(usize);

impl Config {
    fn read32(&self, off: usize) -> u32 {
        unsafe { core::ptr::read_volatile((self.0 + off) as *const u32) }
    }

    fn write32(&self, off: usize, v: u32) {
        unsafe { core::ptr::write_volatile((self.0 + off) as *mut u32, v) }
    }

    fn read16(&self, off: usize) -> u16 {
        (self.read32(off & !3) >> ((off & 2) * 8)) as u16
    }

    fn write16(&self, off: usize, v: u16) {
        let shift = (off & 2) * 8;
        let old = self.read32(off & !3) & !(0xffff << shift);
        self.write32(off & !3, old | (v as u32) << shift);
    }

    fn read8(&self, off: usize) -> u8 {
        (self.read32(off & !3) >> ((off & 3) * 8)) as u8
    }

    fn capability(&self, id: u8) -> Option<usize> {
        if self.read16(0x06) & (1 << 4) == 0 {
            return None;
        }
        let mut at = self.read8(0x34) as usize & !3;
        for _ in 0..48 {
            if at < 0x40 {
                return None;
            }
            if self.read8(at) == id {
                return Some(at);
            }
            at = self.read8(at + 1) as usize & !3;
        }
        None
    }
}

fn acpi_ecam(env: &mut Env) -> Option<usize> {
    if env.bi.acpi_rsdp == 0 {
        return None;
    }
    let mut rsdp = [0u8; 36];
    if !phys_read(env, env.bi.acpi_rsdp, &mut rsdp) {
        return None;
    }
    let (root, wide) = if rsdp[15] >= 2 && le64(&rsdp, 24) != 0 {
        (le64(&rsdp, 24) as usize, true)
    } else {
        (le32(&rsdp, 16) as usize, false)
    };
    let mut table = [0u8; 36 + 64 * 8];
    if !phys_read(env, root, &mut table[..36]) {
        return None;
    }
    let len = (le32(&table, 4) as usize).clamp(36, table.len());
    if !phys_read(env, root, &mut table[..len]) {
        return None;
    }
    let step = if wide { 8 } else { 4 };
    (36..len).step_by(step).find_map(|off| {
        let pa = if wide {
            le64(&table, off) as usize
        } else {
            le32(&table, off) as usize
        };
        let mut h = [0u8; 60];
        (phys_read(env, pa, &mut h) && &h[..4] == b"MCFG" && le32(&h, 4) >= 60 && h[54] == 0)
            .then(|| le64(&h, 44) as usize)
    })
}

fn be32(b: &[u8], off: usize) -> u32 {
    u32::from_be_bytes(b[off..off + 4].try_into().unwrap())
}

fn cells(v: &[u8], at: usize, n: usize) -> usize {
    (0..n).fold(0, |a, i| a << 32 | be32(v, at + 4 * i) as usize)
}

fn fdt_host(tree: &[u8]) -> Option<Host> {
    let structs = be32(tree, 8) as usize;
    let strings = be32(tree, 12) as usize;
    let mut at = structs;
    let (mut generic, mut reg, mut ranges): (bool, Option<&[u8]>, Option<&[u8]>) = (false, None, None);
    loop {
        let token = be32(tree, at);
        at += 4;
        match token {
            1 | 2 if generic => break,
            1 => {
                let name_len = tree[at..].iter().position(|&c| c == 0)?;
                at = (at + name_len + 4) & !3;
                (reg, ranges) = (None, None);
            }
            2 | 4 => {}
            3 => {
                let len = be32(tree, at) as usize;
                let name_off = be32(tree, at + 4) as usize;
                let value = &tree[at + 8..at + 8 + len];
                at = (at + 8 + len + 3) & !3;
                let name = &tree[strings + name_off..];
                match &name[..name.iter().position(|&c| c == 0)?] {
                    b"compatible" => generic = value.split(|&c| c == 0).any(|c| c == b"pci-host-ecam-generic"),
                    b"reg" => reg = Some(value),
                    b"ranges" => ranges = Some(value),
                    _ => {}
                }
            }
            _ => return None,
        }
    }
    let ecam = cells(reg?, 0, 2);
    let mem32 = ranges.and_then(|r| {
        r.as_chunks::<28>()
            .0
            .iter()
            .find(|e| (be32(&e[..], 0) >> 24) & 3 == 2)
            .map(|e| (cells(e, 4, 2), cells(e, 12, 2), cells(e, 20, 2)))
    });
    Some(Host { ecam, mem32 })
}

fn host(env: &mut Env) -> Option<Host> {
    if let Some(ecam) = acpi_ecam(env) {
        return Some(Host { ecam, mem32: None });
    }
    if env.bi.fdt == 0 {
        return None;
    }
    let tree = unsafe { core::slice::from_raw_parts(env.bi.fdt as *const u8, env.bi.fdt_size) };
    fdt_host(tree)
}

fn assign_bar(cfg: &Config, host: &Host) -> Option<usize> {
    let bar = cfg.read32(0x10);
    check!(bar & 1 == 0, "edu bar 0 is not memory: {bar:#x}");
    let assigned = (bar & !0xf) as usize;
    if assigned != 0 {
        return Some(assigned);
    }
    let (pci, cpu, size) = host.mem32?;
    cfg.write32(0x10, u32::MAX);
    let need = (!(cfg.read32(0x10) & !0xf)).wrapping_add(1) as usize;
    check!(need.is_power_of_two() && need <= size, "edu bar 0 size {need:#x}");
    let at = pci.next_multiple_of(need);
    cfg.write32(0x10, at as u32);
    Some(at - pci + cpu)
}

struct Edu {
    dev: usize,
    cfg: Config,
    bar: usize,
}

fn find_edu(env: &mut Env) -> Option<Edu> {
    let Some(host) = host(env) else {
        println!("  no pci host bridge");
        return None;
    };
    let found = (0..32).find_map(|dev| {
        let va = phys_va(env, host.ecam + (dev << 15))?;
        (Config(va).read32(0) == EDU).then_some((dev, va))
    });
    let Some((dev, va)) = found else {
        println!("  no edu device on bus 0 (qemu -device edu)");
        return None;
    };
    let cfg = Config(va);
    let Some(bar) = assign_bar(&cfg, &host) else {
        println!("  edu bar 0 unassigned and no pci memory window");
        return None;
    };
    Some(Edu { dev, cfg, bar })
}

fn iommu_present() -> bool {
    io_space_control_fault(SLOT_IO_SPACE_CONTROL).is_ok()
}

fn confine(env: &mut Env, dev: usize) -> Option<(CPtr, CPtr)> {
    if !iommu_present() {
        return None;
    }
    let device = env.slot();
    io_space_control_issue(SLOT_IO_SPACE_CONTROL, dev << 3, SLOT_CNODE, device, 64).expect("edu device cap");
    let space = env.retype(ObjectType::IoSpace, 0).expect("io space");
    io_device_attach(device, space).expect("attach edu");
    Some((device, space))
}

pub fn test_pci_msi(env: &mut Env) {
    let Some(Edu { dev, cfg, bar }) = find_edu(env) else {
        return;
    };
    let Some(msi) = cfg.capability(CAP_MSI) else {
        check!(false, "edu has no msi capability");
        return;
    };
    let handler = env.slot();
    let (addr, data) = match irq_control_get_msi(SLOT_IRQ_CONTROL, MSI_IRQ, dev << 3, SLOT_CNODE, handler, 64) {
        Ok(v) => v,
        Err(Error::IllegalOperation) => {
            println!("  edu at 00:{dev:02x}.0, no msi controller on this machine");
            return;
        }
        Err(e) => {
            check!(false, "msi for edu: {e:?}");
            return;
        }
    };
    let confined = confine(env, dev);
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    irq_handler_set_notification(handler, n).expect("msi notification");
    let command = cfg.read32(0x04) & 0xffff;
    cfg.write32(0x04, command | CMD_MEMORY | CMD_MASTER | CMD_NO_INTX);
    let control = cfg.read16(msi + 2);
    let wide = control & (1 << 7) != 0;
    cfg.write32(msi + 4, addr as u32);
    if wide {
        cfg.write32(msi + 8, (addr as u64 >> 32) as u32);
        cfg.write16(msi + 12, data as u16);
    } else {
        cfg.write16(msi + 8, data as u16);
    }
    cfg.write16(msi + 2, (control & !(7 << 4)) | 1);
    let regs = phys_va(env, bar).expect("edu registers");
    let read = |off: usize| unsafe { core::ptr::read_volatile((regs + off) as *const u32) };
    let write = |off: usize, v: u32| unsafe { core::ptr::write_volatile((regs + off) as *mut u32, v) };
    write(EDU_LIVE, 0x1234_5678);
    check!(read(EDU_LIVE) == !0x1234_5678, "edu liveness {:#x}", read(EDU_LIVE));
    let start = microhx_sys::debug_clock();
    for round in 0..ROUNDS {
        let bit = 1 << round;
        write(EDU_RAISE, bit);
        microhx_sys::wait(n);
        check!(read(EDU_STATUS) & bit != 0, "edu status {:#x}", read(EDU_STATUS));
        write(EDU_ACK, bit);
        irq_handler_ack(handler).expect("msi ack");
    }
    let end = microhx_sys::debug_clock();
    check!(microhx_sys::poll(n) == 0, "msi arrived without a request");
    cfg.write16(msi + 2, control & !1);
    cfg.write32(0x04, command);
    cnode_delete(SLOT_CNODE, handler, 64).expect("delete msi handler");
    if let Some((device, space)) = confined {
        cnode_delete(SLOT_CNODE, space, 64).expect("delete io space");
        cnode_delete(SLOT_CNODE, device, 64).expect("delete edu device cap");
    }
    let us = (end.now - start.now) * 1_000_000 / start.frequency;
    println!(
        "  edu at 00:{dev:02x}.0, bar {bar:#x}, {ROUNDS} msi to {addr:#x}/{data:#x} in {us} us{}{}",
        if wide { ", 64-bit address" } else { "" },
        if confined.is_some() { ", through the iommu" } else { "" }
    );
}

const EDU_DMA_SRC: usize = 0x80;
const EDU_DMA_DST: usize = 0x88;
const EDU_DMA_COUNT: usize = 0x90;
const EDU_DMA_CMD: usize = 0x98;
const EDU_BUFFER: u64 = 0x40000;
const DMA_RUN: u64 = 1;
const DMA_TO_RAM: u64 = 2;
const IOVA: usize = 0x0010_0000;
const DMA_VA: usize = 0x3600_0000;
const DMA_BYTES: u64 = 64;

struct Dma(usize);

impl Dma {
    fn run(&self, src: u64, dst: u64, cmd: u64) -> bool {
        let w = |off: usize, v: u64| unsafe { core::ptr::write_volatile((self.0 + off) as *mut u64, v) };
        w(EDU_DMA_SRC, src);
        w(EDU_DMA_DST, dst);
        w(EDU_DMA_COUNT, DMA_BYTES);
        w(EDU_DMA_CMD, cmd | DMA_RUN);
        let start = microhx_sys::debug_clock();
        while unsafe { core::ptr::read_volatile((self.0 + EDU_DMA_CMD) as *const u64) } & DMA_RUN != 0 {
            if microhx_sys::debug_clock().now - start.now > start.frequency * 2 {
                return false;
            }
            microhx_sys::yield_now();
        }
        true
    }

    fn to_device(&self, iova: usize) -> bool {
        self.run(iova as u64, EDU_BUFFER, 0)
    }

    fn to_ram(&self, iova: usize) -> bool {
        self.run(EDU_BUFFER, iova as u64, DMA_TO_RAM)
    }
}

fn drain_faults() -> usize {
    let mut n = 0;
    while let Ok(Some(_)) = io_space_control_fault(SLOT_IO_SPACE_CONTROL) {
        n += 1;
    }
    n
}

fn next_fault() -> Option<IoFault> {
    let start = microhx_sys::debug_clock();
    loop {
        if let Ok(Some(f)) = io_space_control_fault(SLOT_IO_SPACE_CONTROL) {
            return Some(f);
        }
        if microhx_sys::debug_clock().now - start.now > start.frequency / 10 {
            return None;
        }
        microhx_sys::yield_now();
    }
}

fn map_io(env: &mut Env, frame: CPtr, space: CPtr, iova: usize, rights: Rights) -> usize {
    let mut tables = 0;
    loop {
        match frame_map_io(frame, space, iova, rights) {
            Ok(()) => return tables,
            Err(Error::FailedLookup) => {
                let pt = env.retype(ObjectType::IoPageTable, 0).expect("io page table");
                io_page_table_map(pt, space, iova).expect("io page table map");
                tables += 1;
            }
            Err(e) => panic!("frame_map_io {iova:#x}: {e:?}"),
        }
    }
}

fn bytes(va: usize) -> &'static mut [u8] {
    unsafe { core::slice::from_raw_parts_mut(va as *mut u8, DMA_BYTES as usize) }
}

pub fn test_iommu_dma(env: &mut Env) {
    let r = io_space_control_fault(SLOT_IO_SPACE_CONTROL);
    if r.is_err() {
        check!(
            r == Err(Error::InvalidCapability),
            "io space control without an iommu: {r:?}"
        );
        check!(
            env.retype(ObjectType::IoSpace, 0) == Err(Error::IllegalOperation),
            "io space without an iommu"
        );
        println!("  no iommu on this machine");
        return;
    }
    let Some(Edu { dev, cfg, bar }) = find_edu(env) else {
        return;
    };
    let rid = dev << 3;
    let regs = phys_va(env, bar).expect("edu registers");
    let dma = Dma(regs);
    let command = cfg.read32(0x04) & 0xffff;
    cfg.write32(0x04, command | CMD_MEMORY | CMD_MASTER);
    drain_faults();

    let device = env.slot();
    let r = io_space_control_issue(SLOT_IO_SPACE_CONTROL, MAX_IO_DEVICES, SLOT_CNODE, device, 64);
    check!(r == Err(Error::RangeError), "device id beyond the limit gave {r:?}");
    io_space_control_issue(SLOT_IO_SPACE_CONTROL, rid, SLOT_CNODE, device, 64).expect("edu device cap");
    let copy = env.slot();
    let r = cnode_copy(SLOT_CNODE, copy, 64, SLOT_CNODE, SLOT_IO_SPACE_CONTROL, 64, Rights::ALL);
    check!(r == Err(Error::IllegalOperation), "io space control copied: {r:?}");

    let space = env.retype(ObjectType::IoSpace, 0).expect("io space");
    let frame = env.map_new_page(DMA_VA);
    let pattern: [u8; DMA_BYTES as usize] = core::array::from_fn(|i| (i * 7 + 3) as u8);
    bytes(DMA_VA).copy_from_slice(&pattern);
    let back = DMA_VA + 0x800;

    check!(dma.to_ram(IOVA + 0x800), "edu dma timed out before attach");
    check!(
        bytes(back).iter().all(|&b| b == 0),
        "dma reached ram before the device was attached"
    );
    let blocked = next_fault();
    drain_faults();

    let io_frame = env.slot();
    cnode_copy(SLOT_CNODE, io_frame, 64, SLOT_CNODE, frame, 64, Rights::ALL).expect("frame copy");
    let r = frame_map_io(io_frame, space, IOVA + 1, Rights::RW);
    check!(r == Err(Error::AlignmentError), "unaligned iova gave {r:?}");
    let r = frame_map_io(io_frame, space, 1 << 39, Rights::RW);
    check!(r == Err(Error::InvalidArgument), "iova beyond 39 bits gave {r:?}");
    let r = frame_map_io(io_frame, SLOT_VSPACE, IOVA, Rights::RW);
    check!(r == Err(Error::InvalidCapability), "vspace as io space gave {r:?}");
    let r = frame_map_io(frame, space, IOVA, Rights::RW);
    check!(
        r == Err(Error::InvalidCapability),
        "frame mapped in a vspace went into an io space: {r:?}"
    );
    let tables = map_io(env, io_frame, space, IOVA, Rights::RW);
    let r = frame_map(io_frame, SLOT_VSPACE, DMA_VA + 0x10_0000, Rights::RW, 0);
    check!(
        r == Err(Error::InvalidCapability),
        "io-mapped frame went into a vspace: {r:?}"
    );
    io_device_attach(device, space).expect("attach edu");
    check!(
        io_device_attach(device, space).is_ok(),
        "attaching twice to the same io space"
    );
    let other = env.retype(ObjectType::IoSpace, 0).expect("second io space");
    let r = io_device_attach(device, other);
    check!(r == Err(Error::DeleteFirst), "device attached to two io spaces: {r:?}");

    check!(dma.to_device(IOVA), "edu dma to the device timed out");
    check!(dma.to_ram(IOVA + 0x800), "edu dma to ram timed out");
    check!(
        bytes(back) == &pattern[..],
        "dma round trip through iova {IOVA:#x}: {:?}",
        &bytes(back)[..8]
    );
    check!(drain_faults() == 0, "faults from mapped dma");

    bytes(back).fill(0);
    frame_unmap(io_frame).expect("io unmap");
    check!(dma.to_ram(IOVA + 0x800), "edu dma after unmap timed out");
    check!(bytes(back).iter().all(|&b| b == 0), "dma reached an unmapped iova");
    let unmapped = next_fault();
    if let Some(f) = unmapped {
        check!(f.device == rid, "fault from device {:#x}, expected {rid:#x}", f.device);
        check!(
            f.address == IOVA || f.address == 0,
            "fault at {:#x}, expected {IOVA:#x}",
            f.address
        );
        check!(f.flags & io::FAULT_BLOCKED == 0, "fault flags {:#x}", f.flags);
    }
    drain_faults();

    map_io(env, io_frame, space, IOVA, Rights::READ);
    check!(dma.to_ram(IOVA + 0x800), "edu dma to a read-only page timed out");
    check!(bytes(back).iter().all(|&b| b == 0), "dma wrote a read-only page");
    check!(dma.to_device(IOVA), "edu read of a read-only page timed out");
    let readonly = next_fault();
    drain_faults();

    io_device_detach(device).expect("detach");
    check!(dma.to_ram(IOVA + 0x800), "edu dma after detach timed out");
    check!(bytes(back).iter().all(|&b| b == 0), "dma reached ram after detach");
    drain_faults();
    io_device_attach(device, other).expect("attach to the second io space");
    cnode_delete(SLOT_CNODE, other, 64).expect("delete attached io space");
    io_device_attach(device, space).expect("attach after the io space died");
    check!(dma.to_device(IOVA), "edu dma after reattach timed out");
    cnode_delete(SLOT_CNODE, io_frame, 64).expect("delete io frame");
    check!(dma.to_ram(IOVA + 0x800), "edu dma after frame delete timed out");
    check!(bytes(back).iter().all(|&b| b == 0), "dma reached a deleted frame");
    cnode_delete(SLOT_CNODE, device, 64).expect("delete device");
    cnode_delete(SLOT_CNODE, space, 64).expect("delete io space");
    drain_faults();
    cfg.write32(0x04, command);
    println!(
        "  edu 00:{dev:02x}.0: {tables} io page tables, dma round trip at iova {IOVA:#x}; faults: blocked {}, unmapped {}, read-only {}",
        describe(blocked),
        describe(unmapped),
        describe(readonly)
    );
}

fn describe(f: Option<IoFault>) -> &'static str {
    match f {
        None => "none",
        Some(f) if f.flags & io::FAULT_BLOCKED != 0 => "blocked",
        Some(f) if f.flags & io::FAULT_PERMISSION != 0 => "permission",
        Some(f) if f.flags & io::FAULT_TRANSLATION != 0 => "translation",
        Some(_) => "other",
    }
}
