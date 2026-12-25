use core::arch::asm;

use microhx_abi::Error;

use crate::drivers::mmio::Mmio;
use crate::mem::{frames, phys_to_virt};
use crate::sync::Global;

const GITS_CTLR: usize = 0x00;
const GITS_TYPER: usize = 0x08;
const GITS_CBASER: usize = 0x80;
const GITS_CWRITER: usize = 0x88;
const GITS_CREADR: usize = 0x90;
const GITS_BASER: usize = 0x100;
const GITS_TRANSLATER: usize = 0x1_0040;
const ITS_SIZE: usize = 0x2_0000;

const GICR_CTLR: usize = 0x00;
const GICR_TYPER: usize = 0x08;
const GICR_PROPBASER: usize = 0x70;
const GICR_PENDBASER: usize = 0x78;

const LPI_BASE: usize = 8192;
const ID_BITS: u64 = 14;
pub const LPIS: usize = 64;
const EVENT_BITS: u64 = 6;
const ITT_BYTES: usize = 1 << 10;
const MAX_DEVICES: usize = 16;
const DEVICE_TABLE_BYTES: usize = 64 << 10;
const QUEUE_BYTES: usize = 4096;

const CACHE_WAWB: u64 = 7;
const INNER_SHAREABLE: u64 = 1;
const PROP_PRIORITY: u8 = 0xa0 | 2;

const CMD_SYNC: u64 = 0x05;
const CMD_MAPD: u64 = 0x08;
const CMD_MAPC: u64 = 0x09;
const CMD_MAPTI: u64 = 0x0a;
const CMD_INV: u64 = 0x0c;
const CMD_DISCARD: u64 = 0x0f;

#[derive(Clone, Copy)]
struct Device {
    id: u32,
    users: usize,
}

struct Its {
    regs: Mmio,
    pa: usize,
    queue: usize,
    write: usize,
    prop: usize,
    target: u64,
    device_ids: usize,
    devices: [Option<Device>; MAX_DEVICES],
    itts: usize,
    lpi_device: [Option<u32>; LPIS],
}

static ITS: Global<Option<Its>> = Global::new(None);

fn clean(va: usize, len: usize) {
    let mut a = va & !63;
    while a < va + len {
        unsafe { asm!("dc civac, {}", in(reg) a, options(nostack)) };
        a += 64;
    }
    unsafe { asm!("dsb ish", options(nostack)) };
}

fn alloc(bytes: usize, align: usize) -> usize {
    let pa = frames::alloc(bytes, align).expect("gic its tables");
    clean(phys_to_virt(pa), bytes);
    pa
}

fn table_attrs() -> u64 {
    CACHE_WAWB << 59 | INNER_SHAREABLE << 10
}

pub fn init(pa: usize, redist: Mmio, dist_typer: u32) -> Option<usize> {
    if dist_typer & (1 << 17) == 0 || redist.read64(GICR_TYPER) & 1 == 0 {
        return None;
    }
    let regs = Mmio(crate::mem::kspace::map_device(pa, ITS_SIZE));
    let typer = regs.read64(GITS_TYPER);
    if typer & 1 == 0 {
        return None;
    }
    let id_bits = ID_BITS.min(((dist_typer >> 19) & 0x1f) as u64 + 1);
    let prop_bytes = (1usize << id_bits) - LPI_BASE;
    let prop = alloc(prop_bytes.max(4096), 4096);
    unsafe { core::ptr::write_bytes(phys_to_virt(prop) as *mut u8, PROP_PRIORITY, prop_bytes) };
    clean(phys_to_virt(prop), prop_bytes);
    let pending = alloc(64 << 10, 64 << 10);
    redist.write32(GICR_CTLR, redist.read32(GICR_CTLR) & !1);
    redist.write64(
        GICR_PROPBASER,
        prop as u64 | CACHE_WAWB << 7 | INNER_SHAREABLE << 10 | (id_bits - 1),
    );
    redist.write64(
        GICR_PENDBASER,
        pending as u64 | 1 << 62 | CACHE_WAWB << 7 | INNER_SHAREABLE << 10,
    );
    redist.write32(GICR_CTLR, redist.read32(GICR_CTLR) | 1);

    regs.write32(GITS_CTLR, 0);
    while regs.read32(GITS_CTLR) & (1 << 31) == 0 {
        core::hint::spin_loop();
    }
    let mut device_ids = 0;
    for n in 0..8 {
        let off = GITS_BASER + n * 8;
        let baser = regs.read64(off);
        let kind = (baser >> 56) & 7;
        if kind == 0 {
            continue;
        }
        let entry = ((baser >> 48) & 0x1f) as usize + 1;
        let bytes = if kind == 1 { DEVICE_TABLE_BYTES } else { 64 << 10 };
        let table = alloc(bytes, 64 << 10);
        let value = |page_code: u64, pages: usize| {
            table as u64
                | 1 << 63
                | table_attrs()
                | (baser & (0x7 << 56 | 0x1f << 48))
                | page_code << 8
                | (pages as u64 - 1)
        };
        regs.write64(off, value(0, bytes / 4096));
        if (regs.read64(off) >> 8) & 3 != 0 {
            regs.write64(off, value(2, bytes / (64 << 10)));
        }
        if kind == 1 {
            device_ids = bytes / entry;
        }
    }
    let devbits = ((typer >> 13) & 0x1f) as usize + 1;
    let device_ids = device_ids.min(1 << devbits);
    if device_ids == 0 {
        return None;
    }
    let queue = alloc(QUEUE_BYTES, 64 << 10);
    regs.write64(
        GITS_CBASER,
        queue as u64 | 1 << 63 | table_attrs() | (QUEUE_BYTES / 4096 - 1) as u64,
    );
    regs.write64(GITS_CWRITER, 0);
    regs.write32(GITS_CTLR, 1);
    let target = if typer & (1 << 19) != 0 {
        (redist_pa(redist) as u64) & !0xffff
    } else {
        ((redist.read64(GICR_TYPER) >> 8) & 0xffff) << 16
    };
    let itts = alloc(MAX_DEVICES * ITT_BYTES, 4096);
    *ITS.get() = Some(Its {
        regs,
        pa,
        queue,
        write: 0,
        prop,
        target,
        device_ids,
        devices: [None; MAX_DEVICES],
        itts,
        lpi_device: [None; LPIS],
    });
    let its = ITS.get().as_mut().unwrap();
    its.command([CMD_MAPC, 0, 1 << 63 | target, 0]);
    its.sync();
    Some(device_ids)
}

fn redist_pa(redist: Mmio) -> usize {
    super::gic::redist_phys(redist)
}

impl Its {
    fn command(&mut self, words: [u64; 4]) {
        let slot = phys_to_virt(self.queue + self.write) as *mut u64;
        for (i, w) in words.iter().enumerate() {
            unsafe { slot.add(i).write_volatile(*w) };
        }
        clean(slot as usize, 32);
        self.write = (self.write + 32) % QUEUE_BYTES;
        self.regs.write64(GITS_CWRITER, self.write as u64);
        while self.regs.read64(GITS_CREADR) as usize & !0x1f != self.write {
            core::hint::spin_loop();
        }
    }

    fn sync(&mut self) {
        let target = self.target;
        self.command([CMD_SYNC, 0, target, 0]);
    }

    fn set_prop(&mut self, lpi: usize, enabled: bool) {
        let at = phys_to_virt(self.prop + lpi) as *mut u8;
        unsafe { at.write_volatile(PROP_PRIORITY | enabled as u8) };
        clean(at as usize, 1);
    }

    fn device(&mut self, id: u32) -> Result<usize, Error> {
        if let Some(i) = self.devices.iter().position(|d| d.is_some_and(|d| d.id == id)) {
            self.devices[i].as_mut().unwrap().users += 1;
            return Ok(i);
        }
        let i = self
            .devices
            .iter()
            .position(|d| d.is_none())
            .ok_or(Error::NotEnoughMemory)?;
        let itt = self.itts + i * ITT_BYTES;
        self.devices[i] = Some(Device { id, users: 1 });
        self.command([CMD_MAPD | (id as u64) << 32, EVENT_BITS - 1, 1 << 63 | itt as u64, 0]);
        Ok(i)
    }

    fn release(&mut self, id: u32) {
        let Some(i) = self.devices.iter().position(|d| d.is_some_and(|d| d.id == id)) else {
            return;
        };
        let d = self.devices[i].as_mut().unwrap();
        d.users -= 1;
        if d.users == 0 {
            self.devices[i] = None;
            self.command([CMD_MAPD | (id as u64) << 32, 0, 0, 0]);
        }
    }
}

pub fn doorbell() -> Option<usize> {
    ITS.get().as_ref().map(|i| (i.pa + GITS_TRANSLATER) & !0xfff)
}

pub fn present() -> bool {
    ITS.get().is_some()
}

pub fn map(lpi: usize, device: usize) -> Result<(usize, usize), Error> {
    let its = ITS.get().as_mut().ok_or(Error::IllegalOperation)?;
    if lpi >= LPIS {
        return Err(Error::RangeError);
    }
    if device >= its.device_ids {
        return Err(Error::InvalidArgument);
    }
    if its.lpi_device[lpi].is_some() {
        return Err(Error::RevokeFirst);
    }
    let id = device as u32;
    its.device(id)?;
    its.lpi_device[lpi] = Some(id);
    let dev = (id as u64) << 32;
    its.command([CMD_MAPTI | dev, lpi as u64 | ((LPI_BASE + lpi) as u64) << 32, 0, 0]);
    its.set_prop(lpi, true);
    its.command([CMD_INV | dev, lpi as u64, 0, 0]);
    its.sync();
    Ok((its.pa + GITS_TRANSLATER, lpi))
}

pub fn unmap(lpi: usize) {
    let Some(its) = ITS.get().as_mut() else { return };
    let Some(id) = its.lpi_device.get_mut(lpi).and_then(|d| d.take()) else {
        return;
    };
    its.set_prop(lpi, false);
    its.command([CMD_DISCARD | (id as u64) << 32, lpi as u64, 0, 0]);
    its.release(id);
    its.sync();
}

pub fn intid(lpi: usize) -> usize {
    LPI_BASE + lpi
}

pub fn lpi_of(intid: usize) -> Option<usize> {
    intid.checked_sub(LPI_BASE).filter(|&l| l < LPIS)
}
