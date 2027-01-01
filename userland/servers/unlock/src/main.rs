#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use hxproto::disk_key::{self, Error, KEY_BYTES, LOCK_LIMIT, Server, Service};
use hxproto::transport::Listener;
use hxproto::{Bytes, Caller, Cap, console};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::println;
use hxvault::{Lock, LockError, MasterKey, recovery_secret};

hxrt::main!(main);

const CONSOLE: &str = "/svc/console";
const PROMPT: &[u8] = b"\r\nThis disk is encrypted.\r\nDisk password: ";
const CHECKING: &[u8] = b"\r\nChecking...";
const REFUSED: &[u8] = b"\r\nWrong password. Try again.\r\nDisk password: ";
const ACCEPTED: &[u8] = b"\r\nThe disk is open.\r\n";
const LONGEST_PASSWORD: usize = 1024;
const BACKSPACE: u8 = 0x08;
const DELETE: u8 = 0x7f;
const ERASE_LINE: u8 = 0x15;
const KEY_BADGE: usize = 1;

struct Terminal {
    console: console::Client,
    typed: Notification,
}

impl Terminal {
    fn open() -> Option<Self> {
        let console = console::Client::connect(Endpoint(hxrt::lookup(CONSOLE)?)).ok()?;
        let typed = Notification::new().ok()?;
        console.notify(Cap::Slot(typed.mint(KEY_BADGE).ok()?.0)).ok()?;
        console.boot_finished().ok()?;
        Some(Self { console, typed })
    }

    fn say(&self, text: &[u8]) -> Option<()> {
        self.console.write(Bytes::from_slice(text)?).ok()
    }

    fn password(&self) -> Option<Vec<u8>> {
        let mut line = Vec::with_capacity(LONGEST_PASSWORD);
        loop {
            let keys = self.console.read().ok()?;
            for &key in keys.as_slice() {
                match key {
                    b'\r' | b'\n' => return Some(line),
                    BACKSPACE | DELETE => erase_character(&mut line),
                    ERASE_LINE => line.clear(),
                    _ if line.len() < LONGEST_PASSWORD => line.push(key),
                    _ => {}
                }
            }
            if keys.as_slice().is_empty() {
                self.typed.wait();
            }
        }
    }
}

fn erase_character(line: &mut Vec<u8>) {
    while line.pop().is_some_and(|byte| byte & 0xc0 == 0x80) {}
}

#[derive(Default)]
struct Unlocker {
    is_done: bool,
}

fn failure(e: LockError) -> Error {
    match e {
        LockError::NoMemory => Error::NoMemory,
        _ => Error::Invalid,
    }
}

struct Locks {
    password: Lock,
    recovery: Option<Lock>,
}

impl Locks {
    fn open(&self, typed: &[u8]) -> Result<MasterKey, LockError> {
        let spare = self.recovery.as_ref().zip(recovery_secret(typed));
        match spare.and_then(|(lock, secret)| lock.open(&secret).ok()) {
            Some(master) => Ok(master),
            None => self.password.open(typed),
        }
    }
}

impl Server for Unlocker {
    fn unlock(
        &mut self,
        _: &Caller,
        lock: Bytes<LOCK_LIMIT>,
        recovery: Option<Bytes<LOCK_LIMIT>>,
    ) -> Result<Bytes<KEY_BYTES>, Error> {
        let locks = Locks {
            password: Lock::decode(lock.as_slice()).map_err(failure)?,
            recovery: recovery.and_then(|lock| Lock::decode(lock.as_slice()).ok()),
        };
        let terminal = Terminal::open().ok_or(Error::Io)?;
        terminal.say(PROMPT).ok_or(Error::Io)?;
        loop {
            let password = terminal.password().ok_or(Error::Io)?;
            terminal.say(CHECKING).ok_or(Error::Io)?;
            match locks.open(&password) {
                Ok(master) => {
                    terminal.say(ACCEPTED).ok_or(Error::Io)?;
                    return Bytes::from_slice(&master).ok_or(Error::Invalid);
                }
                Err(LockError::WrongPassword) => terminal.say(REFUSED).ok_or(Error::Io)?,
                Err(e) => return Err(failure(e)),
            }
        }
    }

    fn dismiss(&mut self, _: &Caller) -> Result<(), Error> {
        self.is_done = true;
        Ok(())
    }
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let Some(service) = hxrt::lookup(disk_key::SERVICE) else {
        println!("hxunlock: no {} in the namespace", disk_key::SERVICE);
        return 1;
    };
    match Listener::new(Endpoint(service)) {
        Ok(mut listener) => {
            listener.serve(&mut Service(Unlocker::default()), |service| service.0.is_done);
            0
        }
        Err(e) => {
            println!("hxunlock: listener: {e:?}");
            1
        }
    }
}
