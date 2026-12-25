use hxrt::space;
use hxrt::sys::abi::CPtr;
use hxrt::sys::invoke::cnode_same_object;

const CPTR_DEPTH: usize = usize::BITS as usize;

pub fn same_object(one: CPtr, other: CPtr) -> bool {
    cnode_same_object(space::cnode(), one, other, CPTR_DEPTH) == Ok(true)
}

pub fn leads_to(given: CPtr, service: &str) -> bool {
    hxrt::lookup(service).is_some_and(|known| same_object(given, known))
}
