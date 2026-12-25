use microhx_abi::bootinfo::extra::ENTROPY_BYTES;
use microhx_boot::chacha::{self, Key};

use crate::arch::kaslr as hw;
use crate::boot::BootParams;
use crate::boot::fdt::Fdt;
use crate::mem::phys_to_virt;

const HARDWARE_DRAWS: usize = 4;
const ABSORB_DOMAIN: u32 = 1;
const EXTRACT_DOMAIN: u32 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    pub firmware: bool,
    pub hardware: bool,
}

impl Sources {
    pub fn strong(self) -> bool {
        self.firmware || self.hardware
    }
}

pub struct Pool {
    key: Key,
    sources: Sources,
}

impl Pool {
    pub const fn new() -> Self {
        Self {
            key: [0; 8],
            sources: Sources {
                firmware: false,
                hardware: false,
            },
        }
    }

    fn absorb_words(&mut self, a: u32, b: u32) {
        let out = chacha::block(&self.key, ABSORB_DOMAIN, [a, b, 0]);
        self.key.copy_from_slice(&out[..8]);
    }

    pub fn absorb(&mut self, v: u64) {
        self.absorb_words(v as u32, (v >> 32) as u32);
    }

    pub fn absorb_bytes(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut w = [0u8; 8];
            w[..chunk.len()].copy_from_slice(chunk);
            self.absorb(u64::from_le_bytes(w));
        }
    }

    pub fn sources(&self) -> Sources {
        self.sources
    }

    pub fn extract(&mut self) -> [u8; ENTROPY_BYTES] {
        let out = chacha::block(&self.key, EXTRACT_DOMAIN, [0; 3]);
        self.key.copy_from_slice(&out[8..]);
        let mut seed = [0u8; ENTROPY_BYTES];
        for (dst, w) in seed.as_chunks_mut::<4>().0.iter_mut().zip(&out[..8]) {
            dst.copy_from_slice(&w.to_le_bytes());
        }
        seed
    }
}

impl Default for Pool {
    fn default() -> Self {
        Self::new()
    }
}

pub fn gather(params: &BootParams) -> Pool {
    debug_assert!(chacha::known_answer(), "chacha20 known answer test failed");
    let mut pool = Pool::new();
    pool.absorb(hw::counter());
    if let Some(seed) = params.seed {
        seed.iter().for_each(|&w| pool.absorb(w));
        pool.sources.firmware = true;
    }
    if let Some(tree) = params
        .fdt
        .and_then(|pa| unsafe { Fdt::from_ptr(phys_to_virt(pa) as *const u8) })
    {
        for value in tree.seeds().filter(|v| v.iter().any(|&b| b != 0)) {
            pool.absorb_bytes(value);
            pool.sources.firmware = true;
        }
    }
    for _ in 0..HARDWARE_DRAWS {
        match hw::random() {
            Some(v) => {
                pool.absorb(v);
                pool.sources.hardware = true;
            }
            None => break,
        }
    }
    pool.absorb(hw::counter());
    pool
}
