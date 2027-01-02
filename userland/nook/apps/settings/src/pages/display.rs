use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxproto::window::Size;
use hxrt::{println, time};
use nook_ui::app::{AppWindow, save_resolution};
use nook_ui::resolution::Resolution;
use nook_ui::{NodeId, Response, Spec, Ui};

use super::rows::{self, Level};

const LEAST_BRIGHTNESS: u32 = 5;
const MOST_BRIGHTNESS: u32 = 100;
const KEEP_QUESTION: u32 = 7;
const KEEP: usize = 1;
const TRIAL_SECONDS: u64 = 15;
const ABOUT_SIZE: &str = "A smaller resolution makes everything larger and the desktop faster.";
const NO_BRIGHTNESS: &str = "Use the buttons of the screen: its brightness cannot be changed from here.";

struct Trial {
    before: Size,
    ends: u64,
}

pub struct DisplayPage {
    resolution: NodeId,
    sizes: Vec<Size>,
    trial: Option<Trial>,
    brightness: Option<Level>,
}

const fn resolution_of(size: Size) -> Resolution {
    Resolution {
        width: size.width,
        height: size.height,
    }
}

fn label((index, &size): (usize, &Size)) -> String {
    let note = match index {
        0 => "recommended",
        _ => resolution_of(size).shape(),
    };
    alloc::format!("{} × {}  ({note})", size.width, size.height)
}

impl DisplayPage {
    pub fn build(ui: &mut Ui, page: NodeId, connection: &Connection, size: Size) -> Self {
        let rows = rows::group(ui, page);
        let sizes = connection.resolutions().unwrap_or_else(|_| Vec::from([size]));
        let labels: Vec<String> = sizes.iter().enumerate().map(label).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let row = rows::row(ui, rows, "Resolution", "");
        let resolution = ui.add_dropdown(row, &labels, 0);
        let brightness = connection.brightness().map(|now| {
            let limits = (LEAST_BRIGHTNESS, MOST_BRIGHTNESS);
            let level = rows::level(ui, rows, "Brightness", limits, "%");
            level.show(ui, now.into());
            level
        });
        ui.add(page, Spec::label(ABOUT_SIZE).class("hint").wrap());
        if brightness.is_none() {
            ui.add(page, Spec::label(NO_BRIGHTNESS).class("hint").wrap());
        }
        let shown = Self {
            resolution,
            sizes,
            trial: None,
            brightness,
        };
        shown.show_size(ui, size);
        shown
    }

    fn show_size(&self, ui: &mut Ui, size: Size) {
        if let Some(index) = self.sizes.iter().position(|&s| s == size) {
            ui.choose(self.resolution, index);
        }
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        alloc::vec![("resolution".into(), self.resolution)]
    }

    pub const fn is_waiting(&self) -> bool {
        self.trial.is_some()
    }

    pub fn refresh(&self, ui: &mut Ui, connection: &Connection) {
        if let Some((level, now)) = self.brightness.as_ref().zip(connection.brightness()) {
            level.show(ui, now.into());
        }
    }

    pub fn end_trial_in_time(&mut self, window: &mut AppWindow) {
        if self.trial.as_ref().is_some_and(|t| time::monotonic_ns() >= t.ends) {
            window.dismiss_dialog();
            self.go_back(window);
        }
    }

    pub fn go_back(&mut self, window: &mut AppWindow) {
        let Some(trial) = self.trial.take() else {
            return;
        };
        if let Err(e) = window.connection().set_resolution(trial.before) {
            println!("nook-settings: cannot bring the resolution back: {e:?}");
            return;
        }
        self.show_size(window.ui(), trial.before);
        println!("nook-settings: back to {}", resolution_of(trial.before));
    }

    fn try_size(&mut self, window: &mut AppWindow) -> Result<(), WindowError> {
        let connection = window.connection();
        let before = connection.screen()?;
        let chosen = window.ui().chosen(self.resolution).and_then(|i| self.sizes.get(i));
        let Some(&size) = chosen.filter(|&&size| size != before) else {
            return Ok(());
        };
        if let Err(e) = connection.set_resolution(size) {
            self.show_size(window.ui(), before);
            return Err(e);
        }
        println!("nook-settings: trying {}", resolution_of(size));
        self.trial = Some(Trial {
            before,
            ends: time::monotonic_ns().saturating_add(TRIAL_SECONDS * time::NANOS_PER_SECOND),
        });
        let _ = window.follow_screen();
        let text = alloc::format!(
            "The screen returns to {} × {} in {TRIAL_SECONDS} seconds if you do nothing.",
            before.width,
            before.height
        );
        window.message(KEEP_QUESTION, "Keep this resolution?", &text, &["Revert", "Keep"])?;
        for (name, at) in ["revert", "keep"].iter().zip(window.dialog_spots()) {
            println!(
                "nook-settings: {name} at {},{}",
                at.x + at.width as i32 / 2,
                at.y + at.height as i32 / 2
            );
        }
        Ok(())
    }

    fn keep(&mut self, window: &AppWindow) {
        self.trial = None;
        let size = match window.connection().screen() {
            Ok(size) => resolution_of(size),
            Err(e) => return println!("nook-settings: cannot read the resolution: {e:?}"),
        };
        match save_resolution(size) {
            Ok(()) => println!("nook-settings: resolution {size}"),
            Err(e) => println!("nook-settings: cannot save the resolution: {e:?}"),
        }
    }

    pub fn respond(&mut self, window: &mut AppWindow, response: Response) -> bool {
        match response {
            Response::Dialog(KEEP_QUESTION, KEEP) => self.keep(window),
            Response::Dialog(KEEP_QUESTION, _) => self.go_back(window),
            Response::Changed(id) if id == self.resolution => {
                if let Err(e) = self.try_size(window) {
                    println!("nook-settings: cannot change the resolution: {e:?}");
                    self.go_back(window);
                }
            }
            Response::Changed(id) => {
                let Some(level) = self.brightness.as_ref().filter(|level| level.slider == id) else {
                    return false;
                };
                let percent = level.read(window.ui(), 1);
                if let Err(e) = window.connection().set_brightness(percent as u8) {
                    println!("nook-settings: cannot set the brightness: {e:?}");
                }
            }
            _ => return false,
        }
        true
    }
}
