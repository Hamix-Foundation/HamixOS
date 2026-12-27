use alloc::vec::Vec;

use crate::TlsError;
use crate::classic::{self, Agreed, CLASSIC_SUITES};
use crate::digest::{Digest, Hash};
use crate::record::{
    ALERT, APPLICATION, CHANGE_CIPHER_SPEC, HANDSHAKE, HEADER, MAX_PLAIN, MAX_SEALED, Protection, Suite,
};
use crate::share::{Group, Secret};
use crate::trust::TrustStore;
use crate::x509::Scheme;

const HELLO_REQUEST: u8 = 0;
const CLIENT_HELLO: u8 = 1;
const SERVER_HELLO: u8 = 2;
pub const NEW_SESSION_TICKET: u8 = 4;
const ENCRYPTED_EXTENSIONS: u8 = 8;
pub const CERTIFICATE: u8 = 11;
const CERTIFICATE_VERIFY: u8 = 15;
pub const FINISHED: u8 = 20;
const KEY_UPDATE: u8 = 24;
const LEGACY_VERSION: u16 = 0x0303;
const TLS_1_3: u16 = 0x0304;
const TLS_1_2: u16 = 0x0303;
const DOWNGRADED: [&[u8]; 2] = [b"DOWNGRD\x01", b"DOWNGRD\x00"];
const MESSAGE_HASH: u8 = 254;
const EXT_SERVER_NAME: u16 = 0;
const EXT_GROUPS: u16 = 10;
const EXT_POINT_FORMATS: u16 = 11;
const EXT_SIGNATURES: u16 = 13;
const EXT_PROTOCOLS: u16 = 16;
const EXT_EXTENDED_MASTER: u16 = 23;
const EXT_VERSIONS: u16 = 43;
const EXT_COOKIE: u16 = 44;
const EXT_KEY_SHARE: u16 = 51;
const EXT_RENEGOTIATION: u16 = 0xff01;
const CLOSE_NOTIFY: u8 = 0;
const MAX_HANDSHAKE: usize = 1 << 17;
const MAX_EMPTY_RECORDS: usize = 16;
const PROTOCOL: &[u8] = b"http/1.1";
const VERIFY_CONTEXT: &[u8] = b"TLS 1.3, server CertificateVerify";
pub const SIGNATURES: [(u16, Scheme); 9] = [
    (0x0403, Scheme::Ecdsa(Hash::Sha256)),
    (0x0503, Scheme::Ecdsa(Hash::Sha384)),
    (0x0807, Scheme::Ed25519),
    (0x0804, Scheme::RsaPss(Hash::Sha256)),
    (0x0805, Scheme::RsaPss(Hash::Sha384)),
    (0x0806, Scheme::RsaPss(Hash::Sha512)),
    (0x0401, Scheme::RsaPkcs1(Hash::Sha256)),
    (0x0501, Scheme::RsaPkcs1(Hash::Sha384)),
    (0x0601, Scheme::RsaPkcs1(Hash::Sha512)),
];
const RETRY_RANDOM: [u8; 32] = [
    0xcf, 0x21, 0xad, 0x74, 0xe5, 0x9a, 0x61, 0x11, 0xbe, 0x1d, 0x8c, 0x02, 0x1e, 0x65, 0xb8, 0x91, 0xc2, 0xa2, 0x11,
    0x16, 0x7a, 0xbb, 0x8c, 0x5e, 0x07, 0x9e, 0x09, 0xe2, 0xc8, 0xa8, 0x33, 0x9c,
];

pub trait Transport {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TlsError>;
    fn write_all(&mut self, bytes: &[u8]) -> Result<(), TlsError>;
}

pub struct Config<'a> {
    pub trust: &'a TrustStore,
    pub host: &'a str,
    pub now: u64,
    pub entropy: [u8; 96],
}

pub struct Wire<T> {
    transport: T,
    read: Option<Protection>,
    pub next_read: Option<Protection>,
    pub write: Option<Protection>,
    out: Vec<u8>,
}

pub struct Parser<'a>(pub &'a [u8]);

impl<'a> Parser<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], TlsError> {
        let (head, tail) = self.0.split_at_checked(n).ok_or(TlsError::Malformed)?;
        self.0 = tail;
        Ok(head)
    }

    pub fn number(&mut self, bytes: usize) -> Result<usize, TlsError> {
        Ok(self.take(bytes)?.iter().fold(0, |all, b| all << 8 | usize::from(*b)))
    }

    pub fn vector(&mut self, length_bytes: usize) -> Result<&'a [u8], TlsError> {
        let length = self.number(length_bytes)?;
        self.take(length)
    }
}

pub fn nested(out: &mut Vec<u8>, length_bytes: usize, fill: impl FnOnce(&mut Vec<u8>)) {
    let start = out.len();
    out.resize(start + length_bytes, 0);
    fill(out);
    let length = (out.len() - start - length_bytes) as u32;
    let digits = length.to_be_bytes();
    out[start..start + length_bytes].copy_from_slice(&digits[4 - length_bytes..]);
}

fn short(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

impl<T: Transport> Wire<T> {
    fn fill(&mut self, buffer: &mut [u8], at_boundary: bool) -> Result<(), TlsError> {
        let mut filled = 0;
        while filled < buffer.len() {
            match self.transport.read(&mut buffer[filled..])? {
                0 if at_boundary && filled == 0 => return Err(TlsError::Closed),
                0 => return Err(TlsError::Truncated),
                n => filled += n,
            }
        }
        Ok(())
    }

    fn record(&mut self) -> Result<(u8, Vec<u8>), TlsError> {
        for _ in 0..MAX_EMPTY_RECORDS {
            let mut header = [0u8; HEADER];
            self.fill(&mut header, true)?;
            let length = usize::from(u16::from_be_bytes([header[3], header[4]]));
            if length > MAX_SEALED {
                return Err(TlsError::TooLarge);
            }
            let mut body = alloc::vec![0u8; length];
            self.fill(&mut body, false)?;
            let kind = match (&mut self.read, header[0]) {
                (_, CHANGE_CIPHER_SPEC) if body == [1] => {
                    if let Some(next) = self.next_read.take() {
                        self.read = Some(next);
                    }
                    continue;
                }
                (Some(protection), HANDSHAKE | ALERT | APPLICATION) if protection.is_classic() => {
                    protection.open(&header, &mut body)?
                }
                (Some(protection), APPLICATION) => protection.open(&header, &mut body)?,
                (None, kind @ (HANDSHAKE | ALERT)) => kind,
                _ => return Err(TlsError::Unexpected),
            };
            if kind == ALERT {
                return Err(match body.get(1) {
                    Some(&CLOSE_NOTIFY) => TlsError::Closed,
                    Some(&code) => TlsError::Alert(code),
                    None => TlsError::Malformed,
                });
            }
            if !body.is_empty() {
                return Ok((kind, body));
            }
        }
        Err(TlsError::Unexpected)
    }

    pub fn send(&mut self, kind: u8, body: &[u8]) -> Result<(), TlsError> {
        self.out.clear();
        for chunk in body.chunks(MAX_PLAIN) {
            match &mut self.write {
                Some(protection) => protection.seal(kind, chunk, &mut self.out)?,
                None => {
                    self.out.extend_from_slice(&[kind, 3, 3]);
                    short(&mut self.out, chunk.len() as u16);
                    self.out.extend_from_slice(chunk);
                }
            }
        }
        self.transport.write_all(&self.out)
    }
}

pub struct Handshake {
    pub pending: Vec<u8>,
    pub transcript: Vec<u8>,
}

impl Handshake {
    fn restart(&mut self, hash: Hash, retry: usize, hello: &[u8]) {
        let retry = self.transcript.split_off(self.transcript.len() - retry);
        let digest = hash.of(&self.transcript);
        self.transcript = alloc::vec![MESSAGE_HASH];
        nested(&mut self.transcript, 3, |t| t.extend_from_slice(digest.as_slice()));
        self.transcript.extend_from_slice(&retry);
        self.transcript.extend_from_slice(hello);
    }

    pub fn message<T: Transport>(&mut self, wire: &mut Wire<T>) -> Result<(u8, Vec<u8>), TlsError> {
        loop {
            if let Some(header) = self.pending.first_chunk::<4>() {
                let length = u32::from_be_bytes([0, header[1], header[2], header[3]]) as usize;
                if length > MAX_HANDSHAKE {
                    return Err(TlsError::TooLarge);
                }
                if self.pending.len() >= 4 + length {
                    let kind = header[0];
                    let body = self.pending[4..4 + length].to_vec();
                    self.transcript.extend(self.pending.drain(..4 + length));
                    return Ok((kind, body));
                }
            }
            match wire.record()? {
                (HANDSHAKE, bytes) => self.pending.extend_from_slice(&bytes),
                _ => return Err(TlsError::Unexpected),
            }
        }
    }

    pub fn expect<T: Transport>(&mut self, wire: &mut Wire<T>, wanted: u8) -> Result<Vec<u8>, TlsError> {
        match self.message(wire)? {
            (kind, body) if kind == wanted => Ok(body),
            _ => Err(TlsError::Unexpected),
        }
    }
}

struct Hello<'a> {
    random: &'a [u8],
    session: &'a [u8],
    group: Group,
    cookie: &'a [u8],
}

fn extension(out: &mut Vec<u8>, kind: u16, fill: impl FnOnce(&mut Vec<u8>)) {
    short(out, kind);
    nested(out, 2, fill);
}

fn client_hello(config: &Config, hello: &Hello, share: &[u8]) -> Vec<u8> {
    let mut out = alloc::vec![CLIENT_HELLO];
    nested(&mut out, 3, |h| {
        short(h, LEGACY_VERSION);
        h.extend_from_slice(hello.random);
        nested(h, 1, |h| h.extend_from_slice(hello.session));
        nested(h, 2, |h| {
            Suite::ALL.iter().for_each(|s| short(h, s.code()));
            CLASSIC_SUITES.iter().for_each(|s| short(h, s.code));
        });
        h.extend_from_slice(&[1, 0]);
        nested(h, 2, |h| {
            let is_address = config.host.bytes().all(|b| b.is_ascii_digit() || b == b'.');
            if !is_address {
                extension(h, EXT_SERVER_NAME, |h| {
                    nested(h, 2, |h| {
                        h.push(0);
                        nested(h, 2, |h| h.extend_from_slice(config.host.as_bytes()));
                    });
                });
            }
            extension(h, EXT_GROUPS, |h| {
                nested(h, 2, |h| Group::ALL.iter().for_each(|g| short(h, g.code())));
            });
            extension(h, EXT_POINT_FORMATS, |h| h.extend_from_slice(&[1, 0]));
            extension(h, EXT_SIGNATURES, |h| {
                nested(h, 2, |h| SIGNATURES.iter().for_each(|(code, _)| short(h, *code)));
            });
            extension(h, EXT_PROTOCOLS, |h| {
                nested(h, 2, |h| nested(h, 1, |h| h.extend_from_slice(PROTOCOL)));
            });
            extension(h, EXT_EXTENDED_MASTER, |_| {});
            extension(h, EXT_RENEGOTIATION, |h| h.push(0));
            extension(h, EXT_VERSIONS, |h| {
                nested(h, 1, |h| {
                    short(h, TLS_1_3);
                    short(h, TLS_1_2);
                });
            });
            if !hello.cookie.is_empty() {
                extension(h, EXT_COOKIE, |h| nested(h, 2, |h| h.extend_from_slice(hello.cookie)));
            }
            extension(h, EXT_KEY_SHARE, |h| {
                nested(h, 2, |h| {
                    short(h, hello.group.code());
                    nested(h, 2, |h| h.extend_from_slice(share));
                });
            });
        });
    });
    out
}

struct Answer<'a> {
    random: &'a [u8],
    session: &'a [u8],
    suite: usize,
    version: usize,
    group: Option<Group>,
    share: &'a [u8],
    cookie: &'a [u8],
    extended_master: bool,
}

fn server_hello(body: &[u8]) -> Result<Answer<'_>, TlsError> {
    let mut p = Parser(body);
    let mut answer = Answer {
        version: p.number(2)?,
        random: p.take(32)?,
        session: p.vector(1)?,
        suite: p.number(2)?,
        group: None,
        share: &[],
        cookie: &[],
        extended_master: false,
    };
    if p.number(1)? != 0 {
        return Err(TlsError::Malformed);
    }
    let mut extensions = match p.0.is_empty() {
        true => Parser(&[]),
        false => Parser(p.vector(2)?),
    };
    while !extensions.0.is_empty() {
        let kind = extensions.number(2)? as u16;
        let mut data = Parser(extensions.vector(2)?);
        match kind {
            EXT_VERSIONS => answer.version = data.number(2)?,
            EXT_KEY_SHARE => {
                answer.group = Some(Group::of(data.number(2)?)?);
                if answer.random != RETRY_RANDOM {
                    answer.share = data.vector(2)?;
                }
            }
            EXT_COOKIE => answer.cookie = data.vector(2)?,
            EXT_EXTENDED_MASTER => answer.extended_master = true,
            _ => {}
        }
    }
    Ok(answer)
}

fn modern_suite(answer: &Answer, session: &[u8]) -> Result<Suite, TlsError> {
    let suite = Suite::ALL.into_iter().find(|s| usize::from(s.code()) == answer.suite);
    suite.filter(|_| answer.session == session).ok_or(TlsError::Malformed)
}

fn certificates(body: &[u8]) -> Result<Vec<Vec<u8>>, TlsError> {
    let mut p = Parser(body);
    if !p.vector(1)?.is_empty() {
        return Err(TlsError::Malformed);
    }
    let mut list = Parser(p.vector(3)?);
    let mut chain = Vec::new();
    while !list.0.is_empty() {
        chain.push(list.vector(3)?.to_vec());
        list.vector(2)?;
    }
    Ok(chain)
}

fn finished_tag(hash: Hash, secret: &Digest, transcript: &[u8]) -> Digest {
    let key = hash.derive(secret.as_slice(), b"finished", &[]);
    hash.hmac(key.as_slice(), &[hash.of(transcript).as_slice()])
}

pub struct Session<T> {
    wire: Wire<T>,
    pending: Vec<u8>,
    ready: Vec<u8>,
    consumed: usize,
    closed: bool,
}

impl<T: Transport> Session<T> {
    pub fn connect(transport: T, config: &Config) -> Result<Self, TlsError> {
        let mut wire = Wire {
            transport,
            read: None,
            next_read: None,
            write: None,
            out: Vec::new(),
        };
        let (random, rest) = config.entropy.split_at(32);
        let (session, secret) = rest.split_at(32);
        let secret = Secret::new(core::array::from_fn(|i| secret[i]));
        let mut asked = Hello {
            random,
            session,
            group: Group::X25519,
            cookie: &[],
        };
        let hello = client_hello(config, &asked, &secret.public(asked.group)?);
        wire.send(HANDSHAKE, &hello)?;
        let mut handshake = Handshake {
            pending: Vec::new(),
            transcript: hello,
        };
        let first = handshake.expect(&mut wire, SERVER_HELLO)?;
        let mut answer = server_hello(&first)?;
        let second;
        if answer.random == RETRY_RANDOM {
            let hash = modern_suite(&answer, session)?.hash();
            asked.group = answer.group.filter(|g| *g != asked.group).ok_or(TlsError::Malformed)?;
            asked.cookie = answer.cookie;
            let hello = client_hello(config, &asked, &secret.public(asked.group)?);
            wire.send(CHANGE_CIPHER_SPEC, &[1])?;
            wire.send(HANDSHAKE, &hello)?;
            handshake.restart(hash, first.len() + 4, &hello);
            second = handshake.expect(&mut wire, SERVER_HELLO)?;
            answer = server_hello(&second)?;
            if answer.version != usize::from(TLS_1_3) || answer.random == RETRY_RANDOM {
                return Err(TlsError::Malformed);
            }
        }
        if answer.version == usize::from(TLS_1_2) {
            if DOWNGRADED.iter().any(|mark| answer.random.ends_with(mark)) {
                return Err(TlsError::NoCommonParameters);
            }
            let suite = CLASSIC_SUITES.into_iter().find(|s| usize::from(s.code) == answer.suite);
            let agreed = Agreed {
                suite: suite.ok_or(TlsError::NoCommonParameters)?,
                client_random: random,
                server_random: answer.random,
                extended_master: answer.extended_master,
            };
            classic::complete(&mut wire, &mut handshake, config, &secret, &agreed)?;
            return Ok(Self::ready(wire));
        }
        if answer.version != usize::from(TLS_1_3) {
            return Err(TlsError::NoCommonParameters);
        }
        let suite = modern_suite(&answer, session)?;
        if !handshake.pending.is_empty() {
            return Err(TlsError::Unexpected);
        }
        if answer.group != Some(asked.group) {
            return Err(TlsError::Malformed);
        }
        let shared = secret.shared(asked.group, answer.share)?;
        let hash = suite.hash();
        let empty = hash.of(&[]);
        let zeros = [0u8; 48];
        let zeros = &zeros[..hash.size()];
        let early = hash.hmac(&[], &[zeros]);
        let salt = hash.derive(early.as_slice(), b"derived", empty.as_slice());
        let stage = hash.hmac(salt.as_slice(), &[&shared]);
        let context = hash.of(&handshake.transcript);
        let ours = hash.derive(stage.as_slice(), b"c hs traffic", context.as_slice());
        let theirs = hash.derive(stage.as_slice(), b"s hs traffic", context.as_slice());
        wire.read = Some(Protection::new(suite, theirs));
        handshake.expect(&mut wire, ENCRYPTED_EXTENSIONS)?;
        let chain = certificates(&handshake.expect(&mut wire, CERTIFICATE)?)?;
        let leaf = config.trust.verify(&chain, config.host, config.now)?;
        let mut signed = alloc::vec![b' '; 64];
        signed.extend_from_slice(VERIFY_CONTEXT);
        signed.push(0);
        signed.extend_from_slice(hash.of(&handshake.transcript).as_slice());
        let proof = handshake.expect(&mut wire, CERTIFICATE_VERIFY)?;
        let mut proof = Parser(&proof);
        let code = proof.number(2)?;
        let scheme = SIGNATURES
            .iter()
            .find_map(|(known, scheme)| (usize::from(*known) == code).then_some(*scheme))
            .filter(|scheme| !matches!(scheme, Scheme::RsaPkcs1(_)))
            .ok_or(TlsError::BadSignature)?;
        leaf.key.verify(scheme, &signed, proof.vector(2)?)?;
        let expected = finished_tag(hash, &theirs, &handshake.transcript);
        let finished = handshake.expect(&mut wire, FINISHED)?;
        if !hxsign::equal_in_constant_time(&finished, expected.as_slice()) {
            return Err(TlsError::BadSignature);
        }
        if !handshake.pending.is_empty() {
            return Err(TlsError::Unexpected);
        }
        let salt = hash.derive(stage.as_slice(), b"derived", empty.as_slice());
        let master = hash.hmac(salt.as_slice(), &[zeros]);
        let context = hash.of(&handshake.transcript);
        let ours_later = hash.derive(master.as_slice(), b"c ap traffic", context.as_slice());
        let theirs_later = hash.derive(master.as_slice(), b"s ap traffic", context.as_slice());
        wire.send(CHANGE_CIPHER_SPEC, &[1])?;
        wire.write = Some(Protection::new(suite, ours));
        let tag = finished_tag(hash, &ours, &handshake.transcript);
        let mut message = alloc::vec![FINISHED];
        nested(&mut message, 3, |m| m.extend_from_slice(tag.as_slice()));
        wire.send(HANDSHAKE, &message)?;
        wire.write = Some(Protection::new(suite, ours_later));
        wire.read = Some(Protection::new(suite, theirs_later));
        Ok(Self::ready(wire))
    }

    fn ready(wire: Wire<T>) -> Self {
        Self {
            wire,
            pending: Vec::new(),
            ready: Vec::new(),
            consumed: 0,
            closed: false,
        }
    }

    fn after_handshake(&mut self, bytes: &[u8]) -> Result<(), TlsError> {
        self.pending.extend_from_slice(bytes);
        while let Some(header) = self.pending.first_chunk::<4>() {
            let (kind, length) = (
                header[0],
                u32::from_be_bytes([0, header[1], header[2], header[3]]) as usize,
            );
            if length > MAX_HANDSHAKE {
                return Err(TlsError::TooLarge);
            }
            if self.pending.len() < 4 + length {
                return Ok(());
            }
            let body: Vec<u8> = self.pending.drain(..4 + length).skip(4).collect();
            let is_classic = self.wire.read.as_ref().is_some_and(Protection::is_classic);
            match (kind, body.as_slice()) {
                (HELLO_REQUEST, []) if is_classic => {}
                _ if is_classic => return Err(TlsError::Unexpected),
                (NEW_SESSION_TICKET, _) => {}
                (KEY_UPDATE, [asked @ (0 | 1)]) => {
                    if let Some(read) = &mut self.wire.read {
                        read.update();
                    }
                    if *asked == 1 {
                        self.wire.send(HANDSHAKE, &[KEY_UPDATE, 0, 0, 1, 0])?;
                        if let Some(write) = &mut self.wire.write {
                            write.update();
                        }
                    }
                }
                _ => return Err(TlsError::Unexpected),
            }
        }
        Ok(())
    }

    pub fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TlsError> {
        while self.consumed == self.ready.len() && !self.closed {
            match self.wire.record() {
                Ok((APPLICATION, bytes)) => {
                    self.ready = bytes;
                    self.consumed = 0;
                }
                Ok((HANDSHAKE, bytes)) => self.after_handshake(&bytes)?,
                Ok(_) => return Err(TlsError::Unexpected),
                Err(TlsError::Closed) => self.closed = true,
                Err(e) => return Err(e),
            }
        }
        let rest = &self.ready[self.consumed..];
        let n = rest.len().min(buffer.len());
        buffer[..n].copy_from_slice(&rest[..n]);
        self.consumed += n;
        Ok(n)
    }

    pub fn write_all(&mut self, bytes: &[u8]) -> Result<(), TlsError> {
        self.wire.send(APPLICATION, bytes)
    }

    pub fn close(&mut self) {
        let _ = self.wire.send(ALERT, &[1, CLOSE_NOTIFY]);
    }
}
