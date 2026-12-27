use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use hxtls::{Config, Session, TlsError, Transport};
use hxweb_wire::{Failure, Url};

use crate::policy::is_private;

const TIMEOUT: Duration = Duration::from_secs(25);

pub type Problem = (Failure, String);

pub struct Socket(TcpStream);

impl Transport for Socket {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, TlsError> {
        loop {
            match self.0.read(buffer) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                other => return other.map_err(|_| TlsError::Transport),
            }
        }
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), TlsError> {
        self.0.write_all(bytes).map_err(|_| TlsError::Transport)
    }
}

pub enum Stream {
    Plain(TcpStream),
    Secure(Box<Session<Socket>>),
}

fn unreachable(e: &io::Error) -> Problem {
    (Failure::Unreachable, e.to_string())
}

pub fn resolve(url: &Url, public_only: bool) -> Result<Vec<SocketAddr>, Problem> {
    let found = (url.host.as_str(), url.effective_port())
        .to_socket_addrs()
        .map_err(|e| (Failure::NoSuchHost, e.to_string()))?;
    let mut addresses: Vec<SocketAddr> = found.collect();
    if addresses.is_empty() {
        return Err((Failure::NoSuchHost, url.host.clone()));
    }
    if public_only && addresses.iter().any(|a| is_private(a.ip())) {
        return Err((Failure::Blocked, "a public page asked for a private address".into()));
    }
    addresses.sort_by_key(SocketAddr::is_ipv6);
    Ok(addresses)
}

impl Stream {
    pub fn connect(
        url: &Url,
        addresses: &[SocketAddr],
        trust: &hxtls::TrustStore,
        entropy: [u8; 96],
        now: u64,
    ) -> Result<Self, Problem> {
        let socket = TcpStream::connect(addresses).map_err(|e| unreachable(&e))?;
        let _ = socket.set_nodelay(true);
        socket.set_read_timeout(Some(TIMEOUT)).map_err(|e| unreachable(&e))?;
        socket.set_write_timeout(Some(TIMEOUT)).map_err(|e| unreachable(&e))?;
        if !url.is_secure() {
            return Ok(Self::Plain(socket));
        }
        let config = Config {
            trust,
            host: &url.host,
            now,
            entropy,
        };
        Session::connect(Socket(socket), &config)
            .map(|session| Self::Secure(Box::new(session)))
            .map_err(|e| match e {
                TlsError::Transport => (Failure::Unreachable, e.to_string()),
                _ => (Failure::Insecure, e.to_string()),
            })
    }

    pub fn send(&mut self, bytes: &[u8]) -> Result<(), Problem> {
        match self {
            Self::Plain(socket) => socket.write_all(bytes).map_err(|e| unreachable(&e)),
            Self::Secure(session) => session
                .write_all(bytes)
                .map_err(|e| (Failure::Unreachable, e.to_string())),
        }
    }

    pub fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Problem> {
        match self {
            Self::Plain(socket) => socket.read(buffer).map_err(|e| unreachable(&e)),
            Self::Secure(session) => session.read(buffer).map_err(|e| (Failure::Unreachable, e.to_string())),
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        if let Self::Secure(session) = self {
            session.close();
        }
    }
}
