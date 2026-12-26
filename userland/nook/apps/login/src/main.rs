#![no_std]
#![no_main]

extern crate alloc;

mod broker;
mod screen;

use hxdisplay::{Connection, WindowError};
use hxrt::println;

use broker::Broker;
use screen::{LoginScreen, Next};

hxrt::main!(main);

const BROKER_WAKER_BIT: u32 = 2;

fn run() -> Result<(), WindowError> {
    let connection = Connection::open()?;
    let waker = connection.waker_for(BROKER_WAKER_BIT)?;
    let broker = Broker::start(waker).ok_or(WindowError::NoMemory)?;
    let mut screen = LoginScreen::open(&connection)?;
    loop {
        for news in broker.news() {
            if let Next::Leave = screen.learn(news)? {
                return Ok(());
            }
        }
        for response in screen.window.pump()? {
            screen.respond(response);
        }
        screen.window.redraw_if_dirty()?;
        connection.wait();
    }
}

fn main() -> i32 {
    match run() {
        Ok(()) => 0,
        Err(e) => {
            println!("nook-dm: {e:?}");
            1
        }
    }
}
