#![no_std]
#![no_main]

extern crate alloc;

mod browser;
mod model;

use hxdisplay::{Connection, WindowError};
use hxrt::println;

use browser::{Files, Next};

hxrt::main!(main);

fn run() -> Result<(), WindowError> {
    let connection = Connection::open()?;
    let mut files = Files::open(&connection)?;
    files.window.show()?;
    println!("nook-files: browsing {}", files.directory());
    loop {
        for response in files.window.pump()? {
            if let Next::Quit = files.respond(response) {
                println!("nook-files: closed");
                return Ok(());
            }
        }
        files.reap();
        files.window.redraw_if_dirty()?;
        files.announce_layout();
        connection.wait();
    }
}

fn main() -> i32 {
    match run() {
        Ok(()) => 0,
        Err(e) => {
            println!("nook-files: {e:?}");
            1
        }
    }
}
