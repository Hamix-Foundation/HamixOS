#![no_std]
#![no_main]

extern crate alloc;

use alloc::sync::Arc;

use hxblk_disk::{Device, Port};
use hxproto::slot::{self, Error, INITRD, KERNEL, LETTER_BYTES, MENU, Server, Service};
use hxproto::transport::{Bulk, Listener};
use hxproto::{Bytes, Caller, Cap, blk, role};
use hxrt::ipc::Endpoint;
use hxrt::println;
use hxrt::sync::Mutex;
use hxslots::{Part, Slot, SlotError, Slots};

hxrt::main!(main);

const VOLUME_ARGUMENT: &[u8] = b"volume=";
const MENU_START: usize = 4096;

struct Boot {
    slots: Option<Slots<Device>>,
    window: Bulk,
}

fn failure(e: SlotError) -> Error {
    match e {
        SlotError::TooLarge(_) => Error::TooLarge,
        SlotError::NotWritten(_) => Error::NotWritten,
        SlotError::NoSlots => Error::Absent,
        SlotError::Fat(_) => Error::Io,
    }
}

fn part_of(wire: u8) -> Result<Part, Error> {
    match wire {
        MENU => Ok(Part::Menu),
        KERNEL => Ok(Part::Kernel),
        INITRD => Ok(Part::Initrd),
        _ => Err(Error::Invalid),
    }
}

fn wire(slot: Slot) -> Result<Bytes<LETTER_BYTES>, Error> {
    Bytes::from_slice(&[slot.letter()]).ok_or(Error::Invalid)
}

impl Boot {
    fn admit(&mut self, caller: &Caller) -> Result<(&mut Slots<Device>, &mut Bulk), Error> {
        match role::is_superuser(caller.badge) {
            true => Ok((self.slots.as_mut().ok_or(Error::Absent)?, &mut self.window)),
            false => Err(Error::NotPermitted),
        }
    }
}

impl Server for Boot {
    fn active(&mut self, _: &Caller) -> Result<Bytes<LETTER_BYTES>, Error> {
        wire(self.slots.as_ref().ok_or(Error::Absent)?.active())
    }

    fn window_page(&mut self, caller: &Caller, index: u8) -> Result<Cap, Error> {
        self.admit(caller)?.1.page(index).map(Cap::Slot).ok_or(Error::Invalid)
    }

    fn capacity(&mut self, caller: &Caller, part: u8) -> Result<u64, Error> {
        let (slots, _) = self.admit(caller)?;
        Ok(slots.capacity(slots.active().other(), part_of(part)?))
    }

    fn read_active(&mut self, caller: &Caller, part: u8, offset: u64, count: u32) -> Result<(), Error> {
        let (slots, window) = self.admit(caller)?;
        let out = window.bytes_mut().get_mut(..count as usize).ok_or(Error::Invalid)?;
        slots.read(slots.active(), part_of(part)?, offset, out).map_err(failure)
    }

    fn write_spare(&mut self, caller: &Caller, part: u8, offset: u64, count: u32) -> Result<(), Error> {
        let (slots, window) = self.admit(caller)?;
        let data = window.bytes().get(..count as usize).ok_or(Error::Invalid)?;
        slots.write_spare(part_of(part)?, offset, data).map_err(failure)
    }

    fn finish_spare(&mut self, caller: &Caller, part: u8, length: u64) -> Result<(), Error> {
        self.admit(caller)?
            .0
            .finish_spare(part_of(part)?, length)
            .map_err(failure)
    }

    fn switch(&mut self, caller: &Caller) -> Result<Bytes<LETTER_BYTES>, Error> {
        let next = self.admit(caller)?.0.switch().map_err(failure)?;
        println!("hxslot: the next start uses slot {}", next.letter() as char);
        wire(next)
    }
}

fn starts_volume(slots: &mut Slots<Device>, volume: &[u8]) -> bool {
    let mut menu = [0; MENU_START];
    slots.read(slots.active(), Part::Menu, 0, &mut menu).is_ok()
        && menu.windows(volume.len()).any(|text| text == volume)
}

fn find(volume: &[u8]) -> Option<Slots<Device>> {
    let client = blk::Client::connect(Endpoint(hxrt::lookup(blk::SERVICE)?)).ok()?;
    let window = Bulk::receive_shared(|index| client.window_page(index)).ok()?;
    let disks = client.disks().ok()?;
    let port = Arc::new(Mutex::new(Port { client, window }).ok()?);
    (0..disks).find_map(|disk| {
        let geometry = port.lock().client.geometry(disk).ok().filter(|g| !g.read_only)?;
        let mut slots = Slots::find(Device::whole(port.clone(), disk, geometry)).ok()?;
        starts_volume(&mut slots, volume).then_some(slots)
    })
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let Some(service) = hxrt::lookup(slot::SERVICE) else {
        println!("hxslot: no {} in the namespace", slot::SERVICE);
        return 1;
    };
    let Some(volume) = hxrt::args().skip(1).find(|a| a.starts_with(VOLUME_ARGUMENT)) else {
        println!("hxslot: expected volume=<32 hexadecimal digits>");
        return 1;
    };
    let slots = find(volume);
    match &slots {
        Some(found) => println!("hxslot: started from slot {}", found.active().letter() as char),
        None => println!("hxslot: no boot slots, the system cannot update itself"),
    }
    let Ok(window) = Bulk::create() else {
        println!("hxslot: out of memory");
        return 1;
    };
    match Listener::new(Endpoint(service)) {
        Ok(mut listener) => listener.serve(&mut Service(Boot { slots, window }), |_| false),
        Err(e) => println!("hxslot: listener: {e:?}"),
    }
    1
}
