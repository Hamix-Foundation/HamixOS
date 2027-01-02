use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::{Color, ImageMut};
use hxproto::window::Event;
use hxrt::println;
use nook_ui::app::{ACCEPTED, AppWindow, Frame};
use nook_ui::colors::{SWATCHES, hex_of};
use nook_ui::terminal::Terminal;
use nook_ui::{NodeId, Response, Role, Spec, Style, Ui, icons};

use crate::looks::{FontShelf, Looks, SIZES, background_of};
use crate::painter::{Painter, inner, metrics};

const WIDTH: u32 = 460;
const HEIGHT: u32 = 530;
const SHADOW_MARGIN: u32 = 24;
const TITLE: &str = "Terminal Settings";
const SAMPLE: (usize, usize) = (5, 60);
const SAMPLE_TEXT: &[u8] = b"\x1b[1;32muser@hamixos\x1b[0m:\x1b[1;34m~/Documents\x1b[0m$ ls -l\r\n\
    \x1b[34mPictures\x1b[0m  \x1b[32mhello\x1b[0m  notes.txt  \x1b[31mold.tar\x1b[0m\r\n\
    \x1b[33mwarning\x1b[0m: 0O 1lI {} [] => \x1b[7m selected \x1b[0m\r\n\
    \xe2\x94\x8c\xe2\x94\x80\xe2\x94\x80\xe2\x94\x90 \x1b[36m\xe2\x96\x81\xe2\x96\x83\xe2\x96\x85\xe2\x96\x87\x1b[0m $ ";
const OWN: usize = 1;
const SAID_SWATCH: usize = 4;

pub enum Verdict {
    Changed(Looks),
    Closed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Colored {
    Background,
    Text,
}

impl Colored {
    const ALL: [Self; 2] = [Self::Background, Self::Text];

    const fn id(self) -> u32 {
        self as u32 + 1
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Background => "Background colour",
            Self::Text => "Text colour",
        }
    }
}

struct ColorRow {
    of: Colored,
    segments: [NodeId; 2],
    swatch: NodeId,
}

pub struct Preferences<'c> {
    window: AppWindow<'c>,
    looks: Looks,
    fonts: Vec<String>,
    colors: Vec<ColorRow>,
    preview: NodeId,
    font: NodeId,
    size: NodeId,
    reset: NodeId,
    sample: Terminal,
}

fn section(ui: &mut Ui, page: NodeId, title: &str) -> NodeId {
    ui.add(page, Spec::label(title).class("section-title"));
    ui.add(page, Spec::new("box").class("rows"))
}

fn row(ui: &mut Ui, rows: NodeId, text: &str) -> NodeId {
    let row = ui.add(rows, Spec::new("box").class("list-row").row());
    ui.add(row, Spec::label(text).grow(1));
    row
}

fn middle(ui: &mut Ui, row: NodeId, build: impl FnOnce(&mut Ui, NodeId) -> NodeId) -> NodeId {
    let column = ui.add(row, Spec::new("box"));
    ui.add(column, Spec::new("box").grow(1));
    let node = build(ui, column);
    ui.add(column, Spec::new("box").grow(1));
    node
}

impl ColorRow {
    fn build(ui: &mut Ui, rows: NodeId, of: Colored) -> Self {
        let (text, automatic) = match of {
            Colored::Background => ("Background", "From the theme"),
            Colored::Text => ("Text", "Automatic"),
        };
        let row = row(ui, rows, text);
        let swatch = middle(ui, row, |ui, column| ui.add_swatch(column, Color::BLACK));
        ui.set_class(swatch, "wide", true);
        let bar = ui.add(row, Spec::new("box").class("segments").row());
        let segments =
            [automatic, "Own colour"].map(|name| ui.add(bar, Spec::new("segment").role(Role::Radio).text(name)));
        Self { of, segments, swatch }
    }
}

impl<'c> Preferences<'c> {
    pub fn open(connection: &'c Connection, looks: &Looks, shelf: &FontShelf) -> Result<Self, WindowError> {
        let frame = Frame {
            class: "terminal-settings",
            title: Some(TITLE),
            width: WIDTH,
            height: HEIGHT,
            margin: SHADOW_MARGIN,
            resizable: false,
        };
        let mut window = AppWindow::open(connection, frame)?;
        window.set_brand(TITLE, &icons::TERMINAL);
        let content = window.content();
        let ui = window.ui();
        let preview = ui.add(content, Spec::new("terminal").class("preview"));
        let rows = section(ui, content, "Colours");
        let colors = Colored::ALL.map(|of| ColorRow::build(ui, rows, of)).into();
        let rows = section(ui, content, "Font");
        let names = shelf.names();
        let line = row(ui, rows, "Typeface");
        let chosen = names.iter().position(|name| *name == looks.font).unwrap_or(0);
        let font = middle(ui, line, |ui, column| ui.add_dropdown(column, &names, chosen));
        let line = row(ui, rows, "Size");
        let size = middle(ui, line, |ui, column| {
            ui.add_spinbox(column, looks.size, SIZES.0, SIZES.1, 1)
        });
        ui.add(content, Spec::new("box").grow(1));
        let footer = ui.add(content, Spec::new("box").row().class("dialog-buttons"));
        let reset = ui.add(footer, Spec::button("Restore defaults"));
        ui.add(footer, Spec::new("box").grow(1));
        let mut sample = Terminal::new(SAMPLE.0, SAMPLE.1);
        sample.feed(SAMPLE_TEXT);
        let mut preferences = Self {
            window,
            looks: looks.clone(),
            fonts: names.into_iter().map(Into::into).collect(),
            colors,
            preview,
            font,
            size,
            reset,
            sample,
        };
        preferences.window.redraw()?;
        preferences.show_looks(shelf);
        preferences.redraw()?;
        preferences.window.show()?;
        preferences.redraw()?;
        preferences.announce();
        Ok(preferences)
    }

    pub fn owns(&self, event: &Event) -> bool {
        self.window.owns(event)
    }

    pub fn raise(&self) {
        let _ = self.window.window().show(true);
    }

    pub fn tick(&mut self) -> Result<(), WindowError> {
        self.window.tick();
        match self.window.ui().is_dirty() {
            true => self.redraw(),
            false => Ok(()),
        }
    }

    fn announce(&self) {
        let spot = |node: NodeId| {
            let at = self.window.on_screen(self.window.frame_of(node));
            (at.x + at.width as i32 / 2, at.y + at.height as i32 / 2)
        };
        for row in &self.colors {
            let (x, y) = spot(row.segments[OWN]);
            println!("nook-terminal: {} at {x},{y}", row.of.title());
        }
        let ((size_x, size_y), (reset_x, reset_y)) = (spot(self.size), spot(self.reset));
        println!("nook-terminal: defaults at {reset_x},{reset_y}");
        println!("nook-terminal: size at {size_x},{size_y}");
    }

    fn show_looks(&mut self, shelf: &FontShelf) {
        self.window.ui().set_mono(shelf.face(&self.looks.font));
        self.show_colors();
    }

    fn show_colors(&mut self) {
        let worn = self.worn();
        let ui = self.window.ui();
        for row in &self.colors {
            let (own, color) = match row.of {
                Colored::Background => (self.looks.background, background_of(&worn)),
                Colored::Text => (self.looks.text, worn.color),
            };
            ui.set_swatch(row.swatch, color);
            for (index, &segment) in row.segments.iter().enumerate() {
                ui.set_checked(segment, (index == OWN) == own.is_some());
            }
        }
        ui.set_ground(self.preview, self.looks.background);
    }

    fn redraw(&mut self) -> Result<(), WindowError> {
        let Self {
            window,
            preview,
            looks,
            sample,
            ..
        } = self;
        let (preview, rows) = (*preview, sample.size().0);
        let place = window.frame_of(preview);
        let covered = place.y.max(0) as u32..place.bottom().max(0) as u32;
        window
            .redraw_rows(covered, |image: &mut ImageMut, ui: &Ui| {
                let Some(style) = ui.style(preview).map(|style| looks.dress(style)) else {
                    return;
                };
                let (frame, area) = (ui.frame(preview), inner(ui.frame(preview), &style));
                let clip = image.set_clip(frame.intersect(&image.clip()));
                let metrics = metrics(ui.fonts(), &style);
                Painter::new(ui.fonts(), &style, metrics, (area.x, area.y)).paint(sample, image, true, 0..rows);
                image.set_clip(clip);
            })
            .map(drop)
    }

    fn worn(&mut self) -> Style {
        let ui = self.window.ui();
        let mut theme = ui.style(self.preview).cloned().unwrap_or_default();
        theme.fill = ui.theme_fill(self.preview).unwrap_or(theme.fill);
        self.looks.dress(&theme)
    }

    fn set_color(&mut self, of: Colored, color: Option<Color>) {
        match of {
            Colored::Background => self.looks.background = color,
            Colored::Text => self.looks.text = color,
        }
    }

    fn ask_color(&mut self, of: Colored) {
        let worn = self.worn();
        let color = match of {
            Colored::Background => background_of(&worn),
            Colored::Text => worn.color,
        };
        match self.window.choose_color(of.id(), of.title(), color) {
            Ok(()) => {
                let spots = self.window.color_spots();
                if let Some(first) = spots.get(SAID_SWATCH) {
                    println!(
                        "nook-terminal: swatch {} at {},{}",
                        hex_of(SWATCHES[SAID_SWATCH]),
                        first.x + first.width as i32 / 2,
                        first.y + first.height as i32 / 2
                    );
                }
            }
            Err(e) => println!("nook-terminal: cannot choose a colour: {e:?}"),
        }
    }

    fn respond(&mut self, response: Response) -> bool {
        match response {
            Response::Clicked(id) if id == self.reset => self.looks = Looks::default(),
            Response::Clicked(id) | Response::Toggled(id, _) => {
                let Some((of, part)) = self.colors.iter().find_map(|row| {
                    let segment = row.segments.iter().position(|&node| node == id);
                    let part = segment.or((row.swatch == id).then_some(OWN))?;
                    Some((row.of, part))
                }) else {
                    return false;
                };
                if part == OWN {
                    self.ask_color(of);
                    self.show_colors();
                    return false;
                }
                self.set_color(of, None);
            }
            Response::Dialog(id, answer) => {
                let of = Colored::ALL.into_iter().find(|of| of.id() == id);
                let chosen = self.window.take_chosen_color().filter(|_| answer == ACCEPTED);
                let (Some(of), Some(color)) = (of, chosen) else {
                    return false;
                };
                self.set_color(of, Some(color));
            }
            Response::Changed(id) if id == self.size => self.looks.size = self.window.ui().level(id),
            Response::Changed(id) if id == self.font => {
                let chosen = self.window.ui().chosen(id).and_then(|index| self.fonts.get(index));
                let Some(name) = chosen else {
                    return false;
                };
                self.looks.font.clone_from(name);
            }
            _ => return false,
        }
        true
    }

    pub fn handle(&mut self, event: Event) -> Option<Verdict> {
        let response = self.window.handle(event)?;
        if matches!(response, Response::Close | Response::Escaped) {
            return Some(Verdict::Closed);
        }
        if !self.respond(response) {
            return None;
        }
        match self.looks.save() {
            Ok(()) => println!("nook-terminal: saved {} {}", self.looks.font, self.looks.size),
            Err(e) => println!("nook-terminal: cannot save the settings: {e:?}"),
        }
        Some(Verdict::Changed(self.looks.clone()))
    }

    pub fn refresh(&mut self, shelf: &FontShelf) {
        self.show_looks(shelf);
        let ui = self.window.ui();
        ui.set_value(self.size, self.looks.size);
        if let Some(index) = self.fonts.iter().position(|name| *name == self.looks.font) {
            ui.choose(self.font, index);
        }
    }
}
