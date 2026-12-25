use super::{Cap, CapType};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Mdb {
    prev: u64,
    next: u64,
}

const REVOCABLE: u64 = 1;
const FIRST_BADGED: u64 = 2;
const FLAGS: u64 = 3;

#[repr(C, align(32))]
#[derive(Clone, Copy, Default)]
pub struct Cte {
    pub cap: Cap,
    pub mdb: Mdb,
}

const _: () = assert!(core::mem::size_of::<Cte>() == 1 << microhx_abi::object::SLOT_BITS);

impl Cte {
    pub const EMPTY: Cte = Cte {
        cap: Cap::NULL,
        mdb: Mdb { prev: 0, next: 0 },
    };

    pub fn prev(&self) -> *mut Cte {
        (self.mdb.prev & !FLAGS) as *mut Cte
    }

    pub fn next(&self) -> *mut Cte {
        self.mdb.next as *mut Cte
    }

    fn set_prev(&mut self, p: *mut Cte) {
        self.mdb.prev = p as u64 | (self.mdb.prev & FLAGS);
    }

    pub fn set_next(&mut self, n: *mut Cte) {
        self.mdb.next = n as u64;
    }

    pub fn revocable(&self) -> bool {
        self.mdb.prev & REVOCABLE != 0
    }

    pub fn first_badged(&self) -> bool {
        self.mdb.prev & FIRST_BADGED != 0
    }

    fn set_flags(&mut self, revocable: bool, first_badged: bool) {
        self.mdb.prev = (self.mdb.prev & !FLAGS) | revocable as u64 | (first_badged as u64) << 1;
    }

    pub fn is_empty(&self) -> bool {
        self.cap.is_null()
    }
}

pub fn at<'a>(p: *mut Cte) -> &'a mut Cte {
    unsafe { &mut *p }
}

fn is_cap_revocable(new: &Cap, src: &Cap) -> bool {
    match new.cap_type() {
        CapType::Endpoint | CapType::Notification => new.badge() != src.badge(),
        CapType::IrqHandler => src.cap_type() == CapType::IrqControl,
        CapType::Untyped => true,
        _ => false,
    }
}

pub fn insert_original(cap: Cap, dest: *mut Cte) {
    let d = at(dest);
    debug_assert!(d.is_empty());
    d.cap = cap;
    d.mdb = Mdb::default();
    d.set_flags(true, true);
}

pub fn insert_child(cap: Cap, parent: *mut Cte, dest: *mut Cte) {
    let p = at(parent);
    let d = at(dest);
    let next = p.next();
    d.cap = cap;
    d.mdb = Mdb::default();
    d.set_prev(parent);
    d.set_next(next);
    d.set_flags(true, true);
    if !next.is_null() {
        at(next).set_prev(dest);
    }
    p.set_next(dest);
}

pub fn insert(cap: Cap, src: *mut Cte, dest: *mut Cte) {
    let s = at(src);
    let d = at(dest);
    let revocable = is_cap_revocable(&cap, &s.cap);
    if cap.cap_type() == CapType::Untyped && s.cap.same_object_as(&cap) {
        s.cap.set_untyped_free(1 << s.cap.untyped_bits());
    }
    let next = s.next();
    d.cap = cap;
    d.mdb = Mdb::default();
    d.set_prev(src);
    d.set_next(next);
    d.set_flags(revocable, revocable);
    if !next.is_null() {
        at(next).set_prev(dest);
    }
    s.set_next(dest);
}

pub fn move_cap(cap: Cap, src: *mut Cte, dest: *mut Cte) {
    let s = *at(src);
    let d = at(dest);
    d.cap = cap;
    d.mdb = s.mdb;
    if !s.prev().is_null() {
        at(s.prev()).set_next(dest);
    }
    if !s.next().is_null() {
        at(s.next()).set_prev(dest);
    }
    *at(src) = Cte::EMPTY;
}

pub fn swap(cap1: Cap, slot1: *mut Cte, cap2: Cap, slot2: *mut Cte) {
    let mdb1 = at(slot1).mdb;
    let (p1, n1) = (at(slot1).prev(), at(slot1).next());
    if !p1.is_null() {
        at(p1).set_next(slot2);
    }
    if !n1.is_null() {
        at(n1).set_prev(slot2);
    }
    at(slot1).cap = cap2;
    at(slot2).cap = cap1;
    at(slot1).mdb = at(slot2).mdb;
    at(slot2).mdb = mdb1;
    let (p2, n2) = (at(slot1).prev(), at(slot1).next());
    if !p2.is_null() {
        at(p2).set_next(slot1);
    }
    if !n2.is_null() {
        at(n2).set_prev(slot1);
    }
}

pub fn is_parent_of(parent: &Cte, child: &Cte) -> bool {
    if !parent.revocable() || !parent.cap.same_region_as(&child.cap) {
        return false;
    }
    match parent.cap.cap_type() {
        CapType::Endpoint | CapType::Notification => {
            let badge = parent.cap.badge();
            badge == 0 || (badge == child.cap.badge() && !child.first_badged())
        }
        _ => true,
    }
}

pub fn first_child(slot: *mut Cte) -> Option<*mut Cte> {
    let next = at(slot).next();
    (!next.is_null() && is_parent_of(at(slot), at(next))).then_some(next)
}

pub fn has_children(slot: *mut Cte) -> bool {
    first_child(slot).is_some()
}

pub fn is_final(slot: *mut Cte) -> bool {
    let s = at(slot);
    let same = |p: *mut Cte| !p.is_null() && at(p).cap.same_object_as(&s.cap);
    !same(s.prev()) && !same(s.next())
}

pub fn unlink(slot: *mut Cte) {
    let s = *at(slot);
    let prev = s.prev();
    let next = s.next();
    if !prev.is_null() {
        at(prev).set_next(next);
    }
    if !next.is_null() {
        let n = at(next);
        n.set_prev(prev);
        if s.first_badged() {
            n.set_flags(n.revocable(), true);
        }
    }
    *at(slot) = Cte::EMPTY;
}

const VERIFY_REACH: usize = 2;

pub fn verify(slot: *mut Cte) {
    if !cfg!(debug_assertions) {
        return;
    }
    let s = at(slot);
    if s.is_empty() {
        assert!(
            s.prev().is_null() && s.next().is_null(),
            "mdb: empty slot {slot:p} is still linked"
        );
        return;
    }
    let mut cur = slot;
    for _ in 0..VERIFY_REACH {
        let prev = at(cur).prev();
        if prev.is_null() {
            break;
        }
        assert!(
            !at(prev).is_empty(),
            "mdb: empty slot {prev:p} inside a derivation list"
        );
        assert!(
            core::ptr::eq(at(prev).next(), cur),
            "mdb: {prev:p} has a broken forward link"
        );
        assert!(!core::ptr::eq(prev, slot), "mdb: cycle behind {slot:p}");
        cur = prev;
    }
    let mut cur = slot;
    for _ in 0..VERIFY_REACH {
        let next = at(cur).next();
        if next.is_null() {
            break;
        }
        assert!(
            !at(next).is_empty(),
            "mdb: empty slot {next:p} inside a derivation list"
        );
        assert!(
            core::ptr::eq(at(next).prev(), cur),
            "mdb: {next:p} has a broken back link"
        );
        assert!(!core::ptr::eq(next, slot), "mdb: cycle after {slot:p}");
        cur = next;
    }
}
