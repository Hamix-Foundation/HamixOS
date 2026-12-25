#![no_std]
#![no_main]

extern crate alloc;

mod pages;
mod window;

use hxdisplay::{Connection, WindowError};
use hxrt::println;

use window::{Next, Settings};

hxrt::main!(main);

fn run() -> Result<(), WindowError> {
    let connection = Connection::open()?;
    let mut settings = Settings::open(&connection)?;
    settings.redraw()?;
    settings.window.show()?;
    settings.redraw()?;
    println!("nook-settings: ready");
    loop {
        while let Some(event) = connection.event() {
            if let Some(response) = settings.window.handle(event)
                && let Next::Quit = settings.respond(response)
            {
                return Ok(());
            }
        }
        settings.window.tick();
        settings.refresh();
        if settings.window.ui().is_dirty() {
            settings.redraw()?;
        }
        connection.wait();
    }
}

fn main() -> i32 {
    match run() {
        Ok(()) => 0,
        Err(e) => {
            println!("nook-settings: {e:?}");
            1
        }
    }
}
