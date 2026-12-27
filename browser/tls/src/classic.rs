use alloc::vec::Vec;

use crate::TlsError;
use crate::client::{
    CERTIFICATE, Config, FINISHED, Handshake, NEW_SESSION_TICKET, Parser, SIGNATURES, Transport, Wire, nested,
};
use crate::digest::Hash;
use crate::record::{CHANGE_CIPHER_SPEC, HANDSHAKE, Protection, Suite};
use crate::share::{Group, Secret};

const SERVER_KEY_EXCHANGE: u8 = 12;
const CERTIFICATE_REQUEST: u8 = 13;
const SERVER_HELLO_DONE: u8 = 14;
const CLIENT_KEY_EXCHANGE: u8 = 16;
const NAMED_CURVE: usize = 3;
const MASTER: usize = 48;
const FINISHED_TAG: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Exchange {
    Curve,
    Finite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicSuite {
    pub code: u16,
    exchange: Exchange,
    cipher: Suite,
}

const fn suite(code: u16, exchange: Exchange, cipher: Suite) -> ClassicSuite {
    ClassicSuite { code, exchange, cipher }
}

pub const CLASSIC_SUITES: [ClassicSuite; 9] = [
    suite(0xcca9, Exchange::Curve, Suite::ChaCha20),
    suite(0xcca8, Exchange::Curve, Suite::ChaCha20),
    suite(0xc02b, Exchange::Curve, Suite::Aes128),
    suite(0xc02f, Exchange::Curve, Suite::Aes128),
    suite(0xc02c, Exchange::Curve, Suite::Aes256),
    suite(0xc030, Exchange::Curve, Suite::Aes256),
    suite(0xccaa, Exchange::Finite, Suite::ChaCha20),
    suite(0x009e, Exchange::Finite, Suite::Aes128),
    suite(0x009f, Exchange::Finite, Suite::Aes256),
];

pub struct Agreed<'a> {
    pub suite: ClassicSuite,
    pub client_random: &'a [u8],
    pub server_random: &'a [u8],
    pub extended_master: bool,
}

struct Offer<'a> {
    signed: &'a [u8],
    ours: Vec<u8>,
    shared: Vec<u8>,
    proof: Parser<'a>,
}

fn certificates(body: &[u8]) -> Result<Vec<Vec<u8>>, TlsError> {
    let mut list = Parser(Parser(body).vector(3)?);
    let mut chain = Vec::new();
    while !list.0.is_empty() {
        chain.push(list.vector(3)?.to_vec());
    }
    Ok(chain)
}

fn message(kind: u8, fill: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut message = alloc::vec![kind];
    nested(&mut message, 3, fill);
    message
}

fn offer<'a>(body: &'a [u8], exchange: Exchange, secret: &Secret) -> Result<Offer<'a>, TlsError> {
    let mut p = Parser(body);
    let (ours, shared) = match exchange {
        Exchange::Curve => {
            if p.number(1)? != NAMED_CURVE {
                return Err(TlsError::NoCommonParameters);
            }
            let group = Group::of(p.number(2)?)?;
            let shared = secret.shared(group, p.vector(1)?)?;
            let mut ours = Vec::new();
            let public = secret.public(group)?;
            nested(&mut ours, 1, |o| o.extend_from_slice(&public));
            (ours, shared)
        }
        Exchange::Finite => {
            let (prime, generator, theirs) = (p.vector(2)?, p.vector(2)?, p.vector(2)?);
            let finite = secret.finite(prime, generator, theirs)?;
            let mut ours = Vec::new();
            nested(&mut ours, 2, |o| o.extend_from_slice(&finite.ours));
            (ours, finite.shared)
        }
    };
    Ok(Offer {
        signed: &body[..body.len() - p.0.len()],
        ours,
        shared,
        proof: p,
    })
}

fn finished(hash: Hash, master: &[u8], label: &[u8], transcript: &[u8]) -> [u8; FINISHED_TAG] {
    let mut tag = [0u8; FINISHED_TAG];
    hash.stretch(master, label, &[hash.of(transcript).as_slice()], &mut tag);
    tag
}

pub fn complete<T: Transport>(
    wire: &mut Wire<T>,
    handshake: &mut Handshake,
    config: &Config,
    secret: &Secret,
    agreed: &Agreed,
) -> Result<(), TlsError> {
    let hash = agreed.suite.cipher.hash();
    let chain = certificates(&handshake.expect(wire, CERTIFICATE)?)?;
    let leaf = config.trust.verify(&chain, config.host, config.now)?;
    let body = handshake.expect(wire, SERVER_KEY_EXCHANGE)?;
    let mut offer = offer(&body, agreed.suite.exchange, secret)?;
    let code = offer.proof.number(2)?;
    let scheme = SIGNATURES
        .iter()
        .find_map(|(known, scheme)| (usize::from(*known) == code).then_some(*scheme))
        .ok_or(TlsError::BadSignature)?;
    let signed = [agreed.client_random, agreed.server_random, offer.signed].concat();
    leaf.key.verify(scheme, &signed, offer.proof.vector(2)?)?;
    let mut asks_certificate = false;
    loop {
        match handshake.message(wire)? {
            (CERTIFICATE_REQUEST, _) if !asks_certificate => asks_certificate = true,
            (SERVER_HELLO_DONE, body) if body.is_empty() => break,
            _ => return Err(TlsError::Unexpected),
        }
    }
    if !handshake.pending.is_empty() {
        return Err(TlsError::Unexpected);
    }
    if asks_certificate {
        handshake.send(wire, message(CERTIFICATE, |m| nested(m, 3, |_| {})))?;
    }
    handshake.send(wire, message(CLIENT_KEY_EXCHANGE, |m| m.extend_from_slice(&offer.ours)))?;
    let mut master = [0u8; MASTER];
    let (client, server) = (agreed.client_random, agreed.server_random);
    match agreed.extended_master {
        true => {
            let context = hash.of(&handshake.transcript);
            hash.stretch(
                &offer.shared,
                b"extended master secret",
                &[context.as_slice()],
                &mut master,
            );
        }
        false => hash.stretch(&offer.shared, b"master secret", &[client, server], &mut master),
    }
    let (key, iv) = (agreed.suite.cipher.key_len(), agreed.suite.cipher.classic_iv_len());
    let mut block = alloc::vec![0u8; 2 * (key + iv)];
    hash.stretch(&master, b"key expansion", &[server, client], &mut block);
    let (keys, ivs) = block.split_at(2 * key);
    wire.next_read = Some(Protection::classic(agreed.suite.cipher, &keys[key..], &ivs[iv..]));
    wire.send(CHANGE_CIPHER_SPEC, &[1])?;
    wire.write = Some(Protection::classic(agreed.suite.cipher, &keys[..key], &ivs[..iv]));
    let tag = finished(hash, &master, b"client finished", &handshake.transcript);
    handshake.send(wire, message(FINISHED, |m| m.extend_from_slice(&tag)))?;
    loop {
        let expected = finished(hash, &master, b"server finished", &handshake.transcript);
        match handshake.message(wire)? {
            (NEW_SESSION_TICKET, _) if wire.next_read.is_some() => {}
            (FINISHED, body) if wire.next_read.is_none() => {
                let is_right = hxsign::equal_in_constant_time(&body, &expected) && handshake.pending.is_empty();
                return is_right.then_some(()).ok_or(TlsError::BadSignature);
            }
            _ => return Err(TlsError::Unexpected),
        }
    }
}

impl Handshake {
    fn send<T: Transport>(&mut self, wire: &mut Wire<T>, message: Vec<u8>) -> Result<(), TlsError> {
        self.transcript.extend_from_slice(&message);
        wire.send(HANDSHAKE, &message)
    }
}
