use core::sync::atomic::{AtomicUsize, Ordering};

use hxproto::Cap;
use hxproto::device::{self, Client};
use hxrt::space;
use hxrt::sys::abi::{CPtr, Error, ObjectType, Rights};
use hxrt::sys::invoke::{frame_address, frame_map_io, frame_unmap, io_page_table_map};

use crate::DeviceError;

const TABLE_LEVELS: usize = 2;
const UNBADGED: usize = 0;

const NOT_CONFINED: CPtr = 0;

static IO_SPACE: AtomicUsize = AtomicUsize::new(NOT_CONFINED);

pub fn enter(devices: &Client) -> Result<(), DeviceError> {
    if IO_SPACE.load(Ordering::Acquire) != NOT_CONFINED {
        return Ok(());
    }
    match devices.io_space() {
        Ok(Cap::Slot(space)) => {
            IO_SPACE.store(space, Ordering::Release);
            Ok(())
        }
        Ok(_) => Err(DeviceError::Malformed),
        Err(device::Error::Unsupported) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub struct Exposure {
    pub address: u64,
    alias: Option<CPtr>,
}

fn add_table(io_space: CPtr, address: usize) -> Result<(), Error> {
    let table = space::create(ObjectType::IoPageTable, 0)?;
    match io_page_table_map(table, io_space, address) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = space::destroy(table);
            match e {
                Error::DeleteFirst => Ok(()),
                e => Err(e),
            }
        }
    }
}

fn map(alias: CPtr, io_space: CPtr, address: usize) -> Result<(), Error> {
    for _ in 0..TABLE_LEVELS {
        match frame_map_io(alias, io_space, address, Rights::RW) {
            Err(Error::FailedLookup) => add_table(io_space, address)?,
            outcome => return outcome,
        }
    }
    frame_map_io(alias, io_space, address, Rights::RW)
}

impl Exposure {
    pub fn of(frame: CPtr) -> Result<Self, Error> {
        let address = frame_address(frame)?;
        let alias = match IO_SPACE.load(Ordering::Acquire) {
            NOT_CONFINED => None,
            io_space => {
                let alias = space::mint(frame, Rights::RW, UNBADGED)?;
                map(alias, io_space, address).inspect_err(|_| {
                    let _ = space::destroy(alias);
                })?;
                Some(alias)
            }
        };
        Ok(Self {
            address: address as u64,
            alias,
        })
    }
}

impl Drop for Exposure {
    fn drop(&mut self) {
        if let Some(alias) = self.alias {
            let _ = frame_unmap(alias);
            let _ = space::destroy(alias);
        }
    }
}
