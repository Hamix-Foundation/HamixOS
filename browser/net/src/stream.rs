use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use hxweb_tls::{Config, Session, TlsError, Transport};
use hxweb_wire::{Failure, Url};

const TIMEOUT: Duration = Duration::from_secs(25);
const PATIENCE: Duration = Duration::from_secs(8);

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

fn reach(addresses: &[SocketAddr]) -> io::Result<TcpStream> {
    let mut last = io::Error::from(io::ErrorKind::AddrNotAvailable);
    for address in addresses {
        match TcpStream::connect_timeout(address, PATIENCE) {
            Ok(socket) => return Ok(socket),
            Err(e) => last = e,
        }
    }
    Err(last)
}

impl Stream {
    pub fn connect(
        url: &Url,
        addresses: &[SocketAddr],
        trust: &hxweb_tls::TrustStore,
        entropy: [u8; 96],
        now: u64,
    ) -> Result<Self, Problem> {
        let socket = reach(addresses).map_err(|e| unreachable(&e))?;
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
