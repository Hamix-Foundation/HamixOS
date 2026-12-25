#![no_std]
#![no_main]

extern crate alloc;

mod document;
mod editor;

use hxdisplay::{Connection, WindowError};
use hxrt::println;

use editor::{Next, Notepad};

hxrt::main!(main);

fn run() -> Result<(), WindowError> {
    let connection = Connection::open()?;
    let mut notepad = Notepad::open(&connection)?;
    notepad.window.show()?;
    println!("nook-notepad: editing {}", notepad.path());
    loop {
        for response in notepad.window.pump()? {
            if let Next::Quit = notepad.respond(response) {
                println!("nook-notepad: closed");
                return Ok(());
            }
        }
        notepad.window.redraw_if_dirty()?;
        connection.wait();
    }
}

fn main() -> i32 {
    match run() {
        Ok(()) => 0,
        Err(e) => {
            println!("nook-notepad: {e:?}");
            1
        }
    }
}
