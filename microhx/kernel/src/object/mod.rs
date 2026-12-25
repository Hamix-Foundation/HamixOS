pub mod endpoint;
pub mod ioport;
pub mod irq;
pub mod notification;
pub mod reply;
pub mod sched_context;
pub mod tcb;
pub mod timer;
pub mod untyped;
pub mod vspace;

use crate::cap::{Cap, CapType};
use crate::mem::phys_ptr;

pub fn obj<'a, T>(pa: usize) -> &'a mut T {
    unsafe { &mut *phys_ptr::<T>(pa) }
}

pub fn finalise(cap: Cap) {
    match cap.cap_type() {
        CapType::Endpoint => endpoint::cancel_all(obj(cap.ptr())),
        CapType::Notification => notification::finalise(obj(cap.ptr())),
        CapType::Reply => reply::finalise(obj(cap.ptr())),
        CapType::Tcb => tcb::finalise(obj(cap.ptr())),
        CapType::Frame => vspace::unmap_frame_cap(&cap),
        CapType::PageTable => vspace::unmap_page_table_cap(&cap),
        CapType::VSpace => vspace::finalise_vspace(&cap),
        CapType::AsidPool => vspace::finalise_asid_pool(&cap),
        CapType::IrqHandler => irq::clear(cap.irq()),
        CapType::SchedContext => sched_context::finalise(obj(cap.ptr())),
        CapType::Timer => timer::finalise(obj(cap.ptr())),
        CapType::IoPort => ioport::finalise(&cap),
        CapType::IoDevice => crate::iommu::detach(cap.io_device_id()),
        CapType::IoSpace => crate::iommu::finalise_space(&cap),
        CapType::IoPageTable => crate::iommu::unmap_table_cap(&cap),
        CapType::GuestSpace => crate::virt::finalise_space(&cap),
        _ => {}
    }
}

pub fn finalise_copy(cap: Cap) {
    match cap.cap_type() {
        CapType::Frame => vspace::unmap_frame_cap(&cap),
        CapType::PageTable => vspace::unmap_page_table_cap(&cap),
        CapType::IoPageTable => crate::iommu::unmap_table_cap(&cap),
        _ => {}
    }
}
