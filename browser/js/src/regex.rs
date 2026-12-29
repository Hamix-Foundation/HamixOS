use std::rc::Rc;

use crate::value::{Str, Units};

const MAX_PROGRAM: usize = 1 << 17;
const MAX_STEPS: u64 = 20_000_000;
const MAX_BACKTRACK: usize = 1 << 21;
const MAX_DEPTH: u32 = 400;
const UNSET: usize = usize::MAX;
const NO_LIMIT: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
    pub sticky: bool,
    pub indices: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Property {
    Letter,
    Upper,
    Lower,
    Number,
    Punctuation,
    Symbol,
    Space,
    Mark,
    Control,
    Emoji,
    Name,
    Range(&'static [(u32, u32)]),
    Any,
}

#[derive(Clone, Debug)]
enum Item {
    Range(u32, u32),
    Digit(bool),
    Word(bool),
    Space(bool),
    Property(Property, bool),
}

#[derive(Clone, Debug)]
struct Class {
    items: Vec<Item>,
    negated: bool,
    ascii: [u64; 2],
}

#[derive(Clone, Debug)]
enum One {
    Char(u32),
    Any,
    Class(Rc<Class>),
}

enum Node {
    Empty,
    One(One),
    Sequence(Vec<Node>),
    Either(Vec<Node>),
    Group(Box<Node>, u32),
    Repeat {
        inner: Box<Node>,
        least: u32,
        most: u32,
        greedy: bool,
        groups: (u32, u32),
    },
    Start,
    End,
    Boundary(bool),
    Back(u32),
    NamedBack(Rc<str>),
    Look {
        inner: Box<Node>,
        behind: bool,
        negated: bool,
    },
}

#[derive(Clone, Debug)]
enum Op {
    One(One, bool),
    Run {
        one: One,
        least: u32,
        most: u32,
        greedy: bool,
        behind: bool,
    },
    Split(u32, u32),
    Jump(u32),
    Save(u32),
    Reset(u32, u32),
    Mark(u32),
    Moved(u32),
    Start,
    End,
    Boundary(bool),
    Back(u32, bool),
    Look {
        negated: bool,
        next: u32,
    },
    Match,
}

pub struct Regex {
    pub source: Str,
    pub flags: Flags,
    pub flag_text: Str,
    pub names: Vec<(Rc<str>, u32)>,
    pub groups: u32,
    slots: usize,
    program: Vec<Op>,
    openers: Option<Openers>,
}

#[derive(Clone, Copy, Default)]
struct Openers([u64; 2]);

impl Openers {
    fn rules_out(&self, unit: u32) -> bool {
        unit < 128 && self.0[unit as usize / 64] & 1 << (unit % 64) == 0
    }

    fn admit(&mut self, one: &One, flags: Flags) {
        for unit in (0..128).filter(|unit| one.fits(*unit, flags)) {
            self.0[unit as usize / 64] |= 1 << (unit % 64);
        }
    }

    fn of(program: &[Op], flags: Flags) -> Option<Self> {
        let mut openers = Self::default();
        let mut seen = vec![false; program.len()];
        let mut pending = vec![0];
        while let Some(pc) = pending.pop() {
            if std::mem::replace(&mut seen[pc as usize], true) {
                continue;
            }
            match &program[pc as usize] {
                Op::One(one, false) => openers.admit(one, flags),
                Op::Run {
                    one,
                    least,
                    behind: false,
                    ..
                } => {
                    openers.admit(one, flags);
                    if *least == 0 {
                        pending.push(pc + 1);
                    }
                }
                Op::Split(first, second) => pending.extend([*first, *second]),
                Op::Jump(to) => pending.push(*to),
                Op::Look { next, .. } => pending.push(*next),
                Op::Save(_) | Op::Mark(_) | Op::Reset(..) | Op::Moved(_) | Op::Start | Op::Boundary(_) => {
                    pending.push(pc + 1);
                }
                _ => return None,
            }
        }
        Some(openers)
    }
}

impl One {
    fn fits(&self, code: u32, flags: Flags) -> bool {
        match self {
            Self::Char(wanted) => code == *wanted || flags.ignore_case && fold(code) == fold(*wanted),
            Self::Any => flags.dot_all || !is_line_end(code),
            Self::Class(class) => class.has(code, flags.ignore_case),
        }
    }
}

pub type Captures = Vec<Option<(usize, usize)>>;

trait Text {
    fn unit(&self, at: usize) -> u32;
    fn count(&self) -> usize;
}

impl Text for [u8] {
    fn unit(&self, at: usize) -> u32 {
        u32::from(self[at])
    }

    fn count(&self) -> usize {
        self.len()
    }
}

impl Text for [u16] {
    fn unit(&self, at: usize) -> u32 {
        u32::from(self[at])
    }

    fn count(&self) -> usize {
        self.len()
    }
}

const LATIN: &[(u32, u32)] = &[
    (0x41, 0x5a),
    (0x61, 0x7a),
    (0xaa, 0xaa),
    (0xba, 0xba),
    (0xc0, 0xd6),
    (0xd8, 0xf6),
    (0xf8, 0x2b8),
    (0x1e00, 0x1eff),
];
const CYRILLIC: &[(u32, u32)] = &[(0x400, 0x52f), (0x1c80, 0x1c88), (0x2de0, 0x2dff), (0xa640, 0xa69f)];
const GREEK: &[(u32, u32)] = &[(0x370, 0x3ff), (0x1f00, 0x1fff)];
const HAN: &[(u32, u32)] = &[
    (0x2e80, 0x2fd5),
    (0x3005, 0x3007),
    (0x3400, 0x4dbf),
    (0x4e00, 0x9fff),
    (0xf900, 0xfaff),
    (0x20000, 0x323af),
];
const HIRAGANA: &[(u32, u32)] = &[(0x3041, 0x309f)];
const KATAKANA: &[(u32, u32)] = &[(0x30a1, 0x30ff), (0x31f0, 0x31ff), (0xff66, 0xff9d)];
const HANGUL: &[(u32, u32)] = &[(0x1100, 0x11ff), (0x3130, 0x318f), (0xac00, 0xd7a3)];
const ARABIC: &[(u32, u32)] = &[
    (0x600, 0x6ff),
    (0x750, 0x77f),
    (0x8a0, 0x8ff),
    (0xfb50, 0xfdff),
    (0xfe70, 0xfeff),
];
const HEBREW: &[(u32, u32)] = &[(0x591, 0x5f4), (0xfb1d, 0xfb4f)];
const DEVANAGARI: &[(u32, u32)] = &[(0x900, 0x97f), (0xa8e0, 0xa8ff)];
const THAI: &[(u32, u32)] = &[(0xe01, 0xe5b)];
const ASCII: &[(u32, u32)] = &[(0, 0x7f)];
const EMOJI_PARTS: &[(u32, u32)] = &[
    (0x23, 0x23),
    (0x2a, 0x2a),
    (0x30, 0x39),
    (0x200d, 0x200d),
    (0x20e3, 0x20e3),
    (0xfe0f, 0xfe0f),
    (0x1f1e6, 0x1f1ff),
    (0x1f3fb, 0x1f3ff),
];
const EMOJI: &[(u32, u32)] = &[
    (0x203c, 0x203c),
    (0x2049, 0x2049),
    (0x2122, 0x2122),
    (0x2139, 0x2139),
    (0x2194, 0x21aa),
    (0x231a, 0x23ff),
    (0x25aa, 0x25fe),
    (0x2600, 0x27bf),
    (0x2934, 0x2935),
    (0x2b05, 0x2b55),
    (0x1f000, 0x1faff),
];
const MARKS: &[(u32, u32)] = &[
    (0x300, 0x36f),
    (0x483, 0x489),
    (0x591, 0x5bd),
    (0x610, 0x61a),
    (0x64b, 0x65f),
    (0x900, 0x903),
    (0x93a, 0x94f),
    (0x1ab0, 0x1aff),
    (0x1dc0, 0x1dff),
    (0x20d0, 0x20ff),
    (0xfe00, 0xfe0f),
    (0xfe20, 0xfe2f),
];
const PUNCTUATION: &[(u32, u32)] = &[
    (0x21, 0x23),
    (0x25, 0x2a),
    (0x2c, 0x2f),
    (0x3a, 0x3b),
    (0x3f, 0x40),
    (0x5b, 0x5d),
    (0x5f, 0x5f),
    (0x7b, 0x7b),
    (0x7d, 0x7d),
    (0xa1, 0xa1),
    (0xa7, 0xa7),
    (0xab, 0xab),
    (0xb6, 0xb7),
    (0xbb, 0xbb),
    (0xbf, 0xbf),
    (0x2010, 0x2027),
    (0x2030, 0x205e),
    (0x3001, 0x3003),
    (0x3008, 0x3011),
    (0xff01, 0xff0f),
];
const SYMBOLS: &[(u32, u32)] = &[
    (0x24, 0x24),
    (0x2b, 0x2b),
    (0x3c, 0x3e),
    (0x5e, 0x5e),
    (0x60, 0x60),
    (0x7c, 0x7c),
    (0x7e, 0x7e),
    (0xa2, 0xa6),
    (0xa8, 0xa9),
    (0xac, 0xac),
    (0xae, 0xb1),
    (0xb4, 0xb4),
    (0xb8, 0xb8),
    (0xd7, 0xd7),
    (0xf7, 0xf7),
    (0x20a0, 0x20bf),
    (0x2100, 0x214f),
    (0x2190, 0x23ff),
    (0x2500, 0x27bf),
    (0x1f000, 0x1faff),
];

const SENTENCE_ENDS: &[(u32, u32)] = &[
    (0x21, 0x21),
    (0x2e, 0x2e),
    (0x3f, 0x3f),
    (0x589, 0x589),
    (0x61d, 0x61f),
    (0x6d4, 0x6d4),
    (0x700, 0x702),
    (0x964, 0x965),
    (0x104a, 0x104b),
    (0x1362, 0x1362),
    (0x1367, 0x1368),
    (0x17d4, 0x17d5),
    (0x1803, 0x1803),
    (0x1809, 0x1809),
    (0x2024, 0x2024),
    (0x203c, 0x203d),
    (0x2047, 0x2049),
    (0x2e2e, 0x2e2e),
    (0x3002, 0x3002),
    (0xfe52, 0xfe52),
    (0xfe56, 0xfe57),
    (0xff01, 0xff01),
    (0xff0e, 0xff0e),
    (0xff1f, 0xff1f),
    (0xff61, 0xff61),
];
const PHRASE_ENDS: &[(u32, u32)] = &[
    (0x21, 0x21),
    (0x2c, 0x2c),
    (0x2e, 0x2e),
    (0x3a, 0x3b),
    (0x3f, 0x3f),
    (0x37e, 0x37e),
    (0x387, 0x387),
    (0x589, 0x589),
    (0x5c3, 0x5c3),
    (0x60c, 0x60c),
    (0x61b, 0x61f),
    (0x6d4, 0x6d4),
    (0x700, 0x70a),
    (0x964, 0x965),
    (0xe5a, 0xe5b),
    (0x104a, 0x104b),
    (0x1361, 0x1368),
    (0x17d4, 0x17d6),
    (0x2024, 0x2024),
    (0x203c, 0x203d),
    (0x2047, 0x2049),
    (0x3001, 0x3002),
    (0xfe50, 0xfe57),
    (0xff01, 0xff01),
    (0xff0c, 0xff0c),
    (0xff0e, 0xff0e),
    (0xff1a, 0xff1b),
    (0xff1f, 0xff1f),
    (0xff61, 0xff64),
];
const QUOTES: &[(u32, u32)] = &[
    (0x22, 0x22),
    (0x27, 0x27),
    (0xab, 0xab),
    (0xbb, 0xbb),
    (0x2018, 0x201f),
    (0x2039, 0x203a),
    (0x300c, 0x300f),
    (0x301d, 0x301f),
    (0xff02, 0xff02),
    (0xff07, 0xff07),
];

fn within(table: &[(u32, u32)], code: u32) -> bool {
    table.iter().any(|(a, b)| (*a..=*b).contains(&code))
}

fn property_named(name: &str) -> Option<Property> {
    let (key, value) = name.split_once('=').unwrap_or(("", name));
    if matches!(key, "Script" | "sc" | "Script_Extensions" | "scx") {
        return Some(Property::Range(match value {
            "Latin" | "Latn" => LATIN,
            "Cyrillic" | "Cyrl" => CYRILLIC,
            "Greek" | "Grek" => GREEK,
            "Han" | "Hani" => HAN,
            "Hiragana" | "Hira" => HIRAGANA,
            "Katakana" | "Kana" => KATAKANA,
            "Hangul" | "Hang" => HANGUL,
            "Arabic" | "Arab" => ARABIC,
            "Hebrew" | "Hebr" => HEBREW,
            "Devanagari" | "Deva" => DEVANAGARI,
            "Thai" => THAI,
            "Syriac" | "Syrc" => &[(0x700, 0x74f), (0x860, 0x86f)],
            "Thaana" | "Thaa" => &[(0x780, 0x7b1)],
            "Mandaic" | "Mand" => &[(0x840, 0x85e)],
            "Armenian" | "Armn" => &[(0x531, 0x58f), (0xfb13, 0xfb17)],
            "Georgian" | "Geor" => &[(0x10a0, 0x10ff), (0x1c90, 0x1cbf), (0x2d00, 0x2d2d)],
            "Bengali" | "Beng" => &[(0x980, 0x9fe)],
            "Tamil" | "Taml" => &[(0xb82, 0xbfa)],
            "Telugu" | "Telu" => &[(0xc00, 0xc7f)],
            "Khmer" | "Khmr" => &[(0x1780, 0x17f9), (0x19e0, 0x19ff)],
            "Lao" | "Laoo" => &[(0xe81, 0xedf)],
            "Myanmar" | "Mymr" => &[(0x1000, 0x109f)],
            "Ethiopic" | "Ethi" => &[(0x1200, 0x139f), (0x2d80, 0x2dde)],
            "Bopomofo" | "Bopo" => &[(0x2ea, 0x2eb), (0x3105, 0x312f), (0x31a0, 0x31bf)],
            _ => return None,
        }));
    }
    Some(match value {
        "L" | "Letter" | "Alphabetic" | "Alpha" | "ID_Start" | "IDS" | "XID_Start" | "XIDS" | "Lo" | "Other_Letter"
        | "Lm" | "Modifier_Letter" | "Cased" | "LC" | "Cased_Letter" => Property::Letter,
        "Lu" | "Uppercase_Letter" | "Lt" | "Titlecase_Letter" | "Uppercase" => Property::Upper,
        "Ll" | "Lowercase_Letter" | "Lowercase" => Property::Lower,
        "N" | "Number" | "Nd" | "Decimal_Number" | "Nl" | "Letter_Number" | "No" | "Other_Number" | "digit" => {
            Property::Number
        }
        "P"
        | "Punctuation"
        | "punct"
        | "Pd"
        | "Ps"
        | "Pe"
        | "Po"
        | "Pi"
        | "Pf"
        | "Pc"
        | "Connector_Punctuation"
        | "Dash_Punctuation"
        | "Dash"
        | "Open_Punctuation"
        | "Close_Punctuation"
        | "Initial_Punctuation"
        | "Final_Punctuation"
        | "Other_Punctuation" => Property::Punctuation,
        "S" | "Symbol" | "Sm" | "Math_Symbol" | "Math" | "Sc" | "Currency_Symbol" | "So" | "Other_Symbol" | "Sk"
        | "Modifier_Symbol" => Property::Symbol,
        "Z"
        | "Separator"
        | "Zs"
        | "Space_Separator"
        | "Zl"
        | "Zp"
        | "White_Space"
        | "space"
        | "Line_Separator"
        | "Paragraph_Separator" => Property::Space,
        "M" | "Mark" | "Mn" | "Nonspacing_Mark" | "Mc" | "Spacing_Mark" | "Me" | "Enclosing_Mark"
        | "Combining_Mark" => Property::Mark,
        "C" | "Other" | "Cc" | "Control" | "Cf" | "Format" | "Default_Ignorable_Code_Point" | "DI" | "cntrl" => {
            Property::Control
        }
        "Emoji" | "Emoji_Presentation" | "Extended_Pictographic" | "RGI_Emoji" => Property::Emoji,
        "ID_Continue" | "IDC" | "XID_Continue" | "XIDC" => Property::Name,
        "Emoji_Modifier" => Property::Range(&[(0x1f3fb, 0x1f3ff)]),
        "Emoji_Modifier_Base" => Property::Emoji,
        "Emoji_Component" => Property::Range(EMOJI_PARTS),
        "Regional_Indicator" | "RI" => Property::Range(&[(0x1f1e6, 0x1f1ff)]),
        "Variation_Selector" | "VS" => Property::Range(&[(0x180b, 0x180d), (0xfe00, 0xfe0f)]),
        "Cs" | "Surrogate" => Property::Range(&[(0xd800, 0xdfff)]),
        "Co" | "Private_Use" => Property::Range(&[(0xe000, 0xf8ff), (0xf0000, 0x0010_ffff)]),
        "ASCII_Hex_Digit" | "AHex" | "Hex_Digit" => Property::Range(&[(0x30, 0x39), (0x41, 0x46), (0x61, 0x66)]),
        "ASCII" => Property::Range(ASCII),
        "Any" | "Assigned" => Property::Any,
        "Sentence_Terminal" | "STerm" => Property::Range(SENTENCE_ENDS),
        "Terminal_Punctuation" | "Term" => Property::Range(PHRASE_ENDS),
        "Quotation_Mark" | "QMark" => Property::Range(QUOTES),
        "Ideographic" | "Ideo" | "Unified_Ideograph" | "UIdeo" => Property::Range(HAN),
        "Diacritic" | "Dia" | "Extender" | "Ext" | "Grapheme_Extend" | "Gr_Ext" => Property::Mark,
        "Case_Ignorable" | "CI" => Property::Mark,
        "Join_Control" | "Join_C" => Property::Range(&[(0x200c, 0x200d)]),
        "Pattern_White_Space" | "Pat_WS" => Property::Range(&[
            (0x9, 0xd),
            (0x20, 0x20),
            (0x85, 0x85),
            (0x200e, 0x200f),
            (0x2028, 0x2029),
        ]),
        "Pattern_Syntax" | "Pat_Syn" => Property::Punctuation,
        "Changes_When_Lowercased" | "CWL" => Property::Upper,
        "Changes_When_Uppercased" | "CWU" | "Changes_When_Titlecased" | "CWT" => Property::Lower,
        "Noncharacter_Code_Point" | "NChar" | "Cn" | "Unassigned" => {
            Property::Range(&[(0xfdd0, 0xfdef), (0xfffe, 0xffff)])
        }
        _ => return None,
    })
}

fn has_property(property: Property, code: u32) -> bool {
    let is = |test: fn(char) -> bool| char::from_u32(code).is_some_and(test);
    match property {
        Property::Letter => is(char::is_alphabetic),
        Property::Upper => is(char::is_uppercase),
        Property::Lower => is(char::is_lowercase),
        Property::Number => is(char::is_numeric),
        Property::Punctuation => within(PUNCTUATION, code),
        Property::Symbol => within(SYMBOLS, code),
        Property::Space => is_space(code),
        Property::Mark => within(MARKS, code),
        Property::Control => is(char::is_control) || matches!(code, 0xad | 0x200b..=0x200f | 0x202a..=0x202e | 0xfeff),
        Property::Emoji => within(EMOJI, code),
        Property::Name => is(char::is_alphanumeric) || code == 0x5f || within(MARKS, code),
        Property::Range(table) => within(table, code),
        Property::Any => true,
    }
}

const fn is_word(code: u32) -> bool {
    matches!(code, 0x30..=0x39 | 0x41..=0x5a | 0x5f | 0x61..=0x7a)
}

fn is_space(code: u32) -> bool {
    matches!(code, 9..=13 | 32 | 0xa0 | 0xfeff)
        || code > 0x1000 && char::from_u32(code).is_some_and(char::is_whitespace)
}

const fn is_line_end(code: u32) -> bool {
    matches!(code, 10 | 13 | 0x2028 | 0x2029)
}

fn fold(code: u32) -> u32 {
    if code < 128 {
        return if matches!(code, 0x61..=0x7a) { code - 32 } else { code };
    }
    let Some(c) = char::from_u32(code) else {
        return code;
    };
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) if u as u32 >= 128 => u as u32,
        _ => code,
    }
}

fn unfold(code: u32) -> u32 {
    let lower = char::from_u32(code).map(char::to_lowercase);
    lower
        .filter(|l| l.len() == 1)
        .and_then(|mut l| l.next())
        .map_or(code, |c| c as u32)
}

impl Class {
    fn new(items: Vec<Item>, negated: bool, ignore_case: bool) -> Self {
        let mut class = Self {
            items,
            negated,
            ascii: [0; 2],
        };
        for code in 0..128u32 {
            if class.slow(code, ignore_case) {
                class.ascii[code as usize / 64] |= 1 << (code % 64);
            }
        }
        class
    }

    fn holds(&self, code: u32) -> bool {
        self.items.iter().any(|item| match item {
            Item::Range(a, b) => (*a..=*b).contains(&code),
            Item::Digit(yes) => (0x30..=0x39).contains(&code) == *yes,
            Item::Word(yes) => is_word(code) == *yes,
            Item::Space(yes) => is_space(code) == *yes,
            Item::Property(property, yes) => has_property(*property, code) == *yes,
        })
    }

    fn slow(&self, code: u32, ignore_case: bool) -> bool {
        let found = self.holds(code) || ignore_case && (self.holds(fold(code)) || self.holds(unfold(code)));
        found != self.negated
    }

    fn has(&self, code: u32, ignore_case: bool) -> bool {
        match code < 128 {
            true => self.ascii[code as usize / 64] >> (code % 64) & 1 == 1,
            false => self.slow(code, ignore_case),
        }
    }
}

struct Parser<'a> {
    text: &'a [u16],
    at: usize,
    flags: Flags,
    groups: u32,
    names: Vec<(Rc<str>, u32)>,
    depth: u32,
    has_names: bool,
}

type Parsed<T> = Result<T, String>;

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.text
            .get(self.at)
            .map(|u| char::from_u32(u32::from(*u)).unwrap_or('\u{fffd}'))
    }

    fn looking(&self, text: &str) -> bool {
        text.bytes()
            .enumerate()
            .all(|(i, b)| self.text.get(self.at + i) == Some(&u16::from(b)))
    }

    fn eat(&mut self, text: &str) -> bool {
        let found = self.looking(text);
        if found {
            self.at += text.len();
        }
        found
    }

    fn code(&mut self) -> Parsed<u32> {
        let unit = *self.text.get(self.at).ok_or("Unexpected end of a regular expression")?;
        self.at += 1;
        if self.flags.unicode
            && (0xd800..0xdc00).contains(&unit)
            && let Some(low) = self.text.get(self.at).filter(|l| (0xdc00..0xe000).contains(*l))
        {
            self.at += 1;
            return Ok(0x10000 + ((u32::from(unit) - 0xd800) << 10) + (u32::from(*low) - 0xdc00));
        }
        Ok(u32::from(unit))
    }

    fn either(&mut self) -> Parsed<Node> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("Regular expression too large".into());
        }
        let mut all = vec![self.sequence()?];
        while self.eat("|") {
            all.push(self.sequence()?);
        }
        self.depth -= 1;
        Ok(if all.len() == 1 {
            all.remove(0)
        } else {
            Node::Either(all)
        })
    }

    fn sequence(&mut self) -> Parsed<Node> {
        let mut all = Vec::new();
        while let Some(c) = self.peek() {
            if matches!(c, '|' | ')') {
                break;
            }
            let first = self.groups;
            let atom = self.atom()?;
            all.push(self.quantified(atom, first)?);
        }
        Ok(match all.len() {
            0 => Node::Empty,
            1 => all.remove(0),
            _ => Node::Sequence(all),
        })
    }

    fn count(&mut self) -> Option<u32> {
        let from = self.at;
        let mut value = 0u32;
        while let Some(digit) = self.peek().and_then(|c| c.to_digit(10)) {
            value = value.saturating_mul(10).saturating_add(digit);
            self.at += 1;
        }
        (self.at > from).then_some(value)
    }

    fn braces(&mut self) -> Option<(u32, u32)> {
        let from = self.at;
        self.at += 1;
        let least = self.count();
        let range = least.and_then(|least| {
            if self.eat("}") {
                return Some((least, least));
            }
            if !self.eat(",") {
                return None;
            }
            let most = if self.looking("}") { NO_LIMIT } else { self.count()? };
            self.eat("}").then_some((least, most))
        });
        if range.is_none() {
            self.at = from;
        }
        range
    }

    fn quantified(&mut self, atom: Node, first: u32) -> Parsed<Node> {
        let range = match self.peek() {
            Some('*') => Some((0, NO_LIMIT)),
            Some('+') => Some((1, NO_LIMIT)),
            Some('?') => Some((0, 1)),
            Some('{') => match self.braces() {
                Some(range) => {
                    self.at -= 1;
                    Some(range)
                }
                None => return Ok(atom),
            },
            _ => None,
        };
        let Some((least, most)) = range else {
            return Ok(atom);
        };
        self.at += 1;
        if matches!(atom, Node::Start | Node::End | Node::Boundary(_)) || least > most {
            return Err("Nothing to repeat".into());
        }
        Ok(Node::Repeat {
            inner: Box::new(atom),
            least,
            most,
            greedy: !self.eat("?"),
            groups: (first, self.groups),
        })
    }

    fn name(&mut self) -> Parsed<Rc<str>> {
        let from = self.at;
        while self.peek().is_some_and(|c| c != '>') {
            self.at += 1;
        }
        let name = String::from_utf16_lossy(&self.text[from..self.at]);
        if name.is_empty() || !self.eat(">") {
            return Err("Invalid capture group name".into());
        }
        Ok(name.into())
    }

    fn group(&mut self) -> Parsed<Node> {
        let look = |behind, negated| {
            move |inner| Node::Look {
                inner: Box::new(inner),
                behind,
                negated,
            }
        };
        let wrap: Box<dyn Fn(Node) -> Node> = if self.eat("?:") {
            Box::new(|inner| Node::Sequence(vec![inner]))
        } else if self.eat("?=") {
            Box::new(look(false, false))
        } else if self.eat("?!") {
            Box::new(look(false, true))
        } else if self.eat("?<=") {
            Box::new(look(true, false))
        } else if self.eat("?<!") {
            Box::new(look(true, true))
        } else {
            self.groups += 1;
            let index = self.groups;
            if self.eat("?<") {
                let name = self.name()?;
                self.names.push((name, index));
            } else if self.looking("?") {
                return Err("Invalid group".into());
            }
            Box::new(move |inner| Node::Group(Box::new(inner), index))
        };
        let inner = self.either()?;
        if !self.eat(")") {
            return Err("Unterminated group".into());
        }
        Ok(wrap(inner))
    }

    fn atom(&mut self) -> Parsed<Node> {
        let code = self.code()?;
        Ok(match char::from_u32(code) {
            Some('^') => Node::Start,
            Some('$') => Node::End,
            Some('.') => Node::One(One::Any),
            Some('(') => self.group()?,
            Some('[') => Node::One(One::Class(Rc::new(self.class()?))),
            Some('*' | '+' | '?') => return Err("Nothing to repeat".into()),
            Some('\\') => self.escape()?,
            _ => Node::One(One::Char(code)),
        })
    }

    fn escape(&mut self) -> Parsed<Node> {
        match self.peek() {
            Some('b') => {
                self.at += 1;
                return Ok(Node::Boundary(true));
            }
            Some('B') => {
                self.at += 1;
                return Ok(Node::Boundary(false));
            }
            Some('k') if self.has_names || self.flags.unicode => {
                self.at += 1;
                if !self.eat("<") {
                    return Err("Invalid named reference".into());
                }
                return Ok(Node::NamedBack(self.name()?));
            }
            Some('1'..='9') => {
                let from = self.at;
                let group = self.count().unwrap_or(0);
                if group <= self.total_groups() {
                    return Ok(Node::Back(group));
                }
                self.at = from;
            }
            _ => {}
        }
        Ok(match self.class_escape()? {
            Item::Range(a, b) if a == b => Node::One(One::Char(a)),
            item => Node::One(One::Class(Rc::new(Class::new(
                vec![item],
                false,
                self.flags.ignore_case,
            )))),
        })
    }

    fn total_groups(&self) -> u32 {
        let mut total = 0;
        let mut in_class = false;
        let mut at = 0;
        while at < self.text.len() {
            match u8::try_from(self.text[at]) {
                Ok(b'\\') => at += 1,
                Ok(b'[') => in_class = true,
                Ok(b']') => in_class = false,
                Ok(b'(') if !in_class => {
                    let next = |i: usize| self.text.get(at + i).copied().unwrap_or(0);
                    let is_named = next(1) == 63 && next(2) == 60 && next(3) != 61 && next(3) != 33;
                    total += u32::from(next(1) != 63 || is_named);
                }
                _ => {}
            }
            at += 1;
        }
        total
    }

    fn hex(&mut self, digits: usize) -> Option<u32> {
        let mut value = 0;
        for i in 0..digits {
            let unit = *self.text.get(self.at + i)?;
            value = value * 16 + char::from_u32(u32::from(unit))?.to_digit(16)?;
        }
        self.at += digits;
        Some(value)
    }

    fn unicode_escape(&mut self) -> Parsed<Option<u32>> {
        if self.flags.unicode && self.eat("{") {
            let mut value = 0u32;
            while let Some(digit) = self.peek().and_then(|c| c.to_digit(16)) {
                value = value.saturating_mul(16).saturating_add(digit);
                self.at += 1;
            }
            return match self.eat("}") && value <= 0x10_ffff {
                true => Ok(Some(value)),
                false => Err("Invalid Unicode escape".into()),
            };
        }
        let Some(high) = self.hex(4) else {
            return Ok(None);
        };
        if self.flags.unicode && (0xd800..0xdc00).contains(&high) && self.looking("\\u") {
            let from = self.at;
            self.at += 2;
            if let Some(low) = self.hex(4).filter(|l| (0xdc00..0xe000).contains(l)) {
                return Ok(Some(0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00)));
            }
            self.at = from;
        }
        Ok(Some(high))
    }

    fn property(&mut self, yes: bool) -> Parsed<Item> {
        let from = self.at + 1;
        if !self.eat("{") {
            return Err("Invalid property name".into());
        }
        while self.peek().is_some_and(|c| c != '}') {
            self.at += 1;
        }
        let name = String::from_utf16_lossy(&self.text[from..self.at]);
        self.at += 1;
        let property = property_named(&name).ok_or_else(|| format!("Invalid property name {name}"))?;
        Ok(Item::Property(property, yes))
    }

    fn class_escape(&mut self) -> Parsed<Item> {
        let code = self.code().map_err(|_| "\\ at end of pattern")?;
        let single = |code| Ok(Item::Range(code, code));
        match char::from_u32(code) {
            Some('d') => Ok(Item::Digit(true)),
            Some('D') => Ok(Item::Digit(false)),
            Some('w') => Ok(Item::Word(true)),
            Some('W') => Ok(Item::Word(false)),
            Some('s') => Ok(Item::Space(true)),
            Some('S') => Ok(Item::Space(false)),
            Some('p') if self.flags.unicode => self.property(true),
            Some('P') if self.flags.unicode => self.property(false),
            Some('t') => single(9),
            Some('n') => single(10),
            Some('v') => single(11),
            Some('f') => single(12),
            Some('r') => single(13),
            Some('b') => single(8),
            Some('0') if !self.peek().is_some_and(|c| c.is_ascii_digit()) => single(0),
            Some('0'..='7') if !self.flags.unicode => {
                let mut value = code - 48;
                while let Some(digit) = self.peek().and_then(|c| c.to_digit(8)).filter(|d| value * 8 + d < 256) {
                    value = value * 8 + digit;
                    self.at += 1;
                }
                single(value)
            }
            Some('c') => {
                let letter = self.peek().filter(char::is_ascii_alphabetic);
                self.at += usize::from(letter.is_some());
                single(letter.map_or(92, |c| c as u32 % 32))
            }
            Some('x') => single(self.hex(2).unwrap_or(code)),
            Some('u') => single(self.unicode_escape()?.unwrap_or(code)),
            _ => single(code),
        }
    }

    fn class(&mut self) -> Parsed<Class> {
        let negated = self.eat("^");
        let mut items = Vec::new();
        loop {
            if self.eat("]") {
                return Ok(Class::new(items, negated, self.flags.ignore_case));
            }
            let first = self.class_item()?;
            let is_range = self.looking("-") && !self.looking("-]") && self.at + 1 < self.text.len();
            if !is_range {
                items.push(first);
                continue;
            }
            self.at += 1;
            let second = self.class_item()?;
            match (&first, &second) {
                (Item::Range(a, _), Item::Range(b, _)) if a <= b => items.push(Item::Range(*a, *b)),
                (Item::Range(..), Item::Range(..)) => return Err("Range out of order in character class".into()),
                _ => items.extend([first, Item::Range(45, 45), second]),
            }
        }
    }

    fn class_item(&mut self) -> Parsed<Item> {
        let code = self.code().map_err(|_| "Unterminated character class")?;
        match code == 92 {
            true => self.class_escape(),
            false => Ok(Item::Range(code, code)),
        }
    }
}

struct Builder {
    program: Vec<Op>,
    slots: u32,
    names: Vec<(Rc<str>, u32)>,
}

impl Builder {
    fn push(&mut self, op: Op) -> Parsed<usize> {
        if self.program.len() >= MAX_PROGRAM {
            return Err("Regular expression too large".into());
        }
        self.program.push(op);
        Ok(self.program.len() - 1)
    }

    fn here(&self) -> u32 {
        self.program.len() as u32
    }

    fn build(&mut self, node: &Node, behind: bool) -> Parsed<()> {
        match node {
            Node::Empty => {}
            Node::One(one) => drop(self.push(Op::One(one.clone(), behind))?),
            Node::Sequence(all) if behind => all.iter().rev().try_for_each(|n| self.build(n, behind))?,
            Node::Sequence(all) => all.iter().try_for_each(|n| self.build(n, behind))?,
            Node::Either(all) => {
                let mut ends = Vec::new();
                for (i, option) in all.iter().enumerate() {
                    if i + 1 == all.len() {
                        self.build(option, behind)?;
                        break;
                    }
                    let split = self.push(Op::Split(0, 0))?;
                    self.build(option, behind)?;
                    ends.push(self.push(Op::Jump(0))?);
                    self.program[split] = Op::Split(split as u32 + 1, self.here());
                }
                let here = self.here();
                ends.into_iter().for_each(|at| self.program[at] = Op::Jump(here));
            }
            Node::Group(inner, index) => {
                self.push(Op::Save(index * 2 + u32::from(behind)))?;
                self.build(inner, behind)?;
                self.push(Op::Save(index * 2 + u32::from(!behind)))?;
            }
            Node::Repeat {
                inner,
                least,
                most,
                greedy,
                groups,
            } => self.repeat(inner, (*least, *most), *greedy, *groups, behind)?,
            Node::Start => drop(self.push(Op::Start)?),
            Node::End => drop(self.push(Op::End)?),
            Node::Boundary(yes) => drop(self.push(Op::Boundary(*yes))?),
            Node::Back(group) => drop(self.push(Op::Back(*group, behind))?),
            Node::NamedBack(name) => {
                let group = self.names.iter().find(|n| n.0 == *name).map(|n| n.1);
                self.push(Op::Back(group.ok_or("Invalid named capture referenced")?, behind))?;
            }
            Node::Look { inner, behind, negated } => {
                let at = self.push(Op::Match)?;
                self.build(inner, *behind)?;
                self.push(Op::Match)?;
                self.program[at] = Op::Look {
                    negated: *negated,
                    next: self.here(),
                };
            }
        }
        Ok(())
    }

    fn repeat(
        &mut self,
        inner: &Node,
        (least, most): (u32, u32),
        greedy: bool,
        groups: (u32, u32),
        behind: bool,
    ) -> Parsed<()> {
        if let Node::One(one) = inner {
            let one = one.clone();
            self.push(Op::Run {
                one,
                least,
                most,
                greedy,
                behind,
            })?;
            return Ok(());
        }
        let has_groups = groups.1 > groups.0;
        let body = |this: &mut Self| -> Parsed<()> {
            if has_groups {
                this.push(Op::Reset(groups.0 + 1, groups.1))?;
            }
            this.build(inner, behind)
        };
        for _ in 0..least {
            body(self)?;
        }
        let split = |a, b| if greedy { Op::Split(a, b) } else { Op::Split(b, a) };
        if most == NO_LIMIT {
            let mark = self.slots;
            self.slots += 1;
            let top = self.push(Op::Split(0, 0))?;
            self.push(Op::Mark(mark))?;
            body(self)?;
            self.push(Op::Moved(mark))?;
            self.push(Op::Jump(top as u32))?;
            self.program[top] = split(top as u32 + 1, self.here());
            return Ok(());
        }
        let mut exits = Vec::new();
        for _ in least..most {
            exits.push(self.push(Op::Split(0, 0))?);
            body(self)?;
        }
        let here = self.here();
        exits
            .into_iter()
            .for_each(|at| self.program[at] = split(at as u32 + 1, here));
        Ok(())
    }
}

pub fn parse_flags(text: &str) -> Option<Flags> {
    let mut flags = Flags::default();
    for c in text.chars() {
        let flag = match c {
            'g' => &mut flags.global,
            'i' => &mut flags.ignore_case,
            'm' => &mut flags.multiline,
            's' => &mut flags.dot_all,
            'u' | 'v' => &mut flags.unicode,
            'y' => &mut flags.sticky,
            'd' => &mut flags.indices,
            _ => return None,
        };
        if std::mem::replace(flag, true) {
            return None;
        }
    }
    Some(flags)
}

enum Saved {
    Branch(u32, usize),
    Slot(u32, usize),
    Greedy { pc: u32, least: usize, at: usize },
    Lazy { pc: u32, at: usize, left: u32 },
}

struct Matcher<'a, T: Text + ?Sized> {
    regex: &'a Regex,
    text: &'a T,
    slots: Vec<usize>,
    saved: Vec<Saved>,
    steps: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct TooSlow;

impl<T: Text + ?Sized> Matcher<'_, T> {
    fn forward(&self, at: usize) -> Option<(u32, usize)> {
        if at >= self.text.count() {
            return None;
        }
        let unit = self.text.unit(at);
        if self.regex.flags.unicode && (0xd800..0xdc00).contains(&unit) && at + 1 < self.text.count() {
            let low = self.text.unit(at + 1);
            if (0xdc00..0xe000).contains(&low) {
                return Some((0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00), at + 2));
            }
        }
        Some((unit, at + 1))
    }

    fn backward(&self, at: usize) -> Option<(u32, usize)> {
        let before = at.checked_sub(1)?;
        let unit = self.text.unit(before);
        if self.regex.flags.unicode && (0xdc00..0xe000).contains(&unit) && before > 0 {
            let high = self.text.unit(before - 1);
            if (0xd800..0xdc00).contains(&high) {
                return Some((0x10000 + ((high - 0xd800) << 10) + (unit - 0xdc00), before - 1));
            }
        }
        Some((unit, before))
    }

    fn one(&self, one: &One, at: usize, behind: bool) -> Option<usize> {
        let (code, next) = if behind { self.backward(at)? } else { self.forward(at)? };
        one.fits(code, self.regex.flags).then_some(next)
    }

    fn set(&mut self, slot: u32, value: usize) {
        self.saved.push(Saved::Slot(slot, self.slots[slot as usize]));
        self.slots[slot as usize] = value;
    }

    fn word_at(&self, at: usize) -> bool {
        at < self.text.count() && is_word(self.text.unit(at))
    }

    fn back(&self, group: u32, at: usize, behind: bool) -> Option<usize> {
        let (from, to) = (self.slots[group as usize * 2], self.slots[group as usize * 2 + 1]);
        if from == UNSET || to == UNSET {
            return Some(at);
        }
        let length = to - from;
        let start = if behind { at.checked_sub(length)? } else { at };
        if start + length > self.text.count() {
            return None;
        }
        let same = |i| {
            let (a, b) = (self.text.unit(from + i), self.text.unit(start + i));
            a == b || self.regex.flags.ignore_case && fold(a) == fold(b)
        };
        (0..length)
            .all(same)
            .then_some(if behind { start } else { start + length })
    }

    fn resume(&mut self, floor: usize) -> Option<(u32, usize)> {
        while self.saved.len() > floor {
            match self.saved.pop()? {
                Saved::Branch(pc, at) => return Some((pc, at)),
                Saved::Slot(slot, old) => self.slots[slot as usize] = old,
                Saved::Greedy { pc, least, at } => {
                    if at > least {
                        let before = at - 1;
                        self.saved.push(Saved::Greedy { pc, least, at: before });
                        return Some((pc, before));
                    }
                }
                Saved::Lazy { pc, at, left } => {
                    let Op::Run { one, behind, .. } = &self.regex.program[pc as usize - 1] else {
                        continue;
                    };
                    if left > 0
                        && let Some(next) = self.one(one, at, *behind)
                    {
                        self.saved.push(Saved::Lazy {
                            pc,
                            at: next,
                            left: left - 1,
                        });
                        return Some((pc, next));
                    }
                }
            }
        }
        None
    }

    fn repeat(&mut self, pc: u32, at: usize) -> Option<usize> {
        let regex = self.regex;
        let Op::Run {
            one,
            least,
            most,
            greedy,
            behind,
        } = &regex.program[pc as usize]
        else {
            return None;
        };
        let mut now = at;
        for _ in 0..*least {
            now = self.one(one, now, *behind)?;
        }
        let left = if *most == NO_LIMIT { NO_LIMIT } else { most - least };
        if !greedy {
            self.saved.push(Saved::Lazy {
                pc: pc + 1,
                at: now,
                left,
            });
            return Some(now);
        }
        let least_at = now;
        let is_fixed = !*behind && !regex.flags.unicode;
        let mut count = 0;
        while count < left
            && let Some(next) = self.one(one, now, *behind)
        {
            if !is_fixed {
                self.saved.push(Saved::Branch(pc + 1, now));
            }
            now = next;
            count += 1;
        }
        self.steps += u64::from(count);
        if is_fixed && now > least_at {
            self.saved.push(Saved::Greedy {
                pc: pc + 1,
                least: least_at,
                at: now,
            });
        }
        Some(now)
    }

    fn run(&mut self, start: u32, from: usize) -> Result<Option<usize>, TooSlow> {
        let regex = self.regex;
        let floor = self.saved.len();
        let (mut pc, mut at) = (start, from);
        loop {
            self.steps += 1;
            if self.steps > MAX_STEPS || self.saved.len() > MAX_BACKTRACK {
                return Err(TooSlow);
            }
            let next = match &regex.program[pc as usize] {
                Op::One(one, behind) => self.one(one, at, *behind).map(|next| (pc + 1, next)),
                Op::Run { .. } => self.repeat(pc, at).map(|next| (pc + 1, next)),
                Op::Split(first, second) => {
                    self.saved.push(Saved::Branch(*second, at));
                    Some((*first, at))
                }
                Op::Jump(to) => Some((*to, at)),
                Op::Save(slot) | Op::Mark(slot) => {
                    self.set(*slot, at);
                    Some((pc + 1, at))
                }
                Op::Reset(first, last) => {
                    (first * 2..last * 2 + 2).for_each(|slot| self.set(slot, UNSET));
                    Some((pc + 1, at))
                }
                Op::Moved(slot) => (self.slots[*slot as usize] != at).then_some((pc + 1, at)),
                Op::Start => {
                    let is_start = at == 0 || regex.flags.multiline && is_line_end(self.text.unit(at - 1));
                    is_start.then_some((pc + 1, at))
                }
                Op::End => {
                    let count = self.text.count();
                    let is_end = at == count || regex.flags.multiline && is_line_end(self.text.unit(at));
                    is_end.then_some((pc + 1, at))
                }
                Op::Boundary(yes) => {
                    let is_boundary = (at > 0 && self.word_at(at - 1)) != self.word_at(at);
                    (is_boundary == *yes).then_some((pc + 1, at))
                }
                Op::Back(group, behind) => self.back(*group, at, *behind).map(|next| (pc + 1, next)),
                Op::Look { negated, next } => {
                    let height = self.saved.len();
                    let before = self.slots.clone();
                    let found = self.run(pc + 1, at)?.is_some();
                    self.saved.truncate(height);
                    let after = std::mem::replace(&mut self.slots, before);
                    if found && !negated {
                        for (slot, value) in after.into_iter().enumerate() {
                            if self.slots[slot] != value {
                                self.set(slot as u32, value);
                            }
                        }
                    }
                    (found != *negated).then_some((*next, at))
                }
                Op::Match => return Ok(Some(at)),
            };
            match next.or_else(|| self.resume(floor)) {
                Some(state) => (pc, at) = state,
                None => return Ok(None),
            }
        }
    }

    fn search(&mut self, from: usize) -> Result<Option<Captures>, TooSlow> {
        let regex = self.regex;
        let is_anchored = matches!(regex.program.first(), Some(Op::Start)) && !regex.flags.multiline;
        let mut start = from;
        while start <= self.text.count() {
            if let Some(openers) = regex.openers.filter(|_| !regex.flags.sticky) {
                while start < self.text.count() && openers.rules_out(self.text.unit(start)) {
                    start += 1;
                }
            }
            self.slots.fill(UNSET);
            self.saved.clear();
            if let Some(end) = self.run(0, start)? {
                let pair = |i: usize| (self.slots[i * 2], self.slots[i * 2 + 1]);
                let group = |i: usize| Some(pair(i)).filter(|p| p.0 != UNSET && p.1 != UNSET);
                let mut out = vec![Some((start, end))];
                out.extend((1..=regex.groups as usize).map(group));
                return Ok(Some(out));
            }
            if regex.flags.sticky || is_anchored {
                break;
            }
            start += 1;
        }
        Ok(None)
    }
}

impl Regex {
    pub fn new(source: &Str, flag_text: &Str) -> Result<Self, String> {
        let flags = parse_flags(&flag_text.to_string());
        let flags = flags.ok_or_else(|| format!("Invalid flags supplied to RegExp constructor '{flag_text}'"))?;
        let text = source.units().to_vec();
        let mut parser = Parser {
            text: &text,
            at: 0,
            flags,
            groups: 0,
            names: Vec::new(),
            depth: 0,
            has_names: source.to_string().contains("(?<"),
        };
        let complain = |message: String| format!("Invalid regular expression: /{source}/: {message}");
        let node = parser.either().map_err(complain)?;
        if parser.at < text.len() {
            return Err(complain("Unmatched ')'".into()));
        }
        let (groups, names) = (parser.groups, parser.names);
        let mut builder = Builder {
            program: Vec::new(),
            slots: groups * 2 + 2,
            names,
        };
        builder.build(&node, false).map_err(complain)?;
        builder.push(Op::Match).map_err(complain)?;
        Ok(Self {
            source: source.clone(),
            flags,
            flag_text: flag_text.clone(),
            groups,
            slots: builder.slots as usize,
            names: builder.names,
            openers: Openers::of(&builder.program, flags),
            program: builder.program,
        })
    }

    fn matched<T: Text + ?Sized>(&self, text: &T, from: usize) -> Result<Option<Captures>, TooSlow> {
        let mut matcher = Matcher {
            regex: self,
            text,
            slots: vec![UNSET; self.slots],
            saved: Vec::new(),
            steps: 0,
        };
        matcher.search(from)
    }

    pub fn exec(&self, text: &Units, from: usize) -> Result<Option<Captures>, TooSlow> {
        match text {
            Units::Narrow(bytes) => self.matched(&**bytes, from),
            Units::Wide(units) => self.matched(&**units, from),
        }
    }
}
