use core::fmt::{self, Write};

use microhx_abi::CPtr;
use microhx_abi::syscall::MSG_REGS_IN_CPU;

use crate::{MAX_CAPS, ProtoError, Structure};

const WORD_BYTES: usize = size_of::<usize>();

pub const fn words_for_bytes(bytes: usize) -> usize {
    bytes.div_ceil(WORD_BYTES)
}

pub trait Wire: Sized {
    const MAX_WORDS: usize;
    const CAPS: usize = 0;

    fn encode(&self, w: &mut Writer);
    fn decode(r: &mut Reader) -> Result<Self, ProtoError>;
    fn describe(out: &mut dyn Write) -> fmt::Result;

    fn structures(_: &mut dyn FnMut(&'static Structure)) {}
}

pub struct Writer<'a> {
    regs: [usize; MSG_REGS_IN_CPU],
    spill: &'a mut [usize],
    len: usize,
    caps: Caps<CPtr>,
    error: Option<ProtoError>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caps<T: Copy> {
    items: [Option<T>; MAX_CAPS],
    len: usize,
}

impl<T: Copy> Caps<T> {
    pub const fn new() -> Self {
        Self {
            items: [None; MAX_CAPS],
            len: 0,
        }
    }

    pub fn push(&mut self, item: T) -> Result<(), ProtoError> {
        let slot = self.items.get_mut(self.len).ok_or(ProtoError::TooManyCaps)?;
        *slot = Some(item);
        self.len += 1;
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = T> + '_ {
        self.items[..self.len].iter().flatten().copied()
    }

    fn take(&mut self, index: usize) -> Option<T> {
        self.items.get_mut(index)?.take()
    }
}

impl<'a> Writer<'a> {
    pub fn new(spill: &'a mut [usize]) -> Self {
        Self {
            regs: [0; MSG_REGS_IN_CPU],
            spill,
            len: 0,
            caps: Caps::new(),
            error: None,
        }
    }

    #[inline]
    pub fn push(&mut self, word: usize) {
        if self.len >= self.spill.len() {
            self.fail(ProtoError::TooLong);
            return;
        }
        match self.regs.get_mut(self.len) {
            Some(r) => *r = word,
            None => self.spill[self.len] = word,
        }
        self.len += 1;
    }

    pub fn push_cap(&mut self, cap: CPtr) {
        if let Err(e) = self.caps.push(cap) {
            self.fail(e);
        }
    }

    pub fn fail(&mut self, e: ProtoError) {
        self.error.get_or_insert(e);
    }

    pub fn finish(self) -> Result<Encoded, ProtoError> {
        match self.error {
            Some(e) => Err(e),
            None => Ok(Encoded {
                regs: self.regs,
                len: self.len,
                caps: self.caps,
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Encoded {
    pub regs: [usize; MSG_REGS_IN_CPU],
    pub len: usize,
    pub caps: Caps<CPtr>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    Slot(CPtr),
    Badge(usize),
}

pub struct Reader<'a> {
    regs: [usize; MSG_REGS_IN_CPU],
    spill: &'a mut [usize],
    len: usize,
    pos: usize,
    caps: Caps<Cap>,
    next_cap: usize,
}

impl<'a> Reader<'a> {
    pub fn new(regs: [usize; MSG_REGS_IN_CPU], spill: &'a mut [usize], len: usize, caps: Caps<Cap>) -> Self {
        let len = len.min(spill.len());
        Self {
            regs,
            spill,
            len,
            pos: 0,
            caps,
            next_cap: 0,
        }
    }

    #[inline]
    pub fn word(&mut self) -> Result<usize, ProtoError> {
        if self.pos >= self.len {
            return Err(ProtoError::Malformed);
        }
        let w = match self.regs.get(self.pos) {
            Some(&r) => r,
            None => self.spill[self.pos],
        };
        self.pos += 1;
        Ok(w)
    }

    pub fn take_cap(&mut self) -> Result<Cap, ProtoError> {
        let cap = self.caps.take(self.next_cap).ok_or(ProtoError::Malformed)?;
        self.next_cap += 1;
        Ok(cap)
    }

    pub fn finish(&self) -> Result<(), ProtoError> {
        if self.pos == self.len && self.next_cap == self.caps.len() {
            Ok(())
        } else {
            Err(ProtoError::Malformed)
        }
    }

    pub fn into_unclaimed_caps(self) -> Caps<Cap> {
        let mut rest = Caps::new();
        for c in self.caps.items[self.next_cap..self.caps.len].iter().flatten() {
            let _ = rest.push(*c);
        }
        rest
    }

    pub fn into_spill(self) -> &'a mut [usize] {
        self.spill
    }
}

impl Wire for () {
    const MAX_WORDS: usize = 0;

    fn encode(&self, _: &mut Writer) {}

    fn decode(_: &mut Reader) -> Result<Self, ProtoError> {
        Ok(())
    }

    fn describe(out: &mut dyn Write) -> fmt::Result {
        out.write_str("()")
    }
}

impl Wire for bool {
    const MAX_WORDS: usize = 1;

    fn encode(&self, w: &mut Writer) {
        w.push(*self as usize);
    }

    fn decode(r: &mut Reader) -> Result<Self, ProtoError> {
        match r.word()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(ProtoError::Malformed),
        }
    }

    fn describe(out: &mut dyn Write) -> fmt::Result {
        out.write_str("bool")
    }
}

macro_rules! unsigned {
    ($($t:ident),+) => {$(
        impl Wire for $t {
            const MAX_WORDS: usize = 1;

            fn encode(&self, w: &mut Writer) {
                w.push(*self as usize);
            }

            fn decode(r: &mut Reader) -> Result<Self, ProtoError> {
                $t::try_from(r.word()?).map_err(|_| ProtoError::Malformed)
            }

            fn describe(out: &mut dyn Write) -> fmt::Result {
                out.write_str(stringify!($t))
            }
        }
    )+};
}

macro_rules! signed {
    ($($t:ident),+) => {$(
        impl Wire for $t {
            const MAX_WORDS: usize = 1;

            fn encode(&self, w: &mut Writer) {
                w.push(*self as isize as usize);
            }

            fn decode(r: &mut Reader) -> Result<Self, ProtoError> {
                $t::try_from(r.word()? as isize).map_err(|_| ProtoError::Malformed)
            }

            fn describe(out: &mut dyn Write) -> fmt::Result {
                out.write_str(stringify!($t))
            }
        }
    )+};
}

unsigned!(u8, u16, u32, u64, usize);
signed!(i8, i16, i32, i64, isize);

impl Wire for Cap {
    const MAX_WORDS: usize = 0;
    const CAPS: usize = 1;

    fn encode(&self, w: &mut Writer) {
        match *self {
            Cap::Slot(c) => w.push_cap(c),
            Cap::Badge(_) => w.fail(ProtoError::Unsendable),
        }
    }

    fn decode(r: &mut Reader) -> Result<Self, ProtoError> {
        r.take_cap()
    }

    fn describe(out: &mut dyn Write) -> fmt::Result {
        out.write_str("cap")
    }
}

impl<T: Wire> Wire for Option<T> {
    const MAX_WORDS: usize = 1 + T::MAX_WORDS;
    const CAPS: usize = T::CAPS;

    fn encode(&self, w: &mut Writer) {
        match self {
            None => w.push(0),
            Some(v) => {
                w.push(1);
                v.encode(w);
            }
        }
    }

    fn decode(r: &mut Reader) -> Result<Self, ProtoError> {
        match r.word()? {
            0 => Ok(None),
            1 => T::decode(r).map(Some),
            _ => Err(ProtoError::Malformed),
        }
    }

    fn describe(out: &mut dyn Write) -> fmt::Result {
        out.write_str("option<")?;
        T::describe(out)?;
        out.write_str(">")
    }

    fn structures(visit: &mut dyn FnMut(&'static Structure)) {
        T::structures(visit);
    }
}

impl<T: Wire + Default + Copy, const N: usize> Wire for [T; N] {
    const MAX_WORDS: usize = N * T::MAX_WORDS;
    const CAPS: usize = N * T::CAPS;

    fn encode(&self, w: &mut Writer) {
        self.iter().for_each(|v| v.encode(w));
    }

    fn decode(r: &mut Reader) -> Result<Self, ProtoError> {
        let mut out = [T::default(); N];
        for v in &mut out {
            *v = T::decode(r)?;
        }
        Ok(out)
    }

    fn describe(out: &mut dyn Write) -> fmt::Result {
        out.write_str("[")?;
        T::describe(out)?;
        write!(out, "; {N}]")
    }

    fn structures(visit: &mut dyn FnMut(&'static Structure)) {
        T::structures(visit);
    }
}

macro_rules! tuple {
    ($($t:ident $v:ident),+) => {
        impl<$($t: Wire),+> Wire for ($($t,)+) {
            const MAX_WORDS: usize = 0 $(+ $t::MAX_WORDS)+;
            const CAPS: usize = 0 $(+ $t::CAPS)+;

            fn encode(&self, w: &mut Writer) {
                let ($($v,)+) = self;
                $($v.encode(w);)+
            }

            fn decode(r: &mut Reader) -> Result<Self, ProtoError> {
                Ok(($($t::decode(r)?,)+))
            }

            fn describe(out: &mut dyn Write) -> fmt::Result {
                out.write_str("(")?;
                let mut first = true;
                $(
                    if !core::mem::take(&mut first) {
                        out.write_str(", ")?;
                    }
                    $t::describe(out)?;
                )+
                out.write_str(")")
            }

            fn structures(visit: &mut dyn FnMut(&'static Structure)) {
                $($t::structures(visit);)+
            }
        }
    };
}

tuple!(A a);
tuple!(A a, B b);
tuple!(A a, B b, C c);
tuple!(A a, B b, C c, D d);
tuple!(A a, B b, C c, D d, E e);
tuple!(A a, B b, C c, D d, E e, F f);
tuple!(A a, B b, C c, D d, E e, F f, G g);
tuple!(A a, B b, C c, D d, E e, F f, G g, H h);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Bytes<const N: usize> {
    len: usize,
    data: [u8; N],
}

impl<const N: usize> Bytes<N> {
    pub const fn new() -> Self {
        Self { len: 0, data: [0; N] }
    }

    pub fn from_slice(s: &[u8]) -> Option<Self> {
        let mut b = Self::new();
        b.data.get_mut(..s.len())?.copy_from_slice(s);
        b.len = s.len();
        Some(b)
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.data[..self.len]
    }
}

impl<const N: usize> Default for Bytes<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> fmt::Debug for Bytes<N> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.as_slice().fmt(f)
    }
}

impl<const N: usize> Wire for Bytes<N> {
    const MAX_WORDS: usize = 1 + words_for_bytes(N);

    fn encode(&self, w: &mut Writer) {
        w.push(self.len);
        for chunk in self.as_slice().chunks(WORD_BYTES) {
            let mut word = [0; WORD_BYTES];
            word[..chunk.len()].copy_from_slice(chunk);
            w.push(usize::from_le_bytes(word));
        }
    }

    fn decode(r: &mut Reader) -> Result<Self, ProtoError> {
        let len = r.word()?;
        if len > N {
            return Err(ProtoError::Malformed);
        }
        let mut b = Self::new();
        b.len = len;
        for chunk in b.data[..len].chunks_mut(WORD_BYTES) {
            let word = r.word()?.to_le_bytes();
            let (used, padding) = word.split_at(chunk.len());
            if padding.iter().any(|&p| p != 0) {
                return Err(ProtoError::Malformed);
            }
            chunk.copy_from_slice(used);
        }
        Ok(b)
    }

    fn describe(out: &mut dyn Write) -> fmt::Result {
        write!(out, "bytes<{N}>")
    }
}
