#![no_std]
#![no_main]

extern crate alloc;

mod class;
mod function;
#[cfg_attr(feature = "orangepi-zero2w", path = "sunxi.rs")]
mod onboard;
mod service;

use alloc::sync::Arc;

use hxproto::device::Service;
use hxproto::platform;
use hxproto::transport::Listener;
use hxrt::ipc::Endpoint;
use hxrt::sync::Mutex;
use hxrt::{println, thread};

use class::Class;
use service::{Devices, Door};

hxrt::main!(main);

const PLATFORM: &str = "/svc/platform";

fn serve(class: Class, endpoint: Endpoint, devices: Arc<Mutex<Devices>>) {
    match Listener::new(endpoint) {
        Ok(mut listener) => listener.serve(&mut Service(Door { class, devices }), |_| false),
        Err(e) => println!("hxdev: {}: listener: {e:?}", class.name()),
    }
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let Some(platform) = hxrt::lookup(PLATFORM) else {
        println!("hxdev: needs {PLATFORM}");
        return 1;
    };
    let Ok(platform) = platform::Client::connect(Endpoint(platform)) else {
        println!("hxdev: cannot reach {PLATFORM}");
        return 1;
    };
    let devices = Devices::discover(platform);
    println!("hxdev: {} PCI functions for drivers", devices.count());
    if devices.count_onboard() > 0 {
        println!("hxdev: {} onboard controllers", devices.count_onboard());
    }
    let Ok(devices) = Mutex::new(devices) else {
        println!("hxdev: cannot create a lock");
        return 1;
    };
    let devices = Arc::new(devices);
    let mut doors = alloc::vec::Vec::new();
    for class in Class::ALL {
        let Some(endpoint) = hxrt::lookup(class.name()) else {
            continue;
        };
        let shared = devices.clone();
        match thread::spawn(move || serve(class, Endpoint(endpoint), shared)) {
            Ok(door) => doors.push(door),
            Err(e) => println!("hxdev: {}: {e:?}", class.name()),
        }
    }
    doors.into_iter().for_each(|door| door.join());
    1
}
