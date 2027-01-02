#![no_std]
#![no_main]

extern crate alloc;

mod engine;
mod pages;
mod parts;
mod wizard;
mod words;

use hxdisplay::{Connection, WindowError};
use hxrt::println;

use wizard::{Next, Wizard};

hxrt::main!(main);

fn run() -> Result<(), WindowError> {
    let connection = Connection::open()?;
    let mut wizard = Wizard::open(&connection)?;
    wizard.start()?;
    println!("nook-install: ready");
    loop {
        for response in wizard.window.pump()? {
            if let Next::Quit = wizard.respond(response) {
                return Ok(());
            }
        }
        wizard.refresh();
        if wizard.window.ui().is_dirty() {
            wizard.redraw()?;
        }
        connection.wait();
    }
}

fn main() -> i32 {
    match run() {
        Ok(()) => 0,
        Err(e) => {
            println!("nook-install: {e:?}");
            1
        }
    }
}
