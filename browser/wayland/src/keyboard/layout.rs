use std::collections::HashMap;

use super::{ALT, CONTROL, LOCK, SHIFT, is_locked, known_symbols};

const NUMBERS: u32 = 1 << 4;
const FIFTH_LEVEL: u32 = 1 << 5;
const LOGO: u32 = 1 << 6;
const THIRD_LEVEL: u32 = 1 << 7;
const GROUP_WORD: &str = "Group";
const MAX_GROUPS: usize = 4;
const MAX_LEVELS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Symbol {
    Letter(char),
    Name(String),
}

#[derive(Clone, Debug, Default)]
struct Kind {
    cares: u32,
    levels: Vec<(u32, usize)>,
}

#[derive(Clone, Debug, Default)]
struct Group {
    kind: String,
    symbols: Vec<Option<Symbol>>,
}

#[derive(Default)]
pub struct Layout {
    keys: HashMap<u32, Vec<Group>>,
    kinds: HashMap<String, Kind>,
}

fn modifier(name: &str) -> u32 {
    match name.trim() {
        "Shift" => SHIFT,
        "Lock" => LOCK,
        "Control" => CONTROL,
        "Mod1" | "Alt" | "Meta" => ALT,
        "Mod2" | "NumLock" => NUMBERS,
        "Mod3" | "LevelFive" => FIFTH_LEVEL,
        "Mod4" | "Super" | "Hyper" => LOGO,
        "Mod5" | "LevelThree" => THIRD_LEVEL,
        _ => 0,
    }
}

fn modifiers(text: &str) -> u32 {
    text.split('+').map(modifier).fold(0, |all, one| all | one)
}

fn section<'a>(text: &'a str, name: &str) -> &'a str {
    let Some((_, rest)) = text.split_once(name) else {
        return "";
    };
    let end = rest.find("\n};").unwrap_or(rest.len());
    &rest[..end]
}

fn codes(text: &str) -> HashMap<&str, u32> {
    let mut codes = HashMap::new();
    for line in text.lines() {
        let Some((left, right)) = line.trim().trim_end_matches(';').split_once('=') else {
            continue;
        };
        let (left, right) = (left.trim(), right.trim());
        match left.strip_prefix("alias") {
            Some(alias) => {
                if let Some(code) = codes.get(right).copied() {
                    codes.insert(alias.trim(), code);
                }
            }
            None => {
                if let Ok(code) = right.parse() {
                    codes.insert(left, code);
                }
            }
        }
    }
    codes
}

fn quoted(text: &str) -> Option<&str> {
    text.split('"').nth(1)
}

fn kinds(text: &str) -> HashMap<String, Kind> {
    let mut kinds = HashMap::new();
    for part in text.split("type \"").skip(1) {
        let Some((name, body)) = part.split_once('"') else {
            continue;
        };
        let mut kind = Kind::default();
        for line in body.lines().map(|l| l.trim().trim_end_matches(';')) {
            let Some((left, right)) = line.split_once('=') else {
                continue;
            };
            if left.trim() == "modifiers" {
                kind.cares = modifiers(right);
            } else if let Some(when) = left.trim().strip_prefix("map[").and_then(|l| l.strip_suffix(']'))
                && let Ok(level @ 1..) = right.trim().trim_start_matches("Level").parse::<usize>()
            {
                kind.levels.push((modifiers(when), level - 1));
            }
        }
        kinds.insert(name.into(), kind);
    }
    kinds
}

struct Reader {
    names: HashMap<&'static str, Symbol>,
    numbers: HashMap<u32, Symbol>,
}

impl Reader {
    fn new() -> Self {
        let (mut names, mut numbers) = (HashMap::new(), HashMap::new());
        for known in known_symbols() {
            let symbol = known
                .letter
                .map_or_else(|| Symbol::Name(known.name.into()), Symbol::Letter);
            numbers.entry(known.number).or_insert_with(|| symbol.clone());
            names.insert(known.name, symbol);
        }
        Self { names, numbers }
    }

    fn numbered(&self, number: u32) -> Option<Symbol> {
        const UNICODE: u32 = 0x0100_0000;
        const LAST_LETTER: u32 = 0x10_ffff;
        if let Some(symbol) = self.numbers.get(&number) {
            return Some(symbol.clone());
        }
        let code = number.checked_sub(UNICODE).filter(|c| *c <= LAST_LETTER)?;
        char::from_u32(code).map(Symbol::Letter)
    }

    fn symbol(&self, text: &str) -> Option<Symbol> {
        let first = text.trim().trim_start_matches('{').split(',').next()?;
        let name = first.trim().trim_end_matches('}').trim();
        if let Some(symbol) = self.names.get(name) {
            return Some(symbol.clone());
        }
        let hexadecimal = |digits: &str| u32::from_str_radix(digits, 16).ok();
        if let Some(digits) = name.strip_prefix("0x") {
            return self.numbered(hexadecimal(digits)?);
        }
        if let Some(code) = name.strip_prefix('U').filter(|d| d.len() >= 4).and_then(hexadecimal) {
            return char::from_u32(code).map(Symbol::Letter);
        }
        (!matches!(name, "" | "NoSymbol" | "VoidSymbol")).then(|| Symbol::Name(name.into()))
    }

    fn symbols(&self, list: &str) -> Vec<Option<Symbol>> {
        let mut found = Vec::new();
        let (mut start, mut depth) = (0, 0);
        for (at, letter) in list.char_indices() {
            match letter {
                '{' => depth += 1,
                '}' => depth -= 1,
                ',' if depth == 0 => {
                    found.push(self.symbol(&list[start..at]));
                    start = at + 1;
                }
                _ => {}
            }
        }
        found.push(self.symbol(&list[start..]));
        found.truncate(MAX_LEVELS);
        found
    }

    fn groups(&self, body: &str) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        let mut names: Vec<(Option<usize>, String)> = Vec::new();
        let mut rest = body;
        while let Some(open) = rest.find(['[', '"']) {
            let before = &rest[..open];
            let label = before.rsplit([',', '\n']).next().unwrap_or("").trim();
            if rest.as_bytes()[open] == b'"' {
                if label.starts_with("type") {
                    names.push((None, quoted(&rest[open..]).unwrap_or("").into()));
                }
                rest = rest[open + 1..].split_once('"').map_or("", |(_, after)| after);
                continue;
            }
            let Some((inside, after)) = rest[open + 1..].split_once(']') else {
                break;
            };
            rest = after;
            let index = inside
                .trim()
                .trim_start_matches(GROUP_WORD)
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=MAX_GROUPS).contains(n));
            if label == "type"
                && let Some(index) = index
            {
                names.push((Some(index - 1), quoted(rest).unwrap_or("").into()));
                rest = rest.splitn(3, '"').nth(2).unwrap_or("");
            } else if matches!(label, "symbols" | "actions")
                && let Some(index) = index
            {
                let Some((_, list)) = rest.split_once('[') else {
                    break;
                };
                let (list, after) = list.split_once(']').unwrap_or((list, ""));
                rest = after;
                if label == "symbols" {
                    groups.resize_with(groups.len().max(index), Group::default);
                    groups[index - 1].symbols = self.symbols(list);
                }
            } else if label.is_empty() && groups.len() < MAX_GROUPS {
                groups.push(Group {
                    kind: String::new(),
                    symbols: self.symbols(inside),
                });
            }
        }
        for (index, group) in groups.iter_mut().enumerate() {
            let known = names.iter().rfind(|(at, _)| at.is_none_or(|at| at == index));
            group.kind = known.map_or_else(|| inferred(&group.symbols).into(), |(_, name)| name.clone());
        }
        groups
    }
}

fn is_pair(symbols: &[Option<Symbol>]) -> bool {
    match symbols {
        [Some(Symbol::Letter(small)), Some(Symbol::Letter(large)), ..] => {
            small != large && small.to_uppercase().eq([*large])
        }
        _ => false,
    }
}

fn inferred(symbols: &[Option<Symbol>]) -> &'static str {
    let is_keypad = symbols
        .iter()
        .take(2)
        .flatten()
        .any(|s| matches!(s, Symbol::Name(name) if name.starts_with("KP_")));
    match symbols.len() {
        0 | 1 => "ONE_LEVEL",
        2 if is_pair(symbols) => "ALPHABETIC",
        2 if is_keypad => "KEYPAD",
        2 => "TWO_LEVEL",
        _ if is_pair(symbols) && is_pair(&symbols[2..]) => "FOUR_LEVEL_ALPHABETIC",
        _ if is_pair(symbols) => "FOUR_LEVEL_SEMIALPHABETIC",
        _ if is_keypad => "FOUR_LEVEL_KEYPAD",
        _ => "FOUR_LEVEL",
    }
}

impl Layout {
    pub fn parse(text: &str) -> Self {
        let reader = Reader::new();
        let codes = codes(section(text, "xkb_keycodes"));
        let mut keys = HashMap::new();
        for part in section(text, "xkb_symbols").split("\tkey ").skip(1) {
            let Some((name, body)) = part.split_once('{') else {
                continue;
            };
            let end = body.find("};").unwrap_or(body.len());
            if let Some(code) = codes.get(name.trim()) {
                keys.insert(*code, reader.groups(&body[..end]));
            }
        }
        Self {
            keys,
            kinds: kinds(section(text, "xkb_types")),
        }
    }

    fn level(&self, kind: &str, modifiers: u32) -> usize {
        let Some(kind) = self.kinds.get(kind) else {
            return 0;
        };
        let held = modifiers & kind.cares;
        let found = kind.levels.iter().find(|(when, _)| *when == held);
        found.map_or(0, |(_, level)| *level)
    }

    pub fn symbol(&self, code: u32, group: u32, modifiers: u32) -> Option<Symbol> {
        let groups = self.keys.get(&code).filter(|g| !g.is_empty())?;
        let group = &groups[group as usize % groups.len()];
        let level = self.level(&group.kind, modifiers);
        let symbol = group.symbols.get(level).or_else(|| group.symbols.first())?.clone()?;
        let raises = is_locked(modifiers) && self.kinds.get(&group.kind).is_none_or(|k| k.cares & LOCK == 0);
        Some(match symbol {
            Symbol::Letter(letter) if raises => {
                let mut upper = letter.to_uppercase();
                Symbol::Letter(match (upper.next(), upper.next()) {
                    (Some(only), None) => only,
                    _ => letter,
                })
            }
            symbol => symbol,
        })
    }

    pub fn latin(&self, code: u32) -> Option<char> {
        self.keys.get(&code)?.iter().find_map(|g| match g.symbols.first() {
            Some(Some(Symbol::Letter(letter))) if letter.is_ascii() => Some(letter.to_ascii_lowercase()),
            _ => None,
        })
    }
}
