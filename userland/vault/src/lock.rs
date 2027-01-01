use hxcipher::argon2::{Argon2Error, Cost, Input, argon2id};
use hxcipher::seal::{KEY_BYTES, Key, TAG_BYTES};
use hxcipher::xts;

pub const MASTER_KEY_BYTES: usize = xts::KEY_BYTES;
pub const SALT_BYTES: usize = 32;
pub const LOCK_BYTES: usize = WRAPPED_AT + MASTER_KEY_BYTES + TAG_BYTES;

pub const TYPICAL_COST: Cost = Cost {
    kibibytes: 64 * 1024,
    passes: 3,
    lanes: 1,
};

const MAGIC: [u8; 8] = *b"HXVAULT1";
const VERSION: u32 = 1;
const UUID_AT: usize = 24;
const SALT_AT: usize = UUID_AT + size_of::<Uuid>();
const WRAPPED_AT: usize = SALT_AT + SALT_BYTES;
const MOST_KIBIBYTES: u32 = 1024 * 1024;
const MOST_PASSES: u32 = 64;
const MOST_LANES: u32 = 16;
const ONLY_NONCE: [u32; 3] = [0; 3];

pub type Uuid = [u8; 16];
pub type MasterKey = [u8; MASTER_KEY_BYTES];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockError {
    NotLock,
    BadCost,
    NoMemory,
    WrongPassword,
}

impl From<Argon2Error> for LockError {
    fn from(e: Argon2Error) -> Self {
        match e {
            Argon2Error::BadCost => Self::BadCost,
            Argon2Error::NoMemory => Self::NoMemory,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lock([u8; LOCK_BYTES]);

fn password_key(password: &[u8], salt: &[u8], cost: Cost) -> Result<Key, LockError> {
    let input = Input {
        password,
        salt,
        ..Input::default()
    };
    let mut key = [0; KEY_BYTES];
    argon2id(&input, cost, &mut key)?;
    Ok(Key::new(&key))
}

fn is_sane(cost: Cost) -> bool {
    cost.kibibytes <= MOST_KIBIBYTES && cost.passes <= MOST_PASSES && cost.lanes <= MOST_LANES
}

impl Lock {
    pub fn create(
        uuid: Uuid,
        master: &MasterKey,
        password: &[u8],
        salt: &[u8; SALT_BYTES],
        cost: Cost,
    ) -> Result<Self, LockError> {
        if !is_sane(cost) {
            return Err(LockError::BadCost);
        }
        let mut out = [0; LOCK_BYTES];
        out[..8].copy_from_slice(&MAGIC);
        for (at, number) in [VERSION, cost.kibibytes, cost.passes, cost.lanes].iter().enumerate() {
            out[8 + at * 4..12 + at * 4].copy_from_slice(&number.to_le_bytes());
        }
        out[UUID_AT..SALT_AT].copy_from_slice(&uuid);
        out[SALT_AT..WRAPPED_AT].copy_from_slice(salt);
        let (head, tail) = out.split_at_mut(WRAPPED_AT);
        let (wrapped, tag) = tail.split_at_mut(MASTER_KEY_BYTES);
        wrapped.copy_from_slice(master);
        tag.copy_from_slice(&password_key(password, salt, cost)?.seal(ONLY_NONCE, head, wrapped));
        Ok(Self(out))
    }

    fn number(&self, index: usize) -> u32 {
        self.0[8 + index * 4..]
            .first_chunk()
            .copied()
            .map_or(0, u32::from_le_bytes)
    }

    fn cost(&self) -> Cost {
        Cost {
            kibibytes: self.number(1),
            passes: self.number(2),
            lanes: self.number(3),
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, LockError> {
        let lock = Self(*bytes.first_chunk().ok_or(LockError::NotLock)?);
        if lock.0[..8] != MAGIC || lock.number(0) != VERSION {
            return Err(LockError::NotLock);
        }
        match is_sane(lock.cost()) {
            true => Ok(lock),
            false => Err(LockError::BadCost),
        }
    }

    pub fn bytes(&self) -> &[u8; LOCK_BYTES] {
        &self.0
    }

    pub fn uuid(&self) -> Uuid {
        core::array::from_fn(|i| self.0[UUID_AT + i])
    }

    pub fn open(&self, password: &[u8]) -> Result<MasterKey, LockError> {
        let (head, tail) = self.0.split_at(WRAPPED_AT);
        let (wrapped, tag) = tail.split_at(MASTER_KEY_BYTES);
        let mut master: MasterKey = core::array::from_fn(|i| wrapped[i]);
        let tag = tag.first_chunk::<TAG_BYTES>().ok_or(LockError::NotLock)?;
        password_key(password, &head[SALT_AT..], self.cost())?
            .open(ONLY_NONCE, head, &mut master, tag)
            .map_err(|_| LockError::WrongPassword)?;
        Ok(master)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUICK: Cost = Cost {
        kibibytes: 64,
        passes: 1,
        lanes: 1,
    };
    const MASTER: MasterKey = [7; MASTER_KEY_BYTES];

    fn lock() -> Lock {
        Lock::create([9; 16], &MASTER, b"correct horse", &[3; SALT_BYTES], QUICK).unwrap()
    }

    #[test]
    fn only_the_password_opens_the_lock() {
        let lock = Lock::decode(lock().bytes()).unwrap();
        assert_eq!(lock.uuid(), [9; 16]);
        assert_eq!(lock.open(b"correct horse"), Ok(MASTER));
        assert_eq!(lock.open(b"correct horsf"), Err(LockError::WrongPassword));
        assert_eq!(lock.open(b""), Err(LockError::WrongPassword));
    }

    #[test]
    fn the_master_key_is_not_in_the_lock() {
        let lock = lock();
        assert!(!lock.bytes().windows(8).any(|part| part == &MASTER[..8]));
    }

    #[test]
    fn a_changed_lock_never_gives_a_key() {
        let original = lock();
        for at in 0..LOCK_BYTES {
            let mut bytes = *original.bytes();
            bytes[at] ^= 1;
            let opened = Lock::decode(&bytes).and_then(|lock| lock.open(b"correct horse"));
            assert!(opened.is_err(), "byte {at}");
        }
    }

    #[test]
    fn refuses_a_greedy_lock() {
        let mut bytes = *lock().bytes();
        bytes[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Lock::decode(&bytes), Err(LockError::BadCost));
        assert_eq!(Lock::decode(&[0; 10]), Err(LockError::NotLock));
    }
}
