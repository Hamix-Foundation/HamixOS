use alloc::sync::Arc;

use hxproto::audio::{Error, Format, Output, Server};
use hxproto::vfs::{IO_BYTES, Stat, Status, Time};
use hxproto::{Bytes, Caller, Cap};
use hxrt::sync::Mutex;

use crate::audio::Audio;

pub struct Service {
    pub audio: Arc<Mutex<Audio>>,
}

impl Server for Service {
    fn duplicate(&mut self, caller: &Caller) -> Result<Cap, Error> {
        self.audio.lock().duplicate(caller.badge)
    }

    fn close(&mut self, caller: &Caller) -> Result<(), Error> {
        self.audio.lock().close(caller.badge)
    }

    fn write(&mut self, caller: &Caller, data: Bytes<IO_BYTES>) -> Result<u32, Error> {
        self.audio.lock().write(caller, data, true)
    }

    fn stat(&mut self, caller: &Caller) -> Result<Stat, Error> {
        self.audio.lock().stat(caller.badge)
    }

    fn status(&mut self, caller: &Caller) -> Result<Status, Error> {
        let stat = self.audio.lock().stat(caller.badge)?;
        Ok(Status::of_object(stat, 0, 0, Time::default()))
    }

    fn poll(&mut self, caller: &Caller, events: u16, signal: Option<Cap>) -> Result<u16, Error> {
        self.audio.lock().poll(caller.badge, events, signal)
    }

    fn write_now(&mut self, caller: &Caller, data: Bytes<IO_BYTES>) -> Result<u32, Error> {
        self.audio.lock().write(caller, data, false)
    }

    fn device(&mut self, caller: &Caller, kind: u8) -> Result<Cap, Error> {
        self.audio.lock().device(caller.badge, kind)
    }

    fn configure(&mut self, caller: &Caller, format: Format) -> Result<Format, Error> {
        self.audio.lock().configure(caller.badge, format)
    }

    fn drain(&mut self, caller: &Caller) -> Result<(), Error> {
        self.audio.lock().drain(caller)
    }

    fn reset(&mut self, caller: &Caller) -> Result<(), Error> {
        self.audio.lock().reset(caller.badge)
    }

    fn delay(&mut self, caller: &Caller) -> Result<u32, Error> {
        self.audio.lock().delay(caller.badge)
    }

    fn space(&mut self, caller: &Caller) -> Result<u32, Error> {
        self.audio.lock().space(caller.badge)
    }

    fn set_stream_volume(&mut self, caller: &Caller, volume: u16) -> Result<(), Error> {
        self.audio.lock().set_stream_volume(caller.badge, volume)
    }

    fn output(&mut self, _: &Caller) -> Result<Output, Error> {
        Ok(self.audio.lock().output())
    }

    fn set_volume(&mut self, _: &Caller, volume: u16) -> Result<(), Error> {
        self.audio.lock().set_volume(volume);
        Ok(())
    }

    fn set_muted(&mut self, _: &Caller, muted: bool) -> Result<(), Error> {
        self.audio.lock().set_muted(muted);
        Ok(())
    }

    fn watch(&mut self, caller: &Caller, signal: Cap) -> Result<(), Error> {
        self.audio.lock().watch(caller.badge, signal)
    }
}
