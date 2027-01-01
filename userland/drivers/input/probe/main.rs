#![no_std]
#![no_main]

use hxproto::Cap;
use hxproto::input::{Client, PointerEvent, SCROLL_UNIT, TOUCH_BEGAN, TOUCH_ENDED, TOUCH_SWIPE, TOUCHPAD};
use hxproto::{input_feed, window};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::{println, thread, time};

hxrt::main!(main);

const SERVICE: &str = "/svc/input";
const FEED: &str = "/svc/input-feed";
const DISPLAY: &str = "/svc/display";
const SWIPES_ON: u8 = 3;
const LOOK_NS: u64 = 200_000_000;
const REPORT_NS: u64 = 10_000_000;
const REST_NS: u64 = 1_500_000_000;
const SWIPE_REPORTS: i32 = 24;
const SWIPE_STEP: i32 = 10 * SCROLL_UNIT;

fn report(event: &PointerEvent, buttons: &mut u8) {
    if event.buttons != *buttons {
        *buttons = event.buttons;
        println!("hxinput-probe: buttons {} at {},{}", event.buttons, event.x, event.y);
    }
    if event.wheel != 0 {
        println!("hxinput-probe: wheel {}", event.wheel);
    }
}

fn swipe(feed: &input_feed::Client, device: u32, step: i32) {
    let send = |scroll_y: i32, phase: u8| {
        let touch = TOUCHPAD | TOUCH_SWIPE | phase;
        let event = PointerEvent {
            scroll_y,
            touch,
            ..PointerEvent::default()
        };
        let _ = feed.pointer(device, event);
        let _ = time::sleep_ns(REPORT_NS);
    };
    send(0, TOUCH_BEGAN);
    (0..SWIPE_REPORTS).for_each(|_| send(step, 0));
    send(0, TOUCH_ENDED);
}

fn swipe_on_request(feed: input_feed::Client, display: window::Client) {
    let Ok(device) = feed.attach(false) else {
        return;
    };
    let mut is_done = false;
    while time::sleep_ns(LOOK_NS).is_ok() {
        let is_asked = display.desktops().is_ok_and(|all| all.current == SWIPES_ON);
        if is_asked && !is_done {
            println!("hxinput-probe: swiping up");
            swipe(&feed, device, -SWIPE_STEP);
            let _ = time::sleep_ns(REST_NS);
            println!("hxinput-probe: swiping down");
            swipe(&feed, device, SWIPE_STEP);
        }
        is_done = is_asked;
    }
}

fn start_swiper() -> Option<()> {
    let feed = input_feed::Client::connect(Endpoint(hxrt::lookup(FEED)?)).ok()?;
    let display = window::Client::connect(Endpoint(hxrt::lookup(DISPLAY)?)).ok()?;
    thread::spawn(move || swipe_on_request(feed, display)).ok().map(|_| ())
}

fn main() -> i32 {
    let Some(service) = hxrt::lookup(SERVICE) else {
        println!("hxinput-probe: needs {SERVICE}");
        return 1;
    };
    let (Ok(client), Ok(signal)) = (Client::connect(Endpoint(service)), Notification::new()) else {
        println!("hxinput-probe: cannot reach {SERVICE}");
        return 1;
    };
    if client.notify_pointer(Cap::Slot(signal.0)).is_err() {
        println!("hxinput-probe: cannot watch the pointer");
        return 1;
    }
    if start_swiper().is_none() {
        println!("hxinput-probe: cannot swipe");
    }
    println!("hxinput-probe: watching");
    let mut buttons = 0;
    loop {
        signal.wait();
        while let Ok(Some(event)) = client.pointer() {
            report(&event, &mut buttons);
        }
    }
}
