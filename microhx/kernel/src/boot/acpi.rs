use crate::mem::kspace::map_firmware;

const HEADER: usize = 36;
const MAX_TABLE: usize = 4 << 20;
const MAX_ENTRIES: usize = 256;

fn bytes(pa: usize, len: usize) -> Option<&'static [u8]> {
    let va = map_firmware(pa, len)?;
    Some(unsafe { core::slice::from_raw_parts(va as *const u8, len) })
}

pub fn u16_at(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(off..off.checked_add(2)?)?.try_into().ok()?))
}

pub fn u32_at(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(off..off.checked_add(4)?)?.try_into().ok()?))
}

pub fn u64_at(b: &[u8], off: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(off..off.checked_add(8)?)?.try_into().ok()?))
}

fn checksum(b: &[u8]) -> bool {
    b.iter().fold(0u8, |a, &x| a.wrapping_add(x)) == 0
}

pub fn valid_rsdp(pa: usize) -> bool {
    let Some(b) = bytes(pa, 20) else { return false };
    if &b[..8] != b"RSD PTR " || !checksum(b) {
        return false;
    }
    if b[15] < 2 {
        return true;
    }
    let Some(len) = bytes(pa, 36).and_then(|x| u32_at(x, 20)) else {
        return false;
    };
    (36..=4096).contains(&len) && bytes(pa, len as usize).is_some_and(checksum)
}

fn table(pa: usize) -> Option<&'static [u8]> {
    let len = u32_at(bytes(pa, HEADER)?, 4)? as usize;
    if !(HEADER..=MAX_TABLE).contains(&len) {
        return None;
    }
    bytes(pa, len).filter(|t| checksum(t))
}

#[derive(Clone, Copy)]
pub struct Acpi {
    pub rsdp: usize,
    root: &'static [u8],
    wide: bool,
}

impl Acpi {
    pub fn new(rsdp: usize) -> Option<Self> {
        if !valid_rsdp(rsdp) {
            return None;
        }
        let r = bytes(rsdp, 20)?;
        let xsdt = if r[15] >= 2 {
            bytes(rsdp, 36).and_then(|x| u64_at(x, 24))
        } else {
            None
        };
        let (root, wide, sig) = match xsdt.filter(|&x| x != 0) {
            Some(x) => (usize::try_from(x).ok()?, true, b"XSDT"),
            None => (u32_at(r, 16)? as usize, false, b"RSDT"),
        };
        let root = table(root).filter(|t| &t[..4] == sig)?;
        Some(Self { rsdp, root, wide })
    }

    pub fn tables(&self) -> impl Iterator<Item = &'static [u8]> + '_ {
        let step = if self.wide { 8 } else { 4 };
        (HEADER..self.root.len())
            .step_by(step)
            .take(MAX_ENTRIES)
            .filter_map(move |off| {
                let pa = if self.wide {
                    usize::try_from(u64_at(self.root, off)?).ok()?
                } else {
                    u32_at(self.root, off)? as usize
                };
                table(pa)
            })
    }

    pub fn find(&self, sig: &[u8; 4]) -> Option<&'static [u8]> {
        self.tables().find(|t| &t[..4] == sig)
    }
}

pub struct Entries<'a> {
    data: &'a [u8],
    off: usize,
}

impl<'a> Entries<'a> {
    pub fn new(table: &'a [u8], start: usize) -> Self {
        Self {
            data: table,
            off: start,
        }
    }
}

impl<'a> Iterator for Entries<'a> {
    type Item = (u8, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let kind = *self.data.get(self.off)?;
        let len = *self.data.get(self.off + 1)? as usize;
        if len < 2 {
            return None;
        }
        let e = self.data.get(self.off..self.off + len)?;
        self.off += len;
        Some((kind, e))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResetRegister {
    pub space: u8,
    pub address: u64,
    pub value: u8,
}

impl ResetRegister {
    pub const SYSTEM_MEMORY: u8 = 0;
    pub const SYSTEM_IO: u8 = 1;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Fadt {
    pub sci: u16,
    pub flags: u32,
    pub iapc_boot_arch: u16,
    pub arm_boot_arch: u16,
    pub reset: Option<ResetRegister>,
}

impl Fadt {
    pub const RESET_REG_SUP: u32 = 1 << 10;
    pub const HW_REDUCED: u32 = 1 << 20;
    pub const IAPC_NO_MSI: u16 = 1 << 3;
    pub const IAPC_NO_CMOS_RTC: u16 = 1 << 5;
    pub const ARM_PSCI: u16 = 1 << 0;
    pub const ARM_PSCI_HVC: u16 = 1 << 1;

    pub fn parse(t: &[u8]) -> Self {
        let flags = u32_at(t, 112).unwrap_or(0);
        Self {
            sci: u16_at(t, 46).unwrap_or(0),
            flags,
            iapc_boot_arch: u16_at(t, 109).unwrap_or(0),
            arm_boot_arch: u16_at(t, 129).unwrap_or(0),
            reset: Self::reset_register(t, flags),
        }
    }

    fn reset_register(t: &[u8], flags: u32) -> Option<ResetRegister> {
        if flags & Self::RESET_REG_SUP == 0 {
            return None;
        }
        let r = ResetRegister {
            space: *t.get(116)?,
            address: u64_at(t, 120)?,
            value: *t.get(128)?,
        };
        (r.address != 0).then_some(r)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Ecam {
    pub base: u64,
    pub segment: u16,
    pub bus_start: u8,
    pub bus_end: u8,
}

pub fn mcfg(t: &[u8]) -> impl Iterator<Item = Ecam> + '_ {
    (44..t.len()).step_by(16).filter_map(move |off| {
        let e = t.get(off..off + 16)?;
        Some(Ecam {
            base: u64_at(e, 0)?,
            segment: u16_at(e, 8)?,
            bus_start: e[10],
            bus_end: e[11],
        })
    })
}
