use hxdriver::DeviceError;

use crate::virtio_sound::VirtioSound;

pub const CHANNELS: usize = 2;
pub const PERIODS: usize = 4;
pub const PERIODS_PER_SECOND: u32 = 100;
pub const SAMPLE_BYTES: usize = 2;
pub const FRAME_BYTES: usize = CHANNELS * SAMPLE_BYTES;

pub trait Sound {
    fn name(&self) -> &'static str;
    fn rate(&self) -> u32;
    fn samples(&mut self, period: usize) -> &mut [u8];
    fn submit(&mut self, period: usize);
    fn start(&mut self) -> Result<(), DeviceError>;
    fn played(&mut self) -> Option<usize>;
    fn look_around(&mut self) {}
}

impl Sound for VirtioSound {
    fn name(&self) -> &'static str {
        "virtio-sound"
    }

    fn rate(&self) -> u32 {
        self.pcm.rate
    }

    fn samples(&mut self, period: usize) -> &mut [u8] {
        self.samples(period)
    }

    fn submit(&mut self, period: usize) {
        self.submit(period);
    }

    fn start(&mut self) -> Result<(), DeviceError> {
        self.start()
    }

    fn played(&mut self) -> Option<usize> {
        self.played()
    }
}
