use microhx_abi::Error;

use crate::drivers::mmio::Mmio;
use crate::sync::Global;

const MAX_IOAPICS: usize = 8;
const REG_VERSION: u32 = 1;
const MASKED: u32 = 1 << 16;
const LEVEL: u32 = 1 << 15;
const ACTIVE_LOW: u32 = 1 << 13;

#[derive(Clone, Copy)]
struct IoApic {
    pa: usize,
    gsi_base: u32,
    pins: u32,
    mmio: Mmio,
}

#[derive(Clone, Copy)]
struct Override {
    gsi: u32,
    flags: u16,
}

struct State {
    apics: [IoApic; MAX_IOAPICS],
    count: usize,
    overrides: [Option<Override>; 16],
    dest: u32,
}

static STATE: Global<State> = Global::new(State {
    apics: [IoApic {
        pa: 0,
        gsi_base: 0,
        pins: 0,
        mmio: Mmio(0),
    }; MAX_IOAPICS],
    count: 0,
    overrides: [None; 16],
    dest: 0,
});

pub fn add(pa: usize, gsi_base: u32) {
    let s = STATE.get();
    if s.count < MAX_IOAPICS {
        s.apics[s.count] = IoApic {
            pa,
            gsi_base,
            pins: 0,
            mmio: Mmio(0),
        };
        s.count += 1;
    }
}

pub fn add_override(source: u8, gsi: u32, flags: u16) {
    if let Some(o) = STATE.get().overrides.get_mut(source as usize) {
        *o = Some(Override { gsi, flags });
    }
}

fn read(a: &IoApic, reg: u32) -> u32 {
    a.mmio.write32(0, reg);
    a.mmio.read32(0x10)
}

fn write(a: &IoApic, reg: u32, v: u32) {
    a.mmio.write32(0, reg);
    a.mmio.write32(0x10, v);
}

pub fn init(dest: u32) -> (usize, u32) {
    let s = STATE.get();
    s.dest = dest;
    let mut pins = 0;
    for a in s.apics[..s.count].iter_mut() {
        a.mmio = Mmio(crate::mem::kspace::map_device(a.pa, 0x1000));
        a.pins = ((read(a, REG_VERSION) >> 16) & 0xff) + 1;
        for i in 0..a.pins {
            write(a, 0x10 + 2 * i, MASKED);
            write(a, 0x11 + 2 * i, 0);
        }
        pins += a.pins;
    }
    (s.count, pins)
}

fn locate(gsi: u32) -> Option<(IoApic, u32)> {
    let s = STATE.get();
    s.apics[..s.count]
        .iter()
        .find(|a| gsi >= a.gsi_base && gsi < a.gsi_base + a.pins)
        .map(|a| (*a, gsi - a.gsi_base))
}

fn source(irq: usize) -> (u32, u32) {
    if irq < 16 {
        let (gsi, flags) = match STATE.get().overrides[irq] {
            Some(o) => (o.gsi, o.flags),
            None => (irq as u32, 0),
        };
        let low = if flags & 3 == 3 { ACTIVE_LOW } else { 0 };
        let level = if (flags >> 2) & 3 == 3 { LEVEL } else { 0 };
        (gsi, low | level)
    } else {
        (irq as u32, LEVEL | ACTIVE_LOW)
    }
}

pub fn route(irq: usize, vector: u8) -> Result<(), Error> {
    let (gsi, mode) = source(irq);
    let (a, pin) = locate(gsi).ok_or(Error::RangeError)?;
    let cur = read(&a, 0x10 + 2 * pin) & 0xff;
    if cur != 0 && cur != vector as u32 {
        return Err(Error::RevokeFirst);
    }
    write(&a, 0x11 + 2 * pin, STATE.get().dest << 24);
    write(&a, 0x10 + 2 * pin, MASKED | mode | vector as u32);
    Ok(())
}

fn update(irq: usize, f: impl FnOnce(u32) -> u32) {
    let (gsi, _) = source(irq);
    if let Some((a, pin)) = locate(gsi) {
        let v = read(&a, 0x10 + 2 * pin);
        write(&a, 0x10 + 2 * pin, f(v));
    }
}

pub fn mask(irq: usize) {
    update(irq, |v| v | MASKED);
}

pub fn unmask(irq: usize) {
    update(irq, |v| if v & 0xff != 0 { v & !MASKED } else { v });
}

pub fn unroute(irq: usize) {
    update(irq, |_| MASKED);
}
