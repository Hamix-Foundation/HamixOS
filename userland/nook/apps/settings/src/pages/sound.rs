use alloc::format;

use hxproto::audio::{Output, VOLUME_MAX};
use hxrt::println;
use nook_ui::system::{self, Sound};
use nook_ui::{NodeId, Response, Spec, Ui};

use super::rows;

pub struct SoundPage {
    sound: Option<Sound>,
    shown: Option<Output>,
    status: NodeId,
    volume: NodeId,
    level: NodeId,
    mute: NodeId,
    test: NodeId,
    device: NodeId,
    format: NodeId,
    streams: NodeId,
    underruns: NodeId,
}

impl SoundPage {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        let status = ui.add(page, Spec::label("").class("hint"));
        let rows = rows::section(ui, page, "Output volume");
        let row = ui.add(rows, Spec::new("box").class("list-row").row());
        ui.add(row, Spec::label("Volume").grow(1));
        let volume = ui.add_slider(row, 0, u32::from(VOLUME_MAX));
        ui.set_class(volume, "wide", true);
        let level = ui.add(row, Spec::label("").class("value").class("percent"));
        let mute = rows::switch(ui, rows, "Mute", "Silence every program at once", false);
        let row = ui.add(rows, Spec::new("box").class("list-row").row());
        ui.add(row, Spec::label("Check the speakers").grow(1));
        let test = ui.add(row, Spec::button("Play test sound"));
        let rows = rows::section(ui, page, "Device");
        let device = rows::value(ui, rows, "Output");
        let format = rows::value(ui, rows, "Format");
        let streams = rows::value(ui, rows, "Playing now");
        let underruns = rows::value(ui, rows, "Dropouts");
        let mut built = Self {
            sound: Sound::connect(),
            shown: None,
            status,
            volume,
            level,
            mute,
            test,
            device,
            format,
            streams,
            underruns,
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
        ui.set_text(self.streams, &format!("{}", o.streams));
        ui.set_text(self.underruns, &format!("{}", o.underruns));
        ui.set_level(self.volume, u32::from(o.volume));
        ui.set_text(self.level, &format!("{}%", o.volume));
        ui.set_checked(self.mute, o.muted);
    }

    pub fn respond(&mut self, ui: &mut Ui, response: Response) -> bool {
        let Some(sound) = &self.sound else {
            return false;
        };
        match response {
            Response::Changed(id) if id == self.volume => {
                let level = ui.level(id) as u16;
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
