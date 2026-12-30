use alloc::vec::Vec;

pub const MAX_DESCRIPTOR_BYTES: usize = 4096;
const MAX_FIELDS: usize = 64;
const MAX_USAGES: usize = 64;
const MAX_DEPTH: usize = 16;
const MAX_STACK: usize = 8;
const MAX_REPORT_BITS: u32 = 8192;
const MAX_REPORT_SIZE: u32 = 32;
const MAX_REPORT_COUNT: u32 = 1024;

const MAIN: u8 = 0;
const GLOBAL: u8 = 1;
const LOCAL: u8 = 2;
const LONG_ITEM: u8 = 0xfe;

const INPUT: u8 = 0x8;
const FEATURE: u8 = 0xb;
const COLLECTION: u8 = 0xa;
const END_COLLECTION: u8 = 0xc;

const USAGE_PAGE: u8 = 0x0;
const LOGICAL_MIN: u8 = 0x1;
const LOGICAL_MAX: u8 = 0x2;
const REPORT_SIZE: u8 = 0x7;
const REPORT_ID: u8 = 0x8;
const REPORT_COUNT: u8 = 0x9;
const PUSH: u8 = 0xa;
const POP: u8 = 0xb;

const USAGE: u8 = 0x0;
const USAGE_MIN: u8 = 0x1;
const USAGE_MAX: u8 = 0x2;

const APPLICATION: u32 = 1;

const CONSTANT: u32 = 1;
const VARIABLE: u32 = 2;
const RELATIVE: u32 = 4;

pub(crate) const PAGE_DESKTOP: u16 = 0x01;
pub(crate) const PAGE_KEYBOARD: u16 = 0x07;
pub(crate) const PAGE_BUTTON: u16 = 0x09;
pub(crate) const PAGE_CONSUMER: u16 = 0x0c;
pub(crate) const PAGE_DIGITIZER: u16 = 0x0d;
const USAGE_TOUCHPAD: u16 = 0x05;
const USAGE_FINGER: u16 = 0x22;
const USAGE_TIP: u16 = 0x42;
const USAGE_CONFIDENCE: u16 = 0x47;
const USAGE_CONTACT_ID: u16 = 0x51;
const USAGE_INPUT_MODE: u16 = 0x52;
const USAGE_CONTACT_COUNT: u16 = 0x54;
pub(crate) const USAGE_X: u16 = 0x30;
pub(crate) const USAGE_Y: u16 = 0x31;
pub(crate) const USAGE_WHEEL: u16 = 0x38;
pub(crate) const USAGE_PAN: u16 = 0x238;
pub(crate) const ERROR_ROLL_OVER: u16 = 0x01;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    TooLong,
    Truncated,
    Unbalanced,
    TooDeep,
    TooManyFields,
    ReportTooLarge,
    BadReportId,
    Useless,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    X,
    Y,
    Wheel,
    Pan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Tip,
    Confidence,
    Id,
    X,
    Y,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputMode {
    pub report_id: u8,
    pub offset: u32,
    pub bits: u32,
}

const TOUCHPAD_MODE: u64 = 3;

impl InputMode {
    pub const fn length(&self) -> u16 {
        let numbered = if self.report_id == 0 { 0 } else { 1 };
        numbered + self.bits.div_ceil(8) as u16
    }

    pub const fn payload(&self) -> u64 {
        match self.report_id {
            0 => TOUCHPAD_MODE << self.offset,
            id => id as u64 | TOUCHPAD_MODE << (8 + self.offset),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Finger { slot: u8, part: Part },
    ContactCount,
    PadButtons { first: u16 },
    KeyBits { first_usage: u16 },
    KeyArray { usage_min: u16, usage_max: u16 },
    Buttons { first: u16 },
    Axis { axis: Axis, relative: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Field {
    pub report_id: u8,
    pub offset: u32,
    pub size: u32,
    pub count: u32,
    pub logical_min: i32,
    pub logical_max: i32,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub(crate) fields: Vec<Field>,
    pub(crate) numbered: bool,
    pub(crate) input_mode: Option<InputMode>,
}

#[derive(Clone, Copy, Default)]
struct Globals {
    page: u16,
    logical_min: i32,
    logical_max: i32,
    size: u32,
    count: u32,
    report_id: u8,
}

#[derive(Default)]
struct Locals {
    usages: Vec<(u16, u16)>,
    minimum: Option<(u16, u16)>,
    maximum: Option<(u16, u16)>,
}

struct Parser {
    globals: Globals,
    stack: Vec<Globals>,
    locals: Locals,
    depth: usize,
    fields: Vec<Field>,
    offsets: [u32; 256],
    feature_offsets: [u32; 256],
    numbered: bool,
    is_touchpad: bool,
    fingers: u8,
    is_finger: bool,
    input_mode: Option<InputMode>,
}

fn unsigned(data: &[u8]) -> u32 {
    data.iter().rev().fold(0, |v, &b| v << 8 | u32::from(b))
}

fn signed(data: &[u8]) -> i32 {
    match data.len() {
        1 => i32::from(data[0] as i8),
        2 => i32::from(i16::from_le_bytes([data[0], data[1]])),
        4 => i32::from_le_bytes([data[0], data[1], data[2], data[3]]),
        _ => 0,
    }
}

fn usage_of(page: u16, data: &[u8]) -> (u16, u16) {
    let value = unsigned(data);
    match data.len() {
        4 => ((value >> 16) as u16, value as u16),
        _ => (page, value as u16),
    }
}

impl Parser {
    fn new() -> Self {
        Self {
            globals: Globals::default(),
            stack: Vec::new(),
            locals: Locals::default(),
            depth: 0,
            fields: Vec::new(),
            offsets: [0; 256],
            feature_offsets: [0; 256],
            numbered: false,
            is_touchpad: false,
            fingers: 0,
            is_finger: false,
            input_mode: None,
        }
    }

    fn global(&mut self, tag: u8, data: &[u8]) -> Result<(), ParseError> {
        let g = &mut self.globals;
        match tag {
            USAGE_PAGE => g.page = unsigned(data) as u16,
            LOGICAL_MIN => g.logical_min = signed(data),
            LOGICAL_MAX => g.logical_max = signed(data),
            REPORT_SIZE => g.size = unsigned(data),
            REPORT_COUNT => g.count = unsigned(data),
            REPORT_ID => {
                let id = unsigned(data);
                if id == 0 || id > 255 {
                    return Err(ParseError::BadReportId);
                }
                g.report_id = id as u8;
                self.numbered = true;
            }
            PUSH if self.stack.len() < MAX_STACK => self.stack.push(*g),
            PUSH => return Err(ParseError::TooDeep),
            POP => *g = self.stack.pop().ok_or(ParseError::Unbalanced)?,
            _ => {}
        }
        Ok(())
    }

    fn local(&mut self, tag: u8, data: &[u8]) {
        let usage = usage_of(self.globals.page, data);
        match tag {
            USAGE if self.locals.usages.len() < MAX_USAGES => self.locals.usages.push(usage),
            USAGE_MIN => self.locals.minimum = Some(usage),
            USAGE_MAX => self.locals.maximum = Some(usage),
            _ => {}
        }
    }

    fn logical_range(&self) -> (i32, i32) {
        let (min, max) = (self.globals.logical_min, self.globals.logical_max);
        match min >= 0 && max < min {
            true => (min, (max as u32 & self.size_mask()) as i32),
            false => (min, max),
        }
    }

    fn size_mask(&self) -> u32 {
        match self.globals.size {
            0 => 0,
            32.. => u32::MAX,
            s => (1 << s) - 1,
        }
    }

    fn usage_at(&self, index: u32) -> Option<(u16, u16)> {
        let listed = &self.locals.usages;
        if let Some(&u) = listed.get(index as usize) {
            return Some(u);
        }
        if let (Some(min), Some(max)) = (self.locals.minimum, self.locals.maximum) {
            let first = u32::from(min.1) + index - listed.len() as u32;
            return (first <= u32::from(max.1)).then_some((min.0, first as u16));
        }
        listed.last().copied()
    }

    fn push_field(&mut self, field: Field) -> Result<(), ParseError> {
        if self.fields.len() == MAX_FIELDS {
            return Err(ParseError::TooManyFields);
        }
        self.fields.push(field);
        Ok(())
    }

    fn variable(&mut self, offset: u32, relative: bool) -> Result<(), ParseError> {
        let (logical_min, logical_max) = self.logical_range();
        let g = self.globals;
        let mut index = 0;
        while index < g.count {
            let Some((page, usage)) = self.usage_at(index) else {
                break;
            };
            let base = Field {
                report_id: g.report_id,
                offset: offset + index * g.size,
                size: g.size,
                count: 1,
                logical_min,
                logical_max,
                kind: Kind::Buttons { first: 0 },
            };
            let run = |kind| (g.count - index, kind);
            let finger = |part| {
                let slot = self.fingers.saturating_sub(1);
                (1, Kind::Finger { slot, part })
            };
            let (count, kind) = match (page, usage) {
                (PAGE_DIGITIZER, USAGE_TIP) if self.is_finger => finger(Part::Tip),
                (PAGE_DIGITIZER, USAGE_CONFIDENCE) if self.is_finger => finger(Part::Confidence),
                (PAGE_DIGITIZER, USAGE_CONTACT_ID) if self.is_finger => finger(Part::Id),
                (PAGE_DESKTOP, USAGE_X) if self.is_finger => finger(Part::X),
                (PAGE_DESKTOP, USAGE_Y) if self.is_finger => finger(Part::Y),
                (PAGE_DIGITIZER, USAGE_CONTACT_COUNT) if self.is_touchpad => (1, Kind::ContactCount),
                (PAGE_BUTTON, 1..) if self.is_touchpad && g.size == 1 => run(Kind::PadButtons { first: usage }),
                (PAGE_KEYBOARD, _) if g.size == 1 => run(Kind::KeyBits { first_usage: usage }),
                (PAGE_BUTTON, 1..) if g.size == 1 => run(Kind::Buttons { first: usage }),
                (PAGE_DESKTOP, USAGE_X) => (
                    1,
                    Kind::Axis {
                        axis: Axis::X,
                        relative,
                    },
                ),
                (PAGE_DESKTOP, USAGE_Y) => (
                    1,
                    Kind::Axis {
                        axis: Axis::Y,
                        relative,
                    },
                ),
                (PAGE_DESKTOP, USAGE_WHEEL) => (
                    1,
                    Kind::Axis {
                        axis: Axis::Wheel,
                        relative,
                    },
                ),
                (PAGE_CONSUMER, USAGE_PAN) => (
                    1,
                    Kind::Axis {
                        axis: Axis::Pan,
                        relative,
                    },
                ),
                _ => {
                    index += 1;
                    continue;
                }
            };
            let count = match kind {
                Kind::KeyBits { .. } | Kind::Buttons { .. } | Kind::PadButtons { .. } => self.contiguous(index, count),
                _ => count,
            };
            self.push_field(Field { count, kind, ..base })?;
            index += count;
        }
        Ok(())
    }

    fn contiguous(&self, start: u32, limit: u32) -> u32 {
        let Some(first) = self.usage_at(start) else {
            return 1;
        };
        (1..limit)
            .take_while(|&i| self.usage_at(start + i) == Some((first.0, first.1.wrapping_add(i as u16))))
            .count() as u32
            + 1
    }

    fn array(&mut self, offset: u32) -> Result<(), ParseError> {
        let g = self.globals;
        let (logical_min, logical_max) = self.logical_range();
        let (Some(min), Some(max)) = (
            self.locals.minimum.or(self.locals.usages.first().copied()),
            self.locals.maximum.or(self.locals.usages.last().copied()),
        ) else {
            return Ok(());
        };
        if min.0 != PAGE_KEYBOARD || g.size == 0 || g.size > 16 {
            return Ok(());
        }
        self.push_field(Field {
            report_id: g.report_id,
            offset,
            size: g.size,
            count: g.count,
            logical_min,
            logical_max,
            kind: Kind::KeyArray {
                usage_min: min.1,
                usage_max: max.1,
            },
        })
    }

    fn input(&mut self, flags: u32) -> Result<(), ParseError> {
        let g = self.globals;
        if g.size > MAX_REPORT_SIZE || g.count > MAX_REPORT_COUNT {
            return Err(ParseError::ReportTooLarge);
        }
        let offset = self.offsets[usize::from(g.report_id)];
        let end = offset + g.size * g.count;
        if end > MAX_REPORT_BITS {
            return Err(ParseError::ReportTooLarge);
        }
        self.offsets[usize::from(g.report_id)] = end;
        match (flags & CONSTANT != 0, flags & VARIABLE != 0) {
            (true, _) => Ok(()),
            (false, true) => self.variable(offset, flags & RELATIVE != 0),
            (false, false) => self.array(offset),
        }
    }

    fn feature(&mut self) -> Result<(), ParseError> {
        let g = self.globals;
        if g.size > MAX_REPORT_SIZE || g.count > MAX_REPORT_COUNT {
            return Err(ParseError::ReportTooLarge);
        }
        let offset = self.feature_offsets[usize::from(g.report_id)];
        let end = offset + g.size * g.count;
        if end > MAX_REPORT_BITS {
            return Err(ParseError::ReportTooLarge);
        }
        self.feature_offsets[usize::from(g.report_id)] = end;
        let place = (0..g.count.min(MAX_USAGES as u32))
            .find(|&index| self.usage_at(index) == Some((PAGE_DIGITIZER, USAGE_INPUT_MODE)));
        if let Some(index) = place {
            self.input_mode = Some(InputMode {
                report_id: g.report_id,
                offset: offset + index * g.size,
                bits: end,
            });
        } else if let Some(mode) = self.input_mode.as_mut().filter(|m| m.report_id == g.report_id) {
            mode.bits = end;
        }
        Ok(())
    }

    fn collection(&mut self, kind: u32) {
        let usage = self.usage_at(0);
        if kind == APPLICATION {
            self.is_touchpad = usage == Some((PAGE_DIGITIZER, USAGE_TOUCHPAD));
            self.fingers = 0;
        }
        self.is_finger = self.is_touchpad && usage == Some((PAGE_DIGITIZER, USAGE_FINGER));
        self.fingers = self.fingers.saturating_add(self.is_finger.into());
    }

    fn main(&mut self, tag: u8, data: &[u8]) -> Result<(), ParseError> {
        match tag {
            INPUT => self.input(unsigned(data))?,
            FEATURE => self.feature()?,
            COLLECTION if self.depth < MAX_DEPTH => {
                self.depth += 1;
                self.collection(unsigned(data));
            }
            COLLECTION => return Err(ParseError::TooDeep),
            END_COLLECTION => {
                self.depth = self.depth.checked_sub(1).ok_or(ParseError::Unbalanced)?;
                self.is_finger = false;
            }
            _ => {}
        }
        self.locals = Locals::default();
        Ok(())
    }
}

pub fn parse(descriptor: &[u8]) -> Result<Layout, ParseError> {
    if descriptor.len() > MAX_DESCRIPTOR_BYTES {
        return Err(ParseError::TooLong);
    }
    let mut parser = Parser::new();
    let mut at = 0;
    while at < descriptor.len() {
        let prefix = descriptor[at];
        if prefix == LONG_ITEM {
            let size = usize::from(*descriptor.get(at + 1).ok_or(ParseError::Truncated)?);
            at += 3 + size;
            continue;
        }
        let size = match prefix & 3 {
            3 => 4,
            s => usize::from(s),
        };
        let data = descriptor.get(at + 1..at + 1 + size).ok_or(ParseError::Truncated)?;
        let (kind, tag) = ((prefix >> 2) & 3, prefix >> 4);
        match kind {
            MAIN => parser.main(tag, data)?,
            GLOBAL => parser.global(tag, data)?,
            LOCAL => parser.local(tag, data),
            _ => {}
        }
        at += 1 + size;
    }
    if parser.fields.is_empty() {
        return Err(ParseError::Useless);
    }
    Ok(Layout {
        fields: parser.fields,
        numbered: parser.numbered,
        input_mode: parser.input_mode,
    })
}

impl Layout {
    pub fn boot_keyboard() -> Self {
        Self {
            fields: alloc::vec![
                Field {
                    report_id: 0,
                    offset: 0,
                    size: 1,
                    count: 8,
                    logical_min: 0,
                    logical_max: 1,
                    kind: Kind::KeyBits { first_usage: 0xe0 },
                },
                Field {
                    report_id: 0,
                    offset: 16,
                    size: 8,
                    count: 6,
                    logical_min: 0,
                    logical_max: 255,
                    kind: Kind::KeyArray {
                        usage_min: 0,
                        usage_max: 255,
                    },
                },
            ],
            numbered: false,
            input_mode: None,
        }
    }

    pub fn boot_mouse() -> Self {
        let axis = |offset, axis| Field {
            report_id: 0,
            offset,
            size: 8,
            count: 1,
            logical_min: -127,
            logical_max: 127,
            kind: Kind::Axis { axis, relative: true },
        };
        Self {
            fields: alloc::vec![
                Field {
                    report_id: 0,
                    offset: 0,
                    size: 1,
                    count: 3,
                    logical_min: 0,
                    logical_max: 1,
                    kind: Kind::Buttons { first: 1 },
                },
                axis(8, Axis::X),
                axis(16, Axis::Y),
                axis(24, Axis::Wheel),
            ],
            numbered: false,
            input_mode: None,
        }
    }

    pub fn has_keys(&self) -> bool {
        self.fields
            .iter()
            .any(|f| matches!(f.kind, Kind::KeyBits { .. } | Kind::KeyArray { .. }))
    }

    pub fn has_pointer(&self) -> bool {
        self.fields
            .iter()
            .any(|f| matches!(f.kind, Kind::Buttons { .. } | Kind::Axis { .. }))
    }

    pub fn touch_range(&self) -> Option<(i32, i32)> {
        self.fields.iter().find_map(|f| match f.kind {
            Kind::Finger { part: Part::X, .. } => Some((f.logical_min, f.logical_max)),
            _ => None,
        })
    }

    pub const fn input_mode(&self) -> Option<InputMode> {
        self.input_mode
    }

    pub fn is_absolute(&self) -> bool {
        self.fields.iter().any(|f| {
            matches!(
                f.kind,
                Kind::Axis {
                    axis: Axis::X,
                    relative: false
                }
            )
        })
    }
}
