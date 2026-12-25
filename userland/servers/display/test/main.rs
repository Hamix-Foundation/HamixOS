#![no_std]
#![no_main]

use hxdisplay::{Connection, Window, WindowError};
use hxdraw::{Color, Rect};
use hxproto::window::{BUTTONS, FOCUS_IN, KEY};
use hxrt::println;

hxrt::main!(main);

const WIDTH: u32 = 160;
const HEIGHT: u32 = 120;
const FIRST_AT: (i32, i32) = (40, 40);
const SECOND_AT: (i32, i32) = (120, 100);
const QUIT_KEY: u16 = 16;
const PRESSED: u32 = 1;

fn painted<'c>(connection: &'c Connection, at: (i32, i32), color: Color) -> Result<Window<'c>, WindowError> {
    let mut window = connection.create(WIDTH, HEIGHT)?;
    {
        let mut pixels = window.pixels()?;
        pixels.fill(Rect::sized(WIDTH, HEIGHT), color);
        pixels.outline(Rect::sized(WIDTH, HEIGHT), 2, Color::WHITE);
    }
    window.place(at.0, at.1)?;
    window.show(true)?;
    window.commit_all()?;
    Ok(window)
}

fn run() -> Result<(), WindowError> {
    let connection = Connection::open()?;
    let screen = connection.screen()?;
    println!("hxdisplay-test: screen {}x{}", screen.width, screen.height);
    let first = painted(&connection, FIRST_AT, Color::rgb(0xff, 0, 0))?;
    let second = painted(&connection, SECOND_AT, Color::rgba(0, 0, 0xff, 0x80))?;
    println!("hxdisplay-test: ready {} {}", first.id(), second.id());
    loop {
        while let Some(event) = connection.event() {
            match event.kind {
                FOCUS_IN => println!("hxdisplay-test: focus {}", event.surface),
                BUTTONS => println!(
                    "hxdisplay-test: buttons {} on {} at {},{}",
                    event.value, event.surface, event.x, event.y
                ),
                KEY if event.value == PRESSED => {
                    println!("hxdisplay-test: key {} on {}", event.code, event.surface);
                    if event.code == QUIT_KEY {
                        drop(second);
                        drop(first);
                        return Ok(());
                    }
                }
                _ => {}
            }
        }
        connection.wait();
    }
}

fn main() -> i32 {
    match run() {
        Ok(()) => {
            println!("hxdisplay-test: done");
            0
        }
        Err(e) => {
            println!("hxdisplay-test: {e:?}");
            1
        }
    }
}
