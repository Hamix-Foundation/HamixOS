use alloc::vec;
use alloc::vec::Vec;

use hxcipher::xts::Xts;
use hxfs_volume::{BLOCK, Disk, DiskError};

use crate::lock::{LOCK_BYTES, Lock, MasterKey};

pub const DATA_START: u64 = 16;

const PIECE: usize = 16 * BLOCK;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keyhole {
    Password,
    Recovery,
}

impl Keyhole {
    const fn copies(self) -> [u64; 2] {
        match self {
            Self::Password => [0, 8],
            Self::Recovery => [4, 12],
        }
    }
}

pub struct Locked<D> {
    disk: D,
    cipher: Xts,
    piece: Vec<u8>,
}

pub fn lock_of(disk: &mut impl Disk) -> Option<Lock> {
    lock_in(disk, Keyhole::Password).or_else(|| lock_in(disk, Keyhole::Recovery))
}

pub fn lock_in(disk: &mut impl Disk, keyhole: Keyhole) -> Option<Lock> {
    let mut block = vec![0; BLOCK];
    keyhole.copies().into_iter().find_map(|at| {
        disk.read(at, &mut block).ok()?;
        Lock::decode(&block).ok()
    })
}

pub fn write_lock(disk: &mut impl Disk, keyhole: Keyhole, lock: &Lock) -> Result<(), DiskError> {
    let mut block = vec![0; BLOCK];
    block[..LOCK_BYTES].copy_from_slice(lock.bytes());
    fill(disk, keyhole, &block)
}

pub fn erase_lock(disk: &mut impl Disk, keyhole: Keyhole) -> Result<(), DiskError> {
    fill(disk, keyhole, &vec![0; BLOCK])
}

fn fill(disk: &mut impl Disk, keyhole: Keyhole, block: &[u8]) -> Result<(), DiskError> {
    for at in keyhole.copies() {
        disk.write(at, block)?;
        disk.flush()?;
    }
    Ok(())
}

impl<D: Disk> Locked<D> {
    pub fn new(disk: D, master: &MasterKey) -> Self {
        Self {
            disk,
            cipher: Xts::new(master),
            piece: vec![0; PIECE],
        }
    }

    fn place(&self, first: u64, bytes: usize) -> Result<u64, DiskError> {
        first
            .checked_add((bytes / BLOCK) as u64)
            .filter(|&end| end <= self.blocks() && bytes.is_multiple_of(BLOCK))
            .map(|_| DATA_START + first)
            .ok_or(DiskError::OutOfRange)
    }
}

impl<D: Disk> Disk for Locked<D> {
    fn blocks(&self) -> u64 {
        self.disk.blocks().saturating_sub(DATA_START)
    }

    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
        let at = self.place(first, out.len())?;
        self.disk.read(at, out)?;
        self.cipher.open(first, out);
        Ok(())
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        let at = self.place(first, data.len())?;
        for (i, part) in data.chunks(PIECE).enumerate() {
            let ahead = (i * PIECE / BLOCK) as u64;
            let piece = &mut self.piece[..part.len()];
            piece.copy_from_slice(part);
            self.cipher.seal(first + ahead, piece);
            self.disk.write(at + ahead, piece)?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        self.disk.flush()
    }
}

#[cfg(test)]
mod tests {
    use hxfs_volume::{Identity, Kind, Owner, ROOT, Time, Volume, probe};

    use super::*;
    use crate::RECOVERY_COST;
    use crate::lock::{MASTER_KEY_BYTES, SALT_BYTES};

    const BLOCKS: usize = 4096;

    #[derive(Clone)]
    struct Memory(Vec<u8>);

    impl Disk for Memory {
        fn blocks(&self) -> u64 {
            (self.0.len() / BLOCK) as u64
        }

        fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
            let at = first as usize * BLOCK;
            out.copy_from_slice(self.0.get(at..at + out.len()).ok_or(DiskError::OutOfRange)?);
            Ok(())
        }

        fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
            let at = first as usize * BLOCK;
            let place = self.0.get_mut(at..at + data.len()).ok_or(DiskError::OutOfRange)?;
            place.copy_from_slice(data);
            Ok(())
        }

        fn flush(&mut self) -> Result<(), DiskError> {
            Ok(())
        }
    }

    #[test]
    fn a_volume_lives_behind_the_lock_and_leaves_no_trace() {
        let master: MasterKey = core::array::from_fn(|i| i as u8);
        let secret = [b"a very secret sentence".as_slice(); 300].concat();
        let time = Time { seconds: 1, nanos: 0 };
        let disk = Memory(vec![0; BLOCKS * BLOCK]);
        let mut volume = Volume::format(Locked::new(disk, &master), Identity::default(), time).unwrap();
        let file = volume
            .create(ROOT, b"hidden-name", Kind::File, 0o600, Owner::default())
            .unwrap();
        volume.write(file, 0, &secret).unwrap();
        volume.commit().unwrap();
        let mut raw = volume.into_disk().disk;
        for trace in [b"secret".as_slice(), b"hidden-name", b"HXFSVOL1"] {
            assert!(!raw.0.windows(trace.len()).any(|part| part == trace));
        }
        assert!(probe(&mut raw).is_err());
        let mut again = Volume::mount(Locked::new(raw.clone(), &master)).unwrap();
        let file = again.lookup(ROOT, b"hidden-name").unwrap();
        let mut read = vec![0; secret.len()];
        again.read(file, 0, &mut read).unwrap();
        assert!(read == secret);
        assert!(Volume::mount(Locked::new(raw, &[1; MASTER_KEY_BYTES])).is_err());
    }

    #[test]
    fn a_damaged_first_copy_of_the_lock_is_survivable() {
        let cost = crate::Cost {
            kibibytes: 64,
            passes: 1,
            lanes: 1,
        };
        let lock = Lock::create([1; 16], &[2; MASTER_KEY_BYTES], b"p", &[3; SALT_BYTES], cost).unwrap();
        let mut disk = Memory(vec![0; 32 * BLOCK]);
        assert!(lock_of(&mut disk).is_none());
        write_lock(&mut disk, Keyhole::Password, &lock).unwrap();
        disk.0[..BLOCK].fill(0xff);
        assert_eq!(lock_of(&mut disk), Some(lock));
    }

    #[test]
    fn the_password_and_the_recovery_key_open_the_same_disk() {
        let master = [7; MASTER_KEY_BYTES];
        let lock = |secret: &[u8]| Lock::create([1; 16], &master, secret, &[3; SALT_BYTES], RECOVERY_COST).unwrap();
        let mut disk = Memory(vec![0; 32 * BLOCK]);
        write_lock(&mut disk, Keyhole::Password, &lock(b"old")).unwrap();
        write_lock(&mut disk, Keyhole::Recovery, &lock(b"spare")).unwrap();
        write_lock(&mut disk, Keyhole::Password, &lock(b"new")).unwrap();
        let opens =
            |disk: &mut Memory, keyhole, secret: &[u8]| lock_in(disk, keyhole).unwrap().open(secret) == Ok(master);
        assert!(opens(&mut disk, Keyhole::Password, b"new"));
        assert!(!opens(&mut disk, Keyhole::Password, b"old"));
        assert!(opens(&mut disk, Keyhole::Recovery, b"spare"));
        assert!(disk.0[DATA_START as usize * BLOCK..].iter().all(|&byte| byte == 0));
        erase_lock(&mut disk, Keyhole::Recovery).unwrap();
        assert!(lock_in(&mut disk, Keyhole::Recovery).is_none());
        assert!(opens(&mut disk, Keyhole::Password, b"new"));
    }
}
