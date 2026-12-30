#![no_std]
#![no_main]

use hxdisplay::{Connection, WindowError};
use hxrt::println;
use nook_ui::app::{AppWindow, Frame};
use nook_ui::session::processor_name;
use nook_ui::{Response, Spec, icons};

hxrt::main!(main);

const WIDTH: u32 = 420;
const HEIGHT: u32 = 364;
const SHADOW_MARGIN: u32 = 24;
const VERSION: &str = concat!("HamixOS ", env!("CARGO_PKG_VERSION"));
const KERNEL: &str = "MicroHX capability microkernel";
const ARCH: &str = match (cfg!(target_arch = "x86_64"), cfg!(target_arch = "aarch64")) {
    (true, _) => "Architecture: x86_64",
    (_, true) => "Architecture: aarch64",
    _ => "Architecture: riscv64",
};

fn run() -> Result<(), WindowError> {
    let connection = Connection::open()?;
    let frame = Frame {
        class: "about-window",
        title: Some("About HamixOS"),
        width: WIDTH,
        height: HEIGHT,
        margin: SHADOW_MARGIN,
        resizable: false,
    };
    let mut window = AppWindow::open(&connection, frame)?;
    window.identify("nook-about");
    let content = window.content();
    let ui = window.ui();
    let page = ui.add(content, Spec::new("box").class("about").grow(1));
    ui.add(page, Spec::image(&icons::LOGO).class("about-logo"));
    ui.add(page, Spec::label(VERSION).class("version"));
    ui.add(page, Spec::label(KERNEL).class("muted"));
    ui.add(page, Spec::label(ARCH).class("muted"));
    if let Some(processor) = processor_name() {
        ui.add(page, Spec::label(&processor).class("muted"));
    }
    ui.add(page, Spec::label("Desktop: Nook").class("muted").icon(&icons::NOOK));
    let footer = ui.add(content, Spec::new("box").class("footer").row());
    ui.add(footer, Spec::new("box").grow(1));
    let close = ui.add(footer, Spec::button("Close").class("primary"));
    ui.focus(close);
    window.show()?;
    println!("nook-about: ready");
    loop {
        for response in window.pump()? {
            match response {
                Response::Close => return Ok(()),
                Response::Clicked(id) if id == close => return Ok(()),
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
            println!("nook-about: {e:?}");
            1
        }
    }
}
