use microhx_abi::object::{MAX_UNTYPED_BITS, MIN_UNTYPED_BITS, SLOT_BITS};
use microhx_abi::{Error, ObjectType, Rights};

use super::endpoint::Endpoint;
use super::notification::Notification;
use super::obj;
use super::reply::Reply;
use super::sched_context::SchedContext;
use super::tcb::Tcb;
use crate::cap::{Cap, Cte, FrameSize, cte};
use crate::mem::{align_up, phys_ptr};
use crate::preempt::Preempted;

pub fn object_bits(ty: ObjectType, user_bits: usize) -> Result<usize, Error> {
    match ty.fixed_size_bits() {
        Some(b) => Ok(b),
        None => match ty {
            ObjectType::Untyped if (MIN_UNTYPED_BITS..=MAX_UNTYPED_BITS).contains(&user_bits) => Ok(user_bits),
            ObjectType::CNode if (1..=24).contains(&user_bits) => Ok(user_bits + SLOT_BITS),
            _ => Err(Error::RangeError),
        },
    }
}

pub fn create_object(ty: ObjectType, pa: usize, bits: usize, user_bits: usize, device: bool) -> Cap {
    match ty {
        ObjectType::Untyped => Cap::untyped(pa, bits, device),
        ObjectType::Tcb => {
            obj::<Tcb>(pa).init();
            Cap::tcb(pa)
        }
        ObjectType::Endpoint => {
            obj::<Endpoint>(pa).init();
            Cap::endpoint(pa, 0, Rights::ALL)
        }
        ObjectType::Notification => {
            obj::<Notification>(pa).init();
            Cap::notification(pa, 0, Rights::ALL)
        }
        ObjectType::Reply => {
            obj::<Reply>(pa).init();
            Cap::reply(pa, true)
        }
        ObjectType::SchedContext => {
            obj::<SchedContext>(pa).init();
            Cap::sched_context(pa)
        }
        ObjectType::Timer => {
            obj::<super::timer::Timer>(pa).init();
            Cap::timer(pa)
        }
        ObjectType::CNode => Cap::cnode(pa, user_bits, 0, 0),
        ObjectType::SmallFrame => Cap::frame(pa, FrameSize::Small, Rights::RW, device),
        ObjectType::LargeFrame => Cap::frame(pa, FrameSize::Large, Rights::RW, device),
        ObjectType::HugeFrame => Cap::frame(pa, FrameSize::Huge, Rights::RW, device),
        ObjectType::PageTable => Cap::page_table(pa),
        ObjectType::IoSpace => crate::iommu::new_space(pa),
        ObjectType::IoPageTable => Cap::io_page_table(pa),
        ObjectType::Vcpu => crate::virt::new_vcpu(pa),
        ObjectType::GuestSpace => crate::virt::new_space(pa),
        ObjectType::VSpace => {
            crate::arch::mmu::init_user_root(pa, crate::mem::kspace::root());
            Cap::vspace(pa)
        }
    }
}

const RESET_CHUNK: usize = 1 << 14;

pub fn reset(ut_slot: *mut Cte) -> Result<(), Preempted> {
    let cap = unsafe { &mut (*ut_slot).cap };
    let base = cap.untyped_base();
    let mut free = cap.untyped_free();
    if cap.untyped_device() {
        cap.set_untyped_free(0);
        return Ok(());
    }
    while free > 0 {
        let low = (free - 1) & !(RESET_CHUNK - 1);
        unsafe { core::ptr::write_bytes(phys_ptr::<u8>(base + low), 0, free - low) };
        free = low;
        cap.set_untyped_free(free);
        crate::preempt::point()?;
    }
    Ok(())
}

pub fn retype(ut_slot: *mut Cte, ty: ObjectType, user_bits: usize, dest: &[*mut Cte]) -> Result<(), Error> {
    let ut = unsafe { (*ut_slot).cap };
    let bits = object_bits(ty, user_bits)?;
    let device = ut.untyped_device();
    if device
        && !matches!(
            ty,
            ObjectType::Untyped | ObjectType::SmallFrame | ObjectType::LargeFrame | ObjectType::HugeFrame
        )
    {
        return Err(Error::InvalidArgument);
    }
    for &d in dest {
        cte::ensure_empty(d)?;
    }
    if matches!(ty, ObjectType::IoSpace | ObjectType::IoPageTable) {
        crate::iommu::reserve(ty, dest.len())?;
    }
    if matches!(ty, ObjectType::Vcpu | ObjectType::GuestSpace) {
        crate::virt::reserve(ty, dest.len())?;
    }
    let base = ut.untyped_base();
    let size = 1usize << ut.untyped_bits();
    let fresh = !cte::has_children(ut_slot);
    if fresh && reset(ut_slot).is_err() {
        return Ok(());
    }
    let free = unsafe { (*ut_slot).cap.untyped_free() };
    let start = align_up(base + free, 1 << bits);
    let total = dest.len() << bits;
    if bits > ut.untyped_bits() || start + total > base + size {
        return Err(Error::NotEnoughMemory);
    }
    unsafe { (*ut_slot).cap.set_untyped_free(start + total - base) };
    for (i, &d) in dest.iter().enumerate() {
        let cap = create_object(ty, start + (i << bits), bits, user_bits, device);
        cte::insert_child(cap, ut_slot, d);
    }
    Ok(())
}
