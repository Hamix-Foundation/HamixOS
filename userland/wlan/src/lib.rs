#![no_std]

extern crate alloc;

#[cfg(feature = "access-point")]
pub mod access_point;
pub mod aes;
pub mod ccm;
pub mod ccmp;
pub mod eapol;
pub mod frame;
pub mod keys;
pub mod rsn;
pub mod sha1;
mod station;
pub mod wrap;

pub use station::{Failure, Network, Radio, State, Station};

pub type Address = [u8; 6];
pub type PairwiseMaster = [u8; 32];

pub const BROADCAST: Address = [0xff; 6];
pub const LONGEST_NAME: usize = 32;
const PASSPHRASE_ROUNDS: usize = 4096;
const SHORTEST_PASSPHRASE: usize = 8;
const LONGEST_PASSPHRASE: usize = 63;

pub(crate) fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |differs, (a, b)| differs | a ^ b) == 0
}

pub fn pairwise_master(passphrase: &[u8], name: &[u8]) -> Option<PairwiseMaster> {
    let is_plain = passphrase.iter().all(|byte| (b' '..=b'~').contains(byte));
    if !is_plain || !(SHORTEST_PASSPHRASE..=LONGEST_PASSPHRASE).contains(&passphrase.len()) {
        return None;
    }
    let mut master = PairwiseMaster::default();
    sha1::stretch(passphrase, name, PASSPHRASE_ROUNDS, &mut master);
    Some(master)
}
