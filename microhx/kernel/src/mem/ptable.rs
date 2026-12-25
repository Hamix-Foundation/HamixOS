use microhx_abi::Error;

use super::{PAGE_SIZE, phys_ptr};

pub const LEVELS: usize = 3;
pub const ENTRIES: usize = 512;
pub const LEAF: usize = LEVELS - 1;

#[derive(Clone, Copy, Default)]
pub struct Perm {
    pub write: bool,
    pub exec: bool,
    pub device: bool,
}

pub trait Format {
    fn table(&self, pa: usize, level: usize) -> u64;
    fn leaf(&self, pa: usize, perm: Perm) -> u64;
    fn valid(&self, e: u64) -> bool;
    fn entry_pa(&self, e: u64) -> usize;
    fn written(&self, _entry: *const u64) {}
}

pub fn shift(level: usize) -> usize {
    12 + 9 * (LEVELS - 1 - level)
}

pub fn index(va: usize, level: usize) -> usize {
    (va >> shift(level)) & (ENTRIES - 1)
}

pub fn table<'a>(pa: usize) -> &'a mut [u64; ENTRIES] {
    unsafe { &mut *phys_ptr::<[u64; ENTRIES]>(pa) }
}

pub fn write(f: &dyn Format, slot: *mut u64, v: u64) {
    unsafe { core::ptr::write_volatile(slot, v) };
    f.written(slot);
}

pub fn lookup(f: &dyn Format, root: usize, va: usize, level: usize) -> Result<*mut u64, usize> {
    let mut t = root;
    for l in 0..level {
        let e = table(t)[index(va, l)];
        if !f.valid(e) {
            return Err(l);
        }
        t = f.entry_pa(e);
    }
    Ok(&mut table(t)[index(va, level)] as *mut u64)
}

pub fn check(va: usize, bits: usize) -> Result<(), Error> {
    if va & (PAGE_SIZE - 1) != 0 {
        return Err(Error::AlignmentError);
    }
    if va >> bits != 0 {
        return Err(Error::InvalidArgument);
    }
    Ok(())
}

pub fn install_table(f: &dyn Format, root: usize, va: usize, pt: usize) -> Result<(usize, usize), Error> {
    let level = match lookup(f, root, va, LEAF) {
        Ok(_) => return Err(Error::DeleteFirst),
        Err(l) => l,
    };
    let entry = lookup(f, root, va, level).map_err(|_| Error::FailedLookup)?;
    write(f, entry, f.table(pt, level));
    Ok((level, va & !((1 << shift(level)) - 1)))
}

pub fn install_leaf(f: &dyn Format, root: usize, va: usize, pa: usize, perm: Perm) -> Result<(), Error> {
    let entry = lookup(f, root, va, LEAF).map_err(|_| Error::FailedLookup)?;
    let old = unsafe { *entry };
    if f.valid(old) && f.entry_pa(old) != pa {
        return Err(Error::DeleteFirst);
    }
    write(f, entry, f.leaf(pa, perm));
    Ok(())
}

pub fn remove(f: &dyn Format, root: usize, va: usize, level: usize, pa: usize) -> bool {
    let Ok(entry) = lookup(f, root, va, level) else {
        return false;
    };
    let e = unsafe { *entry };
    if f.valid(e) && f.entry_pa(e) == pa {
        write(f, entry, 0);
        return true;
    }
    false
}
