use microhx_abi::object::vm;
use microhx_abi::{Error, Rights};

use crate::arch::mmu;
use crate::cap::{Cap, CapType, Cte, Mapping, cte};
use crate::mem::paging::{self, Attr, MemKind};
use crate::mem::{phys_ptr, phys_to_virt};
use crate::sync::Global;

pub const ASID_LOW_BITS: usize = 9;
pub const ASID_HIGH_BITS: usize = 6;
const _: () = assert!(ASID_LOW_BITS + ASID_HIGH_BITS <= crate::cap::MAPPED_OWNER_BITS);
const POOL_ENTRIES: usize = 1 << ASID_LOW_BITS;

static ASID_TABLE: Global<[usize; 1 << ASID_HIGH_BITS]> = Global::new([0; 1 << ASID_HIGH_BITS]);
const MAX_TAGS: usize = 256;

struct Local {
    root: usize,
    owner: [u16; MAX_TAGS],
}

static LOCAL: Global<[Local; crate::smp::MAX_CPUS]> = Global::new(
    [const {
        Local {
            root: 0,
            owner: [0; MAX_TAGS],
        }
    }; crate::smp::MAX_CPUS],
);
static TAGS: Global<usize> = Global::new(0);

fn local() -> &'static mut Local {
    &mut LOCAL.get()[crate::smp::cpu_id()]
}

fn current_root() -> &'static mut usize {
    &mut local().root
}

pub fn hw_tags() -> usize {
    *TAGS.get()
}

fn tag_of(asid: usize) -> usize {
    match hw_tags() {
        0 | 1 => 0,
        n => 1 + (asid - 1) % (n - 1),
    }
}

fn forget(asid: usize) {
    let tag = tag_of(asid);
    let owner = &mut local().owner[tag];
    if tag != 0 && *owner as usize == asid {
        *owner = 0;
    }
}

fn may_hold(cpu: usize, root: usize, asid: usize) -> bool {
    let l = &LOCAL.get()[cpu];
    let tag = tag_of(asid);
    l.root == root || (tag != 0 && l.owner[tag] as usize == asid)
}

fn shootdown(root: usize, asid: usize) {
    crate::smp::shootdown_where(|cpu| may_hold(cpu, root, asid));
}

fn pool<'a>(pa: usize) -> &'a mut [usize; POOL_ENTRIES] {
    unsafe { &mut *phys_ptr(pa) }
}

pub fn asid_root(asid: usize) -> Option<usize> {
    let p = *ASID_TABLE.get().get(asid >> ASID_LOW_BITS)?;
    if p == 0 {
        return None;
    }
    let root = pool(p)[asid & (POOL_ENTRIES - 1)];
    (root != 0).then_some(root)
}

pub fn vspace_root(cap: &Cap) -> Result<usize, Error> {
    if cap.cap_type() != CapType::VSpace {
        return Err(Error::InvalidCapability);
    }
    let m = cap.mapping().ok_or(Error::InvalidCapability)?;
    match asid_root(m.asid) {
        Some(root) if root == cap.ptr() => Ok(root),
        _ => Err(Error::FailedLookup),
    }
}

pub fn make_pool(ut_slot: *mut Cte, dest: *mut Cte) -> Result<(), Error> {
    let ut = unsafe { (*ut_slot).cap };
    if ut.cap_type() != CapType::Untyped || ut.untyped_bits() != 12 || ut.untyped_device() {
        return Err(Error::InvalidArgument);
    }
    cte::ensure_no_children(ut_slot)?;
    cte::ensure_empty(dest)?;
    let table = ASID_TABLE.get();
    let hi = (0..table.len())
        .find(|&i| table[i] == 0)
        .ok_or(Error::NotEnoughMemory)?;
    let pa = ut.untyped_base();
    unsafe { core::ptr::write_bytes(phys_ptr::<u8>(pa), 0, 4096) };
    table[hi] = pa;
    unsafe { (*ut_slot).cap.set_untyped_free(4096) };
    cte::insert_child(Cap::asid_pool(pa, hi << ASID_LOW_BITS), ut_slot, dest);
    Ok(())
}

pub fn install_pool(pa: usize, hi: usize) -> Cap {
    ASID_TABLE.get()[hi] = pa;
    Cap::asid_pool(pa, hi << ASID_LOW_BITS)
}

pub fn assign(pool_cap: &Cap, vspace_slot: *mut Cte) -> Result<(), Error> {
    let vs = unsafe { &mut (*vspace_slot).cap };
    if vs.cap_type() != CapType::VSpace || vs.mapping().is_some() {
        return Err(Error::InvalidCapability);
    }
    let base = pool_cap.asid_base();
    if ASID_TABLE.get()[base >> ASID_LOW_BITS] != pool_cap.ptr() {
        return Err(Error::FailedLookup);
    }
    let p = pool(pool_cap.ptr());
    let first = if base == 0 { 1 } else { 0 };
    let i = (first..POOL_ENTRIES)
        .find(|&i| p[i] == 0)
        .ok_or(Error::NotEnoughMemory)?;
    p[i] = vs.ptr();
    *vs = vs.with_mapping(
        Some(Mapping {
            asid: base + i,
            vaddr: 0,
        }),
        0,
    );
    Ok(())
}

fn frame_attr(rights: Rights, attrs: usize, device: bool) -> Attr {
    Attr {
        write: rights.contains(Rights::WRITE),
        exec: attrs & vm::ATTR_EXECUTE != 0,
        user: true,
        global: false,
        kind: match (
            attrs & vm::ATTR_UNCACHED != 0,
            attrs & vm::ATTR_WRITE_COMBINE != 0,
            device,
        ) {
            (true, _, _) => MemKind::Device,
            (false, true, _) => MemKind::WriteCombine,
            (false, false, true) => MemKind::Device,
            (false, false, false) => MemKind::Normal,
        },
    }
}

pub fn map_frame(slot: *mut Cte, vspace: &Cap, vaddr: usize, rights: Rights, attrs: usize) -> Result<(), Error> {
    let frame = unsafe { &mut (*slot).cap };
    let root = vspace_root(vspace)?;
    let size = frame.frame_size();
    let bytes = 1usize << size.bits();
    if vaddr & (bytes - 1) != 0 {
        return Err(Error::AlignmentError);
    }
    if vaddr
        .checked_add(bytes)
        .is_none_or(|end| end > crate::arch::layout::user_top())
    {
        return Err(Error::InvalidArgument);
    }
    if size == crate::cap::FrameSize::Huge && !mmu::can_leaf(size.level()) {
        return Err(Error::IllegalOperation);
    }
    let asid = vspace.mapping().unwrap().asid;
    if let Some(m) = frame.mapping()
        && (frame.foreign_mapped() || m.asid != asid || m.vaddr != vaddr)
    {
        return Err(Error::InvalidCapability);
    }
    let pte = paging::lookup_slot(root, vaddr, size.level()).map_err(|_| Error::FailedLookup)?;
    let old = unsafe { *pte };
    if mmu::is_valid(old) && (mmu::is_table(old, size.level()) || mmu::entry_pa(old) != frame.ptr()) {
        return Err(Error::DeleteFirst);
    }
    let attr = frame_attr(frame.rights().intersect(rights), attrs, frame.frame_device());
    if !frame.frame_device() && !matches!(attr.kind, MemKind::Normal) {
        if size == crate::cap::FrameSize::Huge {
            return Err(Error::IllegalOperation);
        }
        mmu::evict_cache(phys_to_virt(frame.ptr()), bytes);
    }
    unsafe { *pte = mmu::make_leaf(frame.ptr(), size.level(), attr) };
    if mmu::is_valid(old) {
        flush(root, asid, vaddr);
    }
    *frame = frame.with_mapping(Some(Mapping { asid, vaddr }), 0);
    Ok(())
}

fn flush(root: usize, asid: usize, vaddr: usize) {
    if *current_root() == root {
        mmu::flush_page(vaddr);
    } else {
        forget(asid);
    }
    shootdown(root, asid);
}

fn flush_space(root: usize, asid: usize) {
    if *current_root() == root {
        mmu::flush_all();
    } else {
        forget(asid);
    }
    shootdown(root, asid);
}

struct Stale {
    root: usize,
    asid: usize,
    vaddr: usize,
}

fn withdraw(cap: &Cap) -> Option<Stale> {
    if cap.io_mapped() {
        crate::iommu::unmap_frame_cap(cap);
        return None;
    }
    if cap.guest_mapped() {
        crate::virt::unmap_cap(cap);
        return None;
    }
    let Mapping { asid, vaddr } = cap.mapping()?;
    let root = asid_root(asid)?;
    let level = cap.frame_size().level();
    let pte = paging::lookup_slot(root, vaddr, level).ok()?;
    let e = unsafe { *pte };
    if !mmu::is_valid(e) || mmu::is_table(e, level) || mmu::entry_pa(e) != cap.ptr() {
        return None;
    }
    unsafe { *pte = 0 };
    Some(Stale { root, asid, vaddr })
}

pub fn unmap_frame_cap(cap: &Cap) {
    if let Some(stale) = withdraw(cap) {
        flush(stale.root, stale.asid, stale.vaddr);
    }
}

pub fn unmap_frames(slots: &[*mut Cte]) {
    let mut unflushed: Option<(usize, usize)> = None;
    for &slot in slots {
        let cap = unsafe { &mut (*slot).cap };
        if let Some(stale) = withdraw(cap) {
            let space = (stale.root, stale.asid);
            if let Some((root, asid)) = unflushed.replace(space).filter(|last| *last != space) {
                flush_space(root, asid);
            }
        }
        *cap = cap.with_mapping(None, 0);
    }
    if let Some((root, asid)) = unflushed {
        flush_space(root, asid);
    }
}

pub fn unmap_frame(slot: *mut Cte) {
    let cap = unsafe { &mut (*slot).cap };
    unmap_frame_cap(cap);
    *cap = cap.with_mapping(None, 0);
}

pub fn map_page_table(slot: *mut Cte, vspace: &Cap, vaddr: usize) -> Result<(), Error> {
    let pt = unsafe { &mut (*slot).cap };
    if pt.mapping().is_some() {
        return Err(Error::InvalidCapability);
    }
    if vaddr >= crate::arch::layout::user_top() {
        return Err(Error::InvalidArgument);
    }
    let root = vspace_root(vspace)?;
    let asid = vspace.mapping().unwrap().asid;
    let level = match paging::lookup_slot(root, vaddr, mmu::levels() - 1) {
        Ok(_) => return Err(Error::DeleteFirst),
        Err(l) => l,
    };
    let pte = paging::lookup_slot(root, vaddr, level).map_err(|_| Error::FailedLookup)?;
    if mmu::is_valid(unsafe { *pte }) {
        return Err(Error::DeleteFirst);
    }
    unsafe { *pte = mmu::make_table(pt.ptr(), true) };
    let base = vaddr & !(paging::level_size(level) - 1);
    *pt = pt.with_mapping(Some(Mapping { asid, vaddr: base }), level);
    Ok(())
}

pub fn unmap_page_table_cap(cap: &Cap) {
    if cap.guest_mapped() {
        crate::virt::unmap_cap(cap);
        return;
    }
    let Some(m) = cap.mapping() else { return };
    let Some(root) = asid_root(m.asid) else { return };
    let level = cap.pt_level();
    if let Ok(pte) = paging::lookup_slot(root, m.vaddr, level) {
        let e = unsafe { *pte };
        if mmu::is_table(e, level) && mmu::entry_pa(e) == cap.ptr() {
            unsafe { *pte = 0 };
            flush_space(root, m.asid);
        }
    }
}

pub fn unmap_page_table(slot: *mut Cte) {
    let cap = unsafe { &mut (*slot).cap };
    unmap_page_table_cap(cap);
    *cap = cap.with_mapping(None, 0);
}

pub fn finalise_vspace(cap: &Cap) {
    if let Some(m) = cap.mapping()
        && asid_root(m.asid) == Some(cap.ptr())
    {
        let p = ASID_TABLE.get()[m.asid >> ASID_LOW_BITS];
        pool(p)[m.asid & (POOL_ENTRIES - 1)] = 0;
        if *current_root() == cap.ptr() {
            activate_kernel_only();
        }
        mmu::flush_all();
        crate::smp::shootdown();
    }
}

pub fn finalise_asid_pool(cap: &Cap) {
    let table = ASID_TABLE.get();
    let hi = cap.asid_base() >> ASID_LOW_BITS;
    if table[hi] == cap.ptr() {
        table[hi] = 0;
        activate_kernel_only();
        mmu::flush_all();
        crate::smp::shootdown();
    }
}

static EMPTY_ROOT: Global<usize> = Global::new(0);

pub fn init() {
    let root = crate::mem::frames::alloc_page().expect("empty user root");
    mmu::init_user_root(root, crate::mem::kspace::root());
    *EMPTY_ROOT.get() = root;
    *TAGS.get() = mmu::tags().min(MAX_TAGS);
    crate::kprintln!("vspace: {} hardware address space tags", hw_tags().saturating_sub(1));
}

pub fn activate_kernel_only() {
    let root = *EMPTY_ROOT.get();
    if *current_root() != root {
        *current_root() = root;
        mmu::activate(root, 0, hw_tags() < 2);
    }
}

pub fn reset_local() {
    *current_root() = 0;
    activate_kernel_only();
    mmu::flush_all();
    local().owner.fill(0);
}

pub fn activate_for(cap: &Cap) {
    match vspace_root(cap) {
        Ok(root) => {
            let l = local();
            if l.root != root {
                l.root = root;
                let asid = cap.mapping().map_or(0, |m| m.asid);
                let tag = tag_of(asid);
                let fresh = tag == 0 || l.owner[tag] as usize != asid;
                l.owner[tag] = asid as u16;
                mmu::activate(root, tag, fresh);
            }
        }
        Err(_) => activate_kernel_only(),
    }
}
