use hxdisplay::Connection;
use hxproto::window::Size;
use hxrt::println;
use nook_ui::{NodeId, Response, Spec, Ui};

use super::rows::{self, Level};

const LEAST_BRIGHTNESS: u32 = 5;
const MOST_BRIGHTNESS: u32 = 100;
const ABOUT_SIZE: &str = "HamixOS starts the screen with its own resolution. One screen is supported for now.";
const NO_BRIGHTNESS: &str = "Use the buttons of the screen: its brightness cannot be changed from here.";

pub struct DisplayPage {
    brightness: Option<Level>,
}

fn shape(size: Size) -> &'static str {
    match f64::from(size.width) / f64::from(size.height.max(1)) {
        ratio if ratio > 2.0 => "ultrawide",
        ratio if ratio > 1.7 => "16:9",
        ratio if ratio > 1.55 => "16:10",
        ratio if ratio > 1.4 => "3:2",
        ratio if ratio > 1.3 => "4:3",
        _ => "square or upright",
    }
}

impl DisplayPage {
    pub fn build(ui: &mut Ui, page: NodeId, connection: &Connection, size: Size) -> Self {
        let rows = rows::group(ui, page);
        let resolution = rows::value(ui, rows, "Resolution");
        ui.set_text(resolution, &alloc::format!("{} × {}", size.width, size.height));
        let form = rows::value(ui, rows, "Shape");
        ui.set_text(form, shape(size));
        let brightness = connection.brightness().map(|now| {
            let limits = (LEAST_BRIGHTNESS, MOST_BRIGHTNESS);
            let level = rows::level(ui, rows, "Brightness", limits, "%");
            level.show(ui, now.into());
            level
        });
        if brightness.is_none() {
            ui.add(page, Spec::label(NO_BRIGHTNESS).class("hint").wrap());
        }
        ui.add(page, Spec::label(ABOUT_SIZE).class("hint").wrap());
        Self { brightness }
    }

    pub fn refresh(&self, ui: &mut Ui, connection: &Connection) {
        if let Some((level, now)) = self.brightness.as_ref().zip(connection.brightness()) {
            level.show(ui, now.into());
        }
    }

    pub fn respond(&self, ui: &mut Ui, connection: &Connection, response: Response) -> bool {
        let Some(level) = &self.brightness else {
            return false;
        };
        if !matches!(response, Response::Changed(id) if id == level.slider) {
            return false;
        }
        let percent = level.read(ui, 1);
        if let Err(e) = connection.set_brightness(percent as u8) {
            println!("nook-settings: cannot set the brightness: {e:?}");
        }
        true
    }
}
