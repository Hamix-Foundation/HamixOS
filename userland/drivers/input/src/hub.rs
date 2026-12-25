use alloc::collections::{BTreeMap, VecDeque};

use hxproto::Cap;
use hxproto::input::{Error, KeyEvent, PRESSED, PointerEvent, RELEASED, REPEATED};
use hxproto::input_feed::{self, MAX_DEVICES};
use hxrt::ipc::Notification;
use hxrt::space;
use hxrt::sys::abi::CPtr;

use crate::pointer;

const QUEUE_LIMIT: usize = 256;
const KEY_CODES: usize = 0x300;
const REPEAT_DELAY_NS: u64 = 500_000_000;
const REPEAT_INTERVAL_NS: u64 = 33_000_000;
const MODIFIERS: [u16; 8] = [29, 42, 54, 56, 97, 100, 125, 126];

pub const INTERNAL: usize = usize::MAX;
pub const MAX_READERS: usize = 16;

pub struct Stream<T> {
    pub events: VecDeque<T>,
    watcher: Option<CPtr>,
}

impl<T> Stream<T> {
    const fn new() -> Self {
        Self {
            events: VecDeque::new(),
            watcher: None,
        }
    }

    fn push(&mut self, event: T) {
        self.queue(event);
        self.wake();
    }

    fn queue(&mut self, event: T) {
        if self.events.len() == QUEUE_LIMIT {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    fn wake(&self) {
        if let Some(watcher) = self.watcher {
            Notification(watcher).signal();
        }
    }

    pub fn watch(&mut self, signal: Cap) -> Result<(), Error> {
        let Cap::Slot(signal) = signal else {
            return Err(Error::BadSignal);
        };
        if let Some(old) = self.watcher.replace(signal) {
            let _ = space::destroy(old);
        }
        if !self.events.is_empty() {
            self.wake();
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SourceId {
    pub client: usize,
    pub device: u32,
}

struct Source {
    held: [u64; KEY_CODES / 64],
    buttons: u8,
    repeats: bool,
}

impl Source {
    fn holds(&self, code: u16) -> bool {
        self.held[usize::from(code) / 64] & (1 << (code % 64)) != 0
    }

    fn set(&mut self, code: u16, held: bool) {
        let word = &mut self.held[usize::from(code) / 64];
        match held {
            true => *word |= 1 << (code % 64),
            false => *word &= !(1 << (code % 64)),
        }
    }
}

struct Repeat {
    source: SourceId,
    code: u16,
    due: u64,
}

pub struct Reader {
    pub keys: Stream<KeyEvent>,
    pub pointer: Stream<PointerEvent>,
}

impl Reader {
    const fn new() -> Self {
        Self {
            keys: Stream::new(),
            pointer: Stream::new(),
        }
    }

    fn point(&mut self, event: PointerEvent) {
        let merged = self
            .pointer
            .events
            .back_mut()
            .is_some_and(|last| pointer::merge(last, &event));
        match merged {
            true => self.pointer.wake(),
            false => self.pointer.push(event),
        }
    }
}

pub struct Hub {
    readers: BTreeMap<usize, Reader>,
    grabs: alloc::vec::Vec<usize>,
    sources: BTreeMap<SourceId, Source>,
    pressed: [u8; KEY_CODES],
    repeat: Option<Repeat>,
    next_device: u32,
}

impl Hub {
    pub const fn new() -> Self {
        Self {
            readers: BTreeMap::new(),
            grabs: alloc::vec::Vec::new(),
            sources: BTreeMap::new(),
            pressed: [0; KEY_CODES],
            repeat: None,
            next_device: 0,
        }
    }

    pub fn reader(&mut self, client: usize) -> Result<&mut Reader, Error> {
        if !self.readers.contains_key(&client) && self.readers.len() >= MAX_READERS {
            return Err(Error::TooManyClients);
        }
        Ok(self.readers.entry(client).or_insert_with(Reader::new))
    }

    fn targets(&mut self) -> impl Iterator<Item = &mut Reader> {
        let grab = self.grabs.last().copied();
        self.readers
            .iter_mut()
            .filter(move |(client, _)| grab.is_none_or(|g| g == **client))
            .map(|(_, reader)| reader)
    }

    fn send_key(&mut self, event: KeyEvent) {
        self.targets().for_each(|r| r.keys.push(event));
    }

    fn send_pointer(&mut self, event: PointerEvent) {
        self.targets().for_each(|r| r.point(event));
    }

    fn let_go(&mut self) {
        for code in 0..KEY_CODES as u16 {
            if self.pressed[usize::from(code)] > 0 {
                self.send_key(KeyEvent { code, action: RELEASED });
            }
        }
        if self.buttons() != 0 {
            self.send_pointer(PointerEvent::default());
        }
    }

    pub fn grab(&mut self, client: usize) -> Result<(), Error> {
        self.reader(client)?;
        if self.grabs.last() != Some(&client) {
            self.let_go();
            self.grabs.retain(|&c| c != client);
            self.grabs.push(client);
        }
        Ok(())
    }

    pub fn ungrab(&mut self, client: usize) {
        if self.grabs.last() == Some(&client) {
            self.let_go();
        }
        self.grabs.retain(|&c| c != client);
    }

    pub fn attach(&mut self, client: usize, repeats: bool) -> Result<SourceId, input_feed::Error> {
        if client != INTERNAL && self.sources.keys().filter(|s| s.client == client).count() >= MAX_DEVICES {
            return Err(input_feed::Error::TooManyDevices);
        }
        let id = SourceId {
            client,
            device: self.next_device,
        };
        self.next_device = self.next_device.wrapping_add(1);
        self.sources.insert(
            id,
            Source {
                held: [0; KEY_CODES / 64],
                buttons: 0,
                repeats,
            },
        );
        Ok(id)
    }

    pub fn key(&mut self, id: SourceId, code: u16, action: u8) -> Result<(), input_feed::Error> {
        let source = self.sources.get_mut(&id).ok_or(input_feed::Error::UnknownDevice)?;
        if usize::from(code) >= KEY_CODES {
            return Ok(());
        }
        let repeats = source.repeats;
        match action {
            PRESSED if !source.holds(code) => {
                source.set(code, true);
                self.press(code);
                if repeats && !MODIFIERS.contains(&code) {
                    self.repeat = Some(Repeat {
                        source: id,
                        code,
                        due: crate::deadline_after_ns(REPEAT_DELAY_NS),
                    });
                }
            }
            RELEASED if source.holds(code) => {
                source.set(code, false);
                self.release(code);
                if self.repeat.as_ref().is_some_and(|r| r.source == id && r.code == code) {
                    self.repeat = None;
                }
            }
            REPEATED if source.holds(code) && !repeats => self.send_key(KeyEvent { code, action }),
            _ => {}
        }
        Ok(())
    }

    fn press(&mut self, code: u16) {
        let count = &mut self.pressed[usize::from(code)];
        *count = count.saturating_add(1);
        if *count == 1 {
            self.send_key(KeyEvent { code, action: PRESSED });
        }
    }

    fn release(&mut self, code: u16) {
        let count = &mut self.pressed[usize::from(code)];
        *count = count.saturating_sub(1);
        if *count == 0 {
            self.send_key(KeyEvent { code, action: RELEASED });
        }
    }

    fn buttons(&self) -> u8 {
        self.sources.values().fold(0, |b, s| b | s.buttons)
    }

    pub fn pointer(&mut self, id: SourceId, event: PointerEvent) -> Result<(), input_feed::Error> {
        let source = self.sources.get_mut(&id).ok_or(input_feed::Error::UnknownDevice)?;
        source.buttons = event.buttons;
        let event = PointerEvent {
            buttons: self.buttons(),
            ..event
        };
        self.send_pointer(event);
        Ok(())
    }

    pub fn detach(&mut self, id: SourceId) -> Result<(), input_feed::Error> {
        let source = self.sources.remove(&id).ok_or(input_feed::Error::UnknownDevice)?;
        for code in 0..KEY_CODES as u16 {
            if source.holds(code) {
                self.release(code);
            }
        }
        if self.repeat.as_ref().is_some_and(|r| r.source == id) {
            self.repeat = None;
        }
        if source.buttons != 0 {
            let buttons = self.buttons();
            self.send_pointer(PointerEvent {
                buttons,
                ..PointerEvent::default()
            });
        }
        Ok(())
    }

    pub fn repeat_due(&mut self, now: u64) -> Option<u64> {
        let repeat = self.repeat.as_mut()?;
        if now >= repeat.due {
            repeat.due = now.saturating_add(hxrt::time::ns_to_ticks(REPEAT_INTERVAL_NS));
            let code = repeat.code;
            self.send_key(KeyEvent { code, action: REPEATED });
        }
        self.repeat.as_ref().map(|r| r.due)
    }
}
