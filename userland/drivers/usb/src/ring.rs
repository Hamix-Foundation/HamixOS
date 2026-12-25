use core::sync::atomic::{Ordering, fence};

use hxrt::space::PAGE_SIZE;
use hxrt::sys::abi::Error;

use hxdriver::dma::Page;

pub const TRB_BYTES: usize = 16;
const TRBS: usize = PAGE_SIZE / TRB_BYTES;
const LINK: usize = TRBS - 1;

pub const CYCLE: u32 = 1;
const TOGGLE_CYCLE: u32 = 1 << 1;
pub const TYPE_SHIFT: u32 = 10;
pub const TYPE_LINK: u32 = 6;

#[derive(Clone, Copy, Debug, Default)]
pub struct Trb {
    pub param: u64,
    pub status: u32,
    pub control: u32,
}

impl Trb {
    pub fn kind(&self) -> u32 {
        (self.control >> TYPE_SHIFT) & 0x3f
    }

    pub fn completion(&self) -> u32 {
        self.status >> 24
    }

    pub fn slot(&self) -> u8 {
        (self.control >> 24) as u8
    }

    pub fn endpoint(&self) -> u8 {
        ((self.control >> 16) & 0x1f) as u8
    }
}

pub struct Ring {
    page: Page,
    enqueue: usize,
    cycle: bool,
}

impl Ring {
    pub fn new() -> Result<Self, Error> {
        let page = Page::new()?;
        page.write(LINK * TRB_BYTES, page.phys());
        page.write(LINK * TRB_BYTES + 12, TYPE_LINK << TYPE_SHIFT | TOGGLE_CYCLE);
        Ok(Self {
            page,
            enqueue: 0,
            cycle: true,
        })
    }

    pub fn base(&self) -> u64 {
        self.page.phys() | u64::from(CYCLE)
    }

    pub fn dequeue_pointer(&self) -> u64 {
        (self.page.phys() + (self.enqueue * TRB_BYTES) as u64) | u64::from(self.cycle)
    }

    pub fn push(&mut self, trb: Trb) -> u64 {
        let at = self.enqueue * TRB_BYTES;
        self.page.write(at, trb.param);
        self.page.write(at + 8, trb.status);
        fence(Ordering::SeqCst);
        self.page.write(at + 12, (trb.control & !CYCLE) | u32::from(self.cycle));
        let address = self.page.phys() + at as u64;
        self.enqueue += 1;
        if self.enqueue == LINK {
            let control: u32 = self.page.read(LINK * TRB_BYTES + 12);
            fence(Ordering::SeqCst);
            self.page
                .write(LINK * TRB_BYTES + 12, (control & !CYCLE) | u32::from(self.cycle));
            self.enqueue = 0;
            self.cycle = !self.cycle;
        }
        fence(Ordering::SeqCst);
        address
    }
}

pub struct EventRing {
    page: Page,
    table: Page,
    dequeue: usize,
    cycle: bool,
}

impl EventRing {
    pub fn new() -> Result<Self, Error> {
        let page = Page::new()?;
        let table = Page::new()?;
        table.write(0, page.phys());
        table.write(8, TRBS as u32);
        Ok(Self {
            page,
            table,
            dequeue: 0,
            cycle: true,
        })
    }

    pub fn table(&self) -> u64 {
        self.table.phys()
    }

    pub fn segments(&self) -> u32 {
        1
    }

    pub fn dequeue_pointer(&self) -> u64 {
        self.page.phys() + (self.dequeue * TRB_BYTES) as u64
    }

    pub fn next(&mut self) -> Option<Trb> {
        let at = self.dequeue * TRB_BYTES;
        let control: u32 = self.page.read(at + 12);
        if (control & CYCLE != 0) != self.cycle {
            return None;
        }
        fence(Ordering::SeqCst);
        let trb = Trb {
            param: self.page.read(at),
            status: self.page.read(at + 8),
            control,
        };
        self.dequeue += 1;
        if self.dequeue == TRBS {
            self.dequeue = 0;
            self.cycle = !self.cycle;
        }
        Some(trb)
    }
}
