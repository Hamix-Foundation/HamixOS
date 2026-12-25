use alloc::sync::Arc;

use hxproto::net::{
    Address, Conversation, Error, HOST_BYTES, Link, PASSPHRASE_BYTES, Resolved, SSID_BYTES, Server, Station,
};
use hxproto::vfs::{IO_BYTES, Stat, Status, Time};
use hxproto::{Bytes, Caller, Cap, role};
use hxrt::ipc::Notification;
use hxrt::sync::Mutex;

use crate::stack::{HANDLE_BADGE, Net};

pub struct Service {
    pub net: Arc<Mutex<Net>>,
    pub kick: Notification,
}

impl Service {
    fn with<T>(&self, op: impl FnOnce(&mut Net) -> Result<T, Error>) -> Result<T, Error> {
        let result = op(&mut self.net.lock());
        self.kick.signal();
        result
    }
}

impl Server for Service {
    fn duplicate(&mut self, caller: &Caller) -> Result<Cap, Error> {
        self.with(|n| n.duplicate(caller.badge))
    }

    fn close(&mut self, caller: &Caller) -> Result<(), Error> {
        self.with(|n| n.close(caller.badge))
    }

    fn read(&mut self, caller: &Caller, count: u32) -> Result<Bytes<IO_BYTES>, Error> {
        self.with(|n| n.read(caller, count, true))
    }

    fn write(&mut self, caller: &Caller, data: Bytes<IO_BYTES>) -> Result<u32, Error> {
        self.with(|n| n.write(caller, data, true))
    }

    fn stat(&mut self, caller: &Caller) -> Result<Stat, Error> {
        self.net.lock().stat(caller.badge)
    }

    fn status(&mut self, caller: &Caller) -> Result<Status, Error> {
        let stat = self.net.lock().stat(caller.badge)?;
        Ok(Status::of_object(stat, 0, 0, Time::default()))
    }

    fn poll(&mut self, caller: &Caller, events: u16, signal: Option<Cap>) -> Result<u16, Error> {
        self.net.lock().poll_socket(caller.badge, events, signal)
    }

    fn read_now(&mut self, caller: &Caller, count: u32) -> Result<Bytes<IO_BYTES>, Error> {
        self.with(|n| n.read(caller, count, false))
    }

    fn write_now(&mut self, caller: &Caller, data: Bytes<IO_BYTES>) -> Result<u32, Error> {
        self.with(|n| n.write(caller, data, false))
    }

    fn shutdown(&mut self, caller: &Caller, how: u8) -> Result<(), Error> {
        self.with(|n| n.shutdown(caller.badge, how))
    }

    fn waiting(&mut self, caller: &Caller) -> Result<(u32, u32), Error> {
        self.net.lock().waiting(caller.badge)
    }

    fn peek(&mut self, caller: &Caller, offset: u32, count: u32) -> Result<Bytes<IO_BYTES>, Error> {
        self.net.lock().peek(caller.badge, offset as usize, count as usize)
    }

    fn stage_message(&mut self, caller: &Caller, part: Bytes<IO_BYTES>, first: bool) -> Result<(), Error> {
        self.net.lock().stage(caller.badge, part.as_slice(), first)
    }

    fn message_rest(&mut self, caller: &Caller) -> Result<Bytes<IO_BYTES>, Error> {
        Ok(self.net.lock().rest(caller.badge))
    }

    fn send_message(
        &mut self,
        caller: &Caller,
        last: Bytes<IO_BYTES>,
        staged: bool,
        to: Option<Address>,
        wait: bool,
    ) -> Result<u32, Error> {
        self.with(|n| n.send_message(caller, last.as_slice(), staged, to, wait))
    }

    fn receive_message(
        &mut self,
        caller: &Caller,
        count: u32,
        keep: bool,
    ) -> Result<(Bytes<IO_BYTES>, u32, Address), Error> {
        self.with(|n| n.receive_message(caller.badge, count as usize, keep))
    }

    fn socket(&mut self, caller: &Caller, kind: u8, family: u8) -> Result<Cap, Error> {
        self.net.lock().open(kind, family, role::is_superuser(caller.badge))
    }

    fn bind_to(&mut self, caller: &Caller, address: Address) -> Result<(), Error> {
        self.net.lock().bind(caller.badge, address)
    }

    fn connect_to(&mut self, caller: &Caller, address: Address, wait: bool) -> Result<(), Error> {
        self.with(|n| n.connect(caller, address, wait))
    }

    fn listen(&mut self, caller: &Caller, backlog: u32) -> Result<(), Error> {
        self.with(|n| n.listen(caller.badge, backlog))
    }

    fn accept(&mut self, caller: &Caller, wait: bool) -> Result<(Cap, Address), Error> {
        self.with(|n| n.accept(caller, wait))
    }

    fn local_address(&mut self, caller: &Caller) -> Result<Address, Error> {
        self.net.lock().local(caller.badge)
    }

    fn peer_address(&mut self, caller: &Caller) -> Result<Address, Error> {
        self.net.lock().peer(caller.badge)
    }

    fn send_to(&mut self, caller: &Caller, data: Bytes<IO_BYTES>, address: Address, wait: bool) -> Result<u32, Error> {
        self.with(|n| n.send_to(caller, data, address, wait))
    }

    fn receive_from(&mut self, caller: &Caller, count: u32, wait: bool) -> Result<(Bytes<IO_BYTES>, Address), Error> {
        self.with(|n| n.receive_from(caller, count, wait))
    }

    fn take_error(&mut self, caller: &Caller) -> Result<u32, Error> {
        self.net.lock().take_error(caller.badge)
    }

    fn conversation(&mut self, _: &Caller, position: u32) -> Result<Option<Conversation>, Error> {
        Ok(self.net.lock().conversation(position as usize))
    }

    fn link(&mut self, _: &Caller, index: u32) -> Result<Option<Link>, Error> {
        Ok(self.net.lock().link(index))
    }

    fn resolve(&mut self, caller: &Caller, host: Bytes<HOST_BYTES>) -> Result<Resolved, Error> {
        self.with(|n| n.resolve(caller, host))
    }

    fn set_enabled(&mut self, caller: &Caller, index: u32, enabled: bool) -> Result<(), Error> {
        if caller.badge & HANDLE_BADGE != 0 || !role::is_operator(caller.badge) {
            return Err(Error::NotPermitted);
        }
        self.with(|n| n.set_enabled(index, enabled))
    }

    fn watch(&mut self, caller: &Caller, signal: Cap) -> Result<(), Error> {
        self.net.lock().watch_link(caller.badge, signal)
    }

    fn kind(&mut self, caller: &Caller) -> Result<u8, Error> {
        self.net.lock().kind(caller.badge)
    }

    fn set_option(&mut self, caller: &Caller, name: u8, value: u32) -> Result<(), Error> {
        self.with(|n| n.set_option(caller.badge, name, value))
    }

    fn option(&mut self, caller: &Caller, name: u8) -> Result<u32, Error> {
        self.net.lock().option(caller.badge, name)
    }

    fn scan(&mut self, _: &Caller, index: u32) -> Result<u32, Error> {
        Err(self.net.lock().no_radio(index))
    }

    fn station(&mut self, _: &Caller, index: u32, _: u32) -> Result<Option<Station>, Error> {
        Err(self.net.lock().no_radio(index))
    }

    fn join(&mut self, _: &Caller, index: u32, _: Bytes<SSID_BYTES>, _: Bytes<PASSPHRASE_BYTES>) -> Result<(), Error> {
        Err(self.net.lock().no_radio(index))
    }
}
