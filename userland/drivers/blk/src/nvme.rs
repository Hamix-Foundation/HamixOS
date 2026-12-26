use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::sync::atomic::{Ordering, fence};

use hxdriver::dma::Page;
use hxdriver::pci::Function;
use hxdriver::{DeviceError, Mmio};
use hxproto::blk::{BLOCK_BYTES, Geometry};
use hxproto::device;

use crate::disk::{Completion, Disk, Operation, Span, settles};

pub const CLASS: u32 = 0x01_08_02;

const REGISTERS_BAR: u8 = 0;
const CAPABILITIES: usize = 0x00;
const CONFIGURATION: usize = 0x14;
const STATUS: usize = 0x1c;
const ADMIN_ENTRIES: usize = 0x24;
const ADMIN_SUBMISSIONS: usize = 0x28;
const ADMIN_COMPLETIONS: usize = 0x30;
const DOORBELLS: usize = 0x1000;
const DOORBELL_BYTES: usize = 4;

const ENABLE: u32 = 1 << 0;
const SUBMISSION_ENTRY_SHIFT: u32 = 6 << 16;
const COMPLETION_ENTRY_SHIFT: u32 = 4 << 20;
const READY: u32 = 1 << 0;
const FATAL: u32 = 1 << 1;
const SMALLEST_PAGE_SHIFT: u32 = 12;
const TIMEOUT_UNIT_NS: u64 = 500_000_000;

const SUBMISSION_BYTES: usize = 64;
const COMPLETION_BYTES: usize = 16;
const COMPLETION_STATE: usize = 12;
const PHASE: u32 = 1 << 16;
const STATUS_SHIFT: u32 = 17;
const MOST_ENTRIES: u16 = 64;

const ADMIN_QUEUE: u16 = 0;
const DATA_QUEUE: u16 = 1;
const VECTOR: u32 = 0;

const CREATE_SUBMISSIONS: u8 = 0x01;
const CREATE_COMPLETIONS: u8 = 0x05;
const IDENTIFY: u8 = 0x06;
const SET_FEATURES: u8 = 0x09;
const FEATURE_QUEUES: u32 = 0x07;
const FLUSH: u8 = 0x00;
const WRITE: u8 = 0x01;
const READ: u8 = 0x02;

const CONTIGUOUS: u32 = 1 << 0;
const INTERRUPTS: u32 = 1 << 1;

const ABOUT_NAMESPACE: u32 = 0;
const ABOUT_CONTROLLER: u32 = 1;
const ACTIVE_NAMESPACES: u32 = 2;
const LARGEST_TRANSFER: usize = 77;
const WRITE_CACHE: usize = 525;
const NAMESPACE_BLOCKS: usize = 0;
const NAMESPACE_FORMAT: usize = 26;
const NAMESPACE_ATTRIBUTES: usize = 99;
const WRITE_PROTECTED: u8 = 1 << 0;
const FORMATS: usize = 128;
const FORMAT_BYTES: usize = 4;
const METADATA_MASK: u32 = 0xffff;
const SMALLEST_BLOCK_SHIFT: u32 = 9;
const LARGEST_BLOCK_SHIFT: u32 = BLOCK_BYTES.trailing_zeros();
const MOST_NAMESPACES: usize = 16;
const LISTED_PAGES: usize = BLOCK_BYTES / size_of::<u64>();

#[derive(Clone, Copy, Default)]
struct Command {
    opcode: u8,
    namespace: u32,
    data: [u64; 2],
    arguments: [u32; 3],
}

struct Ring {
    submissions: Page,
    completions: Page,
    entries: u16,
    tail: u16,
    head: u16,
    phase: u32,
    submission_doorbell: usize,
    completion_doorbell: usize,
}

impl Ring {
    fn new(queue: u16, entries: u16, stride: usize) -> Result<Self, DeviceError> {
        let doorbell = DOORBELLS + usize::from(queue) * 2 * stride;
        Ok(Self {
            submissions: Page::new()?,
            completions: Page::new()?,
            entries,
            tail: 0,
            head: 0,
            phase: PHASE,
            submission_doorbell: doorbell,
            completion_doorbell: doorbell + stride,
        })
    }

    fn submit(&mut self, registers: &Mmio, command: &Command) {
        let at = usize::from(self.tail) * SUBMISSION_BYTES;
        let page = &self.submissions;
        page.zero(at, SUBMISSION_BYTES);
        page.write(at, u32::from(command.opcode) | u32::from(self.tail) << 16);
        page.write(at + 4, command.namespace);
        page.write(at + 24, command.data[0]);
        page.write(at + 32, command.data[1]);
        for (i, &argument) in command.arguments.iter().enumerate() {
            page.write(at + 40 + i * size_of::<u32>(), argument);
        }
        self.tail = (self.tail + 1) % self.entries;
        fence(Ordering::SeqCst);
        registers.write(self.submission_doorbell, u32::from(self.tail));
    }

    fn finished(&mut self, registers: &Mmio) -> Option<u32> {
        fence(Ordering::SeqCst);
        let at = usize::from(self.head) * COMPLETION_BYTES + COMPLETION_STATE;
        let state: u32 = self.completions.read(at);
        if state & PHASE != self.phase {
            return None;
        }
        self.head = (self.head + 1) % self.entries;
        if self.head == 0 {
            self.phase ^= PHASE;
        }
        registers.write(self.completion_doorbell, u32::from(self.head));
        Some(state >> STATUS_SHIFT)
    }
}

struct Controller {
    registers: Mmio,
    admin: Ring,
    data: Ring,
    completion: Completion,
    page_list: Page,
    most_pages: usize,
    has_write_cache: bool,
    is_stuck: bool,
}

impl Controller {
    fn open(devices: &device::Client, function: &Function) -> Result<Self, DeviceError> {
        function.enable(devices)?;
        let probe = Mmio::bar(devices, function, REGISTERS_BAR, 0, DOORBELLS)?;
        let capabilities: u64 = probe.read(CAPABILITIES);
        let entries = (capabilities as u16).saturating_add(1).min(MOST_ENTRIES);
        let within_ns = (capabilities >> 24 & 0xff).max(1) * TIMEOUT_UNIT_NS;
        let stride = DOORBELL_BYTES << (capabilities >> 32 & 0xf);
        let page_shift = SMALLEST_PAGE_SHIFT + (capabilities >> 48 & 0xf) as u32;
        if entries < 2 || page_shift != SMALLEST_PAGE_SHIFT {
            return Err(DeviceError::Unsupported);
        }
        drop(probe);
        let doorbells = usize::from(DATA_QUEUE + 1) * 2 * stride;
        let registers = Mmio::bar(devices, function, REGISTERS_BAR, 0, DOORBELLS + doorbells)?;
        registers.write(CONFIGURATION, 0u32);
        if !settles(within_ns, || registers.read::<u32>(STATUS) & READY == 0) {
            return Err(DeviceError::Unresponsive);
        }
        let mut controller = Self {
            admin: Ring::new(ADMIN_QUEUE, entries, stride)?,
            data: Ring::new(DATA_QUEUE, entries, stride)?,
            completion: Completion::new(devices, function)?,
            page_list: Page::new()?,
            most_pages: LISTED_PAGES,
            has_write_cache: false,
            is_stuck: false,
            registers,
        };
        controller.start(entries, within_ns)?;
        controller.create_data_queue(entries)?;
        Ok(controller)
    }

    fn start(&self, entries: u16, within_ns: u64) -> Result<(), DeviceError> {
        let registers = &self.registers;
        let last = u32::from(entries - 1);
        registers.write(ADMIN_ENTRIES, last << 16 | last);
        registers.write(ADMIN_SUBMISSIONS, self.admin.submissions.phys());
        registers.write(ADMIN_COMPLETIONS, self.admin.completions.phys());
        fence(Ordering::SeqCst);
        registers.write(CONFIGURATION, COMPLETION_ENTRY_SHIFT | SUBMISSION_ENTRY_SHIFT | ENABLE);
        let state = || registers.read::<u32>(STATUS);
        match settles(within_ns, || state() & (READY | FATAL) != 0) && state() & FATAL == 0 {
            true => Ok(()),
            false => Err(DeviceError::Unresponsive),
        }
    }

    fn create_data_queue(&mut self, entries: u16) -> Result<(), DeviceError> {
        let size = u32::from(entries - 1) << 16 | u32::from(DATA_QUEUE);
        let commands = [
            Command {
                opcode: SET_FEATURES,
                arguments: [FEATURE_QUEUES, 0, 0],
                ..Command::default()
            },
            Command {
                opcode: CREATE_COMPLETIONS,
                data: [self.data.completions.phys(), 0],
                arguments: [size, VECTOR << 16 | INTERRUPTS | CONTIGUOUS, 0],
                ..Command::default()
            },
            Command {
                opcode: CREATE_SUBMISSIONS,
                data: [self.data.submissions.phys(), 0],
                arguments: [size, u32::from(DATA_QUEUE) << 16 | CONTIGUOUS, 0],
                ..Command::default()
            },
        ];
        match commands.iter().all(|command| self.administer(command)) {
            true => Ok(()),
            false => Err(DeviceError::Unsupported),
        }
    }

    fn administer(&mut self, command: &Command) -> bool {
        self.admin.submit(&self.registers, command);
        self.is_successful(ADMIN_QUEUE)
    }

    fn execute(&mut self, command: &Command) -> bool {
        if self.is_stuck {
            return false;
        }
        self.data.submit(&self.registers, command);
        self.is_successful(DATA_QUEUE)
    }

    fn is_successful(&mut self, queue: u16) -> bool {
        let Self {
            registers,
            admin,
            data,
            completion,
            ..
        } = self;
        let ring = if queue == ADMIN_QUEUE { admin } else { data };
        let mut status = None;
        let completed = completion.wait_for(|| {
            status = ring.finished(registers);
            status.is_some()
        });
        self.is_stuck |= !completed;
        status == Some(0)
    }

    fn identify(&mut self, subject: u32, namespace: u32) -> Result<Page, DeviceError> {
        let answer = Page::new()?;
        let command = Command {
            opcode: IDENTIFY,
            namespace,
            data: [answer.phys(), 0],
            arguments: [subject, 0, 0],
        };
        match self.administer(&command) {
            true => Ok(answer),
            false if self.is_stuck => {
                core::mem::forget(answer);
                Err(DeviceError::Unresponsive)
            }
            false => Err(DeviceError::Unsupported),
        }
    }

    fn learn_limits(&mut self) -> Result<(), DeviceError> {
        let about = self.identify(ABOUT_CONTROLLER, 0)?;
        self.has_write_cache = about.read::<u8>(WRITE_CACHE) & 1 != 0;
        self.most_pages = match about.read::<u8>(LARGEST_TRANSFER) {
            0 => LISTED_PAGES,
            shift => 1usize
                .checked_shl(shift.into())
                .map_or(LISTED_PAGES, |n| n.min(LISTED_PAGES)),
        };
        Ok(())
    }

    fn namespaces(&mut self) -> Result<Vec<(u32, Shape)>, DeviceError> {
        let active = self.identify(ACTIVE_NAMESPACES, 0)?;
        let ids = (0..MOST_NAMESPACES).map(|i| active.read::<u32>(i * size_of::<u32>()));
        let mut found = Vec::new();
        for id in ids.take_while(|&id| id != 0) {
            if let Some(shape) = Shape::of(&self.identify(ABOUT_NAMESPACE, id)?) {
                found.push((id, shape));
            }
        }
        Ok(found)
    }

    fn describe(&self, pages: &[u64]) -> [u64; 2] {
        match pages {
            [] => [0, 0],
            [only] => [*only, 0],
            [first, second] => [*first, *second],
            [first, rest @ ..] => {
                for (i, &page) in rest.iter().enumerate() {
                    self.page_list.write(i * size_of::<u64>(), page);
                }
                [*first, self.page_list.phys()]
            }
        }
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.registers.write(CONFIGURATION, 0u32);
        settles(TIMEOUT_UNIT_NS, || self.registers.read::<u32>(STATUS) & READY == 0);
    }
}

#[derive(Clone, Copy)]
struct Shape {
    geometry: Geometry,
    sectors_per_block: u64,
}

impl Shape {
    fn of(about: &Page) -> Option<Self> {
        let chosen = about.read::<u8>(NAMESPACE_FORMAT);
        let index = usize::from(chosen & 0xf | chosen >> 1 & 0x30);
        let format: u32 = about.read(FORMATS + index * FORMAT_BYTES);
        let shift = format >> 16 & 0xff;
        if format & METADATA_MASK != 0 || !(SMALLEST_BLOCK_SHIFT..=LARGEST_BLOCK_SHIFT).contains(&shift) {
            return None;
        }
        let sectors_per_block = 1 << (LARGEST_BLOCK_SHIFT - shift);
        Some(Self {
            geometry: Geometry {
                blocks: about.read::<u64>(NAMESPACE_BLOCKS) / sectors_per_block,
                read_only: about.read::<u8>(NAMESPACE_ATTRIBUTES) & WRITE_PROTECTED != 0,
            },
            sectors_per_block,
        })
    }
}

struct Namespace {
    controller: Rc<RefCell<Controller>>,
    id: u32,
    shape: Shape,
}

pub fn open(devices: &device::Client, function: &Function) -> Result<Vec<Box<dyn Disk>>, DeviceError> {
    let mut controller = Controller::open(devices, function)?;
    controller.learn_limits()?;
    let namespaces = controller.namespaces()?;
    let controller = Rc::new(RefCell::new(controller));
    let disk = |(id, shape)| {
        let controller = controller.clone();
        Box::new(Namespace { controller, id, shape }) as Box<dyn Disk>
    };
    Ok(namespaces.into_iter().map(disk).collect())
}

impl Disk for Namespace {
    fn kind(&self) -> &'static str {
        "nvme"
    }

    fn geometry(&self) -> Geometry {
        self.shape.geometry
    }

    fn has_interrupt(&self) -> bool {
        self.controller.borrow().completion.has_interrupt()
    }

    fn transfer(&mut self, operation: Operation, first: u64, span: Span) -> bool {
        let mut controller = self.controller.borrow_mut();
        let opcode = match operation {
            Operation::Read => READ,
            Operation::Write => WRITE,
            Operation::Flush => FLUSH,
        };
        let mut at = first;
        for part in span.pages.chunks(controller.most_pages) {
            let sector = at * self.shape.sectors_per_block;
            let sectors = part.len() as u64 * self.shape.sectors_per_block;
            let command = Command {
                opcode,
                namespace: self.id,
                data: controller.describe(part),
                arguments: [sector as u32, (sector >> 32) as u32, sectors as u32 - 1],
            };
            if !controller.execute(&command) {
                return false;
            }
            at += part.len() as u64;
        }
        true
    }

    fn flush(&mut self) -> bool {
        let mut controller = self.controller.borrow_mut();
        let command = Command {
            opcode: FLUSH,
            namespace: self.id,
            ..Command::default()
        };
        !controller.has_write_cache || controller.execute(&command)
    }
}
