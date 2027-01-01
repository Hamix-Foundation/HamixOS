use alloc::sync::Arc;

use hxproto::net::{
    Address, Conversation, Error, HOST_BYTES, KnownNetwork, Link, PASSPHRASE_BYTES, RadioState, Resolved, SSID_BYTES,
    Server, Station,
};
use hxproto::vfs::{IO_BYTES, Stat, Status, Time};
use hxproto::{Bytes, Caller, Cap, role};
use hxrt::ipc::Notification;
use hxrt::sync::Mutex;

use crate::radio;
use crate::stack::{HANDLE_BADGE, Net};

fn reaches_service(caller: &Caller) -> Result<(), Error> {
    match caller.badge & HANDLE_BADGE {
        0 => Ok(()),
        _ => Err(Error::NotPermitted),
    }
}

fn may_connect(caller: &Caller) -> Result<(), Error> {
    reaches_service(caller)?;
    match role::is_resolving_only(caller.badge) {
        true => Err(Error::NotPermitted),
        false => Ok(()),
    }
}

fn may_configure(caller: &Caller) -> Result<(), Error> {
    may_connect(caller)?;
    match role::is_operator(caller.badge) {
        true => Ok(()),
        false => Err(Error::NotPermitted),
    }
}

fn may_hold_secrets(caller: &Caller) -> Result<(), Error> {
    may_connect(caller)?;
    match role::is_superuser(caller.badge) {
        true => Ok(()),
        false => Err(Error::NotPermitted),
    }
}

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
        may_connect(caller)?;
        let (superuser, user) = (role::is_superuser(caller.badge), role::user_of(caller.badge));
        self.net.lock().open(kind, family, superuser, user)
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
        reaches_service(caller)?;
        self.with(|n| n.resolve(caller, host))
    }

    fn set_enabled(&mut self, caller: &Caller, index: u32, enabled: bool) -> Result<(), Error> {
        may_configure(caller)?;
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

    fn scan(&mut self, caller: &Caller, index: u32) -> Result<u32, Error> {
        may_configure(caller)?;
        self.with(|n| {
            let radio = n.radio(index)?;
            radio.scan();
            Ok(radio.networks().len() as u32)
        })
    }

    fn stations(&mut self, _: &Caller, index: u32) -> Result<u32, Error> {
        Ok(self.net.lock().radio(index)?.networks().len() as u32)
    }

    fn station(&mut self, _: &Caller, index: u32, position: u32) -> Result<Option<Station>, Error> {
        let networks = self.net.lock().radio(index)?.networks();
        Ok(networks.get(position as usize).map(radio::station_of))
    }

    fn join(
        &mut self,
        caller: &Caller,
        index: u32,
        ssid: Bytes<SSID_BYTES>,
        passphrase: Bytes<PASSPHRASE_BYTES>,
    ) -> Result<(), Error> {
        may_configure(caller)?;
        if ssid.as_slice().is_empty() {
            return Err(Error::Invalid);
        }
        self.with(|n| {
            let joined = n.radio(index)?.join(ssid.as_slice(), passphrase.as_slice());
            joined.map_err(|_| Error::Invalid)?;
            n.set_enabled(index, true)
        })
    }

    fn leave(&mut self, caller: &Caller, index: u32) -> Result<(), Error> {
        may_configure(caller)?;
        self.with(|n| n.radio(index).map(|radio| radio.leave()))
    }

    fn radio(&mut self, _: &Caller, index: u32) -> Result<RadioState, Error> {
        Ok(radio::state_of(&self.net.lock().radio(index)?.condition()))
    }

    fn known(&mut self, caller: &Caller, index: u32, position: u32) -> Result<Option<KnownNetwork>, Error> {
        may_hold_secrets(caller)?;
        let mut net = self.net.lock();
        let known = net.radio(index)?.known().get(position as usize);
        Ok(known.map(radio::stored))
    }

    fn remember(&mut self, caller: &Caller, index: u32, network: KnownNetwork) -> Result<(), Error> {
        may_hold_secrets(caller)?;
        let known = radio::restored(&network).ok_or(Error::Invalid)?;
        self.with(|n| n.radio(index).map(|radio| radio.remember(known)))
    }

    fn forget(&mut self, caller: &Caller, index: u32, ssid: Bytes<SSID_BYTES>) -> Result<(), Error> {
        may_configure(caller)?;
        self.with(|n| match n.radio(index)?.forget(ssid.as_slice()) {
            true => Ok(()),
            false => Err(Error::NotFound),
        })
    }
}
