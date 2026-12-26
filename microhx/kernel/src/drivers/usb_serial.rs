use core::sync::atomic::{AtomicBool, Ordering};

use super::mmio::Mmio;
use crate::boot::fdt::Fdt;
use crate::time;

const COMPATIBLE: &[&str] = &["allwinner,sun50i-h616-musb"];
const WINDOW: usize = 0x1000;

const DATA_ENDPOINT: u8 = 1;
const DATA_FIFO: usize = 0x04;
const POWER: usize = 0x40;
const INDEX: usize = 0x42;
const TX_STATUS: usize = 0x82;
const RX_STATUS: usize = 0x86;
const RX_COUNT: usize = 0x88;
const DEVICE_ADDRESS: usize = 0x98;

const POWER_ATTACHED: u8 = 1 << 6;
const TX_PACKET_READY: u16 = 1 << 0;
const RX_PACKET_READY: u16 = 1 << 0;

const HOST_PATIENCE_PER_SECOND: u64 = 50;

static HOST_IS_SILENT: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
pub struct UsbSerial {
    registers: Mmio,
}

impl UsbSerial {
    pub fn left_by_firmware(fdt: &Fdt) -> Option<Self> {
        let (pa, _) = fdt.find_compatible(COMPATIBLE)?.reg(0)?;
        let port = Self {
            registers: Mmio(crate::mem::kspace::map_device(pa, WINDOW)),
        };
        let is_attached = port.registers.read8(POWER) & POWER_ATTACHED != 0;
        port.registers.write8(INDEX, 0);
        let has_address = port.registers.read8(DEVICE_ADDRESS) != 0;
        (is_attached && has_address).then_some(port)
    }

    fn select_data_endpoint(&self) {
        self.registers.write8(INDEX, DATA_ENDPOINT);
    }

    fn can_send(&self) -> bool {
        self.registers.read16(TX_STATUS) & TX_PACKET_READY == 0
    }

    fn wait_for_host(&self) -> bool {
        if self.can_send() {
            HOST_IS_SILENT.store(false, Ordering::Relaxed);
            return true;
        }
        if HOST_IS_SILENT.load(Ordering::Relaxed) {
            return false;
        }
        let deadline = time::now() + time::frequency() / HOST_PATIENCE_PER_SECOND;
        while time::now() < deadline {
            if self.can_send() {
                return true;
            }
            core::hint::spin_loop();
        }
        HOST_IS_SILENT.store(true, Ordering::Relaxed);
        false
    }

    pub fn putc(&self, c: u8) {
        self.select_data_endpoint();
        if self.wait_for_host() {
            self.registers.write8(DATA_FIFO, c);
            let status = self.registers.read16(TX_STATUS);
            self.registers.write16(TX_STATUS, status | TX_PACKET_READY);
        }
    }

    fn finish_packet(&self) {
        let status = self.registers.read16(RX_STATUS);
        self.registers.write16(RX_STATUS, status & !RX_PACKET_READY);
    }

    pub fn getc(&self) -> Option<u8> {
        self.select_data_endpoint();
        if self.registers.read16(RX_STATUS) & RX_PACKET_READY == 0 {
            return None;
        }
        let waiting = self.registers.read16(RX_COUNT);
        let typed = (waiting != 0).then(|| self.registers.read8(DATA_FIFO));
        if waiting <= 1 {
            self.finish_packet();
        }
        typed
    }
}
