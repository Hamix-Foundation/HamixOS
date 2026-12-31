use microhx_boot::screen::{Size, Wish, choose, native_size};

const FULL: Size = Size {
    width: 1920,
    height: 1080,
};
const TINY: Size = Size {
    width: 640,
    height: 480,
};
const PLAIN: Size = Size {
    width: 1280,
    height: 800,
};
const OFFERED: [(u32, Size); 3] = [(0, TINY), (1, PLAIN), (2, FULL)];
const NOTHING: Wish = Wish {
    asked: None,
    native: None,
    current: None,
};

const PANEL_OF_THE_L560: [u8; 128] = [
    0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x0d, 0xae, 0x15, 0x15, 0x00, 0x00, 0x00, 0x00, 0x1a, 0x1d, 0x01,
    0x04, 0x95, 0x22, 0x13, 0x78, 0x03, 0x28, 0x65, 0x97, 0x59, 0x54, 0x8e, 0x27, 0x1e, 0x50, 0x54, 0x00, 0x00, 0x00,
    0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0xb4, 0x3b, 0x80,
    0x4a, 0x71, 0x38, 0x34, 0x40, 0x50, 0x36, 0x68, 0x00, 0x58, 0xc1, 0x10, 0x00, 0x00, 0x1a, 0xcd, 0x27, 0x80, 0x4a,
    0x71, 0x38, 0x34, 0x40, 0x50, 0x36, 0x68, 0x00, 0x58, 0xc1, 0x10, 0x00, 0x00, 0x1a, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x0c,
    0x3d, 0xff, 0x0d, 0x3c, 0x7d, 0x12, 0x12, 0x26, 0x7d, 0x00, 0x00, 0x00, 0x00, 0x5e,
];

#[test]
fn a_panel_names_its_native_size() {
    assert_eq!(native_size(&PANEL_OF_THE_L560), Some(FULL));
}

#[test]
fn damaged_descriptions_are_refused() {
    let whole = PANEL_OF_THE_L560;
    assert_eq!(native_size(&whole[..127]), None);
    for at in 0..whole.len() {
        let mut damaged = whole;
        damaged[at] ^= 0x10;
        assert_eq!(native_size(&damaged), None);
    }
}

#[test]
fn the_native_size_wins_over_the_current_one() {
    for current in [TINY, PLAIN] {
        let wish = Wish {
            native: Some(FULL),
            current: Some(current),
            ..NOTHING
        };
        assert_eq!(choose(OFFERED.into_iter(), &wish), Some(2));
    }
}

#[test]
fn a_chosen_size_wins_over_the_native_one() {
    let wish = Wish {
        asked: Size::parse("1280x800"),
        native: Some(FULL),
        current: Some(TINY),
    };
    assert_eq!(choose(OFFERED.into_iter(), &wish), Some(1));
}

#[test]
fn a_usable_size_stays_when_the_panel_is_unknown() {
    let with = |current| Wish {
        current: Some(current),
        ..NOTHING
    };
    assert_eq!(choose(OFFERED.into_iter(), &with(PLAIN)), None);
    assert_eq!(choose(OFFERED.into_iter(), &with(TINY)), Some(2));
    assert_eq!(choose(core::iter::empty(), &with(TINY)), None);
}

#[test]
fn only_real_sizes_are_read() {
    assert_eq!(Size::parse("1920x1080"), Some(FULL));
    for text in ["", "x", "0x10", "1920", "axb", "-1x5", "99999999999x1"] {
        assert_eq!(Size::parse(text), None);
    }
}

#[test]
fn takes_the_asked_size_from_the_command_line() {
    assert_eq!(Size::asked_in("splash=logo screen=big screen=1920x1080"), Some(FULL));
    assert_eq!(Size::asked_in("splash=logo offscreen=1920x1080"), None);
}
