mod arch {
    pub mod mmu {
        pub fn levels() -> usize {
            4
        }
    }
}
mod cap;
mod spec;

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::process::ExitCode;

use cap::mdb::{self, Cte};
use cap::{Cap, CapType};
use microhx_abi::Rights;
use spec::{Node, Spec};

const NIL: u8 = u8::MAX;
const ROOT_BASE: usize = 0x10_0000;
const ROOT_BITS: usize = 8;
const MIN_CHILD_BITS: usize = 6;
const IRQ: usize = 5;
const BADGES: [usize; 2] = [1, 2];

#[derive(Clone, Copy, Debug)]
enum Kind {
    Endpoint,
    Notification,
    Untyped,
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Retype(u8, u8, Kind),
    Copy(u8, u8),
    Mint(u8, u8, usize),
    Move(u8, u8),
    Swap(u8, u8),
    IrqIssue(u8, u8),
    Delete(u8),
    Revoke(u8),
}

const MAX_SLOTS: usize = 6;
const FLAG_BITS: u64 = 3;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Cell {
    cap: Cap,
    prev: u8,
    next: u8,
    flags: u8,
    original: bool,
    parent: u8,
}

const EMPTY_CELL: Cell = Cell {
    cap: Cap::NULL,
    prev: NIL,
    next: NIL,
    flags: 0,
    original: false,
    parent: NIL,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct State {
    cells: [Cell; MAX_SLOTS],
}

fn words(c: &Cap) -> [u64; 2] {
    unsafe { core::mem::transmute::<Cap, [u64; 2]>(*c) }
}

struct Arena {
    slots: Box<[Cte]>,
}

impl Arena {
    fn new(n: usize) -> Self {
        Self {
            slots: vec![Cte::EMPTY; n].into_boxed_slice(),
        }
    }

    fn slot(&mut self, i: u8) -> *mut Cte {
        &mut self.slots[i as usize]
    }

    fn get(&self, i: usize) -> &Cte {
        &self.slots[i]
    }

    fn index(&self, p: *mut Cte) -> Option<u8> {
        if p.is_null() {
            return Some(NIL);
        }
        let base = self.slots.as_ptr() as usize;
        let off = (p as usize).wrapping_sub(base);
        let size = core::mem::size_of::<Cte>();
        (off.is_multiple_of(size) && off / size < self.slots.len()).then(|| (off / size) as u8)
    }

    fn ptr(&self, i: u8) -> u64 {
        if i == NIL {
            0
        } else {
            self.slots.as_ptr().wrapping_add(i as usize) as u64
        }
    }

    fn decode(&mut self, st: &State) -> Spec {
        let n = self.slots.len();
        let mut spec = Spec::new(n);
        for i in 0..n {
            let c = st.cells[i];
            let [w0, w1] = words(&c.cap);
            let raw = [w0, w1, self.ptr(c.prev) | c.flags as u64, self.ptr(c.next)];
            self.slots[i] = unsafe { core::mem::transmute::<[u64; 4], Cte>(raw) };
            if !c.cap.is_null() {
                spec.slots[i] = Some(Node {
                    cap: c.cap,
                    original: c.original,
                    parent: c.parent,
                });
            }
        }
        spec
    }

    fn encode(&self, spec: &Spec) -> State {
        let n = self.slots.len();
        let mut heads: Vec<usize> = (0..n)
            .filter(|&i| !self.get(i).is_empty() && self.get(i).prev().is_null())
            .collect();
        heads.sort_by_key(|&i| words(&self.get(i).cap));
        let mut order = Vec::with_capacity(n);
        for h in heads {
            let mut cur = h as u8;
            while cur != NIL && order.len() < n {
                order.push(cur);
                cur = self.index(self.get(cur as usize).next()).unwrap_or(NIL);
            }
        }
        let rest: Vec<u8> = (0..n as u8).filter(|i| !order.contains(i)).collect();
        order.extend(rest);
        let mut label = [NIL; MAX_SLOTS];
        for (new, &old) in order.iter().enumerate() {
            label[old as usize] = new as u8;
        }
        let relabel = |i: u8| if i == NIL { NIL } else { label[i as usize] };
        let mut st = State {
            cells: [EMPTY_CELL; MAX_SLOTS],
        };
        for (new, &old) in order.iter().enumerate() {
            let c = self.get(old as usize);
            let Some(node) = spec.slots[old as usize] else { continue };
            let raw = unsafe { core::mem::transmute::<Cte, [u64; 4]>(*c) };
            st.cells[new] = Cell {
                cap: c.cap,
                prev: relabel(self.index(c.prev()).unwrap()),
                next: relabel(self.index(c.next()).unwrap()),
                flags: (raw[2] & FLAG_BITS) as u8,
                original: node.original,
                parent: relabel(node.parent),
            };
        }
        st
    }

    fn cap(&self, i: u8) -> Cap {
        self.slots[i as usize].cap
    }

    fn empty(&self, i: u8) -> bool {
        self.slots[i as usize].is_empty()
    }
}

fn kind_bits(kind: Kind, ut_bits: usize) -> Option<usize> {
    match kind {
        Kind::Endpoint => Some(microhx_abi::object::ENDPOINT_BITS),
        Kind::Notification => Some(microhx_abi::object::NOTIFICATION_BITS),
        Kind::Untyped => (ut_bits > MIN_CHILD_BITS).then_some(ut_bits - 1),
    }
}

fn create(kind: Kind, pa: usize, bits: usize) -> Cap {
    match kind {
        Kind::Endpoint => Cap::endpoint(pa, 0, Rights::ALL),
        Kind::Notification => Cap::notification(pa, 0, Rights::ALL),
        Kind::Untyped => Cap::untyped(pa, bits, false),
    }
}

fn derive(a: &Arena, src: u8, cap: Cap) -> Option<Cap> {
    match cap.cap_type() {
        CapType::Untyped if mdb::has_children(a.slots.as_ptr().wrapping_add(src as usize) as *mut Cte) => None,
        CapType::IrqControl | CapType::Null => None,
        _ => Some(cap),
    }
}

fn badged(cap: Cap, badge: usize) -> Option<Cap> {
    match cap.cap_type() {
        CapType::Endpoint | CapType::Notification if cap.badge() == 0 => Some(cap.with_badge(badge)),
        _ => None,
    }
}

fn apply(a: &mut Arena, s: &mut Spec, op: Op) -> Result<bool, String> {
    match op {
        Op::Retype(u, d, kind) => {
            if u == d || !a.empty(d) || a.cap(u).cap_type() != CapType::Untyped {
                return Ok(false);
            }
            let ut = a.slot(u);
            let cap = a.cap(u);
            let Some(bits) = kind_bits(kind, cap.untyped_bits()) else {
                return Ok(false);
            };
            if !mdb::has_children(ut) {
                unsafe { (*ut).cap.set_untyped_free(0) };
            }
            let base = cap.untyped_base();
            let free = unsafe { (*ut).cap.untyped_free() };
            let start = (base + free).next_multiple_of(1 << bits);
            if start + (1 << bits) > base + (1 << cap.untyped_bits()) {
                return Ok(false);
            }
            unsafe { (*ut).cap.set_untyped_free(start + (1 << bits) - base) };
            let new = create(kind, start, bits);
            s.check_fresh(u, &new)?;
            s.slots[u as usize].as_mut().unwrap().cap = a.cap(u);
            mdb::insert_child(new, ut, a.slot(d));
            s.retype(u, d, new);
        }
        Op::Copy(src, d) | Op::Mint(src, d, _) => {
            if src == d || a.empty(src) || !a.empty(d) {
                return Ok(false);
            }
            let cap = match op {
                Op::Mint(_, _, badge) => badged(a.cap(src), badge),
                _ => Some(a.cap(src)),
            };
            let Some(new) = cap.and_then(|c| derive(a, src, c)) else {
                return Ok(false);
            };
            let (sp, dp) = (a.slot(src), a.slot(d));
            mdb::insert(new, sp, dp);
            s.insert(src, d, new);
        }
        Op::Move(src, d) => {
            if src == d || a.empty(src) || !a.empty(d) {
                return Ok(false);
            }
            let new = a.cap(src);
            let (sp, dp) = (a.slot(src), a.slot(d));
            mdb::move_cap(new, sp, dp);
            s.move_slot(src, d, new);
        }
        Op::Swap(x, y) => {
            if x == y || a.empty(x) || a.empty(y) {
                return Ok(false);
            }
            let (cx, cy) = (a.cap(x), a.cap(y));
            let (px, py) = (a.slot(x), a.slot(y));
            mdb::swap(cx, px, cy, py);
            s.swap(x, y);
        }
        Op::IrqIssue(c, d) => {
            if c == d || !a.empty(d) || a.cap(c).cap_type() != CapType::IrqControl {
                return Ok(false);
            }
            if (0..a.slots.len()).any(|i| a.get(i).cap.cap_type() == CapType::IrqHandler) {
                return Ok(false);
            }
            let new = Cap::irq_handler(IRQ);
            let (cp, dp) = (a.slot(c), a.slot(d));
            mdb::insert(new, cp, dp);
            s.insert(c, d, new);
        }
        Op::Delete(x) => {
            if a.empty(x) {
                return Ok(false);
            }
            mdb::unlink(a.slot(x));
            s.delete(x);
        }
        Op::Revoke(x) => {
            if a.empty(x) {
                return Ok(false);
            }
            let p = a.slot(x);
            while let Some(c) = mdb::first_child(p) {
                mdb::unlink(c);
            }
            s.revoke(x);
        }
    }
    Ok(true)
}

fn check(a: &Arena, s: &Spec) -> Result<(), String> {
    let n = a.slots.len();
    for (i, node) in s.slots.iter().enumerate() {
        let c = a.get(i);
        if c.is_empty() != node.is_none() {
            return Err(format!("slot {i}: kernel and model disagree on emptiness"));
        }
        let (prev, next) = (a.index(c.prev()), a.index(c.next()));
        let (Some(prev), Some(next)) = (prev, next) else {
            return Err(format!("slot {i}: link points outside the cnode"));
        };
        if c.is_empty() {
            if prev != NIL || next != NIL || c.revocable() || c.first_badged() {
                return Err(format!("slot {i}: empty slot keeps links or flags"));
            }
            continue;
        }
        if c.cap != node.unwrap().cap {
            return Err(format!(
                "slot {i}: kernel holds {:?}, model {:?}",
                c.cap,
                node.unwrap().cap
            ));
        }
        if prev != NIL && a.index(a.get(prev as usize).next()) != Some(i as u8) {
            return Err(format!("slot {i}: previous slot {prev} does not link back"));
        }
        if next != NIL && a.index(a.get(next as usize).prev()) != Some(i as u8) {
            return Err(format!("slot {i}: next slot {next} does not link back"));
        }
        for l in [prev, next] {
            if l != NIL && a.get(l as usize).is_empty() {
                return Err(format!("slot {i}: linked to empty slot {l}"));
            }
        }
        let mut steps = 0;
        let mut cur = c.next();
        while !cur.is_null() {
            steps += 1;
            if steps > n {
                return Err(format!("slot {i}: cycle in the derivation list"));
            }
            cur = unsafe { (*cur).next() };
        }
    }
    for i in 0..n {
        if s.slots[i].is_none() {
            continue;
        }
        let p = a.slots.as_ptr().wrapping_add(i) as *mut Cte;
        let mut concrete = Vec::new();
        let mut cur = a.get(i).next();
        while !cur.is_null() && mdb::is_parent_of(a.get(i), unsafe { &*cur }) {
            concrete.push(a.index(cur).unwrap());
            cur = unsafe { (*cur).next() };
        }
        concrete.sort_unstable();
        let abstract_ = s.descendants(i as u8);
        if concrete != abstract_ {
            return Err(format!(
                "slot {i}: kernel descendants {concrete:?}, derivation tree descendants {abstract_:?}"
            ));
        }
        if mdb::has_children(p) != !s.children(i as u8).is_empty() {
            return Err(format!("slot {i}: has_children disagrees with the derivation tree"));
        }
        if mdb::is_final(p) != s.is_final(i as u8) {
            return Err(format!(
                "slot {i}: is_final is {}, but other copies exist: {}",
                mdb::is_final(p),
                !s.is_final(i as u8)
            ));
        }
    }
    s.check()
}

fn ops(n: u8) -> Vec<Op> {
    let mut v = Vec::new();
    for x in 0..n {
        v.push(Op::Delete(x));
        v.push(Op::Revoke(x));
        for y in 0..n {
            if x == y {
                continue;
            }
            for k in [Kind::Endpoint, Kind::Notification, Kind::Untyped] {
                v.push(Op::Retype(x, y, k));
            }
            v.push(Op::Copy(x, y));
            v.push(Op::Move(x, y));
            v.push(Op::Swap(x, y));
            v.push(Op::IrqIssue(x, y));
            for b in BADGES {
                v.push(Op::Mint(x, y, b));
            }
        }
    }
    v
}

fn initial(a: &mut Arena, n: usize) -> State {
    *a = Arena::new(n);
    let mut spec = Spec::new(n);
    let roots = [Cap::untyped(ROOT_BASE, ROOT_BITS, false), Cap::irq_control()];
    for (i, cap) in roots.into_iter().enumerate() {
        mdb::insert_original(cap, a.slot(i as u8));
        spec.slots[i] = Some(Node {
            cap,
            original: true,
            parent: NIL,
        });
    }
    a.encode(&spec)
}

fn describe(st: &State, n: usize) {
    for (i, c) in st.cells[..n].iter().enumerate() {
        if c.cap.is_null() {
            continue;
        }
        let parent = if c.parent == NIL {
            "-".to_string()
        } else {
            c.parent.to_string()
        };
        let badge = match c.cap.cap_type() {
            CapType::Endpoint | CapType::Notification => format!(" badge {}", c.cap.badge()),
            _ => String::new(),
        };
        eprintln!(
            "         slot {i}: {:?}{badge}, flags {}, original {}, parent {parent}, list {} <-> {}",
            c.cap, c.flags, c.original, c.prev as i8, c.next as i8
        );
    }
}

struct Store {
    states: Vec<State>,
    from: Vec<(u32, Option<Op>)>,
    depth: Vec<u32>,
    index: HashMap<u64, u32>,
    overflow: HashMap<State, u32>,
}

impl Store {
    fn fingerprint(st: &State) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        st.hash(&mut h);
        h.finish()
    }

    fn add(&mut self, st: State, from: u32, op: Option<Op>) -> bool {
        let fp = Self::fingerprint(&st);
        match self.index.get(&fp) {
            Some(&id) if self.states[id as usize] == st => return false,
            Some(_) => {
                if self.overflow.contains_key(&st) {
                    return false;
                }
                self.overflow.insert(st, self.states.len() as u32);
            }
            None => {
                self.index.insert(fp, self.states.len() as u32);
            }
        }
        let d = if op.is_some() { self.depth[from as usize] + 1 } else { 0 };
        self.states.push(st);
        self.from.push((from, op));
        self.depth.push(d);
        true
    }

    fn trace(&self, mut at: u32, n: usize) {
        let mut path = Vec::new();
        while let (prev, Some(op)) = self.from[at as usize] {
            path.push((at, op));
            at = prev;
        }
        path.reverse();
        eprintln!("  initial state:");
        describe(&self.states[0], n);
        for (i, (id, op)) in path.iter().enumerate() {
            eprintln!("  {:>3}. {op:?}", i + 1);
            describe(&self.states[*id as usize], n);
        }
    }
}

fn main() -> ExitCode {
    let mut slots = 4usize;
    let mut limit = 8_000_000usize;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--slots" => slots = args.next().and_then(|v| v.parse().ok()).unwrap_or(slots),
            "--limit" => limit = args.next().and_then(|v| v.parse().ok()).unwrap_or(limit),
            _ => {
                eprintln!("usage: microhx-model [--slots N] [--limit STATES]");
                return ExitCode::FAILURE;
            }
        }
    }
    if !(3..=MAX_SLOTS).contains(&slots) {
        eprintln!("model: --slots must be 3..={MAX_SLOTS}");
        return ExitCode::FAILURE;
    }
    let mut a = Arena::new(slots);
    let start = initial(&mut a, slots);
    let ops = ops(slots as u8);
    let mut store = Store {
        states: Vec::new(),
        from: Vec::new(),
        depth: Vec::new(),
        index: HashMap::new(),
        overflow: HashMap::new(),
    };
    store.add(start, 0, None);
    let mut transitions = 0usize;
    let mut head = 0usize;
    let begin = std::time::Instant::now();
    while head < store.states.len() {
        let current = store.states[head];
        for &op in &ops {
            let mut spec = a.decode(&current);
            let applied = apply(&mut a, &mut spec, op).and_then(|done| {
                if done {
                    check(&a, &spec).map(|_| true)
                } else {
                    Ok(false)
                }
            });
            match applied {
                Ok(false) => continue,
                Ok(true) => {}
                Err(e) => {
                    eprintln!("model: invariant violated: {e}");
                    eprintln!("model: trace from the initial state:");
                    store.trace(head as u32, slots);
                    eprintln!("  >>> {op:?}");
                    return ExitCode::FAILURE;
                }
            }
            transitions += 1;
            if store.add(a.encode(&spec), head as u32, Some(op)) && store.states.len() > limit {
                eprintln!("model: state limit {limit} reached, the search is incomplete");
                return ExitCode::FAILURE;
            }
        }
        head += 1;
    }
    println!(
        "model: {slots} slots, {} reachable states, {transitions} transitions, depth {}, {:.1}s: all invariants hold",
        store.states.len(),
        store.depth.iter().max().unwrap_or(&0),
        begin.elapsed().as_secs_f64()
    );
    ExitCode::SUCCESS
}
