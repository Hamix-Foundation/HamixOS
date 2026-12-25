use microhx_abi::object::{GUEST_ADDRESS_BITS, vcpu};
use microhx_abi::{Error, ObjectType, Rights};

use crate::arch::virt as hw;
use crate::boot::BootParams;
use crate::cap::{Cap, CapType, Cte, FrameSize};
use crate::mem::ptable::{self, LEAF, Perm};
use crate::mem::{PAGE_SIZE, phys_ptr};
use crate::smp::MAX_CPUS;
use crate::sync::Global;

pub const MAX_SPACES: usize = 256;
const _: () = assert!(MAX_SPACES <= 1 << crate::cap::MAPPED_OWNER_BITS);
const _: () = assert!(GUEST_ADDRESS_BITS <= crate::cap::MAPPED_ADDRESS_BITS);
const GUEST_SLICE_US: u64 = 10_000;

#[derive(Clone, Copy, Default)]
pub struct Exit {
    pub reason: usize,
    pub a: usize,
    pub b: usize,
    pub c: usize,
}

#[repr(C)]
pub struct Vcpu {
    space: usize,
    vmid: usize,
    pub state: hw::State,
}

const _: () = assert!(core::mem::size_of::<Vcpu>() <= 3 * PAGE_SIZE);

struct Spaces {
    supported: bool,
    roots: [usize; MAX_SPACES],
    generation: [u32; MAX_SPACES],
    seen: [[u32; MAX_SPACES]; MAX_CPUS],
}

static SPACES: Global<Spaces> = Global::new(Spaces {
    supported: false,
    roots: [0; MAX_SPACES],
    generation: [0; MAX_SPACES],
    seen: [[0; MAX_SPACES]; MAX_CPUS],
});

fn spaces() -> &'static mut Spaces {
    SPACES.get()
}

pub fn init(params: &BootParams) {
    match hw::probe(params) {
        Some(name) => {
            spaces().supported = true;
            crate::kprintln!(
                "virt: {name}, {} guest spaces, {GUEST_ADDRESS_BITS}-bit guest physical addresses",
                MAX_SPACES - 1
            );
        }
        None => crate::kdebug!("virt: no hardware virtualization"),
    }
}

pub fn supported() -> bool {
    spaces().supported
}

fn limit() -> usize {
    hw::vmids().min(MAX_SPACES)
}

pub fn reserve(ty: ObjectType, count: usize) -> Result<(), Error> {
    if !supported() {
        return Err(Error::IllegalOperation);
    }
    if ty == ObjectType::GuestSpace && spaces().roots[1..limit()].iter().filter(|&&r| r == 0).count() < count {
        return Err(Error::NotEnoughMemory);
    }
    Ok(())
}

fn obj(pa: usize) -> &'static mut Vcpu {
    unsafe { &mut *phys_ptr::<Vcpu>(pa + PAGE_SIZE) }
}

pub fn new_vcpu(pa: usize) -> Cap {
    let v = obj(pa);
    v.space = 0;
    v.vmid = 0;
    hw::init_state(&mut v.state, pa);
    Cap::vcpu(pa)
}

pub fn new_space(pa: usize) -> Cap {
    let s = spaces();
    let vmid = (1..limit()).find(|&v| s.roots[v] == 0).expect("vmid");
    s.roots[vmid] = pa;
    s.generation[vmid] = s.generation[vmid].wrapping_add(1);
    hw::init_space(pa);
    Cap::guest_space(pa, vmid)
}

fn space(cap: &Cap) -> Result<(usize, usize), Error> {
    if cap.cap_type() != CapType::GuestSpace {
        return Err(Error::InvalidCapability);
    }
    let v = cap.vmid();
    match spaces().roots.get(v) {
        Some(&r) if v != 0 && r == cap.ptr() => Ok((v, hw::space_root(r))),
        _ => Err(Error::FailedLookup),
    }
}

fn changed(vmid: usize) {
    let s = spaces();
    s.generation[vmid] = s.generation[vmid].wrapping_add(1);
}

pub fn finalise_space(cap: &Cap) {
    if let Ok((vmid, _)) = space(cap) {
        changed(vmid);
        spaces().roots[vmid] = 0;
    }
}

pub fn set_space(vcpu: &Cap, space_cap: &Cap) -> Result<(), Error> {
    space(space_cap)?;
    let v = obj(vcpu.ptr());
    v.space = space_cap.ptr();
    v.vmid = space_cap.vmid();
    Ok(())
}

pub fn write_registers(vcpu: &Cap, first: usize, values: &[usize]) -> Result<(), Error> {
    let v = obj(vcpu.ptr());
    if first.checked_add(values.len()).is_none_or(|end| end > vcpu::REGS) {
        return Err(Error::RangeError);
    }
    for (i, &value) in values.iter().enumerate() {
        if !hw::set_reg(&mut v.state, first + i, value as u64) {
            return Err(Error::InvalidArgument);
        }
    }
    Ok(())
}

pub fn read_register(vcpu: &Cap, index: usize) -> Result<usize, Error> {
    hw::reg(&obj(vcpu.ptr()).state, index)
        .map(|r| r as usize)
        .ok_or(Error::RangeError)
}

pub fn run(vcpu: &Cap) -> Result<Exit, Error> {
    let v = obj(vcpu.ptr());
    let s = spaces();
    let root = match s.roots.get(v.vmid) {
        Some(&r) if v.vmid != 0 && r == v.space => hw::space_root(r),
        _ => return Err(Error::FailedLookup),
    };
    let me = crate::smp::cpu_id();
    let fresh = s.seen[me][v.vmid] != s.generation[v.vmid];
    s.seen[me][v.vmid] = s.generation[v.vmid];
    let armed = crate::time::armed();
    let limit = crate::time::now() + crate::time::from_us(GUEST_SLICE_US);
    if armed.is_none_or(|d| d > limit) {
        crate::time::program(Some(limit));
    }
    crate::smp::guest_enter();
    let exit = hw::run(&mut v.state, vcpu.ptr(), root, v.vmid, fresh);
    crate::smp::guest_exit();
    crate::time::program(armed);
    Ok(exit)
}

pub fn map_table(slot: *mut Cte, space_cap: &Cap, gpa: usize) -> Result<(), Error> {
    let pt = unsafe { &mut (*slot).cap };
    if pt.mapping().is_some() {
        return Err(Error::InvalidCapability);
    }
    ptable::check(gpa, GUEST_ADDRESS_BITS)?;
    let (vmid, root) = space(space_cap)?;
    let (level, base) = ptable::install_table(&hw::Stage2, root, gpa, pt.ptr())?;
    *pt = pt.with_guest_mapping(vmid, base, level);
    Ok(())
}

pub fn map_frame(slot: *mut Cte, space_cap: &Cap, gpa: usize, rights: Rights, attrs: usize) -> Result<(), Error> {
    let frame = unsafe { &mut (*slot).cap };
    if frame.frame_size() != FrameSize::Small {
        return Err(Error::IllegalOperation);
    }
    ptable::check(gpa, GUEST_ADDRESS_BITS)?;
    let (vmid, root) = space(space_cap)?;
    if let Some(m) = frame.mapping()
        && (!frame.guest_mapped() || m.asid != vmid || m.vaddr != gpa)
    {
        return Err(Error::InvalidCapability);
    }
    let perm = Perm {
        write: frame.rights().intersect(rights).contains(Rights::WRITE),
        exec: attrs & vcpu::MAP_EXEC != 0,
        device: frame.frame_device() || attrs & vcpu::MAP_DEVICE != 0,
    };
    ptable::install_leaf(&hw::Stage2, root, gpa, frame.ptr(), perm)?;
    changed(vmid);
    *frame = frame.with_guest_mapping(vmid, gpa, LEAF);
    Ok(())
}

pub fn unmap_cap(cap: &Cap) {
    if !cap.guest_mapped() {
        return;
    }
    let Some(m) = cap.mapping() else { return };
    let root = match spaces().roots.get(m.asid) {
        Some(&r) if r != 0 => hw::space_root(r),
        _ => return,
    };
    let level = if cap.cap_type() == CapType::Frame {
        LEAF
    } else {
        cap.pt_level()
    };
    if ptable::remove(&hw::Stage2, root, m.vaddr, level, cap.ptr()) {
        changed(m.asid);
    }
}

pub fn exit_words(e: Exit) -> [usize; 4] {
    [e.reason, e.a, e.b, e.c]
}
