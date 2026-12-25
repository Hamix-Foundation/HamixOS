use core::ptr::null_mut;

use microhx_abi::Error;

use super::Cap;
use super::CapType;
use super::lookup::slot_of;
pub use super::mdb::{Cte, has_children, insert, insert_child, insert_original, move_cap, swap, verify};
use super::mdb::{at, first_child, is_final, unlink};
pub use crate::preempt::Preempted;

struct Reaper {
    current: Cap,
    index: usize,
    parked: *mut Cte,
    draining: bool,
}

static REAPER: crate::sync::Global<Reaper> = crate::sync::Global::new(Reaper {
    current: Cap::NULL,
    index: 0,
    parked: null_mut(),
    draining: false,
});

pub fn delete(slot: *mut Cte) {
    let s = at(slot);
    if s.is_empty() {
        return;
    }
    let cap = s.cap;
    let last = is_final(slot);
    unlink(slot);
    if !last {
        crate::object::finalise_copy(cap);
        return;
    }
    if cap.cap_type() != CapType::CNode {
        crate::object::finalise(cap);
        return;
    }
    let r = REAPER.get();
    if r.draining {
        let s = at(slot);
        s.cap = cap;
        s.set_next(r.parked);
        r.parked = slot;
        return;
    }
    if busy() {
        let _ = drain(false);
    }
    let r = REAPER.get();
    r.current = cap;
    r.index = 0;
}

pub fn busy() -> bool {
    let r = REAPER.get();
    !r.current.is_null() || !r.parked.is_null()
}

pub fn drain(preemptible: bool) -> Result<(), Preempted> {
    let r = REAPER.get();
    r.draining = true;
    let result = reap(preemptible);
    REAPER.get().draining = false;
    result
}

fn reap(preemptible: bool) -> Result<(), Preempted> {
    let r = REAPER.get();
    loop {
        if r.current.is_null() {
            let Some(p) = (unsafe { r.parked.as_mut() }) else {
                return Ok(());
            };
            r.parked = p.next();
            r.current = p.cap;
            r.index = 0;
            *p = Cte::EMPTY;
        }
        let slots = 1usize << r.current.cnode_radix();
        while r.index < slots {
            let slot = slot_of(&r.current, r.index);
            r.index += 1;
            delete(slot);
            if preemptible {
                crate::preempt::point()?;
            }
        }
        r.current = Cap::NULL;
    }
}

pub fn revoke(slot: *mut Cte, preemptible: bool) -> Result<(), Preempted> {
    while let Some(next) = first_child(slot) {
        delete(next);
        drain(preemptible)?;
        if preemptible {
            crate::preempt::point()?;
        }
    }
    Ok(())
}

pub fn ensure_no_children(slot: *mut Cte) -> Result<(), Error> {
    if has_children(slot) {
        Err(Error::RevokeFirst)
    } else {
        Ok(())
    }
}

pub fn ensure_empty(slot: *mut Cte) -> Result<(), Error> {
    if at(slot).is_empty() {
        Ok(())
    } else {
        Err(Error::DeleteFirst)
    }
}

pub fn null() -> *mut Cte {
    null_mut()
}
