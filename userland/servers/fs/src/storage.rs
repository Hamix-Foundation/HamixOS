use alloc::boxed::Box;

use hxblk_disk::Device;
use hxfs_volume::{Disk, DiskError};
use hxproto::{Bytes, disk_key};
use hxrt::ipc::Endpoint;
use hxrt::println;
use hxvault::{Keyhole, Lock, Locked, lock_in};

pub enum Storage {
    Open(Device),
    Locked(Box<Locked<Device>>),
}

impl Storage {
    fn disk(&mut self) -> &mut dyn Disk {
        match self {
            Self::Open(device) => device,
            Self::Locked(locked) => locked.as_mut(),
        }
    }
}

impl Disk for Storage {
    fn blocks(&self) -> u64 {
        match self {
            Self::Open(device) => device.blocks(),
            Self::Locked(locked) => locked.blocks(),
        }
    }

    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
        self.disk().read(first, out)
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        self.disk().write(first, data)
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        self.disk().flush()
    }
}

pub struct Unlocker(Option<disk_key::Client>);

impl Unlocker {
    pub fn connect() -> Self {
        Self(hxrt::lookup(disk_key::SERVICE).and_then(|service| disk_key::Client::connect(Endpoint(service)).ok()))
    }

    pub fn open(&self, device: Device, lock: &Lock) -> Option<Storage> {
        let Some(client) = &self.0 else {
            println!("hxfs: the volume is encrypted, but nobody can ask for its password");
            return None;
        };
        println!("hxfs: the volume is encrypted, waiting for the password");
        let recovery = lock_in(&mut device.clone(), Keyhole::Recovery).filter(|spare| spare.uuid() == lock.uuid());
        let recovery = recovery.and_then(|spare| Bytes::from_slice(spare.bytes()));
        match client.unlock(Bytes::from_slice(lock.bytes())?, recovery) {
            Ok(key) => Some(Storage::Locked(Box::new(Locked::new(
                device,
                key.as_slice().first_chunk()?,
            )))),
            Err(e) => {
                println!("hxfs: cannot unlock the volume: {e:?}");
                None
            }
        }
    }
}

impl Drop for Unlocker {
    fn drop(&mut self) {
        if let Some(client) = &self.0 {
            let _ = client.dismiss();
        }
    }
}
