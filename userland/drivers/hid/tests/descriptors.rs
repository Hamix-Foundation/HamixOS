use hxhid::{KeyChange, Keyboard, Layout, ParseError, Pointer, parse};

fn bytes(hex: &str) -> Vec<u8> {
    hex.split_whitespace()
        .map(|b| u8::from_str_radix(b, 16).unwrap())
        .collect()
}

const QEMU_KEYBOARD: &str = "05 01 09 06 a1 01 75 01 95 08 05 07 19 e0 29 e7 15 00 25 01 81 02 95 01 75 08 81 01 \
    95 05 75 01 05 08 19 01 29 05 91 02 95 01 75 03 91 01 95 06 75 08 15 00 25 ff 05 07 19 00 29 ff 81 00 c0";
const QEMU_MOUSE: &str = "05 01 09 02 a1 01 09 01 a1 00 05 09 19 01 29 03 15 00 25 01 95 03 75 01 81 02 95 01 \
    75 05 81 01 05 01 09 30 09 31 09 38 15 81 25 7f 75 08 95 03 81 06 c0 c0";
const QEMU_TABLET: &str = "05 01 09 02 a1 01 09 01 a1 00 05 09 19 01 29 03 15 00 25 01 95 03 75 01 81 02 95 01 \
    75 05 81 01 05 01 09 30 09 31 15 00 26 ff 7f 35 00 46 ff 7f 75 10 95 02 81 02 05 01 09 38 15 81 25 7f 35 00 45 \
    00 75 08 95 01 81 06 c0 c0";
const CHEAP_RECEIVER: &str = "05 01 09 02 a1 01 85 01 09 01 a1 00 05 09 19 01 29 05 15 00 25 01 95 05 75 01 81 02 \
    95 01 75 03 81 01 05 01 16 01 f8 26 ff 07 75 0c 95 02 09 30 09 31 81 06 15 81 25 7f 75 08 95 01 09 38 81 06 05 \
    0c 0a 38 02 95 01 81 06 c0 c0 05 0c 09 01 a1 01 85 03 75 10 95 02 15 01 26 8c 02 19 01 2a 8c 02 81 00 c0 06 00 \
    ff 09 01 a1 01 85 05 95 07 75 08 15 00 26 ff 00 09 20 81 02 c0";
const NKRO_KEYBOARD: &str = "05 01 09 06 a1 01 85 04 05 07 19 e0 29 e7 15 00 25 01 75 01 95 08 81 02 19 00 29 77 \
    95 78 81 02 c0";

fn layout(hex: &str) -> Layout {
    parse(&bytes(hex)).expect("descriptor parses")
}

fn press(code: u16) -> KeyChange {
    KeyChange { code, pressed: true }
}

fn release(code: u16) -> KeyChange {
    KeyChange { code, pressed: false }
}

#[test]
fn qemu_keyboard() {
    let l = layout(QEMU_KEYBOARD);
    assert!(l.has_keys() && !l.has_pointer());
    let mut keyboard = Keyboard::default();
    let keys = l.decode(&[0x02, 0, 0x04, 0, 0, 0, 0, 0]).keys.unwrap();
    assert_eq!(keyboard.update(&keys), vec![press(30), press(42)]);
    let keys = l.decode(&[0, 0, 0x04, 0x05, 0, 0, 0, 0]).keys.unwrap();
    assert_eq!(keyboard.update(&keys), vec![release(42), press(48)]);
    assert_eq!(l.decode(&[0, 0, 1, 1, 1, 1, 1, 1]).keys, None);
    assert_eq!(keyboard.release_all(), vec![release(30), release(48)]);
    assert_eq!(l, Layout::boot_keyboard().clone_with(&l));
}

trait SameDecoding {
    fn clone_with(&self, other: &Layout) -> Layout;
}

impl SameDecoding for Layout {
    fn clone_with(&self, other: &Layout) -> Layout {
        let report = [0x22, 0, 0x2c, 0x10, 0, 0, 0, 0];
        assert_eq!(self.decode(&report), other.decode(&report));
        other.clone()
    }
}

#[test]
fn qemu_mouse_and_boot_mouse() {
    for l in [layout(QEMU_MOUSE), Layout::boot_mouse()] {
        let p = l.decode(&[0x05, 0x05, 0xfb, 0x01]).pointer.unwrap();
        assert_eq!((p.buttons, p.x, p.y, p.wheel, p.absolute), (5, 5, -5, 1, false));
        let p = l.decode(&[0x01, 0x02, 0x03]).pointer.unwrap();
        assert_eq!((p.buttons, p.x, p.y, p.wheel), (1, 2, 3, 0));
    }
}

#[test]
fn qemu_tablet() {
    let l = layout(QEMU_TABLET);
    assert!(l.is_absolute());
    let p = l.decode(&[0x00, 0xff, 0x3f, 0x00, 0x20, 0xff]).pointer.unwrap();
    assert_eq!(
        p,
        Pointer {
            buttons: 0,
            x: 0x3fff,
            y: 0x2000,
            wheel: -1,
            pan: 0,
            absolute: true,
            x_range: (0, 0x7fff),
            y_range: (0, 0x7fff),
        }
    );
}

#[test]
fn cheap_receiver_with_report_ids() {
    let l = layout(CHEAP_RECEIVER);
    assert!(l.has_pointer() && !l.has_keys() && !l.is_absolute());
    let p = l.decode(&[1, 0x12, 0xfd, 0x2f, 0x00, 0xff, 0x01]).pointer.unwrap();
    assert_eq!((p.buttons, p.x, p.y, p.wheel, p.pan), (0x12, -3, 2, -1, 1));
    assert_eq!(l.decode(&[3, 0xe9, 0x00, 0, 0]), Default::default());
    assert_eq!(l.decode(&[5, 1, 2, 3, 4, 5, 6, 7]), Default::default());
    assert_eq!(l.decode(&[9, 1, 2, 3]), Default::default());
    assert_eq!(l.decode(&[]), Default::default());
    let short = l.decode(&[1, 0x01]).pointer.unwrap();
    assert_eq!((short.buttons, short.x, short.y), (1, 0, 0));
}

#[test]
fn nkro_bitmap_keyboard() {
    let l = layout(NKRO_KEYBOARD);
    let mut report = [0u8; 17];
    report[0] = 4;
    report[1] = 0x01;
    report[2] = 0x10;
    report[2 + 0x29 / 8] |= 1 << (0x29 % 8);
    let mut keyboard = Keyboard::default();
    let keys = l.decode(&report).keys.unwrap();
    assert_eq!(keyboard.update(&keys), vec![press(30), press(1), press(29)]);
}

#[test]
fn broken_descriptors_are_refused() {
    assert_eq!(parse(&bytes("a1 01 c0 c0")), Err(ParseError::Unbalanced));
    assert_eq!(parse(&bytes("05 01 09 02 a1")), Err(ParseError::Truncated));
    assert_eq!(
        parse(&bytes("06 00 ff 09 01 a1 01 75 08 95 08 81 02 c0")),
        Err(ParseError::Useless)
    );
    assert_eq!(parse(&bytes("75 20 96 ff ff 81 02")), Err(ParseError::ReportTooLarge));
    assert_eq!(parse(&bytes("85 00")), Err(ParseError::BadReportId));
    assert_eq!(parse(&[0xa1, 0x01, 0x05]), Err(ParseError::Truncated));
    let deep: Vec<u8> = std::iter::repeat_n([0xa1, 0x00], 20).flatten().collect();
    assert_eq!(parse(&deep), Err(ParseError::TooDeep));
    assert_eq!(parse(&[0xa4; 9]), Err(ParseError::TooDeep));
    assert_eq!(parse(&vec![0u8; 5000]), Err(ParseError::TooLong));
}

struct Sequence(u64);

impl Sequence {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
}

fn exercise(layout: &Layout, s: &mut Sequence) {
    let mut keyboard = Keyboard::default();
    for _ in 0..8 {
        let len = (s.next() % 40) as usize;
        let report = layout.decode(&s.bytes(len));
        if let Some(keys) = report.keys {
            let _ = keyboard.update(&keys);
        }
    }
    let _ = keyboard.release_all();
}

#[test]
fn random_descriptors_never_panic() {
    let mut s = Sequence(0x1234_5678_9abc_def0);
    for _ in 0..100_000 {
        let len = (s.next() % 160) as usize;
        if let Ok(l) = parse(&s.bytes(len)) {
            exercise(&l, &mut s);
        }
    }
}

#[test]
fn mutated_real_descriptors_never_panic() {
    let mut s = Sequence(0xdead_beef_cafe_f00d);
    let originals: Vec<Vec<u8>> = [QEMU_KEYBOARD, QEMU_MOUSE, QEMU_TABLET, CHEAP_RECEIVER, NKRO_KEYBOARD]
        .iter()
        .map(|h| bytes(h))
        .collect();
    for _ in 0..50_000 {
        let mut d = originals[(s.next() % originals.len() as u64) as usize].clone();
        for _ in 0..1 + s.next() % 4 {
            let at = (s.next() as usize) % d.len();
            match s.next() % 3 {
                0 => d[at] ^= 1 << (s.next() % 8),
                1 => d[at] = s.next() as u8,
                _ => d.truncate(at),
            }
            if d.is_empty() {
                break;
            }
        }
        if let Ok(l) = parse(&d) {
            exercise(&l, &mut s);
        }
    }
}
