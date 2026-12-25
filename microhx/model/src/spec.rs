use crate::NIL;
use crate::cap::{Cap, CapType};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Node {
    pub cap: Cap,
    pub original: bool,
    pub parent: u8,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Spec {
    pub slots: Vec<Option<Node>>,
}

fn badged_kind(c: &Cap) -> bool {
    matches!(c.cap_type(), CapType::Endpoint | CapType::Notification)
}

fn originates(new: &Cap, src: &Cap) -> bool {
    match new.cap_type() {
        CapType::Endpoint | CapType::Notification => new.badge() != src.badge(),
        CapType::IrqHandler => src.cap_type() == CapType::IrqControl,
        CapType::Untyped => true,
        _ => false,
    }
}

fn derived_from(src: &Node, new: &Cap, new_original: bool) -> bool {
    if !src.original || !src.cap.same_region_as(new) {
        return false;
    }
    if badged_kind(&src.cap) && src.cap.badge() != 0 {
        return src.cap.badge() == new.badge() && !new_original;
    }
    true
}

fn region(c: &Cap) -> Option<(usize, usize)> {
    if !c.is_physical() {
        return None;
    }
    let start = c.ptr();
    Some((start, start + (1usize << c.object_size_bits())))
}

fn overlap(a: &Cap, b: &Cap) -> bool {
    match (region(a), region(b)) {
        (Some((s1, e1)), Some((s2, e2))) => s1 < e2 && s2 < e1,
        _ => false,
    }
}

fn same_object(a: &Cap, b: &Cap) -> bool {
    a.same_object_as(b) || b.same_object_as(a)
}

impl Spec {
    pub fn new(n: usize) -> Self {
        Self { slots: vec![None; n] }
    }

    fn node(&self, i: u8) -> &Node {
        self.slots[i as usize].as_ref().unwrap()
    }

    fn reparent(&mut self, from: u8, to: u8) {
        for n in self.slots.iter_mut().flatten() {
            if n.parent == from {
                n.parent = to;
            }
        }
    }

    fn ancestors(&self, i: u8) -> Vec<u8> {
        let mut v = Vec::new();
        let mut p = self.node(i).parent;
        while p != NIL && v.len() <= self.slots.len() {
            v.push(p);
            p = self.slots[p as usize].map_or(NIL, |n| n.parent);
        }
        v
    }

    fn is_ancestor(&self, a: u8, of: u8) -> bool {
        self.ancestors(of).contains(&a)
    }

    pub fn children(&self, i: u8) -> Vec<u8> {
        (0..self.slots.len() as u8)
            .filter(|&c| self.slots[c as usize].is_some_and(|n| n.parent == i))
            .collect()
    }

    pub fn descendants(&self, i: u8) -> Vec<u8> {
        (0..self.slots.len() as u8)
            .filter(|&c| self.slots[c as usize].is_some() && self.is_ancestor(i, c))
            .collect()
    }

    pub fn is_final(&self, i: u8) -> bool {
        let cap = self.node(i).cap;
        !(0..self.slots.len() as u8)
            .any(|o| o != i && self.slots[o as usize].is_some_and(|n| n.cap.same_object_as(&cap)))
    }

    pub fn retype(&mut self, u: u8, d: u8, new: Cap) {
        self.slots[d as usize] = Some(Node {
            cap: new,
            original: true,
            parent: u,
        });
    }

    pub fn insert(&mut self, src: u8, d: u8, new: Cap) {
        let s = *self.node(src);
        let original = originates(&new, &s.cap);
        let parent = if derived_from(&s, &new, original) {
            src
        } else {
            s.parent
        };
        if new.cap_type() == CapType::Untyped && s.cap.same_object_as(&new) {
            let full = 1usize << s.cap.untyped_bits();
            self.slots[src as usize].as_mut().unwrap().cap.set_untyped_free(full);
        }
        self.slots[d as usize] = Some(Node {
            cap: new,
            original,
            parent,
        });
    }

    pub fn move_slot(&mut self, src: u8, d: u8, new: Cap) {
        let mut n = self.slots[src as usize].take().unwrap();
        n.cap = new;
        self.slots[d as usize] = Some(n);
        self.reparent(src, d);
    }

    pub fn swap(&mut self, x: u8, y: u8) {
        self.slots.swap(x as usize, y as usize);
        for n in self.slots.iter_mut().flatten() {
            if n.parent == x {
                n.parent = y;
            } else if n.parent == y {
                n.parent = x;
            }
        }
    }

    pub fn delete(&mut self, x: u8) {
        let parent = self.node(x).parent;
        self.slots[x as usize] = None;
        self.reparent(x, parent);
    }

    pub fn revoke(&mut self, x: u8) {
        for d in self.descendants(x) {
            self.slots[d as usize] = None;
        }
    }

    pub fn check_fresh(&self, u: u8, new: &Cap) -> Result<(), String> {
        let mut allowed = self.ancestors(u);
        allowed.push(u);
        for (i, n) in self.slots.iter().enumerate() {
            if let Some(n) = n
                && !allowed.contains(&(i as u8))
                && overlap(&n.cap, new)
            {
                return Err(format!(
                    "retype from slot {u} hands out {new:?}, still reachable through slot {i} ({:?})",
                    n.cap
                ));
            }
        }
        Ok(())
    }

    pub fn check(&self) -> Result<(), String> {
        for (i, n) in self.slots.iter().enumerate() {
            let Some(n) = n else { continue };
            if n.parent == NIL {
                continue;
            }
            let Some(p) = self.slots.get(n.parent as usize).copied().flatten() else {
                return Err(format!("slot {i}: parent {} is empty", n.parent));
            };
            if self.ancestors(i as u8).len() > self.slots.len() {
                return Err(format!("slot {i}: derivation cycle"));
            }
            if !p.cap.same_region_as(&n.cap) {
                return Err(format!(
                    "slot {i}: {:?} is derived from {:?}, which does not cover it",
                    n.cap, p.cap
                ));
            }
        }
        for (i, a) in self.slots.iter().enumerate() {
            for (j, b) in self.slots.iter().enumerate().skip(i + 1) {
                let (Some(a), Some(b)) = (a, b) else { continue };
                if overlap(&a.cap, &b.cap)
                    && !same_object(&a.cap, &b.cap)
                    && !self.is_ancestor(i as u8, j as u8)
                    && !self.is_ancestor(j as u8, i as u8)
                {
                    return Err(format!(
                        "slots {i} and {j}: {:?} and {:?} overlap without a derivation path",
                        a.cap, b.cap
                    ));
                }
            }
        }
        Ok(())
    }
}
