#![forbid(unsafe_code)]

use std::io::{self, ErrorKind, Read, Write};
use std::string::ToString;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rustls::client::Resumption;
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::time_provider::TimeProvider;
use rustls::{CertificateError, ClientConfig, ClientConnection, Error, RootCertStore};

use hxweb_tls::{Channel, Guard, TlsError, Transport, Wire, decode_pem};

const PROTOCOL: &[u8] = b"http/1.1";
const REMEMBERED_SERVERS: usize = 64;

#[derive(Debug, Default)]
struct Clock(AtomicU64);

impl TimeProvider for Clock {
    fn current_time(&self) -> Option<UnixTime> {
        let seconds = Duration::from_secs(self.0.load(Ordering::Relaxed));
        Some(UnixTime::since_unix_epoch(seconds))
    }
}

pub struct TrustStore {
    settings: Option<Arc<ClientConfig>>,
    clock: Arc<Clock>,
}

fn settings(pem: &str, clock: Arc<Clock>) -> Result<ClientConfig, Error> {
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(decode_pem(pem).into_iter().map(CertificateDer::from));
    let provider = Arc::new(aws_lc_rs::default_provider());
    let mut settings = ClientConfig::builder_with_details(provider, clock)
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    settings.alpn_protocols = [PROTOCOL.to_vec()].into();
    settings.resumption = Resumption::in_memory_sessions(REMEMBERED_SERVERS);
    Ok(settings)
}

impl TrustStore {
    pub fn from_pem(text: &str) -> Self {
        let clock = Arc::new(Clock::default());
        Self {
            settings: settings(text, clock.clone()).ok().map(Arc::new),
            clock,
        }
    }
}

struct Pipe<'a, T>(&'a mut T);

fn failed(error: TlsError) -> io::Error {
    match error {
        TlsError::Transport => ErrorKind::ConnectionAborted.into(),
        other => io::Error::other(other.to_string()),
    }
}

impl<T: Transport> Read for Pipe<'_, T> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer).map_err(failed)
    }
}

impl<T: Transport> Write for Pipe<'_, T> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write_all(bytes).map_err(failed)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn judged(error: &Error) -> TlsError {
    use CertificateError as Certificate;
    match error {
        Error::AlertReceived(alert) => TlsError::Alert(u8::from(*alert)),
        Error::InvalidCertificate(problem) => match problem {
            Certificate::Expired
            | Certificate::ExpiredContext { .. }
            | Certificate::NotValidYet
            | Certificate::NotValidYetContext { .. } => TlsError::Expired,
            Certificate::NotValidForName | Certificate::NotValidForNameContext { .. } => TlsError::WrongHost,
            Certificate::UnknownIssuer => TlsError::UnknownIssuer,
            Certificate::BadSignature => TlsError::BadSignature,
            _ => TlsError::BadCertificate,
        },
        Error::PeerIncompatible(_) => TlsError::NoCommonParameters,
        Error::DecryptError => TlsError::BadRecord,
        Error::PeerSentOversizedRecord => TlsError::TooLarge,
        Error::InvalidMessage(_) | Error::PeerMisbehaved(_) => TlsError::Malformed,
        _ => TlsError::Unexpected,
    }
}

struct Session<T> {
    transport: T,
    connection: ClientConnection,
}

impl<T: Transport> Session<T> {
    fn connect(transport: T, trust: &TrustStore, host: &str, now: u64) -> Result<Self, TlsError> {
        trust.clock.0.store(now, Ordering::Relaxed);
        let settings = trust.settings.clone().ok_or(TlsError::NoCommonParameters)?;
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let name = ServerName::try_from(host).map_err(|_| TlsError::WrongHost)?;
        let mut connection = ClientConnection::new(settings, name.to_owned()).map_err(|e| judged(&e))?;
        connection.set_buffer_limit(None);
        let mut session = Self { transport, connection };
        while session.connection.is_handshaking() {
            session.send_waiting()?;
            if session.connection.is_handshaking() && session.take_records()? == 0 {
                return Err(TlsError::Truncated);
            }
        }
        session.send_waiting()?;
        Ok(session)
    }

    fn send_waiting(&mut self) -> Result<(), TlsError> {
        while self.connection.wants_write() {
            self.connection
                .write_tls(&mut Pipe(&mut self.transport))
                .map_err(|_| TlsError::Transport)?;
        }
        Ok(())
    }

    fn take_records(&mut self) -> Result<usize, TlsError> {
        let count = self
            .connection
            .read_tls(&mut Pipe(&mut self.transport))
            .map_err(|_| TlsError::Transport)?;
        if let Err(problem) = self.connection.process_new_packets() {
            let _ = self.send_waiting();
            return Err(judged(&problem));
        }
        Ok(count)
    }
}

impl<T: Transport> Transport for Session<T> {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TlsError> {
        loop {
            match self.connection.reader().read(buffer) {
                Ok(count) => return Ok(count),
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(_) => return Ok(0),
            }
            self.take_records()?;
            self.send_waiting()?;
        }
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), TlsError> {
        self.connection
            .writer()
            .write_all(bytes)
            .map_err(|_| TlsError::Transport)?;
        self.send_waiting()
    }
}

impl<T: Transport> Channel for Session<T> {
    fn close(&mut self) {
        self.connection.send_close_notify();
        let _ = self.send_waiting();
    }
}

impl Guard for TrustStore {
    fn protect(&self, wire: Wire, host: &str, now: u64) -> Result<Box<dyn Channel + Send>, TlsError> {
        Ok(Box::new(Session::connect(wire, self, host, now)?))
    }
}

#[cfg(test)]
mod tests;
