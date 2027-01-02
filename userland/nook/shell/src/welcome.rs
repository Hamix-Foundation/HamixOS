#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;

use hxdisplay::{Connection, WindowError};
use hxrt::println;
use nook_ui::app::{AppWindow, Frame};
use nook_ui::icons::Icon;
use nook_ui::session::{Launch, Session};
use nook_ui::{NodeId, Response, Role, Spec, Ui, icons};

hxrt::main!(main);

const WIDTH: u32 = 720;
const HEIGHT: u32 = 430;
const SHADOW_MARGIN: u32 = 28;
const INSTALLER: &str = "/bin/nook-install";
const GREETING: &str = "Welcome to HamixOS";
const SUMMARY: &str = "A Unix-like system on the MicroHX capability microkernel";
const ABOUT: &str = concat!("Version ", env!("CARGO_PKG_VERSION"));
const STAYS: &str = "Installing is always possible later from Applications.";
const MISSING: &str = "The installer could not be started.";

struct Welcome {
    try_card: NodeId,
    install_card: NodeId,
    note: NodeId,
}

fn card(ui: &mut Ui, row: NodeId, icon: &Icon, title: &str, text: &str) -> NodeId {
    let card = ui.add(row, Spec::new("button").class("way").role(Role::Button).fraction(500));
    ui.add(card, Spec::image(icon).class("way-picture"));
    ui.add(card, Spec::label(title).class("way-title"));
    ui.add(card, Spec::label(text).class("way-text").wrap());
    card
}

fn build(ui: &mut Ui, root: NodeId) -> Welcome {
    let body = ui.add(root, Spec::new("box").class("welcome-body").grow(1));
    ui.add(body, Spec::image(&icons::LOGO).class("welcome-logo"));
    ui.add(body, Spec::label(GREETING).class("welcome-title"));
    ui.add(body, Spec::label(SUMMARY).class("welcome-summary"));
    let ways = ui.add(body, Spec::new("box").class("ways").row());
    let try_card = card(
        ui,
        ways,
        &icons::DESKTOP,
        "Try HamixOS",
        "Use the system from this medium. Nothing on the computer is changed.",
    );
    let install_card = card(
        ui,
        ways,
        &icons::DISK,
        "Install HamixOS",
        "Put the system on a disk, alone or next to another system.",
    );
    let footer = ui.add(root, Spec::new("box").class("footer").row());
    let note = ui.add(footer, Spec::label(STAYS).class("muted").grow(1));
    ui.add(footer, Spec::label(ABOUT).class("muted"));
    ui.focus(try_card);
    Welcome {
        try_card,
        install_card,
        note,
    }
}

fn become_installer() {
    let Some(session) = Session::connect() else {
        return;
    };
    let error = session.become_program(&Launch {
        path: INSTALLER,
        argv: &[String::from("nook-install")],
        environment: &session.environment(&[]),
        directory: None,
        stdio: [None, None, None],
    });
    println!("nook-welcome: cannot start {INSTALLER}: {error:?}");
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
    for (name, card) in [("install", welcome.install_card), ("ready, try", welcome.try_card)] {
        let place = window.ui().frame(card);
        let target = window.on_screen(place);
        println!(
            "nook-welcome: {name} at {},{}",
            target.x + target.width as i32 / 2,
            target.y + target.height as i32 / 2
        );
    }
    loop {
        for response in window.pump()? {
            match response {
                Response::Clicked(id) if id == welcome.try_card => {
                    println!("nook-welcome: try");
                    return Ok(());
                }
                Response::Clicked(id) if id == welcome.install_card => {
                    println!("nook-welcome: install");
                    become_installer();
                    window.ui().set_text(welcome.note, MISSING);
                }
                _ => {}
            }
        }
        window.redraw_if_dirty()?;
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
