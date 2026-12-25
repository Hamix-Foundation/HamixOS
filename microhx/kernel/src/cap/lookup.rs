use microhx_abi::Error;

use super::{Cap, CapType, Cte};
use crate::mem::phys_ptr;

pub const WORD_BITS: usize = usize::BITS as usize;

#[derive(Clone, Copy, Debug)]
pub enum LookupFault {
    InvalidRoot,
    MissingCapability(usize),
    DepthMismatch(usize, usize),
    GuardMismatch(usize, usize, usize),
}

impl From<LookupFault> for Error {
    fn from(_: LookupFault) -> Self {
        Error::FailedLookup
    }
}

const fn mask(bits: usize) -> usize {
    if bits >= WORD_BITS { usize::MAX } else { (1 << bits) - 1 }
}

pub fn slot_of(cnode: &Cap, index: usize) -> *mut Cte {
    unsafe { phys_ptr::<Cte>(cnode.ptr()).add(index) }
}

pub fn resolve(root: Cap, cptr: usize, depth: usize) -> Result<(*mut Cte, usize), LookupFault> {
    let mut node = root;
    let mut bits = depth;
    if node.cap_type() != CapType::CNode {
        return Err(LookupFault::InvalidRoot);
    }
    loop {
        let radix = node.cnode_radix();
        let guard_bits = node.cnode_guard_bits();
        let level = radix + guard_bits;
        if level == 0 {
            return Err(LookupFault::InvalidRoot);
        }
        if guard_bits > bits {
            return Err(LookupFault::GuardMismatch(bits, node.cnode_guard(), guard_bits));
        }
        let guard = (cptr >> (bits - guard_bits)) & mask(guard_bits);
        if guard != node.cnode_guard() {
            return Err(LookupFault::GuardMismatch(bits, node.cnode_guard(), guard_bits));
        }
        if level > bits {
            return Err(LookupFault::DepthMismatch(bits, level));
        }
        let index = (cptr >> (bits - level)) & mask(radix);
        let slot = slot_of(&node, index);
        if bits == level {
            return Ok((slot, 0));
        }
        bits -= level;
        let next = unsafe { (*slot).cap };
        if next.cap_type() != CapType::CNode {
            return Ok((slot, bits));
        }
        node = next;
    }
}

pub fn lookup_slot(root: Cap, cptr: usize) -> Result<*mut Cte, LookupFault> {
    resolve(root, cptr, WORD_BITS).map(|(s, _)| s)
}

pub fn lookup_cap(root: Cap, cptr: usize) -> Result<(*mut Cte, Cap), LookupFault> {
    let slot = lookup_slot(root, cptr)?;
    let cap = unsafe { (*slot).cap };
    if cap.is_null() {
        return Err(LookupFault::MissingCapability(0));
    }
    Ok((slot, cap))
}

pub fn lookup_exact(root: Cap, cptr: usize, depth: usize) -> Result<*mut Cte, Error> {
    if depth == 0 || depth > WORD_BITS {
        return Err(Error::RangeError);
    }
    match resolve(root, cptr, depth)? {
        (slot, 0) => Ok(slot),
        _ => Err(Error::FailedLookup),
    }
}
