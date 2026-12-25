#[cfg(target_arch = "x86_64")]
mod amdvi;
#[cfg(target_arch = "riscv64")]
mod riscv;
#[cfg(target_arch = "aarch64")]
mod smmuv3;
#[cfg(target_arch = "x86_64")]
mod vtd;

use microhx_abi::object::{IOVA_BITS, MAX_IO_DEVICES, io};
use microhx_abi::{Error, Rights};

use crate::boot::BootParams;
use crate::cap::{Cap, CapType, Cte, FrameSize, cte};
use crate::mem::PAGE_SIZE;
use crate::mem::ptable::{self, Format, LEAF, Perm, index, table};
use crate::sync::Global;

pub const MAX_DOMAINS: usize = 256;
const _: () = assert!(MAX_DOMAINS <= 1 << crate::cap::MAPPED_OWNER_BITS);
const _: () = assert!(IOVA_BITS <= crate::cap::MAPPED_ADDRESS_BITS);
const DOORBELL_TABLES: usize = 2;

#[derive(Clone, Copy, Debug)]
pub struct Fault {
    pub device: usize,
    pub address: usize,
    pub flags: usize,
}

pub trait Backend: Format {
    fn name(&self) -> &'static str;
    fn domains(&self) -> usize;
    fn attach(&mut self, device: usize, domain: usize, root: usize);
    fn detach(&mut self, device: usize, domain: usize);
    fn flush(&mut self, domain: usize);
    fn fault(&mut self) -> Option<Fault>;
}

struct State {
    hw: Option<&'static mut dyn Backend>,
    roots: [usize; MAX_DOMAINS],
    attached: [u16; MAX_IO_DEVICES],
    doorbell: Option<usize>,
    disabled: bool,
}

static STATE: Global<State> = Global::new(State {
    hw: None,
    roots: [0; MAX_DOMAINS],
    attached: [0; MAX_IO_DEVICES],
    doorbell: None,
    disabled: false,
});

fn state() -> &'static mut State {
    STATE.get()
}

fn hw() -> Result<&'static mut dyn Backend, Error> {
    match state().hw.as_mut() {
        Some(h) => Ok(&mut **h),
        None => Err(Error::IllegalOperation),
    }
}

pub fn configure(cmdline: &str) {
    for arg in cmdline.split_ascii_whitespace() {
        match arg {
            "iommu=off" => state().disabled = true,
            "iommu=on" => state().disabled = false,
            a if a.starts_with("iommu=") => crate::kwarn!("cmdline: unknown iommu mode '{}'", &a[6..]),
            _ => {}
        }
    }
}

pub fn present() -> bool {
    state().hw.is_some()
}

pub fn init(params: &BootParams) {
    if state().disabled {
        crate::kprintln!("iommu: disabled on the command line");
        return;
    }
    #[cfg(target_arch = "x86_64")]
    let found = vtd::probe(params).or_else(|| amdvi::probe(params));
    #[cfg(target_arch = "aarch64")]
    let found = smmuv3::probe(params);
    #[cfg(target_arch = "riscv64")]
    let found = riscv::probe(params);
    let Some(hw) = found else {
        crate::kdebug!("iommu: none found, device dma is not confined");
        return;
    };
    let s = state();
    s.doorbell = crate::arch::msi_doorbell().filter(|&d| d >> IOVA_BITS == 0);
    crate::kprintln!(
        "iommu: {}, {} domains, devices 0..{} blocked until attached{}",
        hw.name(),
        hw.domains().min(MAX_DOMAINS) - 1,
        MAX_IO_DEVICES,
        match s.doorbell {
            Some(_) => ", msi doorbell in every io space",
            None => "",
        }
    );
    s.hw = Some(hw);
}

pub fn reserve(ty: microhx_abi::ObjectType, count: usize) -> Result<(), Error> {
    let hw = hw()?;
    if ty == microhx_abi::ObjectType::IoSpace {
        let limit = hw.domains().min(MAX_DOMAINS);
        let free = state().roots[1..limit].iter().filter(|&&r| r == 0).count();
        if free < count {
            return Err(Error::NotEnoughMemory);
        }
    }
    Ok(())
}

pub fn new_space(pa: usize) -> Cap {
    let s = state();
    let hw = hw().expect("io space without an iommu");
    let limit = hw.domains().min(MAX_DOMAINS);
    let domain = (1..limit).find(|&d| s.roots[d] == 0).expect("io domain");
    s.roots[domain] = pa;
    if let Some(db) = s.doorbell {
        let mut t = pa;
        for l in 0..DOORBELL_TABLES {
            let next = pa + (l + 1) * PAGE_SIZE;
            ptable::write(hw, &mut table(t)[index(db, l)], hw.table(next, l));
            t = next;
        }
        let perm = Perm {
            write: true,
            device: true,
            ..Perm::default()
        };
        ptable::write(hw, &mut table(t)[index(db, LEAF)], hw.leaf(db, perm));
    }
    Cap::io_space(pa, domain)
}

fn space_root(cap: &Cap) -> Result<(usize, usize), Error> {
    if cap.cap_type() != CapType::IoSpace {
        return Err(Error::InvalidCapability);
    }
    let d = cap.io_domain();
    match state().roots.get(d) {
        Some(&r) if d != 0 && r == cap.ptr() => Ok((d, r)),
        _ => Err(Error::FailedLookup),
    }
}

pub fn issue(id: usize, control: *mut Cte, dest: *mut Cte) -> Result<(), Error> {
    hw()?;
    if id >= MAX_IO_DEVICES {
        return Err(Error::RangeError);
    }
    cte::ensure_empty(dest)?;
    cte::insert(Cap::io_device(id), control, dest);
    Ok(())
}

pub fn attach(device: &Cap, space: &Cap) -> Result<(), Error> {
    let hw = hw()?;
    let (domain, root) = space_root(space)?;
    let id = device.io_device_id();
    let s = state();
    match s.attached[id] as usize {
        0 => {}
        d if d == domain => return Ok(()),
        _ => return Err(Error::DeleteFirst),
    }
    hw.attach(id, domain, root);
    s.attached[id] = domain as u16;
    Ok(())
}

pub fn detach(id: usize) {
    let s = state();
    if id >= MAX_IO_DEVICES || s.attached[id] == 0 {
        return;
    }
    if let Some(hw) = s.hw.as_mut() {
        hw.detach(id, s.attached[id] as usize);
    }
    s.attached[id] = 0;
}

pub fn finalise_space(cap: &Cap) {
    let Ok((domain, _)) = space_root(cap) else { return };
    let s = state();
    let mut id = 0;
    while let Some(i) = s.attached[id..].iter().position(|&d| d as usize == domain) {
        detach(id + i);
        id += i + 1;
    }
    if let Some(hw) = s.hw.as_mut() {
        hw.flush(domain);
    }
    s.roots[domain] = 0;
}

pub fn map_table(slot: *mut Cte, space: &Cap, iova: usize) -> Result<(), Error> {
    let hw = hw()?;
    let pt = unsafe { &mut (*slot).cap };
    if pt.io_mapped() {
        return Err(Error::InvalidCapability);
    }
    ptable::check(iova, IOVA_BITS)?;
    let (domain, root) = space_root(space)?;
    let (level, base) = ptable::install_table(hw, root, iova, pt.ptr())?;
    hw.flush(domain);
    *pt = pt.with_io_mapping(domain, base, level);
    Ok(())
}

fn clear(cap: &Cap, level: usize) {
    let Some(m) = cap.mapping() else { return };
    let s = state();
    let Some(hw) = s.hw.as_mut() else { return };
    let root = match s.roots.get(m.asid) {
        Some(&r) if r != 0 => r,
        _ => return,
    };
    if ptable::remove(&**hw, root, m.vaddr, level, cap.ptr()) {
        hw.flush(m.asid);
    }
}

pub fn unmap_table_cap(cap: &Cap) {
    if cap.io_mapped() {
        clear(cap, cap.pt_level());
    }
}

pub fn unmap_table(slot: *mut Cte) {
    let cap = unsafe { &mut (*slot).cap };
    unmap_table_cap(cap);
    *cap = cap.with_mapping(None, 0);
}

pub fn map_frame(slot: *mut Cte, space: &Cap, iova: usize, rights: Rights) -> Result<(), Error> {
    let hw = hw()?;
    let frame = unsafe { &mut (*slot).cap };
    if frame.frame_size() != FrameSize::Small {
        return Err(Error::IllegalOperation);
    }
    ptable::check(iova, IOVA_BITS)?;
    let (domain, root) = space_root(space)?;
    if let Some(m) = frame.mapping()
        && (!frame.io_mapped() || m.asid != domain || m.vaddr != iova)
    {
        return Err(Error::InvalidCapability);
    }
    let perm = Perm {
        write: frame.rights().intersect(rights).contains(Rights::WRITE),
        exec: false,
        device: frame.frame_device(),
    };
    ptable::install_leaf(hw, root, iova, frame.ptr(), perm)?;
    hw.flush(domain);
    *frame = frame.with_io_mapping(domain, iova, LEAF);
    Ok(())
}

pub fn unmap_frame_cap(cap: &Cap) {
    if cap.io_mapped() {
        clear(cap, LEAF);
    }
}

pub fn fault() -> Result<Option<[usize; 3]>, Error> {
    let hw = hw()?;
    Ok(hw.fault().map(|f| {
        let blocked = f.device < MAX_IO_DEVICES && state().attached[f.device] == 0;
        let flags = f.flags | if blocked { io::FAULT_BLOCKED } else { 0 };
        [f.device, f.address, flags]
    }))
}

#[cfg(not(target_arch = "x86_64"))]
fn iommu_map(fdt: &crate::boot::fdt::Fdt) -> usize {
    let mut offset = 0;
    fdt.walk(|n, _| {
        if let Some(p) = n.prop("iommu-map")
            && let (Some(rid), Some(sid)) = (p.u32(0), p.u32(2))
        {
            offset = (sid as usize).wrapping_sub(rid as usize);
            return false;
        }
        true
    });
    offset
}

pub fn spin_until(mut done: impl FnMut() -> bool, what: &str) -> bool {
    for _ in 0..10_000_000 {
        if done() {
            return true;
        }
        core::hint::spin_loop();
    }
    crate::kwarn!("iommu: timed out waiting for {what}");
    false
}

pub fn barrier() {
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    #[cfg(target_arch = "aarch64")]
    unsafe {
        core::arch::asm!("dsb sy", options(nostack, preserves_flags))
    };
    #[cfg(target_arch = "riscv64")]
    unsafe {
        core::arch::asm!("fence iorw, iorw", options(nostack, preserves_flags))
    };
}
