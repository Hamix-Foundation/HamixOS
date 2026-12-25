use microhx_boot::chacha::{self, Key};
use microhx_sys::abi::{Error, ObjectType};

use crate::sync::Mutex;

const OUTPUT_WORDS: usize = 8;
const JITTER_SAMPLES: usize = 256;
const RESEED_WORDS: usize = 4;
const RESEED_AFTER_BLOCKS: u32 = 4096;
const RESEED_AFTER_SECONDS: u64 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strength {
    Seeded,
    JitterOnly,
}

struct Rng {
    key: Key,
    out: [u32; OUTPUT_WORDS],
    used: usize,
    blocks: u32,
    reseeded_at: u64,
}

struct State {
    rng: Rng,
    strength: Strength,
    reseeds: u64,
}

static STATE: Mutex<State> = Mutex::unattached(State {
    rng: Rng {
        key: [0; 8],
        out: [0; OUTPUT_WORDS],
        used: OUTPUT_WORDS,
        blocks: 0,
        reseeded_at: 0,
    },
    strength: Strength::JitterOnly,
    reseeds: 0,
});

pub(crate) fn seed(seed: Option<&[u8]>) {
    let mut s = STATE.lock();
    match seed {
        Some(bytes) => {
            s.rng.absorb_bytes(bytes);
            s.strength = Strength::Seeded;
        }
        None => s.rng.absorb_jitter(),
    }
    s.reseed();
}

pub(crate) fn attach() -> Result<(), Error> {
    STATE.attach(crate::space::create(ObjectType::Notification, 0)?);
    Ok(())
}

pub fn absorb(bytes: &[u8]) {
    let mut s = STATE.lock();
    s.rng.absorb_bytes(bytes);
    s.rng.absorb(microhx_sys::counter());
}

pub fn reseed() -> bool {
    STATE.lock().reseed()
}

pub fn reseeds() -> u64 {
    STATE.lock().reseeds
}

pub fn strength() -> Strength {
    STATE.lock().strength
}

pub fn u64() -> u64 {
    STATE.lock().fresh().next_u64()
}

pub fn below(bound: u64) -> u64 {
    STATE.lock().fresh().below(bound)
}

pub fn fill(out: &mut [u8]) {
    let mut s = STATE.lock();
    for chunk in out.chunks_mut(size_of::<u64>()) {
        let bytes = s.fresh().next_u64().to_le_bytes();
        chunk.copy_from_slice(&bytes[..chunk.len()]);
    }
}

impl State {
    fn reseed(&mut self) -> bool {
        let words = crate::cpu::random_words::<RESEED_WORDS>();
        if let Some(words) = words {
            words.into_iter().for_each(|word| self.rng.absorb(word));
            self.strength = Strength::Seeded;
        }
        let now = microhx_sys::counter();
        self.rng.absorb(now);
        self.rng.blocks = 0;
        self.rng.reseeded_at = now;
        self.reseeds += 1;
        words.is_some()
    }

    fn fresh(&mut self) -> &mut Rng {
        if self.rng.is_stale() {
            self.reseed();
        }
        &mut self.rng
    }
}

impl Rng {
    fn is_stale(&self) -> bool {
        self.used == OUTPUT_WORDS
            && (self.blocks >= RESEED_AFTER_BLOCKS
                || microhx_sys::counter().wrapping_sub(self.reseeded_at)
                    >= crate::time::frequency().saturating_mul(RESEED_AFTER_SECONDS))
    }

    fn absorb_bytes(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(size_of::<u64>()) {
            let mut word = [0u8; size_of::<u64>()];
            word[..chunk.len()].copy_from_slice(chunk);
            self.absorb(u64::from_le_bytes(word));
        }
    }

    fn absorb_jitter(&mut self) {
        let mut last = microhx_sys::counter();
        for _ in 0..JITTER_SAMPLES {
            microhx_sys::yield_now();
            let now = microhx_sys::counter();
            self.absorb(now.wrapping_sub(last));
            last = now;
        }
    }

    fn absorb(&mut self, value: u64) {
        let block = chacha::block(&self.key, 0, [value as u32, (value >> 32) as u32, 1]);
        self.key.copy_from_slice(&block[..8]);
        self.used = OUTPUT_WORDS;
    }

    fn refill(&mut self) {
        let block = chacha::block(&self.key, 0, [0; 3]);
        self.key.copy_from_slice(&block[..8]);
        self.out.copy_from_slice(&block[8..]);
        self.used = 0;
        self.blocks += 1;
    }

    fn next_u32(&mut self) -> u32 {
        if self.used == OUTPUT_WORDS {
            self.refill();
        }
        let word = core::mem::take(&mut self.out[self.used]);
        self.used += 1;
        word
    }

    fn next_u64(&mut self) -> u64 {
        u64::from(self.next_u32()) | u64::from(self.next_u32()) << 32
    }

    fn below(&mut self, bound: u64) -> u64 {
        if bound <= 1 {
            return 0;
        }
        let zone = u64::MAX - u64::MAX % bound;
        loop {
            let v = self.next_u64();
            if v < zone {
                return v % bound;
            }
        }
    }
}

pub(crate) fn locks_are_free() -> bool {
    STATE.is_free()
}
