extern crate std;

use std::string::String;
use std::vec::Vec;

use super::*;

const Q: u16 = 16;
const A: u16 = 30;
const C: u16 = 46;
const E: u16 = 18;
const EQUALS: u16 = 13;

fn number(id: &str) -> LayoutNumber {
    LayoutNumber::named(id).unwrap()
}

fn with(id: &str) -> Keymap {
    let mut keys = Keymap::default();
    keys.set_layout(number(id));
    keys
}

fn typed(keys: &mut Keymap, held: &[u16], code: u16) -> Key {
    for h in held {
        keys.translate(*h, PRESSED);
    }
    let key = keys.translate(code, PRESSED);
    keys.translate(code, RELEASED);
    for h in held {
        keys.translate(*h, RELEASED);
    }
    key
}

#[test]
fn every_layout_names_every_key() {
    for layout in Layout::all() {
        for level in layout.levels {
            assert!(level.is_empty() || level.chars().count() == KEYS, "{}", layout.id);
        }
        assert!(!layout.levels[1].is_empty());
    }
    for accent in &ACCENTS {
        assert_eq!(accent.plain.chars().count(), accent.marked.chars().count());
    }
}

#[test]
fn numbers_of_layouts_stay() {
    let first: Vec<&str> = Layout::all().iter().map(|l| l.id).take(5).collect();
    assert_eq!(first, ["us", "ua", "gb", "de", "fr"]);
    assert_eq!(LayoutNumber::new(Layout::all().len() as u8), None);
}

#[test]
fn ukrainian_letters_and_latin_shortcuts() {
    let mut keys = with("ua");
    assert_eq!(typed(&mut keys, &[], Q), Key::Char('й'));
    assert_eq!(typed(&mut keys, &[LEFT_SHIFT], Q), Key::Char('Й'));
    assert_eq!(typed(&mut keys, &[RIGHT_ALT], EQUALS), Key::Char('≠'));
    assert_eq!(typed(&mut keys, &[LEFT_CTRL], C), Key::Ctrl('c'));
    typed(&mut keys, &[], CAPS_LOCK);
    assert_eq!(typed(&mut keys, &[], Q), Key::Char('Й'));
    assert_eq!(typed(&mut keys, &[], FIRST_DIGIT), Key::Char('1'));
}

const FIRST_DIGIT: u16 = 2;

#[test]
fn french_shortcuts_follow_the_letters_on_the_keys() {
    let mut keys = with("fr");
    assert_eq!(typed(&mut keys, &[], Q), Key::Char('a'));
    assert_eq!(typed(&mut keys, &[LEFT_CTRL], Q), Key::Ctrl('a'));
    assert_eq!(typed(&mut keys, &[], A), Key::Char('q'));
}

#[test]
fn accents_wait_for_a_letter() {
    let mut keys = with("de");
    assert_eq!(typed(&mut keys, &[], EQUALS), Key::None);
    assert_eq!(typed(&mut keys, &[], E), Key::Char('é'));
    assert_eq!(typed(&mut keys, &[], EQUALS), Key::None);
    assert_eq!(typed(&mut keys, &[], SPACE), Key::Char('´'));
    assert_eq!(typed(&mut keys, &[], EQUALS), Key::None);
    assert_eq!(typed(&mut keys, &[], BACKSPACE), Key::Backspace);
    assert_eq!(typed(&mut keys, &[], E), Key::Char('e'));
}

#[test]
fn chords_switch_only_when_nothing_else_was_pressed() {
    let mut switch = Switch::default();
    assert_eq!(switch.key(LEFT_ALT, PRESSED), Pass::On);
    assert_eq!(switch.key(LEFT_SHIFT, PRESSED), Pass::On);
    assert_eq!(switch.key(LEFT_SHIFT, RELEASED), Pass::OnAndSwitch);
    assert_eq!(switch.key(LEFT_SHIFT, PRESSED), Pass::On);
    assert_eq!(switch.key(TAB, PRESSED), Pass::On);
    assert_eq!(switch.key(TAB, RELEASED), Pass::On);
    assert_eq!(switch.key(LEFT_ALT, RELEASED), Pass::On);
    assert_eq!(switch.key(LEFT_SHIFT, RELEASED), Pass::On);
}

#[test]
fn whole_keys_are_swallowed() {
    let mut switch = Switch::default();
    switch.set(Shortcut::LogoSpace);
    assert_eq!(switch.key(SPACE, PRESSED), Pass::On);
    assert_eq!(switch.key(SPACE, RELEASED), Pass::On);
    switch.key(LEFT_LOGO, PRESSED);
    assert_eq!(switch.key(SPACE, PRESSED), Pass::SwallowAndSwitch);
    assert_eq!(switch.key(SPACE, 2), Pass::Swallow);
    assert_eq!(switch.key(SPACE, RELEASED), Pass::Swallow);
    switch.set(Shortcut::CapsLock);
    assert_eq!(switch.key(CAPS_LOCK, PRESSED), Pass::SwallowAndSwitch);
    for shortcut in Shortcut::ALL {
        assert_eq!(Shortcut::from_number(shortcut.number()), Some(shortcut));
        assert_eq!(Shortcut::named(shortcut.id()), Some(shortcut));
    }
}

#[test]
fn the_xkb_keymap_has_a_group_for_each_layout() {
    let base = include_str!("../../servers/wayland/data/hamixos-us.xkb");
    let layouts = ["us", "ua", "de"].map(|id| number(id).layout());
    let mut text = String::new();
    write_keymap(&mut text, base, &layouts).unwrap();
    assert!(text.contains("symbols[Group2]= [ U0439, U0419"));
    assert!(text.contains("dead_acute, dead_grave"));
    assert_eq!(text.matches("symbols[Group3]").count(), KEYS);
    assert!(text.contains("\tkey <RTRN>"));
}

#[test]
fn the_compose_key_joins_two_characters() {
    let mut keys = Keymap::default();
    assert_eq!(typed(&mut keys, &[], COMPOSE), Key::None);
    assert_eq!(typed(&mut keys, &[], C), Key::None);
    assert_eq!(typed(&mut keys, &[], C), Key::None);
    assert_eq!(typed(&mut keys, &[], C), Key::Char('c'));
    typed(&mut keys, &[], COMPOSE);
    typed(&mut keys, &[], EQUALS);
    assert_eq!(typed(&mut keys, &[], E), Key::Char('€'));
    typed(&mut keys, &[], COMPOSE);
    typed(&mut keys, &[LEFT_SHIFT], 40);
    assert_eq!(typed(&mut keys, &[], E), Key::Char('ë'));
    typed(&mut keys, &[], COMPOSE);
    assert_eq!(typed(&mut keys, &[], 1), Key::Escape);
    assert_eq!(typed(&mut keys, &[], A), Key::Char('a'));
}

#[test]
fn logo_alone_is_a_tap() {
    const LOGO: u16 = 125;
    const SPACE: u16 = 57;
    const SHIFT: u16 = 42;
    let mut tap = crate::LogoTap::default();
    let mut run = |keys: &[(u16, u8)]| {
        keys.iter()
            .fold(false, |any, &(code, action)| tap.key(code, action) | any)
    };
    assert!(run(&[(LOGO, 1), (LOGO, 2), (LOGO, 0)]));
    assert!(!run(&[(LOGO, 1), (SPACE, 1), (SPACE, 0), (LOGO, 0)]));
    assert!(!run(&[(SHIFT, 1), (LOGO, 1), (LOGO, 0), (SHIFT, 0)]));
    assert!(!run(&[(LOGO, 1), (SHIFT, 1), (SHIFT, 0), (LOGO, 0)]));
    assert!(run(&[(LOGO, 1), (LOGO, 0)]));
}

#[test]
fn a_click_spoils_the_tap() {
    let mut tap = crate::LogoTap::default();
    tap.key(125, 1);
    tap.spoil();
    assert!(!tap.key(125, 0));
}
