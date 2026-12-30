use alloc::format;

use hxproto::audio::{Output, VOLUME_MAX};
use hxrt::println;
use nook_ui::system::{self, Sound};
use nook_ui::{NodeId, Response, Spec, Ui};

use super::rows::{self, Level};

pub struct SoundPage {
    sound: Option<Sound>,
    shown: Option<Output>,
    status: NodeId,
    volume: Level,
    mute: NodeId,
    test: NodeId,
    device: NodeId,
    format: NodeId,
}

impl SoundPage {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        let status = ui.add(page, Spec::label("").class("hint"));
        let rows = rows::group(ui, page);
        let volume = rows::percent(ui, rows, "Volume");
        let mute = rows::switch(ui, rows, "Mute", "", false);
        let row = rows::row(ui, rows, "Check the speakers", "");
        let test = ui.add(row, Spec::button("Play a sound"));
        let rows = rows::section(ui, page, "Device");
        let device = rows::value(ui, rows, "Output");
        let format = rows::value(ui, rows, "Format");
        let mut built = Self {
            sound: Sound::connect(),
            shown: None,
            status,
            volume,
            mute,
            test,
            device,
            format,
        };
        built.refresh(ui);
        built
    }

    pub fn refresh(&mut self, ui: &mut Ui) {
        let output = self.sound.as_ref().and_then(Sound::output);
        if output == self.shown && output.is_some() {
            return;
        }
        self.shown = output;
        ui.set_text(self.status, &system::describe_sound(output.as_ref()));
        let Some(o) = output else {
            ui.set_text(self.device, "—");
            return;
        };
        let name = alloc::string::String::from_utf8_lossy(o.name.as_slice()).into_owned();
        let device = if o.present {
            name
        } else {
            format!("{name} (no sound card)")
        };
        ui.set_text(self.device, &device);
        let channels = if o.channels == 2 { "stereo" } else { "mono" };
        ui.set_text(self.format, &format!("{} Hz · {channels}", o.rate));
        self.volume.show(ui, u32::from(o.volume));
        ui.set_checked(self.mute, o.muted);
    }

    pub fn respond(&mut self, ui: &mut Ui, response: Response) -> bool {
        let Some(sound) = &self.sound else {
            return false;
        };
        match response {
            Response::Changed(id) if id == self.volume.slider => {
                let level = self.volume.read(ui, 1).min(u32::from(VOLUME_MAX)) as u16;
                sound.set_volume(level);
                println!("nook-settings: volume {level}");
            }
            Response::Toggled(id, on) if id == self.mute => {
                sound.set_muted(on);
                println!("nook-settings: muted {on}");
            }
            Response::Clicked(id) if id == self.test => {
                let played = sound.play_chime();
                println!(
                    "nook-settings: test sound {}",
                    if played { "playing" } else { "failed" }
                );
            }
            _ => return false,
        }
        self.refresh(ui);
        true
    }
}
