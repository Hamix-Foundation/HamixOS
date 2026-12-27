use std::cell::RefCell;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;

#[derive(Clone, Copy)]
pub struct Atom(&'static str);

thread_local! {
    static KNOWN: RefCell<QuickSet<&'static str>> = RefCell::default();
}

impl Atom {
    pub fn new(text: &str) -> Self {
        KNOWN.with_borrow_mut(|known| match known.get(text) {
            Some(found) => Self(found),
            None => {
                let kept: &'static str = Box::leak(text.into());
                known.insert(kept);
                Self(kept)
            }
        })
    }

    pub fn lower(text: &str) -> Self {
        match text.bytes().any(|b| b.is_ascii_uppercase()) {
            true => Self::new(&text.to_ascii_lowercase()),
            false => Self::new(text),
        }
    }

    pub const fn as_str(&self) -> &'static str {
        self.0
    }

    fn address(&self) -> (usize, usize) {
        (self.0.as_ptr() as usize, self.0.len())
    }
}

impl PartialEq for Atom {
    fn eq(&self, other: &Self) -> bool {
        self.address() == other.address()
    }
}

impl Eq for Atom {}

impl Hash for Atom {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.address().hash(state);
    }
}

impl PartialEq<str> for Atom {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for Atom {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl Deref for Atom {
    type Target = str;

    fn deref(&self) -> &str {
        self.0
    }
}

impl fmt::Debug for Atom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

impl fmt::Display for Atom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

#[derive(Clone, Copy, Default)]
pub struct QuickHasher(u64);

impl Hasher for QuickHasher {
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 32
    }

    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        words.iter().for_each(|w| self.write_u64(u64::from_le_bytes(*w)));
        if !rest.is_empty() {
            self.write_u64(rest.iter().fold(0, |word, b| word << 8 | u64::from(*b)));
        }
    }

    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }
}

pub type QuickBuild = std::hash::BuildHasherDefault<QuickHasher>;
pub type QuickMap<K, V> = std::collections::HashMap<K, V, QuickBuild>;
pub type QuickSet<T> = std::collections::HashSet<T, QuickBuild>;

impl Atom {
    pub fn digest(&self) -> u32 {
        let mut hasher = QuickHasher::default();
        self.hash(&mut hasher);
        hasher.finish() as u32 | 1
    }
}
