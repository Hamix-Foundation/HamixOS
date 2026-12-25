use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::{self, Write};

use crate::{
    FIRST_ORDINAL, HELLO, MAX_CAPS, PROTOCOL_ERROR_BASE, ProtoError, REPLY, RING_CLOSE, RING_OPEN, RING_PAGE,
    RING_SIGNAL,
};

pub type Shape = fn(&mut dyn Write) -> fmt::Result;
pub type Visit = fn(&mut dyn FnMut(&'static Structure));

pub struct Param {
    pub name: &'static str,
    pub shape: Shape,
}

pub struct Message {
    pub ordinal: usize,
    pub name: &'static str,
    pub params: &'static [Param],
    pub reply: Shape,
    pub structures: Visit,
}

pub struct Structure {
    pub name: &'static str,
    pub fields: &'static [Param],
}

impl Structure {
    pub fn describe(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "struct {} {{", self.name)?;
        for (i, f) in self.fields.iter().enumerate() {
            out.write_str(if i > 0 { ", " } else { " " })?;
            write!(out, "{}: ", f.name)?;
            (f.shape)(out)?;
        }
        out.write_str(" }")
    }
}

pub struct Protocol {
    pub name: &'static str,
    pub id: usize,
    pub major: usize,
    pub minor: usize,
    pub messages: &'static [Message],
    pub errors: &'static [(usize, &'static str)],
}

impl Protocol {
    pub fn structures(&self) -> Result<Vec<&'static Structure>, DuplicateStructure> {
        let mut found: Vec<&'static Structure> = Vec::new();
        let mut duplicate = None;
        for m in self.messages {
            (m.structures)(&mut |s| match found.iter().find(|f| f.name == s.name) {
                None => found.push(s),
                Some(f) if !same_definition(f, s) => duplicate = Some(DuplicateStructure(s.name)),
                Some(_) => {}
            });
        }
        match duplicate {
            Some(d) => Err(d),
            None => Ok(found),
        }
    }

    pub fn describe(&self, out: &mut dyn Write) -> fmt::Result {
        for s in self.structures().map_err(|_| fmt::Error)? {
            s.describe(out)?;
            out.write_str("\n")?;
        }
        for m in self.messages {
            write!(out, "message {} {}(", m.ordinal, m.name)?;
            for (i, p) in m.params.iter().enumerate() {
                if i > 0 {
                    out.write_str(", ")?;
                }
                write!(out, "{}: ", p.name)?;
                (p.shape)(out)?;
            }
            out.write_str(") -> ")?;
            (m.reply)(out)?;
            out.write_str("\n")?;
        }
        for (code, name) in self.errors {
            writeln!(out, "error {code} {name}")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DuplicateStructure(pub &'static str);

fn same_definition(a: &Structure, b: &Structure) -> bool {
    let (mut da, mut db) = (String::new(), String::new());
    a.describe(&mut da).is_ok() && b.describe(&mut db).is_ok() && da == db
}

pub const WIRE_VERSION: (usize, usize) = (2, 0);

pub fn describe_wire(out: &mut dyn Write) -> fmt::Result {
    writeln!(out, "label hello {HELLO}")?;
    writeln!(
        out,
        "hello request (id: usize, major: usize, minor: usize) -> (usize, usize, usize)"
    )?;
    writeln!(
        out,
        "label ring_open {RING_OPEN} (pages_log2: usize, slot_words: usize, notify: cap) -> (usize, usize, cap)"
    )?;
    writeln!(out, "label ring_page {RING_PAGE} (ring: usize, page: usize) -> cap")?;
    writeln!(out, "label ring_close {RING_CLOSE} (ring: usize) -> ()")?;
    writeln!(out, "label first_ordinal {FIRST_ORDINAL}")?;
    writeln!(out, "badge ring_signal {RING_SIGNAL:#x}")?;
    writeln!(out, "label reply {REPLY:#x}")?;
    writeln!(out, "status ok 0")?;
    writeln!(out, "status protocol_base {PROTOCOL_ERROR_BASE:#x}")?;
    for e in ProtoError::ALL {
        writeln!(out, "status {e:?} {:#x}", e.status())?;
    }
    writeln!(out, "id fnv1a64")?;
    writeln!(out, "encode integer one word, signed sign-extended, range checked")?;
    writeln!(out, "encode bool one word 0 or 1")?;
    writeln!(out, "encode option tag word 0 or 1, then the value")?;
    writeln!(out, "encode array and tuple elements in order")?;
    writeln!(out, "encode struct fields in declaration order")?;
    writeln!(
        out,
        "encode bytes length word, then little-endian words with zero padding"
    )?;
    writeln!(
        out,
        "encode cap transferred capabilities in field order, at most {MAX_CAPS} per message, received into consecutive slots"
    )?;
    crate::ring::describe_layout(out)
}

pub const fn protocol_id(name: &str) -> usize {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let bytes = name.as_bytes();
    let mut hash = OFFSET;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(PRIME);
        i += 1;
    }
    hash as usize
}
