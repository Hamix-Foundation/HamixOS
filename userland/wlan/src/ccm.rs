use alloc::vec::Vec;

use crate::aes::{Aes, BLOCK, Block};
use crate::same_bytes;

pub const NONCE_BYTES: usize = 13;
pub const TAG_BYTES: usize = 8;
const COUNTER_FLAGS: u8 = 1;
const FIRST_FLAGS: u8 = 0x59;
const LONGEST: usize = u16::MAX as usize;

fn numbered(flags: u8, nonce: &[u8; NONCE_BYTES], number: u16) -> Block {
    let mut block = [0; BLOCK];
    block[0] = flags;
    block[1..14].copy_from_slice(nonce);
    block[14..].copy_from_slice(&number.to_be_bytes());
    block
}

fn mix(into: &mut Block, data: &[u8]) {
    into.iter_mut().zip(data).for_each(|(a, b)| *a ^= b);
}

struct Session<'a> {
    aes: &'a Aes,
    nonce: &'a [u8; NONCE_BYTES],
    chain: Block,
}

impl<'a> Session<'a> {
    fn new(aes: &'a Aes, nonce: &'a [u8; NONCE_BYTES], associated: &[u8], length: u16) -> Self {
        let mut chain = aes.encrypt(&numbered(FIRST_FLAGS, nonce, length));
        let size = (associated.len() as u16).to_be_bytes();
        mix(&mut chain, &size);
        for (i, byte) in associated.iter().enumerate() {
            let at = (i + size.len()) % BLOCK;
            if at == 0 {
                chain = aes.encrypt(&chain);
            }
            chain[at] ^= byte;
        }
        Self {
            aes,
            nonce,
            chain: aes.encrypt(&chain),
        }
    }

    fn step(&mut self, number: u16) -> Block {
        let mut pair = [numbered(COUNTER_FLAGS, self.nonce, number), self.chain];
        self.aes.encrypt_pair(&mut pair);
        self.chain = pair[1];
        pair[0]
    }

    fn key_stream(&self, number: u16) -> Block {
        self.aes.encrypt(&numbered(COUNTER_FLAGS, self.nonce, number))
    }

    fn tag(&self) -> [u8; TAG_BYTES] {
        let mut tag = self.key_stream(0);
        mix(&mut tag, &self.chain);
        core::array::from_fn(|i| tag[i])
    }
}

pub fn seal(aes: &Aes, nonce: &[u8; NONCE_BYTES], associated: &[u8], out: &mut Vec<u8>, from: usize) -> Option<()> {
    let length = out.len().checked_sub(from).filter(|&length| length <= LONGEST)?;
    let mut session = Session::new(aes, nonce, associated, length as u16);
    for (i, chunk) in out[from..].chunks_mut(BLOCK).enumerate() {
        mix(&mut session.chain, chunk);
        let stream = session.step(i as u16 + 1);
        chunk.iter_mut().zip(stream).for_each(|(byte, key)| *byte ^= key);
    }
    let tag = session.tag();
    out.extend_from_slice(&tag);
    Some(())
}

pub fn open(aes: &Aes, nonce: &[u8; NONCE_BYTES], associated: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    let (data, tag) = sealed.split_last_chunk::<TAG_BYTES>()?;
    let length = u16::try_from(data.len()).ok()?;
    let mut session = Session::new(aes, nonce, associated, length);
    let mut plain = data.to_vec();
    for (i, chunk) in plain.chunks_mut(BLOCK).enumerate() {
        let stream = session.key_stream(i as u16 + 1);
        chunk.iter_mut().zip(stream).for_each(|(byte, key)| *byte ^= key);
        mix(&mut session.chain, chunk);
        session.chain = session.aes.encrypt(&session.chain);
    }
    same_bytes(&session.tag(), tag).then_some(plain)
}
