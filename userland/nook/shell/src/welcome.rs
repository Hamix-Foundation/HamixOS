#![no_std]
#![no_main]

use hxdisplay::{Connection, WindowError};
use hxrt::println;
use nook_ui::app::{AppWindow, Frame};
use nook_ui::{NodeId, Response, Spec, Ui};

hxrt::main!(main);

const WIDTH: u32 = 760;
const HEIGHT: u32 = 460;
const SHADOW_MARGIN: u32 = 28;
const LANGUAGES: [&str; 1] = ["English"];
const GREETING: &str = "Welcome to HamixOS";
const SUMMARY: &str = "A Unix-like system on the MicroHX capability microkernel.";
const DETAILS: &str = "Try HamixOS straight from this medium: nothing on your computer is changed. \
                       Installing to a disk will be possible in a later release.";

struct Welcome {
    try_button: NodeId,
}

fn build(ui: &mut Ui, root: NodeId) -> Welcome {
    let body = ui.add(root, Spec::new("box").class("body").row().grow(1));
    let sidebar = ui.add(body, Spec::new("box").class("sidebar"));
    ui.add(sidebar, Spec::label("LANGUAGE").class("side-title"));
    let list = ui.add(sidebar, Spec::new("list").scroll().grow(1));
    for (index, language) in LANGUAGES.iter().enumerate() {
        ui.add(list, Spec::item(language).checked(index == 0));
    }
    let main = ui.add(body, Spec::new("box").class("main").grow(1));
    ui.add(main, Spec::label(GREETING).class("title"));
    ui.add(main, Spec::label(SUMMARY).class("subtitle").wrap());
    ui.add(main, Spec::label(DETAILS).class("muted").wrap());
    let footer = ui.add(root, Spec::new("box").class("footer").row());
    ui.add(footer, Spec::new("box").grow(1));
    ui.add(footer, Spec::button("Install").class("install").disabled(true));
    let try_button = ui.add(footer, Spec::button("Try").class("primary"));
    ui.focus(try_button);
    Welcome { try_button }
}

fn run() -> Result<(), WindowError> {
    let connection = Connection::open()?;
    let frame = Frame {
        class: "welcome",
        title: None,
        width: WIDTH,
        height: HEIGHT,
        resizable: false,
        margin: SHADOW_MARGIN,
    };
    let mut window = AppWindow::open(&connection, frame)?;
    let content = window.content();
    let welcome = build(window.ui(), content);
    window.show()?;
    let button = window.ui().frame(welcome.try_button);
    let target = window.on_screen(button);
    println!(
        "nook-welcome: ready, try at {},{}",
        target.x + target.width as i32 / 2,
        target.y + target.height as i32 / 2
    );
    loop {
        for response in window.pump()? {
            match response {
                Response::Clicked(id) if id == welcome.try_button => {
                    println!("nook-welcome: try");
                    return Ok(());
                }
                _ => {}
            }
        }
        connection.wait();
    }
}

fn main() -> i32 {
    match run() {
        Ok(()) => 0,
        Err(e) => {
            println!("nook-welcome: {e:?}");
            1
        }
    }
}
