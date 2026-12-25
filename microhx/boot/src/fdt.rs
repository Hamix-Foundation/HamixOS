const MAGIC: u32 = 0xd00d_feed;
const BEGIN_NODE: u32 = 1;
const END_NODE: u32 = 2;
const PROP: u32 = 3;
const NOP: u32 = 4;
const END: u32 = 9;
const MAX_DEPTH: usize = 16;

fn be32(b: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn be64(b: &[u8], off: usize) -> u64 {
    ((be32(b, off) as u64) << 32) | be32(b, off + 4) as u64
}

fn align4(x: usize) -> usize {
    (x + 3) & !3
}

fn cstr(b: &[u8], off: usize) -> &str {
    let Some(tail) = b.get(off..) else { return "" };
    let len = tail.iter().position(|&byte| byte == 0).unwrap_or(tail.len());
    core::str::from_utf8(&tail[..len]).unwrap_or("")
}

#[derive(Clone, Copy)]
pub struct Fdt<'a> {
    data: &'a [u8],
    structs: &'a [u8],
    strings: &'a [u8],
}

#[derive(Clone, Copy)]
pub struct Node<'a> {
    fdt: Fdt<'a>,
    pub name: &'a str,
    pub depth: usize,
    props: usize,
    pub addr_cells: u32,
    pub size_cells: u32,
}

pub const SEED_PROPERTIES: [&str; 2] = ["kaslr-seed", "rng-seed"];

#[derive(Clone, Copy)]
pub struct Prop<'a> {
    pub name: &'a str,
    pub value: &'a [u8],
}

impl<'a> Prop<'a> {
    pub fn u32(&self, idx: usize) -> Option<u32> {
        (self.value.len() >= idx * 4 + 4).then(|| be32(self.value, idx * 4))
    }

    pub fn cells(&self, idx: usize, n: u32) -> Option<u64> {
        let off = idx * 4;
        match n {
            1 => (self.value.len() >= off + 4).then(|| be32(self.value, off) as u64),
            2 => (self.value.len() >= off + 8).then(|| be64(self.value, off)),
            _ => None,
        }
    }

    pub fn str(&self) -> &'a str {
        cstr(self.value, 0)
    }

    pub fn strings(&self) -> impl Iterator<Item = &'a str> {
        self.value
            .split(|&b| b == 0)
            .filter(|s| !s.is_empty())
            .filter_map(|s| core::str::from_utf8(s).ok())
    }
}

impl Fdt<'static> {
    pub unsafe fn from_ptr(ptr: *const u8) -> Option<Self> {
        let head = unsafe { core::slice::from_raw_parts(ptr, 40) };
        if be32(head, 0) != MAGIC {
            return None;
        }
        let total = be32(head, 4) as usize;
        Self::from_bytes(unsafe { core::slice::from_raw_parts(ptr, total) })
    }

    pub fn from_bytes(bytes: &'static [u8]) -> Option<Self> {
        if bytes.len() < 40 || be32(bytes, 0) != MAGIC {
            return None;
        }
        let total = be32(bytes, 4) as usize;
        let data = bytes.get(..total)?;
        if data.len() < 40 {
            return None;
        }
        let section = |off: usize, len: usize| data.get(be32(data, off) as usize..)?.get(..be32(data, len) as usize);
        Some(Self {
            data,
            structs: section(8, 36)?,
            strings: section(12, 32)?,
        })
    }
}

impl<'a> Fdt<'a> {
    pub fn total_size(&self) -> usize {
        self.data.len()
    }

    pub fn reservations(&self) -> impl Iterator<Item = (u64, u64)> + 'a {
        let data = self.data;
        let mut off = be32(data, 16) as usize;
        core::iter::from_fn(move || {
            if off.checked_add(16).is_none_or(|end| end > data.len()) {
                return None;
            }
            let addr = be64(data, off);
            let size = be64(data, off + 8);
            off += 16;
            (addr != 0 || size != 0).then_some((addr, size))
        })
    }

    fn reservation_block(&self) -> usize {
        16 * (self.reservations().count() + 1)
    }

    pub fn packed_len(&self) -> usize {
        40 + self.reservation_block() + self.structs.len() + self.strings.len()
    }

    pub fn pack_into(&self, dst: &mut [u8]) -> Option<usize> {
        let total = self.packed_len();
        let out = dst.get_mut(..total)?;
        out.fill(0);
        let rsv = 40;
        let structs = rsv + self.reservation_block();
        let strings = structs + self.structs.len();
        let header = [
            MAGIC,
            total as u32,
            structs as u32,
            strings as u32,
            rsv as u32,
            be32(self.data, 20),
            be32(self.data, 24),
            be32(self.data, 28),
            self.strings.len() as u32,
            self.structs.len() as u32,
        ];
        for (i, w) in header.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
        }
        for (i, (addr, size)) in self.reservations().enumerate() {
            let at = rsv + i * 16;
            out[at..at + 8].copy_from_slice(&addr.to_be_bytes());
            out[at + 8..at + 16].copy_from_slice(&size.to_be_bytes());
        }
        out[structs..strings].copy_from_slice(self.structs);
        out[strings..].copy_from_slice(self.strings);
        for value in self.seeds() {
            let at = structs + (value.as_ptr() as usize - self.structs.as_ptr() as usize);
            out[at..at + value.len()].fill(0);
        }
        Some(total)
    }

    pub fn seeds(&self) -> impl Iterator<Item = &'a [u8]> {
        let chosen = self.chosen();
        SEED_PROPERTIES
            .iter()
            .filter_map(move |name| chosen.as_ref()?.prop(name))
            .map(|p| p.value)
    }

    pub fn walk(&self, mut f: impl FnMut(&Node<'a>, &[&'a str]) -> bool) {
        let s = self.structs;
        let mut off = 0;
        let mut depth = 0usize;
        let mut cells = [(2u32, 1u32); MAX_DEPTH + 1];
        let mut path: [&str; MAX_DEPTH] = [""; MAX_DEPTH];
        while off + 4 <= s.len() {
            let tok = be32(s, off);
            off += 4;
            match tok {
                BEGIN_NODE => {
                    if depth >= MAX_DEPTH {
                        return;
                    }
                    let name = cstr(s, off);
                    off = align4(off + name.len() + 1);
                    let node = Node {
                        fdt: *self,
                        name,
                        depth,
                        props: off,
                        addr_cells: cells[depth].0,
                        size_cells: cells[depth].1,
                    };
                    let mut child = cells[depth];
                    if let Some(p) = node.prop("#address-cells").and_then(|p| p.u32(0)) {
                        child.0 = p;
                    }
                    if let Some(p) = node.prop("#size-cells").and_then(|p| p.u32(0)) {
                        child.1 = p;
                    }
                    if depth < MAX_DEPTH {
                        path[depth] = name;
                        cells[depth + 1] = child;
                    }
                    if !f(&node, &path[..depth.min(MAX_DEPTH)]) {
                        return;
                    }
                    depth += 1;
                }
                END_NODE => depth = depth.saturating_sub(1),
                PROP => {
                    let Some(header) = off.checked_add(8).and_then(|end| s.get(off..end)) else {
                        return;
                    };
                    let len = be32(header, 0) as usize;
                    let Some(next) = off.checked_add(8).and_then(|x| x.checked_add(len)) else {
                        return;
                    };
                    off = align4(next);
                }
                NOP => {}
                END => return,
                _ => return,
            }
        }
    }

    pub fn find(&self, mut pred: impl FnMut(&Node<'a>, &[&'a str]) -> bool) -> Option<Node<'a>> {
        let mut found = None;
        self.walk(|n, p| {
            if pred(n, p) {
                found = Some(*n);
                false
            } else {
                true
            }
        });
        found
    }

    pub fn find_compatible(&self, compat: &[&str]) -> Option<Node<'a>> {
        self.find(|n, _| n.is_compatible(compat) && n.is_enabled())
    }

    pub fn find_path(&self, target: &str) -> Option<Node<'a>> {
        let target = target.trim_end_matches('/');
        if target.is_empty() {
            return self.find(|n, _| n.depth == 0);
        }
        self.find(|n, parents| {
            if n.depth == 0 {
                return false;
            }
            let mut rest = target;
            for comp in parents.iter().skip(1).chain(core::iter::once(&n.name)) {
                let Some(r) = rest.strip_prefix('/') else { return false };
                let (head, tail) = r.split_at(r.find('/').unwrap_or(r.len()));
                let matches = head == *comp || (!head.contains('@') && comp.split('@').next() == Some(head));
                if !matches {
                    return false;
                }
                rest = tail;
            }
            rest.is_empty()
        })
    }

    pub fn chosen(&self) -> Option<Node<'a>> {
        self.find(|n, _| n.depth == 1 && n.name == "chosen")
    }

    pub fn resolve_alias(&self, name: &str) -> Option<Node<'a>> {
        if name.starts_with('/') {
            return self.find_path(name);
        }
        let aliases = self.find(|n, _| n.depth == 1 && n.name == "aliases")?;
        let path = aliases.prop(name)?.str();
        self.find_path(path)
    }

    pub fn stdout(&self) -> Option<Node<'a>> {
        let chosen = self.chosen()?;
        let path = chosen
            .prop("stdout-path")
            .or_else(|| chosen.prop("linux,stdout-path"))?
            .str();
        let path = path.split(':').next().unwrap_or(path);
        self.resolve_alias(path)
    }

    pub fn timebase_frequency(&self) -> Option<u64> {
        let cpus = self.find(|n, _| n.depth == 1 && n.name == "cpus")?;
        let p = cpus.prop("timebase-frequency")?;
        p.cells(0, (p.value.len() / 4) as u32)
    }
}

impl<'a> Node<'a> {
    pub fn props(&self) -> impl Iterator<Item = Prop<'a>> {
        let s = self.fdt.structs;
        let strings = self.fdt.strings;
        let mut off = self.props;
        core::iter::from_fn(move || {
            loop {
                if off + 4 > s.len() {
                    return None;
                }
                let tok = be32(s, off);
                match tok {
                    NOP => off += 4,
                    PROP => {
                        let header = off.checked_add(12)?;
                        let raw = s.get(off..header)?;
                        let len = be32(raw, 4) as usize;
                        let nameoff = be32(raw, 8) as usize;
                        let end = header.checked_add(len)?;
                        let value = s.get(header..end)?;
                        off = align4(end);
                        return Some(Prop {
                            name: cstr(strings, nameoff),
                            value,
                        });
                    }
                    _ => return None,
                }
            }
        })
    }

    pub fn prop(&self, name: &str) -> Option<Prop<'a>> {
        self.props().find(|p| p.name == name)
    }

    pub fn is_compatible(&self, list: &[&str]) -> bool {
        self.prop("compatible")
            .is_some_and(|p| p.strings().any(|c| list.contains(&c)))
    }

    pub fn is_enabled(&self) -> bool {
        self.prop("status").is_none_or(|p| matches!(p.str(), "okay" | "ok"))
    }

    pub fn reg(&self, idx: usize) -> Option<(usize, usize)> {
        let p = self.prop("reg")?;
        let stride = (self.addr_cells + self.size_cells) as usize;
        let base = p.cells(idx * stride, self.addr_cells)?;
        let size = if self.size_cells == 0 {
            0
        } else {
            p.cells(idx * stride + self.addr_cells as usize, self.size_cells)?
        };
        Some((base as usize, size as usize))
    }

    pub fn regs(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        (0..).map_while(move |i| self.reg(i))
    }

    pub fn u32_prop(&self, name: &str) -> Option<u32> {
        self.prop(name)?.u32(0)
    }
}
