use hxhid::{Contact, Contacts, Gesture, Touchpad, parse, synaptics};

const RANGE: (i32, i32) = (0, 1300);

fn at(places: &[(i32, i32)], buttons: u8) -> Contacts {
    let finger = |(id, &(x, y)): (usize, &(i32, i32))| Contact { id: id as u8, x, y };
    Contacts {
        fingers: places.iter().enumerate().map(finger).collect(),
        buttons,
    }
}

fn play(steps: &[(u64, Contacts)]) -> Vec<Gesture> {
    let mut pad = Touchpad::new(RANGE);
    steps
        .iter()
        .flat_map(|(ms, contacts)| pad.update(contacts, *ms))
        .collect()
}

#[test]
fn one_finger_moves_the_pointer() {
    let moves = play(&[
        (0, at(&[(100, 100)], 0)),
        (10, at(&[(110, 100)], 0)),
        (20, at(&[(120, 104)], 0)),
    ]);
    let sum = moves.iter().fold((0, 0), |all, g| (all.0 + g.x, all.1 + g.y));
    assert!(sum.0 > 15 && sum.1 > 1 && sum.0 > 3 * sum.1, "{sum:?}");
    assert!(moves.iter().all(|g| g.scroll_y == 0 && g.buttons == 0));
}

#[test]
fn faster_fingers_go_further() {
    let slow = play(&[(0, at(&[(100, 100)], 0)), (40, at(&[(140, 100)], 0))]);
    let fast = play(&[(0, at(&[(100, 100)], 0)), (8, at(&[(140, 100)], 0))]);
    assert!(fast[0].x > slow[0].x);
}

#[test]
fn two_fingers_scroll_and_let_go() {
    let steps = [
        (0, at(&[(100, 100), (300, 100)], 0)),
        (10, at(&[(100, 120), (300, 120)], 0)),
        (20, at(&[(101, 140), (301, 140)], 0)),
        (30, at(&[(101, 140)], 0)),
        (40, at(&[(150, 140)], 0)),
        (250, at(&[], 0)),
    ];
    let gestures = play(&steps);
    assert!(gestures[0].has_begun);
    assert!(gestures[1].scroll_y > 200 && gestures[1].scroll_x == 0);
    assert!(gestures.iter().any(|g| g.has_ended));
    assert!(gestures.iter().all(|g| (g.x, g.y) == (0, 0) && !g.is_tap));
}

#[test]
fn taps_click_with_the_button_of_their_fingers() {
    for (fingers, button) in [
        (vec![(100, 100)], 1),
        (vec![(100, 100), (300, 100)], 2),
        (vec![(1, 1), (2, 2), (3, 3)], 4),
    ] {
        let gestures = play(&[(0, at(&fingers, 0)), (60, at(&[], 0))]);
        let taps: Vec<u8> = gestures.iter().filter(|g| g.is_tap).map(|g| g.buttons).collect();
        assert_eq!(taps, [button, 0]);
    }
}

#[test]
fn a_long_or_moving_touch_is_no_tap() {
    let long = play(&[(0, at(&[(100, 100)], 0)), (500, at(&[], 0))]);
    let moving = play(&[(0, at(&[(100, 100)], 0)), (50, at(&[(180, 100)], 0)), (90, at(&[], 0))]);
    assert!(long.iter().chain(&moving).all(|g| !g.is_tap));
}

#[test]
fn a_press_keeps_its_button_until_the_release() {
    let steps = [
        (0, at(&[(100, 100), (300, 100)], 1)),
        (10, at(&[(100, 100)], 1)),
        (30, at(&[(100, 100)], 0)),
        (40, at(&[], 0)),
    ];
    let buttons: Vec<u8> = play(&steps).iter().map(|g| g.buttons).collect();
    assert_eq!(buttons, [2, 0]);
}

fn three(x: i32, y: i32) -> Contacts {
    at(&[(x, y), (x + 200, y), (x + 400, y)], 0)
}

#[test]
fn three_fingers_swipe_up() {
    let mut steps = vec![(0, at(&[(100, 500), (300, 500)], 0))];
    steps.extend((1..=10).map(|i| (10 * i, three(100, 500 - 20 * i as i32))));
    steps.extend([
        (110, at(&[(100, 300), (300, 280)], 0)),
        (120, at(&[(100, 300)], 0)),
        (130, at(&[], 0)),
    ]);
    let gestures = play(&steps);
    let swipes: Vec<&Gesture> = gestures.iter().filter(|g| g.is_swipe).collect();
    assert!(swipes.first().unwrap().has_begun && swipes.last().unwrap().has_ended);
    let climbed: i32 = swipes.iter().map(|g| g.scroll_y).sum();
    assert!(climbed < -1500, "{climbed}");
    assert!(gestures.iter().all(|g| !g.is_tap && (g.x, g.y) == (0, 0)));
    assert!(gestures.iter().filter(|g| !g.is_swipe).all(|g| g.scroll_y == 0));
    assert_eq!(gestures.iter().filter(|g| g.has_begun).count(), 2);
    assert_eq!(gestures.iter().filter(|g| g.has_ended).count(), 2);
}

#[test]
fn three_fingers_sideways_are_no_swipe() {
    let steps: Vec<_> = (0..10).map(|i| (10 * i, three(100 + 20 * i as i32, 500))).collect();
    assert!(play(&steps).iter().all(|g| !g.is_swipe));
}

const PRECISION_TOUCHPAD: &str = "05 0d 09 05 a1 01 85 01 09 22 a1 02 15 00 25 01 09 47 09 42 95 02 75 01 81 02 95 01 \
    75 02 25 03 09 51 81 02 75 01 95 04 81 03 05 01 15 00 26 ff 0f 75 10 95 01 09 30 81 02 09 31 81 02 c0 05 0d 09 22 \
    a1 02 15 00 25 01 09 47 09 42 95 02 75 01 81 02 95 01 75 02 25 03 09 51 81 02 75 01 95 04 81 03 05 01 15 00 26 ff \
    0f 75 10 95 01 09 30 81 02 09 31 81 02 c0 05 0d 09 54 25 7f 95 01 75 08 81 02 05 09 09 01 25 01 75 01 95 01 81 02 \
    95 07 81 03 c0 05 0d 09 0e a1 01 85 03 09 22 a1 02 09 52 15 00 25 0a 75 08 95 01 b1 02 c0 c0";

#[test]
fn a_precision_touchpad_reports_its_fingers() {
    let bytes: Vec<u8> = PRECISION_TOUCHPAD
        .split_whitespace()
        .map(|b| u8::from_str_radix(b, 16).unwrap())
        .collect();
    let layout = parse(&bytes).unwrap();
    assert_eq!(layout.touch_range(), Some((0, 0x0fff)));
    let mode = layout.input_mode().unwrap();
    assert_eq!((mode.report_id, mode.length(), mode.payload()), (3, 2, 0x0303));
    let report = layout.decode(&[1, 0x03, 0x10, 0x01, 0x20, 0x02, 0x07, 0x30, 0x01, 0x40, 0x02, 2, 1]);
    let touches = report.touches.unwrap();
    assert_eq!((report.pointer, touches.count, touches.buttons), (None, 2, 1));
    let expected = [
        Contact {
            id: 0,
            x: 0x110,
            y: 0x220,
        },
        Contact {
            id: 1,
            x: 0x130,
            y: 0x240,
        },
    ];
    assert_eq!(touches.fingers, expected);
    let palm = layout
        .decode(&[1, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0])
        .touches
        .unwrap();
    assert!(palm.fingers.is_empty());
}

#[test]
fn synaptics_packets_show_fingers() {
    let packet = [0x90, 0x21, 0x40, 0xc0, 0x34, 0x56];
    let touch = synaptics::decode(&packet).unwrap();
    assert_eq!((touch.fingers.len(), touch.buttons), (1, 0));
    assert_eq!((touch.fingers[0].x, touch.fingers[0].y), (0x134, 4448 - 0x256));
    assert_eq!(
        synaptics::decode(&[0x80, 0x21, 0x40, 0xc0, 0x34, 0x56])
            .unwrap()
            .fingers
            .len(),
        2
    );
    assert_eq!(
        synaptics::decode(&[0x80, 0x21, 0x05, 0xc0, 0x34, 0x56])
            .unwrap()
            .fingers
            .len(),
        0
    );
    assert!(synaptics::decode(&[0x84, 0x21, 0x05, 0xc4, 0x34, 0x56]).is_none());
    assert!(synaptics::is_aligned(0, 0x90) && !synaptics::is_aligned(0, 0xc0) && !synaptics::is_aligned(3, 0x80));
}
