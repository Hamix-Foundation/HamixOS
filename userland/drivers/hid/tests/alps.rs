use hxhid::alps::{self, Kind, Packet, Stick};
use hxhid::{Contact, Contacts};

fn touch(packet: [u8; 6], kind: Kind) -> Contacts {
    match alps::decode(&packet, kind) {
        Some(Packet::Touch(contacts)) => contacts,
        other => panic!("{other:?}"),
    }
}

const NOBODY: (i32, i32) = (0xff0, 0x7ff);

fn pair(first: (i32, i32), second: (i32, i32), flags: u8) -> [u8; 6] {
    let (x, y, across, down) = (first.0, first.1, second.0, second.1);
    [
        0x48 | (y & 7) as u8 | flags,
        (y >> 3) as u8,
        0x40 | ((x >> 4) & 0x80) as u8 | ((x >> 5) & 0x3f) as u8,
        0x48 | ((x << 1) & 0x30) as u8 | (x & 7) as u8 | ((across >> 4) & 0x80) as u8,
        0x40 | ((across >> 3) & 0x80) as u8 | ((across >> 4) & 0x3f) as u8,
        ((down >> 3) & 0x80) as u8 | ((down >> 4) & 0x3f) as u8,
    ]
}

#[test]
fn only_known_signatures_are_touchpads() {
    assert_eq!(alps::identify([0x88, 0xb6, 0x06]), Some(Kind::Clickpad));
    assert_eq!(alps::identify([0x88, 0xba, 0x00]), Some(Kind::Buttons));
    assert_eq!(alps::identify([0x88, 0x07, 0x9d]), None);
    assert_eq!(alps::identify([0x00, 0x00, 0x64]), None);
}

#[test]
fn one_finger_keeps_every_bit_of_its_place() {
    for place in [(0xabc, 0x5a3), (1, 1), (0xfff, 0x7ff), (0, 0), (0x800, 0x400)] {
        let packet = pair(place, NOBODY, 0);
        assert!(alps::is_aligned(0, packet[0]) && alps::is_aligned(3, packet[3]));
        let expected = Contact {
            id: 0,
            x: place.0,
            y: 0x7ff - place.1,
        };
        assert_eq!(touch(packet, Kind::Buttons).fingers, [expected]);
    }
}

#[test]
fn two_fingers_are_both_seen() {
    let fingers = touch(pair((0x300, 0x200), (0x9a0, 0x450), 0), Kind::Buttons).fingers;
    assert_eq!(fingers.len(), 2);
    assert_eq!((fingers[1].x, fingers[1].y), (0x9a0, 0x7ff - 0x45f));
}

#[test]
fn a_finger_may_come_in_the_second_place() {
    let fingers = touch(pair((0, 0x7ff), (0x9a0, 0x450), 0), Kind::Clickpad).fingers;
    let expected = Contact {
        id: 0,
        x: 0x9a0,
        y: 0x7ff - 0x45f,
    };
    assert_eq!(fingers, [expected]);
}

#[test]
fn a_clickpad_counts_the_fingers_it_cannot_place() {
    let packet = |flags| pair((0x300, 0x200), (0x9a0, 0x450), flags);
    assert_eq!(touch(packet(0x20), Kind::Clickpad).fingers.len(), 3);
    assert_eq!(touch(packet(0x30), Kind::Clickpad).fingers.len(), 4);
    assert_eq!(touch(packet(0x30), Kind::Buttons).fingers.len(), 2);
    assert_eq!(touch(packet(0x30), Kind::Clickpad).buttons, 0);
}

#[test]
fn a_new_touch_waits_for_its_place() {
    assert_eq!(alps::decode(&[0x58, 0, 0x40, 0x48, 0, 0], Kind::Clickpad), None);
}

#[test]
fn a_crowd_is_counted() {
    let packet = [0x48, 0x40, 0x50, 0x48, 0x11, 0x01];
    assert_eq!(touch(packet, Kind::Buttons).fingers.len(), 4);
}

#[test]
fn lifting_the_fingers_ends_the_touch() {
    assert_eq!(touch([0x48, 0, 0x40, 0x48, 0, 0], Kind::Buttons), Contacts::default());
}

#[test]
fn buttons_depend_on_the_kind() {
    let packet = pair((0x300, 0x200), NOBODY, 0xa0);
    assert_eq!(touch(packet, Kind::Buttons).buttons, 3);
    assert_eq!(touch(packet, Kind::Clickpad).buttons, 1);
}

#[test]
fn the_stick_moves_both_ways() {
    let decoded = |packet| alps::decode(&packet, Kind::Buttons);
    let right_down = Stick { x: 5, y: 3, buttons: 1 };
    assert_eq!(
        decoded([0x48, 1, 5, 0x78 & !0x10 | 5, 0xbe, 0]),
        Some(Packet::Stick(right_down))
    );
    let left = Stick {
        x: -2,
        y: 0,
        buttons: 0,
    };
    assert_eq!(decoded([0x48, 0, 0xbe, 0x58, 0x06, 0]), Some(Packet::Stick(left)));
}

#[test]
fn no_packet_breaks_the_decoder() {
    let mut state = 0x1234_5678u32;
    for _ in 0..200_000 {
        let packet = core::array::from_fn(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        });
        if let Some(Packet::Touch(contacts)) = alps::decode(&packet, Kind::Buttons) {
            assert!(contacts.fingers.len() <= hxhid::MAX_CONTACTS);
        }
    }
}
