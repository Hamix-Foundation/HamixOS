use hxkeymap::Key;

use super::{ALT, CONTROL, Keyboard, LOCK, Press, SHIFT, State};

const THIRD: u32 = 1 << 7;
const NUMBERS: u32 = 1 << 4;
const Q: u16 = 16;
const THREE: u16 = 4;
const S: u16 = 31;
const APOSTROPHE: u16 = 40;
const KEYPAD_ONE: u16 = 79;
const LEFT_SHIFT: u16 = 42;
const RIGHT_ALT: u16 = 100;
const F11: u16 = 87;
const UP: u16 = 103;
const ENGLISH: u32 = 0;
const UKRAINIAN: u32 = 1;

fn press(code: u16, group: u32, held: u32) -> Press {
    let pressed = [include_str!("us-ua.xkb"), include_str!("compact.xkb")].map(|text| {
        let mut keyboard = Keyboard::read(text);
        keyboard.set_state(State {
            depressed: held,
            group,
            ..State::default()
        });
        keyboard.press(code)
    });
    assert_eq!(pressed[0], pressed[1]);
    pressed[0]
}

fn letter(letter: char) -> Press {
    Press::Key(Key::Char(letter))
}

#[test]
fn each_language_types_its_letters() {
    assert_eq!(press(Q, ENGLISH, 0), letter('q'));
    assert_eq!(press(Q, ENGLISH, SHIFT), letter('Q'));
    assert_eq!(press(Q, UKRAINIAN, 0), letter('й'));
    assert_eq!(press(Q, UKRAINIAN, SHIFT), letter('Й'));
    assert_eq!(press(S, UKRAINIAN, 0), letter('і'));
    assert_eq!(press(APOSTROPHE, UKRAINIAN, 0), letter('є'));
    assert_eq!(press(THREE, UKRAINIAN, SHIFT), letter('№'));
    assert_eq!(press(THREE, UKRAINIAN, THIRD), letter('§'));
    assert_eq!(press(THREE, UKRAINIAN, THIRD | SHIFT), letter('₴'));
}

#[test]
fn capitals_lock_changes_letters_only() {
    assert_eq!(press(Q, UKRAINIAN, LOCK), letter('Й'));
    assert_eq!(press(Q, UKRAINIAN, LOCK | SHIFT), letter('й'));
    assert_eq!(press(THREE, ENGLISH, LOCK), letter('3'));
}

#[test]
fn commands_work_in_any_language() {
    assert_eq!(press(S, UKRAINIAN, CONTROL), Press::Key(Key::Ctrl('s')));
    assert_eq!(press(Q, UKRAINIAN, CONTROL | SHIFT), Press::Key(Key::Ctrl('q')));
}

#[test]
fn other_keys_have_their_meaning() {
    assert_eq!(press(F11, ENGLISH, 0), Press::Function(11));
    assert_eq!(press(UP, UKRAINIAN, ALT), Press::Key(Key::Up));
    assert_eq!(press(KEYPAD_ONE, ENGLISH, NUMBERS), letter('1'));
    assert_eq!(press(KEYPAD_ONE, ENGLISH, 0), Press::Key(Key::End));
    assert_eq!(press(LEFT_SHIFT, ENGLISH, 0), Press::Modifier);
    assert_eq!(press(RIGHT_ALT, UKRAINIAN, 0), Press::Modifier);
}

#[test]
fn a_broken_layout_types_nothing() {
    for text in [
        "",
        "xkb_keymap {",
        "xkb_symbols \"a\" {\n\tkey <A> { [ a, { b",
        "xkb_keycodes { <A> = 9; ",
    ] {
        assert_eq!(Keyboard::read(text).press(1), Press::Nothing);
    }
}

fn hamixos_keymap(ids: &[&str]) -> String {
    let base = include_str!("../../../../userland/servers/wayland/data/hamixos-us.xkb");
    let layouts: Vec<_> = ids
        .iter()
        .filter_map(|id| hxkeymap::LayoutNumber::named(id))
        .map(|n| n.layout())
        .collect();
    let mut text = String::new();
    hxkeymap::write_keymap(&mut text, base, &layouts).unwrap();
    text
}

#[test]
fn the_keymap_of_hamixos_types_in_each_layout() {
    for (ids, group, expected) in [(&["us"][..], 0, 'q'), (&["us", "ua"], 0, 'q'), (&["us", "ua"], 1, 'й')] {
        let mut keyboard = Keyboard::read(&hamixos_keymap(ids));
        keyboard.set_state(State {
            group,
            ..State::default()
        });
        assert_eq!(keyboard.press(Q), letter(expected));
        keyboard.set_state(State {
            group,
            depressed: CONTROL,
            ..State::default()
        });
        assert_eq!(keyboard.press(Q), Press::Key(Key::Ctrl('q')));
    }
}
