use crate::arch::mmu;

use super::{PAGE_SIZE, phys_ptr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemKind {
    Normal,
    WriteCombine,
    Device,
}

#[derive(Clone, Copy, Debug)]
pub struct Attr {
    pub write: bool,
    pub exec: bool,
    pub user: bool,
    pub global: bool,
    pub kind: MemKind,
}

impl Attr {
    pub const KERNEL_RW: Attr = Attr {
        write: true,
        exec: false,
        user: false,
        global: true,
        kind: MemKind::Normal,
    };
    pub const KERNEL_RX: Attr = Attr {
        write: false,
        exec: true,
        user: false,
        global: true,
        kind: MemKind::Normal,
    };
    pub const KERNEL_RO: Attr = Attr {
        write: false,
        exec: false,
        user: false,
        global: true,
        kind: MemKind::Normal,
    };
    pub const KERNEL_DEVICE: Attr = Attr {
        write: true,
        exec: false,
        user: false,
        global: true,
        kind: MemKind::Device,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapError {
    NoMemory,
    AlreadyMapped,
    MissingTable(usize),
    Misaligned,
}

pub const ENTRIES: usize = 512;

pub fn level_shift(level: usize) -> usize {
    12 + 9 * (mmu::levels() - 1 - level)
}

pub fn level_size(level: usize) -> usize {
    1 << level_shift(level)
}

pub fn index(va: usize, level: usize) -> usize {
    let entries = if level == 0 { mmu::root_entries() } else { ENTRIES };
    (va >> level_shift(level)) & (entries - 1)
}

pub fn table<'a>(pa: usize) -> &'a mut [u64; ENTRIES] {
    unsafe { &mut *phys_ptr::<[u64; ENTRIES]>(pa) }
}

pub fn lookup_slot(root: usize, va: usize, level: usize) -> Result<*mut u64, usize> {
    let mut t = root;
    for l in 0..level {
        let e = table(t)[index(va, l)];
        if !mmu::is_table(e, l) {
            return Err(l);
        }
        t = mmu::entry_pa(e);
    }
    Ok(&mut table(t)[index(va, level)] as *mut u64)
}

pub fn walk(root: usize, va: usize) -> Option<(usize, u64)> {
    let mut t = root;
    for l in 0..mmu::levels() {
        let e = table(t)[index(va, l)];
        if !mmu::is_valid(e) {
            return None;
        }
        if !mmu::is_table(e, l) {
            return Some((l, e));
        }
        t = mmu::entry_pa(e);
    }
    None
}

pub fn map(
    root: usize,
    va: usize,
    pa: usize,
    level: usize,
    attr: Attr,
    alloc: &mut dyn FnMut() -> Option<usize>,
) -> Result<(), MapError> {
    let size = level_size(level);
    if va & (size - 1) != 0 || pa & (size - 1) != 0 {
        return Err(MapError::Misaligned);
    }
    let mut t = root;
    for l in 0..level {
        let slot = &mut table(t)[index(va, l)];
        if !mmu::is_valid(*slot) {
            let new = alloc().ok_or(MapError::NoMemory)?;
            *slot = mmu::make_table(new, attr.user);
        } else if !mmu::is_table(*slot, l) {
            return Err(MapError::AlreadyMapped);
        }
        t = mmu::entry_pa(*slot);
    }
    let slot = &mut table(t)[index(va, level)];
    if mmu::is_valid(*slot) {
        return Err(MapError::AlreadyMapped);
    }
    *slot = mmu::make_leaf(pa, level, attr);
    Ok(())
}

pub fn map_range(
    root: usize,
    va: usize,
    pa: usize,
    len: usize,
    attr: Attr,
    alloc: &mut dyn FnMut() -> Option<usize>,
) -> Result<(), MapError> {
    let end = va.checked_add(len).ok_or(MapError::Misaligned)?;
    let (mut va, mut pa) = (va, pa);
    while va < end {
        let level = (0..mmu::levels())
            .find(|&l| {
                let s = level_size(l);
                mmu::can_leaf(l)
                    && va & (s - 1) == 0
                    && pa & (s - 1) == 0
                    && va.checked_add(s).is_some_and(|e| e <= end)
            })
            .unwrap_or(mmu::levels() - 1);
        map(root, va, pa, level, attr, alloc)?;
        va += level_size(level);
        pa = pa.checked_add(level_size(level)).ok_or(MapError::Misaligned)?;
    }
    Ok(())
}

pub fn page_count(len: usize) -> usize {
    len.div_ceil(PAGE_SIZE)
}
