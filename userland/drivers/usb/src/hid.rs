use alloc::string::String;
use alloc::vec::Vec;

use hxdriver::dma::Page;
use hxusbhost::hid::{Interface, Reader, open};
use hxusbhost::request::UsbError;

use crate::device::SPEED_HIGH;
use crate::inputs::Inputs;
use crate::ring::{Ring, Trb};
use crate::xhci::{Controller, no_memory};

const IN_FLIGHT: usize = 8;
const BUFFER_BYTES: usize = 512;
const TRB_NORMAL: u32 = 1;
const INTERRUPT_ON_SHORT: u32 = 1 << 2;
const INTERRUPT_ON_COMPLETION: u32 = 1 << 5;
const ENDPOINT_INTERRUPT_IN: u32 = 7;
const ERROR_RETRIES: u32 = 3;

pub struct HidInterface {
    pub dci: u8,
    pub ring: Ring,
    buffers: Page,
    packet: u16,
    interval: u8,
    pub reader: Reader,
    inflight: Vec<(u64, usize)>,
}

fn interval_exponent(interval: u8, speed: u32) -> u32 {
    match speed {
        s if s >= SPEED_HIGH => u32::from(interval.clamp(1, 16)) - 1,
        _ => (u32::from(interval.max(1)) * 8).ilog2().clamp(3, 10),
    }
}

impl HidInterface {
    pub fn write_context(&self, input: &Page, at: usize, speed: u32) {
        let packet = u32::from(self.packet);
        input.write(at, interval_exponent(self.interval, speed) << 16);
        input.write(at + 4, ERROR_RETRIES << 1 | ENDPOINT_INTERRUPT_IN << 3 | packet << 16);
        input.write(at + 8, self.ring.base());
        input.write(at + 16, packet | packet << 16);
    }

    pub fn fill(&mut self) -> bool {
        let mut pushed = false;
        for buffer in 0..IN_FLIGHT {
            if self.inflight.len() == IN_FLIGHT {
                break;
            }
            if !self.inflight.iter().any(|&(_, b)| b == buffer) {
                self.queue(buffer);
                pushed = true;
            }
        }
        pushed
    }

    fn queue(&mut self, buffer: usize) {
        let address = self.ring.push(Trb {
            param: self.buffers.phys() + (buffer * BUFFER_BYTES) as u64,
            status: u32::from(self.packet),
            control: TRB_NORMAL << crate::ring::TYPE_SHIFT | INTERRUPT_ON_SHORT | INTERRUPT_ON_COMPLETION,
        });
        self.inflight.push((address, buffer));
    }

    pub fn forget_inflight(&mut self) {
        self.inflight.clear();
    }

    pub fn requeue(&mut self, event: &Trb) {
        if let Some(i) = self.inflight.iter().position(|&(a, _)| a == event.param) {
            let (_, buffer) = self.inflight.swap_remove(i);
            self.queue(buffer);
        }
    }

    pub fn completed(&mut self, event: &Trb, feed: &Inputs) {
        let Some(&(_, buffer)) = self.inflight.iter().find(|&&(a, _)| a == event.param) else {
            return;
        };
        let residual = (event.status & 0xff_ffff) as usize;
        let length = usize::from(self.packet).saturating_sub(residual);
        self.reader
            .report(self.buffers.bytes(buffer * BUFFER_BYTES, length), feed);
    }
}

pub fn describe(interfaces: &[HidInterface]) -> String {
    let kinds: Vec<&str> = interfaces.iter().map(|i| i.reader.kind()).collect();
    kinds.join(", ")
}

impl Controller {
    pub fn prepare(&mut self, slot: u8, interface: &Interface) -> Result<HidInterface, UsbError> {
        let (ring, buffers) = (Ring::new().map_err(no_memory)?, Page::new().map_err(no_memory)?);
        Ok(HidInterface {
            dci: (interface.endpoint & 0xf) * 2 + 1,
            ring,
            buffers,
            packet: interface.packet.min(BUFFER_BYTES as u16),
            interval: interface.interval,
            reader: open(self, slot, interface)?,
            inflight: Vec::new(),
        })
    }
}
