use hxhid::{Gesture, Pointer};
use hxproto::input::{ABSOLUTE_MAX, PointerEvent};
use hxproto::input_feed::Client;
use hxrt::ipc::Endpoint;
use hxusbhost::hid::Feed;
use hxusbhost::request::UsbError;

const FEED: &str = "/svc/input-feed";

pub struct Inputs(Option<Client>);

impl Inputs {
    pub fn connect() -> Self {
        Self(hxrt::lookup(FEED).and_then(|service| Client::connect(Endpoint(service)).ok()))
    }
}

const NS_PER_MS: u64 = 1_000_000;

fn scale(value: i32, (min, max): (i32, i32)) -> i32 {
    let span = i64::from(max) - i64::from(min);
    if span <= 0 {
        return 0;
    }
    let offset = i64::from(value.clamp(min, max)) - i64::from(min);
    (offset * i64::from(ABSOLUTE_MAX) / span) as i32
}

impl Feed for Inputs {
    fn attach(&self, repeats: bool) -> Result<Option<u32>, UsbError> {
        self.0
            .as_ref()
            .map(|feed| feed.attach(repeats))
            .transpose()
            .map_err(|_| UsbError::NoMemory)
    }

    fn detach(&self, id: u32) {
        if let Some(feed) = &self.0 {
            let _ = feed.detach(id);
        }
    }

    fn key(&self, id: u32, code: u16, pressed: bool) {
        if let Some(feed) = &self.0 {
            let _ = feed.key(id, code, pressed);
        }
    }

    fn pointer(&self, id: u32, p: &Pointer) {
        let (x, y) = match p.absolute {
            true => (scale(p.x, p.x_range), scale(p.y, p.y_range)),
            false => (p.x, p.y),
        };
        let event = PointerEvent {
            absolute: p.absolute,
            x,
            y,
            wheel: p.wheel,
            buttons: p.buttons,
            ..PointerEvent::default()
        };
        if let Some(feed) = &self.0 {
            let _ = feed.pointer(id, event);
        }
    }

    fn gesture(&self, id: u32, gesture: &Gesture) {
        if let Some(feed) = &self.0 {
            let _ = feed.pointer(id, PointerEvent::from(gesture));
        }
    }

    fn now_ms(&self) -> u64 {
        hxrt::time::monotonic_ns() / NS_PER_MS
    }
}
