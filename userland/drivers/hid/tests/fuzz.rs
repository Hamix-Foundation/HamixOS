use hxhid::{Contacts, Keyboard, Touchpad, parse};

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

fn bytes(hex: &str) -> Vec<u8> {
    hex.split_whitespace()
        .map(|b| u8::from_str_radix(b, 16).unwrap())
        .collect()
}

fn use_device(input: &[u8]) {
    let (descriptor, report) = input.split_at(input.len() - input.len().min(64));
    let Ok(layout) = parse(descriptor) else {
        return;
    };
    let mut keyboard = Keyboard::default();
    let mut touchpad = layout.touch_range().map(Touchpad::new);
    for size in [0, 1, 3, 8, report.len()] {
        let decoded = layout.decode(&report[..size.min(report.len())]);
        if let Some(keys) = decoded.keys {
            let _ = keyboard.update(&keys);
        }
    }
    if let Some(touchpad) = touchpad.as_mut() {
        for (now, part) in report.chunks(16).enumerate() {
            if let Some(touches) = layout.decode(part).touches {
                let contacts = Contacts {
                    fingers: touches.fingers,
                    buttons: touches.buttons,
                };
                let _ = touchpad.update(&contacts, now as u64 * 8_000_000);
            }
        }
    }
    let _ = keyboard.release_all();
}

#[test]
fn a_hostile_usb_device_cannot_crash_the_driver() {
    let seeds: Vec<Vec<u8>> = [QEMU_KEYBOARD, QEMU_MOUSE, QEMU_TABLET, CHEAP_RECEIVER, NKRO_KEYBOARD]
        .iter()
        .map(|hex| {
            let mut seed = bytes(hex);
            seed.extend([1, 0, 4, 5, 6, 7, 8, 9].repeat(8));
            seed
        })
        .collect();
    let seeds: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();
    hxfuzz::run("hid", &seeds, use_device);
}
