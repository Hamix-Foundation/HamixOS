#![no_std]
#![no_main]

extern crate alloc;

mod request;

use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::Rect;
use hxproto::proc::STDOUT;
use hxproto::vfs;
use hxrt::println;
use nook_ui::app::{Anchor, AppWindow, Choice, FileChoice, FileDialog, MenuItem, PopupMenu, home_directory};

use request::{Kind, Request, UsageError};

hxrt::main!(main);

const CHOSEN: i32 = 0;
const CANCELLED: i32 = 1;
const USAGE: i32 = 2;
const FAILED: i32 = 3;

fn answer(text: &str) -> i32 {
    let mut line = Vec::from(text.as_bytes());
    line.push(b'\n');
    match vfs::stream(STDOUT).map(|out| out.write_all(&line)) {
        Some(Ok(())) => CHOSEN,
        _ => FAILED,
    }
}

fn wait_for<T>(connection: &Connection, mut step: impl FnMut() -> Option<T>) -> T {
    loop {
        if let Some(found) = step() {
            return found;
        }
        connection.wait();
    }
}

fn choose_file(connection: &Connection, request: &Request, mode: nook_ui::app::FileMode) -> Result<i32, WindowError> {
    let start = request
        .directory
        .clone()
        .or_else(home_directory)
        .unwrap_or_else(|| String::from("/"));
    let title = request.title.as_deref().unwrap_or(match mode {
        nook_ui::app::FileMode::Open => "Open File",
        nook_ui::app::FileMode::Save => "Save File",
        nook_ui::app::FileMode::Folder => "Choose Folder",
    });
    let suggested = request.name.as_deref().unwrap_or("");
    let mut dialog = FileDialog::open(connection, mode, title, &start, suggested)?;
    let screen = connection.work_area()?;
    dialog.place_over(Rect::new(screen.x, screen.y, screen.width, screen.height))?;
    dialog.window().redraw()?;
    println!("nook-dialog: file chooser in {}", dialog.directory());
    let choice = wait_for(connection, || {
        let mut found = None;
        while let Some(event) = connection.event() {
            if found.is_none() && dialog.owns(&event) {
                found = dialog.handle(event);
            }
        }
        dialog.window().tick();
        found
    });
    dialog.close();
    println!("nook-dialog: file chooser answered");
    Ok(match choice {
        FileChoice::Chosen(path) => answer(&path),
        FileChoice::Cancelled => CANCELLED,
    })
}

fn menu_items(labels: &[String]) -> Vec<MenuItem> {
    let mut command = 0;
    labels
        .iter()
        .map(|label| match label.as_str() {
            "-" => MenuItem::Separator,
            _ => {
                command += 1;
                match label.strip_prefix('!') {
                    Some(dimmed) => MenuItem::action(dimmed, command).enabled(false),
                    None => MenuItem::action(label, command),
                }
            }
        })
        .collect()
}

fn chosen_label(items: &[MenuItem], command: u32) -> Option<&str> {
    items.iter().find_map(|item| match item {
        MenuItem::Action(action) if action.command == command => Some(action.label.as_str()),
        _ => None,
    })
}

fn pop_menu(connection: &Connection, request: &Request) -> Result<i32, WindowError> {
    let items = menu_items(&request.items);
    let (x, y) = match request.at {
        Some(at) => at,
        None => {
            let pointer = connection.pointer()?;
            (pointer.x, pointer.y)
        }
    };
    let screen = connection.work_area()?;
    let mut menu = PopupMenu::new(connection)?;
    menu.show(
        Anchor::Point(x, y),
        Rect::new(screen.x, screen.y, screen.width, screen.height),
        &items,
    )?;
    let window: &mut AppWindow = menu.window();
    window.redraw()?;
    println!("nook-dialog: menu at {x},{y}");
    let choice = wait_for(connection, || {
        let mut found = None;
        while let Some(event) = connection.event() {
            if found.is_none() && menu.owns(&event) {
                found = menu.handle(event);
            }
        }
        menu.tick();
        if found.is_none() && menu.settle() {
            found = Some(Choice::Dismissed);
        }
        found
    });
    let _ = menu.hide();
    println!("nook-dialog: menu answered");
    Ok(match choice {
        Choice::Chosen(command) => match (request.index, chosen_label(&items, command)) {
            (true, _) => answer(&alloc::format!("{}", command - 1)),
            (false, Some(label)) => answer(label),
            (false, None) => CANCELLED,
        },
        Choice::Dismissed => CANCELLED,
    })
}

fn run(request: Request) -> Result<i32, WindowError> {
    let connection = Connection::open()?;
    match request.kind {
        Kind::File(mode) => choose_file(&connection, &request, mode),
        Kind::Menu => pop_menu(&connection, &request),
    }
}

fn main() -> i32 {
    let request = match Request::parse(hxrt::args().skip(1)) {
        Ok(request) => request,
        Err(UsageError(problem)) => {
            println!("nook-dialog: {problem}");
            println!("{}", request::USAGE);
            return USAGE;
        }
    };
    match run(request) {
        Ok(code) => code,
        Err(e) => {
            println!("nook-dialog: {e:?}");
            FAILED
        }
    }
}
