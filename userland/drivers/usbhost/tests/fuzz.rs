use std::cell::Cell;
use std::fmt;

use hxhid::{Gesture, Pointer};
use hxusbhost::hid::{Feed, Host, interfaces, open};
use hxusbhost::request::{Request, UsbError};

const KEYBOARD: &[u8] = &[
    9, 2, 34, 0, 1, 1, 0, 0xa0, 50, 9, 4, 0, 0, 1, 3, 1, 1, 0, 9, 0x21, 0x11, 1, 0, 1, 0x22, 63, 0, 7, 5, 0x81, 3, 8,
    0, 10,
];
const TWO_INTERFACES: &[u8] = &[
    9, 2, 59, 0, 2, 1, 0, 0xa0, 50, 9, 4, 0, 0, 1, 3, 1, 1, 0, 9, 0x21, 0x11, 1, 0, 1, 0x22, 0, 0, 7, 5, 0x81, 3, 8, 0,
    10, 9, 4, 1, 0, 1, 3, 0, 0, 0, 9, 0x21, 0x11, 1, 0, 1, 0x22, 52, 0, 7, 5, 0x82, 3, 64, 0, 1,
];
const MOUSE_REPORT: &[u8] = &[
    5, 1, 9, 2, 0xa1, 1, 9, 1, 0xa1, 0, 5, 9, 0x19, 1, 0x29, 3, 0x15, 0, 0x25, 1, 0x95, 3, 0x75, 1, 0x81, 2, 0x95, 1,
    0x75, 5, 0x81, 1, 5, 1, 9, 0x30, 9, 0x31, 9, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 8, 0x95, 3, 0x81, 6, 0xc0, 0xc0,
];
const SPLIT: usize = 64;

#[derive(Default)]
struct Deaf {
    attached: Cell<u32>,
}

impl Feed for Deaf {
    fn attach(&self, _: bool) -> Result<Option<u32>, UsbError> {
        self.attached.set(self.attached.get() + 1);
        Ok(Some(self.attached.get()))
    }

    fn detach(&self, _: u32) {
        self.attached.set(self.attached.get() - 1);
    }

    fn key(&self, _: u32, _: u16, _: bool) {}

    fn pointer(&self, _: u32, _: &Pointer) {}

    fn gesture(&self, _: u32, _: &Gesture) {}

    fn now_ms(&self) -> u64 {
        7
    }
}

struct Hostile<'a> {
    feed: Deaf,
    answer: &'a [u8],
}

impl Host for Hostile<'_> {
    type Feed = Deaf;

    fn request(&mut self, _: u8, request: Request) -> Result<Vec<u8>, UsbError> {
        match self.answer.first() {
            Some(0xff) => Err(UsbError::Timeout),
            _ => Ok(self.answer[..self.answer.len().min(request.length.into())].to_vec()),
        }
    }

    fn feed(&self) -> &Deaf {
        &self.feed
    }

    fn say(&self, _: fmt::Arguments) {}
}

fn plug_in(input: &[u8]) {
    let (configuration, answer) = input.split_at(input.len().min(SPLIT));
    let mut host = Hostile {
        feed: Deaf::default(),
        answer,
    };
    for interface in interfaces(configuration) {
        assert!(interface.packet != 0);
        let Ok(mut reader) = open(&mut host, 1, &interface) else {
            continue;
        };
        for report in [&[][..], &answer[..answer.len().min(8)], answer, configuration] {
            reader.report(report, &host.feed);
        }
        reader.detach(&host.feed);
    }
    assert_eq!(host.feed.attached.get(), 0);
}

#[test]
fn a_hostile_device_cannot_crash_the_host() {
    let seeds: Vec<Vec<u8>> = [KEYBOARD, TWO_INTERFACES]
        .iter()
        .map(|configuration| {
            let mut seed = configuration.to_vec();
            seed.resize(SPLIT, 0);
            seed.extend(MOUSE_REPORT);
            seed
        })
        .collect();
    let seeds: Vec<&[u8]> = seeds.iter().map(Vec::as_slice).collect();
    hxfuzz::run("usb-descriptors", &seeds, plug_in);
}
