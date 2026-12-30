use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::Rect;
use hxproto::window::LAYER_OVERLAY;
use hxrt::println;
use nook_ui::app::{AppWindow, load_icon};
use nook_ui::{NodeId, ROOT, Spec};

use crate::taskbar::icon_name;

const WIDTH: u32 = 420;
const ROW_HEIGHT: u32 = 36;
const FRAME: u32 = 10;
const MOST_ROWS: usize = 10;

pub struct Switcher<'c> {
    pub window: AppWindow<'c>,
    list: NodeId,
    rows: Vec<(u32, NodeId, String)>,
    margin: u32,
}

impl<'c> Switcher<'c> {
    pub fn new(connection: &'c Connection, margin: u32) -> Result<Self, WindowError> {
        let area = Rect::new(0, 0, WIDTH + 2 * margin, ROW_HEIGHT + 2 * margin);
        let mut window = AppWindow::fixed(connection, Spec::new("switcher"), area, margin)?;
        window.set_layer(LAYER_OVERLAY)?;
        let list = window.ui().add(ROOT, Spec::new("list").scroll().grow(1));
        Ok(Self {
            window,
            list,
            rows: Vec::new(),
            margin,
        })
    }

    fn open(&mut self, connection: &Connection) -> Result<(), WindowError> {
        let windows = connection.toplevels()?;
        let current = connection.desktops()?.current;
        let ui = self.window.ui();
        ui.remove_children(self.list);
        self.rows.clear();
        for surface in connection.candidates()? {
            let Some(window) = windows.iter().find(|window| window.surface == surface) else {
                continue;
            };
            let title = String::from_utf8_lossy(window.title.as_slice()).into_owned();
            let app = connection.identity(surface).unwrap_or_default();
            let row = ui.add(self.list, Spec::item("").row());
            ui.add(row, Spec::image(&load_icon(icon_name(&app))));
            ui.add(row, Spec::label(&title).grow(1).shrink());
            if window.desktop() != current {
                let place = alloc::format!("Desktop {}", window.desktop() + 1);
                ui.add(row, Spec::label(&place).class("value"));
            }
            self.rows.push((surface, row, title));
        }
        let screen = connection.screen()?;
        let height = self.rows.len().clamp(1, MOST_ROWS) as u32 * ROW_HEIGHT + FRAME + 2 * self.margin;
        let width = WIDTH + 2 * self.margin;
        let (x, y) = (screen.width as i32 - width as i32, screen.height as i32 - height as i32);
        self.window.reshape(Rect::new(x / 2, y / 2, width, height))?;
        self.window.redraw()
    }

    pub fn mark(&mut self, connection: &Connection, surface: u32) -> Result<(), WindowError> {
        if surface == 0 {
            println!("nook: switcher closed");
            return self.window.hide();
        }
        if !self.window.is_visible() {
            self.open(connection)?;
        }
        if let Some((_, row, title)) = self.rows.iter().find(|(id, ..)| *id == surface) {
            self.window.ui().select(*row);
            println!("nook: switcher marks {title}");
        }
        match self.window.is_visible() {
            true => self.window.redraw_if_dirty(),
            false => self.window.show(),
        }
    }
}
