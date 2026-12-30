use core::fmt::{Result, Write};

use crate::{KEYS, LEVELS, Layout, accent};

pub const MAX_GROUPS: usize = 4;

const SYMBOLS: &str = "xkb_symbols ";
const NAMES: [&str; KEYS] = [
    "TLDE", "AE01", "AE02", "AE03", "AE04", "AE05", "AE06", "AE07", "AE08", "AE09", "AE10", "AE11", "AE12", "AD01",
    "AD02", "AD03", "AD04", "AD05", "AD06", "AD07", "AD08", "AD09", "AD10", "AD11", "AD12", "AC01", "AC02", "AC03",
    "AC04", "AC05", "AC06", "AC07", "AC08", "AC09", "AC10", "AC11", "BKSL", "LSGT", "AB01", "AB02", "AB03", "AB04",
    "AB05", "AB06", "AB07", "AB08", "AB09", "AB10",
];

const fn dead_name(mark: char) -> &'static str {
    match mark {
        '\u{300}' => "dead_grave",
        '\u{301}' => "dead_acute",
        '\u{302}' => "dead_circumflex",
        '\u{303}' => "dead_tilde",
        '\u{304}' => "dead_macron",
        '\u{306}' => "dead_breve",
        '\u{307}' => "dead_abovedot",
        '\u{308}' => "dead_diaeresis",
        '\u{309}' => "dead_hook",
        '\u{30a}' => "dead_abovering",
        '\u{30b}' => "dead_doubleacute",
        '\u{30c}' => "dead_caron",
        '\u{31b}' => "dead_horn",
        '\u{323}' => "dead_belowdot",
        '\u{327}' => "dead_cedilla",
        '\u{328}' => "dead_ogonek",
        _ => "dead_stroke",
    }
}

fn key_name(line: &str) -> Option<&str> {
    line.trim_start()
        .strip_prefix("key <")?
        .split_once('>')
        .map(|(name, _)| name)
}

fn kind(layout: &Layout, place: usize) -> &'static str {
    match (layout.has_third_level(), layout.is_letter(place)) {
        (false, false) => "TWO_LEVEL",
        (false, true) => "ALPHABETIC",
        (true, false) => "FOUR_LEVEL",
        (true, true) => "FOUR_LEVEL_SEMIALPHABETIC",
    }
}

fn write_key(out: &mut impl Write, name: &str, place: usize, layouts: &[&Layout]) -> Result {
    write!(out, "\tkey <{name}> {{")?;
    for (index, layout) in layouts.iter().enumerate() {
        let group = index + 1;
        let comma = if index == 0 { "" } else { "," };
        write!(out, "{comma}\n\t\ttype[Group{group}]= \"{}\",", kind(layout, place))?;
        write!(out, "\n\t\tsymbols[Group{group}]= [ ")?;
        let levels = if layout.has_third_level() { LEVELS } else { LEVELS / 2 };
        for level in 0..levels {
            if level > 0 {
                out.write_str(", ")?;
            }
            match layout.at(place, level) {
                None => out.write_str("NoSymbol")?,
                Some(mark) if accent(mark).is_some() => out.write_str(dead_name(mark))?,
                Some(letter) => write!(out, "U{:04X}", u32::from(letter))?,
            }
        }
        out.write_str(" ]")?;
    }
    out.write_str("\n\t};\n")
}

pub fn write_keymap(out: &mut impl Write, base: &str, layouts: &[&Layout]) -> Result {
    let mut is_in_symbols = false;
    for line in base.lines() {
        is_in_symbols |= line.starts_with(SYMBOLS);
        let name = key_name(line).filter(|_| is_in_symbols);
        match name.and_then(|name| Some((name, NAMES.iter().position(|n| *n == name)?))) {
            Some((name, place)) => write_key(out, name, place, layouts)?,
            None => writeln!(out, "{line}")?,
        }
    }
    Ok(())
}
