#![no_std]
#![no_main]

extern crate alloc;

mod viewer;

use hxdisplay::{Connection, WindowError};
use hxrt::println;

use viewer::{Next, Viewer};

hxrt::main!(main);

fn run() -> Result<(), WindowError> {
    let connection = Connection::open()?;
    let mut viewer = Viewer::open(&connection)?;
    viewer.redraw()?;
    viewer.window.show()?;
    viewer.announce();
    loop {
        for response in viewer.window.pump()? {
            if let Next::Quit = viewer.respond(response) {
                println!("nook-pictures: closed");
                return Ok(());
            }
        }
        viewer.redraw_if_dirty()?;
        connection.wait();
    }
}

fn main() -> i32 {
    match run() {
        Ok(()) => 0,
        Err(e) => {
            println!("nook-pictures: {e:?}");
            1
        }
    }
}
