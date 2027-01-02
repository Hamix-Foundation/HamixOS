#![no_std]
#![no_main]

extern crate alloc;

mod carry;
mod compositor;
mod crew;
mod cursor;
mod effects;
mod layouts;
mod margins;
mod outline;
mod overview;
mod pointing;
mod rest;
mod scene;
mod shortcuts;
mod slide;
mod swipe;
mod tiles;

use alloc::sync::Arc;

use hxproto::input;
use hxproto::transport::Listener;
use hxproto::window::Service;
use hxrt::ipc::{Endpoint, Notification};
use hxrt::sync::Mutex;
use hxrt::{println, thread};

use compositor::{Display, Windows};

hxrt::main!(main);

const GPU: &str = "/svc/gpu";
const INPUT: &str = "/svc/input";
const SERVICE: &str = "/svc/display";
const KEYS_BADGE: usize = 1;
const POINTER_BADGE: usize = 2;

fn events(display: Arc<Mutex<Display>>, reader: input::Client, signal: Notification) {
    loop {
        {
            let mut d = display.lock();
            while let Ok(Some(key)) = reader.next() {
                d.key(key);
            }
            while let Ok(Some(motion)) = reader.pointer() {
                d.pointer(motion);
            }
            d.compose();
        }
        signal.wait();
    }
}

const FRAME_NS: u64 = 16_000_000;
const LEAST_PAUSE_NS: u64 = 2_000_000;
const LEAST_REST: u64 = 4;
const TIDY_NS: u64 = 1_000_000_000;

fn animate(display: Arc<Mutex<Display>>, ticks: Notification) {
    loop {
        ticks.wait();
        loop {
            let began = hxrt::time::monotonic_ns();
            if !display.lock().animate() {
                break;
            }
            let spent = hxrt::time::monotonic_ns().saturating_sub(began);
            let _ = hxrt::time::sleep_ns(
                FRAME_NS
                    .saturating_sub(spent)
                    .max(spent / LEAST_REST)
                    .max(LEAST_PAUSE_NS),
            );
        }
    }
}

fn tidy(display: Arc<Mutex<Display>>) {
    while hxrt::time::sleep_ns(TIDY_NS).is_ok() {
        let mut display = display.lock();
        display.end_abandoned();
        display.rest_when_idle();
    }
}

fn subscribe(reader: &input::Client, signal: Notification) -> Option<()> {
    let keys = signal.mint(KEYS_BADGE).ok()?;
    let pointer = signal.mint(POINTER_BADGE).ok()?;
    reader.notify(hxproto::Cap::Slot(keys.0)).ok()?;
    reader.notify_pointer(hxproto::Cap::Slot(pointer.0)).ok()
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let (Some(gpu), Some(input), Some(service)) = (hxrt::lookup(GPU), hxrt::lookup(INPUT), hxrt::lookup(SERVICE))
    else {
        println!("hxdisplay: needs {GPU}, {INPUT} and {SERVICE}");
        return 1;
    };
    let (Ok(reader), Ok(control)) = (
        input::Client::connect(Endpoint(input)),
        input::Client::connect(Endpoint(input)),
    ) else {
        println!("hxdisplay: cannot reach {INPUT}");
        return 1;
    };
    let Ok(ticks) = Notification::new() else {
        println!("hxdisplay: cannot create a notification");
        return 1;
    };
    let display = match Display::new(gpu, control, Endpoint(service), ticks) {
        Ok(d) => d,
        Err(e) => {
            println!("hxdisplay: {e}");
            return 1;
        }
    };
    println!("hxdisplay: screen {}x{}", display.size().width, display.size().height);
    let Ok(signal) = Notification::new() else {
        println!("hxdisplay: cannot create a notification");
        return 1;
    };
    if subscribe(&reader, signal).is_none() {
        println!("hxdisplay: cannot watch {INPUT}");
        return 1;
    }
    let Ok(display) = Mutex::new(display).map(Arc::new) else {
        println!("hxdisplay: cannot create a lock");
        return 1;
    };
    let watcher = display.clone();
    if thread::spawn(move || events(watcher, reader, signal)).is_err() {
        println!("hxdisplay: cannot start the input thread");
        return 1;
    }
    let tidied = display.clone();
    if thread::spawn(move || tidy(tidied)).is_err() {
        println!("hxdisplay: cannot start the tidying thread");
        return 1;
    }
    let animated = display.clone();
    if thread::spawn(move || animate(animated, ticks)).is_err() {
        println!("hxdisplay: cannot start the animation thread");
        return 1;
    }
    match Listener::new(Endpoint(service)) {
        Ok(mut listener) => {
            listener.serve(&mut Service(Windows(display)), |_| false);
            0
        }
        Err(e) => {
            println!("hxdisplay: {e:?}");
            1
        }
    }
}
