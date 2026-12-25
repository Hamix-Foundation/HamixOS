#![no_std]
#![no_main]

use hxproto::Cap;
use hxproto::input::{Client, PointerEvent};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::println;

hxrt::main!(main);

const SERVICE: &str = "/svc/input";

fn report(event: &PointerEvent, buttons: &mut u8) {
    if event.buttons != *buttons {
        *buttons = event.buttons;
        println!("hxinput-probe: buttons {} at {},{}", event.buttons, event.x, event.y);
    }
    if event.wheel != 0 {
        println!("hxinput-probe: wheel {}", event.wheel);
    }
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
    println!("hxinput-probe: watching");
    let mut buttons = 0;
    loop {
        signal.wait();
        while let Ok(Some(event)) = client.pointer() {
            report(&event, &mut buttons);
        }
    }
}
