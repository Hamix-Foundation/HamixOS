use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::{Image, ImageMut, Rect};
use hximage::Bitmap;
use hxrt::println;
use nook_pictures_view::{Placement, Size, View, is_picture};
use nook_ui::app::{AppWindow, FileMode, Frame, Menu, MenuItem, home_directory, join, list_dir, parent_of, read_bytes};
use nook_ui::{Key, NodeId, Response, ScrollStep, Spec, Ui, icons};

const WIDTH: u32 = 880;
const HEIGHT: u32 = 600;
const SHADOW_MARGIN: u32 = 24;
const OPAQUE: u32 = 256;
const PAN_STEP: i32 = 60;
const WALLPAPERS: &str = "/usr/share/nook/wallpapers";

const OPEN: u32 = 1;
const QUIT: u32 = 2;
const PREVIOUS: u32 = 3;
const NEXT: u32 = 4;
const ZOOM_IN: u32 = 5;
const ZOOM_OUT: u32 = 6;
const FIT: u32 = 7;
const ACTUAL: u32 = 8;
const ABOUT: u32 = 9;

const OPEN_DIALOG: u32 = 1;
const ABOUT_DIALOG: u32 = 2;
const ACCEPTED: usize = 0;

pub enum Next {
    Stay,
    Quit,
}

struct Tools {
    open: NodeId,
    previous: NodeId,
    next: NodeId,
}

pub struct Viewer<'c> {
    pub window: AppWindow<'c>,
    path: Option<String>,
    picture: Option<Bitmap>,
    shown: Option<Bitmap>,
    view: View,
    is_stale: bool,
    stage: NodeId,
    name: NodeId,
    facts: NodeId,
    zoom: NodeId,
    tools: Tools,
}

fn menus() -> Vec<Menu> {
    vec![
        Menu::new("File")
            .item(MenuItem::action("Open…", OPEN).shortcut('o').icon(&icons::OPEN))
            .separator()
            .item(MenuItem::action("Quit", QUIT).shortcut('q')),
        Menu::new("View")
            .item(MenuItem::action("Previous", PREVIOUS))
            .item(MenuItem::action("Next", NEXT))
            .separator()
            .item(MenuItem::action("Zoom In", ZOOM_IN).shortcut('='))
            .item(MenuItem::action("Zoom Out", ZOOM_OUT).shortcut('-'))
            .item(MenuItem::action("Fit to Window", FIT).shortcut('0'))
            .item(MenuItem::action("Actual Size", ACTUAL).shortcut('1')),
        Menu::new("Help").item(MenuItem::action("About Pictures", ABOUT).icon(&icons::ABOUT)),
    ]
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn size_of(picture: &Bitmap) -> Size {
    Size {
        width: picture.width,
        height: picture.height,
    }
}

fn paint(target: &mut ImageMut, picture: &Bitmap, stage: Rect, place: &Placement) {
    let Ok(source) = Image::new(&picture.pixels, picture.width, picture.height, picture.width as usize) else {
        return;
    };
    let whole = target.clip();
    target.set_clip(whole.intersect(&stage));
    let Size { width, height } = place.size;
    target.stretch(
        &source,
        Rect::new(stage.x + place.x, stage.y + place.y, width, height),
        OPAQUE,
    );
    target.set_clip(whole);
}

impl<'c> Viewer<'c> {
    pub fn open(connection: &'c Connection) -> Result<Self, WindowError> {
        let frame = Frame {
            class: "pictures",
            title: Some("Pictures"),
            width: WIDTH,
            height: HEIGHT,
            margin: SHADOW_MARGIN,
            resizable: true,
        };
        let mut window = AppWindow::open(connection, frame)?;
        window.set_brand("Pictures", &icons::PICTURES);
        window.set_menu(menus());
        let (content, header) = (window.content(), window.header());
        let ui = window.ui();
        let name = ui.add(header, Spec::label("").class("document").grow(1).shrink());
        let tools = Tools {
            open: ui.add_tool(header, &icons::OPEN, "Open (Ctrl+O)"),
            previous: ui.add_tool(header, &icons::BACK, "Previous picture (Left)"),
            next: ui.add_tool(header, &icons::FORWARD, "Next picture (Right)"),
        };
        let stage = ui.add(content, Spec::new("box").class("stage").grow(1));
        let bar = ui.add_statusbar(content);
        let facts = ui.add(bar, Spec::label("").grow(1));
        let zoom = ui.add(bar, Spec::label("").class("position"));
        let mut viewer = Self {
            window,
            path: None,
            picture: None,
            shown: None,
            view: View::default(),
            is_stale: true,
            stage,
            name,
            facts,
            zoom,
            tools,
        };
        let given = hxrt::args().nth(1).and_then(|path| core::str::from_utf8(path).ok());
        match given {
            Some(path) => viewer.load(String::from(path)),
            None => viewer.describe("Open a picture to look at it"),
        }
        Ok(viewer)
    }

    pub fn announce(&mut self) {
        let stage = self.stage_on_screen();
        println!(
            "nook-pictures: stage at {},{} {}x{}",
            stage.x, stage.y, stage.width, stage.height
        );
    }

    fn stage_on_screen(&self) -> Rect {
        self.window.on_screen(self.window.frame_of(self.stage))
    }

    fn describe(&mut self, facts: &str) {
        let name = self.path.as_deref().map_or("", name_of);
        let title = if name.is_empty() {
            String::from("Pictures")
        } else {
            format!("{name} — Pictures")
        };
        let name = String::from(name);
        self.window.set_title(&title);
        let ui = self.window.ui();
        ui.set_text(self.name, &name);
        ui.set_text(self.facts, facts);
    }

    fn load(&mut self, path: String) {
        let decoded = read_bytes(&path).ok_or("cannot be read").and_then(|bytes| {
            hximage::decode(&bytes).map_err(|e| {
                println!("nook-pictures: {path}: {e:?}");
                "is not a picture this program knows"
            })
        });
        let name = String::from(name_of(&path));
        self.path = Some(path);
        self.shown = None;
        self.view = View::default();
        self.is_stale = true;
        match decoded {
            Ok(picture) => {
                println!("nook-pictures: showing {name} {}x{}", picture.width, picture.height);
                self.describe(&format!("{} × {}", picture.width, picture.height));
                self.picture = Some(picture);
            }
            Err(reason) => {
                println!("nook-pictures: {name} {reason}");
                self.picture = None;
                self.describe(&format!("{name} {reason}"));
            }
        }
    }

    fn step(&mut self, is_forward: bool) {
        let Some(path) = &self.path else {
            return;
        };
        let directory = parent_of(path);
        let mut names: Vec<String> = list_dir(&directory)
            .into_iter()
            .filter(|name| is_picture(name))
            .collect();
        names.sort_unstable();
        let here = names.iter().position(|name| name == name_of(path));
        let count = names.len();
        let wanted = match (here, is_forward) {
            _ if count == 0 => return,
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
            (None, _) => 0,
        };
        if here != Some(wanted) {
            self.load(join(&directory, &names[wanted]));
        }
    }

    fn room(&self) -> Size {
        let stage = self.window.frame_of(self.stage);
        Size {
            width: stage.width,
            height: stage.height,
        }
    }

    fn look(&mut self, change: impl FnOnce(&mut View, Size, Size)) {
        let room = self.room();
        if let Some(picture) = &self.picture {
            change(&mut self.view, size_of(picture), room);
            self.is_stale = true;
        }
    }

    fn pan(&mut self, x: i32, y: i32) {
        self.look(|view, picture, room| view.move_by((x, y), picture, room));
    }

    pub fn redraw_if_dirty(&mut self) -> Result<(), WindowError> {
        match self.is_stale || self.window.needs_redraw() {
            true => self.redraw(),
            false => Ok(()),
        }
    }

    pub fn redraw(&mut self) -> Result<(), WindowError> {
        if self.is_stale {
            self.window.ui().mark_dirty();
        }
        let (stage, view) = (self.stage, self.view);
        let (picture, shown) = (&self.picture, &mut self.shown);
        let mut percent = 0;
        self.window.redraw_with(|target: &mut ImageMut, ui: &Ui| {
            let (Some(picture), frame) = (picture, ui.frame(stage)) else {
                return;
            };
            let room = Size {
                width: frame.width,
                height: frame.height,
            };
            let place = view.placement(size_of(picture), room);
            percent = view.percent(size_of(picture), room);
            let is_smaller = place.size.width < picture.width;
            if is_smaller && shown.as_ref().is_none_or(|shown| size_of(shown) != place.size) {
                *shown = picture.resized(place.size.width, place.size.height).ok();
            }
            match shown.as_ref().filter(|_| is_smaller) {
                Some(shown) => paint(target, shown, frame, &place),
                None => paint(target, picture, frame, &place),
            }
        })?;
        self.is_stale = false;
        let text = if percent == 0 {
            String::new()
        } else {
            format!("{percent}%")
        };
        if self.window.ui().text(self.zoom) != text {
            self.window.ui().set_text(self.zoom, &text);
            self.is_stale = true;
        }
        Ok(())
    }

    fn choose(&mut self) {
        let directory = match &self.path {
            Some(path) => parent_of(path),
            None => home_directory().unwrap_or_else(|| String::from(WALLPAPERS)),
        };
        if let Err(e) = self
            .window
            .choose_file(OPEN_DIALOG, FileMode::Open, "Open Picture", &directory, "")
        {
            println!("nook-pictures: cannot open the file chooser: {e:?}");
        }
    }

    fn command(&mut self, command: u32) -> Next {
        match command {
            OPEN => self.choose(),
            QUIT => return Next::Quit,
            PREVIOUS => self.step(false),
            NEXT => self.step(true),
            ZOOM_IN => self.look(View::zoom_in),
            ZOOM_OUT => self.look(View::zoom_out),
            FIT => self.look(|view, _, _| view.show_whole()),
            ACTUAL => self.look(View::show_actual),
            ABOUT => {
                let text = "Shows PNG, JPEG, GIF, WebP and ICO pictures.";
                if let Err(e) = self.window.introduce(ABOUT_DIALOG, &icons::PICTURES, "Pictures", text) {
                    println!("nook-pictures: cannot show the about box: {e:?}");
                }
            }
            _ => {}
        }
        Next::Stay
    }

    fn key(&mut self, key: Key) -> Next {
        match key {
            Key::Left | Key::Right if !self.view.fits() => {
                self.pan(if key == Key::Left { PAN_STEP } else { -PAN_STEP }, 0);
            }
            Key::Up | Key::Down => self.pan(0, if key == Key::Up { PAN_STEP } else { -PAN_STEP }),
            Key::Left | Key::PageUp => return self.command(PREVIOUS),
            Key::Right | Key::PageDown | Key::Char(' ') => return self.command(NEXT),
            Key::Char('+' | '=') => return self.command(ZOOM_IN),
            Key::Char('-') => return self.command(ZOOM_OUT),
            Key::Char('0') => return self.command(FIT),
            Key::Char('1') => return self.command(ACTUAL),
            _ => {}
        }
        Next::Stay
    }

    pub fn respond(&mut self, response: Response) -> Next {
        match response {
            Response::Close => return Next::Quit,
            Response::Menu(command) => return self.command(command),
            Response::Clicked(id) if id == self.tools.open => return self.command(OPEN),
            Response::Clicked(id) if id == self.tools.previous => return self.command(PREVIOUS),
            Response::Clicked(id) if id == self.tools.next => return self.command(NEXT),
            Response::Key(key) => return self.key(key),
            Response::Wheel(wheel) => self.pan(0, -wheel.pixels(PAN_STEP)),
            Response::Scroll(ScrollStep::Moved(step)) => self.pan(0, -step),
            Response::Resized(..) => self.is_stale = true,
            Response::Dialog(OPEN_DIALOG, ACCEPTED) => {
                if let Some(path) = self.window.take_chosen_file() {
                    self.load(path);
                }
            }
            _ => {}
        }
        Next::Stay
    }
}
