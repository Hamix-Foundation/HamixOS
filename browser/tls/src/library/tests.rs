use std::io::{Cursor, Read, Write};
use std::string::String;
use std::sync::Arc;
use std::vec::Vec;

use rustls::crypto::aws_lc_rs;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection};

use super::{Config, Session, TrustStore};
use crate::{TlsError, Transport, decode_pem};

const ROOT: &str = include_str!("../testdata/session-root.pem");
const OTHER_ROOT: &str = include_str!("../testdata/root.pem");
const LEAF: &str = include_str!("../testdata/session-leaf.pem");
const KEY: &[u8] = include_bytes!("../testdata/session-leaf.key.der");
const HOST: &str = "session.example";
const IN_2027: u64 = 1_800_000_000;
const IN_2001: u64 = 1_000_000_000;

struct Echo {
    server: ServerConnection,
    waiting: Vec<u8>,
    breaks: bool,
}

impl Echo {
    fn new() -> Self {
        let chain = decode_pem(LEAF).into_iter().map(CertificateDer::from).collect();
        let key = PrivatePkcs8KeyDer::from(KEY).into();
        let settings = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(chain, key);
        let mut server = ServerConnection::new(Arc::new(settings.unwrap())).unwrap();
        server.set_buffer_limit(None);
        Self {
            server,
            waiting: Vec::new(),
            breaks: false,
        }
    }
}

impl Transport for Echo {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TlsError> {
        while self.server.wants_write() {
            self.server
                .write_tls(&mut self.waiting)
                .map_err(|_| TlsError::Transport)?;
        }
        let count = self.waiting.len().min(buffer.len());
        for (out, byte) in buffer.iter_mut().zip(self.waiting.drain(..count)) {
            *out = byte;
        }
        if self.breaks {
            buffer[count - 1] ^= 1;
        }
        Ok(count)
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), TlsError> {
        let mut cursor = Cursor::new(bytes);
        while (cursor.position() as usize) < bytes.len() {
            self.server.read_tls(&mut cursor).map_err(|_| TlsError::Transport)?;
            if self.server.process_new_packets().is_err() {
                return Ok(());
            }
            let mut heard = Vec::new();
            let _ = self.server.reader().read_to_end(&mut heard);
            self.server
                .writer()
                .write_all(&heard)
                .map_err(|_| TlsError::Transport)?;
        }
        Ok(())
    }
}

fn meet(root: &str, host: &str, now: u64) -> Result<Session<Echo>, TlsError> {
    let trust = TrustStore::from_pem(root);
    let config = Config {
        trust: &trust,
        host,
        now,
    };
    Session::connect(Echo::new(), &config)
}

fn refusal(root: &str, host: &str, now: u64) -> Option<TlsError> {
    meet(root, host, now).err()
}

#[test]
fn a_session_carries_text_both_ways() {
    let mut session = meet(ROOT, HOST, IN_2027).unwrap();
    let text: String = "сторінка ".repeat(4000);
    session.write_all(text.as_bytes()).unwrap();
    let mut heard = Vec::new();
    let mut part = [0u8; 4096];
    while heard.len() < text.len() {
        let count = session.read(&mut part).unwrap();
        assert!(count > 0);
        heard.extend_from_slice(&part[..count]);
    }
    assert_eq!(heard, text.as_bytes());
}

#[test]
fn a_server_must_prove_its_name() {
    assert_eq!(refusal(ROOT, "other.example", IN_2027), Some(TlsError::WrongHost));
    assert_eq!(refusal(OTHER_ROOT, HOST, IN_2027), Some(TlsError::UnknownIssuer));
    assert_eq!(refusal(ROOT, HOST, IN_2001), Some(TlsError::Expired));
    assert_eq!(refusal("", HOST, IN_2027), Some(TlsError::UnknownIssuer));
}

#[test]
fn a_changed_record_is_refused() {
    let trust = TrustStore::from_pem(ROOT);
    let config = Config {
        trust: &trust,
        host: HOST,
        now: IN_2027,
    };
    let mut session = Session::connect(Echo::new(), &config).unwrap();
    session.transport.breaks = true;
    session.write_all(b"hello").unwrap();
    assert_eq!(session.read(&mut [0u8; 64]), Err(TlsError::BadRecord));
}
