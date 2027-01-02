use alloc::string::String;
use alloc::vec::Vec;

use hxproto::{Message, Structure};
use hxrt::sys::abi::CPtr;

const WORD_BYTES: usize = size_of::<usize>();
const WAITING: &str = "wait";
const EDGES: [u64; 14] = [
    0,
    1,
    2,
    7,
    0x7f,
    0xff,
    0x7fff,
    0xffff,
    0x7fff_ffff,
    0x8000_0000,
    0xffff_ffff,
    i64::MAX as u64,
    i64::MIN as u64,
    u64::MAX,
];
const TEXTS: [&[u8]; 14] = [
    b"",
    b"/",
    b".",
    b"/tmp",
    b"/tmp/storm",
    b"/tmp/storm/../storm-a",
    b"storm-b",
    b"../../../../etc/passwd",
    b"/dev/null",
    b"/dev/tty",
    b"/dev/shm/storm",
    b"/bin/true",
    b"/tmp//./storm/",
    b"with\0zero",
];

pub struct Random(u64);

impl Random {
    pub const fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    fn word(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.word() % limit.max(1) as u64) as usize
    }
}

#[derive(Default)]
pub struct Body {
    pub words: Vec<usize>,
    pub caps: Vec<CPtr>,
}

struct Maker<'a, F> {
    structures: &'a [&'static Structure],
    random: &'a mut Random,
    pick_cap: F,
    body: Body,
}

fn split_last_number(inner: &str) -> Option<(&str, usize)> {
    let (item, count) = inner.rsplit_once("; ")?;
    Some((item, count.parse().ok()?))
}

fn elements(inner: &str) -> Vec<&str> {
    let (mut depth, mut from, mut out) = (0, 0, Vec::new());
    for (at, c) in inner.char_indices() {
        match c {
            '(' | '[' | '<' => depth += 1,
            ')' | ']' | '>' => depth -= 1,
            ',' if depth == 0 => {
                out.push(inner[from..at].trim());
                from = at + 1;
            }
            _ => {}
        }
    }
    out.push(inner[from..].trim());
    out.retain(|element| !element.is_empty());
    out
}

impl<F: FnMut(&mut Random) -> CPtr> Maker<'_, F> {
    fn integer(&mut self, bits: u32, is_signed: bool) -> usize {
        let value = match self.random.below(3) {
            0 => EDGES[self.random.below(EDGES.len())],
            1 => self.random.below(16) as u64,
            _ => self.random.word() >> self.random.below(64),
        };
        let unused = u64::BITS - bits;
        match is_signed {
            true => ((value << unused) as i64 >> unused) as usize,
            false => (value << unused >> unused) as usize,
        }
    }

    fn bytes(&mut self, most: usize) {
        let data: Vec<u8> = match self.random.below(4) {
            0 => {
                let length = self.random.below(most + 1);
                (0..length).map(|_| self.random.word() as u8).collect()
            }
            1 => b"a/".iter().copied().cycle().take(most).collect(),
            _ => TEXTS[self.random.below(TEXTS.len())]
                .iter()
                .copied()
                .take(most)
                .collect(),
        };
        self.body.words.push(data.len());
        for part in data.chunks(WORD_BYTES) {
            let mut word = [0; WORD_BYTES];
            word[..part.len()].copy_from_slice(part);
            self.body.words.push(usize::from_le_bytes(word));
        }
    }

    fn value(&mut self, shape: &str) {
        let inside = |open: &str, close: &str| shape.strip_prefix(open)?.strip_suffix(close);
        if let Some(most) = inside("bytes<", ">").and_then(|n| n.parse().ok()) {
            return self.bytes(most);
        }
        if let Some(inner) = inside("option<", ">") {
            let is_given = self.random.below(2);
            self.body.words.push(is_given);
            if is_given == 1 {
                self.value(inner);
            }
            return;
        }
        if let Some((item, count)) = inside("[", "]").and_then(split_last_number) {
            return (0..count).for_each(|_| self.value(item));
        }
        if let Some(inner) = inside("(", ")") {
            return elements(inner).into_iter().for_each(|element| self.value(element));
        }
        if let Some(structure) = self.structures.iter().find(|structure| structure.name == shape) {
            for field in structure.fields {
                let mut text = String::new();
                let _ = (field.shape)(&mut text);
                self.value(&text);
            }
            return;
        }
        let word = match shape {
            "cap" => {
                let cap = (self.pick_cap)(self.random);
                return self.body.caps.push(cap);
            }
            "bool" => self.random.below(2),
            "u8" => self.integer(8, false),
            "u16" => self.integer(16, false),
            "u32" => self.integer(32, false),
            "i8" => self.integer(8, true),
            "i16" => self.integer(16, true),
            "i32" => self.integer(32, true),
            _ => self.integer(64, false),
        };
        self.body.words.push(word);
    }
}

pub fn body(
    message: &Message,
    structures: &[&'static Structure],
    random: &mut Random,
    pick_cap: impl FnMut(&mut Random) -> CPtr,
) -> Body {
    let mut maker = Maker {
        structures,
        random,
        pick_cap,
        body: Body::default(),
    };
    for param in message.params {
        if param.name == WAITING {
            maker.body.words.push(0);
            continue;
        }
        let mut text = String::new();
        let _ = (param.shape)(&mut text);
        maker.value(&text);
    }
    let Maker { random, mut body, .. } = maker;
    if random.below(16) == 0 {
        match random.below(3) {
            0 => body.words.truncate(random.below(body.words.len() + 1)),
            1 => body.words.push(random.word() as usize),
            _ => {
                let at = random.below(body.words.len());
                if let Some(word) = body.words.get_mut(at) {
                    *word = random.word() as usize;
                }
            }
        }
    }
    body
}
