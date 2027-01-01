use alloc::sync::Arc;

use hxproto::cred::Credentials;
use hxproto::genuine::leads_to;
use hxproto::proc;
use hxproto::transport::Listener;
use hxproto::vfs::{
    Alarm, DirEntry, Error, FileLock, FsStat, IO_BYTES, KIND_CHARACTER, LocalName, MountOptions, Mounted, PATH_BYTES,
    Server, Service, Stat, Status, Termios, Time,
};
use hxproto::watchers::Watcher;
use hxproto::{Bytes, Caller, Cap};
use hxrt::ipc::Endpoint;
use hxrt::space;
use hxrt::sync::Mutex;
use hxrt::sys::abi::{CPtr, Error as KernelError, Rights};
use hxrt::{println, thread};

use crate::{Display, Typed};

const STREAM_BADGE: usize = 1;
const STREAM_MODE: u16 = 0o620;
const CLIENT_RIGHTS: Rights = Rights::WRITE.union(Rights::GRANT).union(Rights::GRANT_REPLY);

type Path = Bytes<PATH_BYTES>;

fn drop_cap(cap: Cap) {
    if let Cap::Slot(slot) = cap {
        let _ = hxrt::space::destroy(slot);
    }
}

struct Stream {
    display: Arc<Mutex<Display>>,
    typed: Arc<Mutex<Typed>>,
    client: CPtr,
}

pub fn start(display: Arc<Mutex<Display>>, typed: Arc<Mutex<Typed>>) -> Result<CPtr, KernelError> {
    let endpoint = Endpoint::new()?;
    let client = endpoint.mint(CLIENT_RIGHTS, STREAM_BADGE)?.0;
    let handle = thread::spawn(move || match Listener::new(endpoint) {
        Ok(mut listener) => listener.serve(&mut Service(Stream { display, typed, client }), |_| false),
        Err(e) => println!("hxcon: terminal listener: {e:?}"),
    })?;
    drop(handle);
    Ok(client)
}

impl Server for Stream {
    fn attach(&mut self, _: &Caller, token: Cap) -> Result<Cap, Error> {
        if let Cap::Slot(slot) = token {
            let _ = hxrt::space::destroy(slot);
        }
        Err(Error::Invalid)
    }

    fn open(&mut self, _: &Caller, _: Path, _: u32, _: u16) -> Result<Cap, Error> {
        Err(Error::NotDirectory)
    }

    fn duplicate(&mut self, _: &Caller) -> Result<Cap, Error> {
        Ok(Cap::Slot(self.client))
    }

    fn close(&mut self, _: &Caller) -> Result<(), Error> {
        Ok(())
    }

    fn read(&mut self, caller: &Caller, count: u32) -> Result<Bytes<IO_BYTES>, Error> {
        if count == 0 {
            return Ok(Bytes::new());
        }
        let mut typed = self.typed.lock();
        if typed.tty.is_timed() {
            return Err(Error::WouldBlock);
        }
        let reader = caller.defer().ok_or(Error::NoMemory)?;
        typed.tty.wait(reader, count as usize);
        typed.pump(&self.display);
        Ok(Bytes::new())
    }

    fn read_now(&mut self, _: &Caller, count: u32) -> Result<Bytes<IO_BYTES>, Error> {
        self.typed.lock().read_now(count as usize, &self.display)
    }

    fn write_now(&mut self, caller: &Caller, data: Bytes<IO_BYTES>) -> Result<u32, Error> {
        self.write(caller, data)
    }

    fn read_at(&mut self, _: &Caller, _: u64, _: u32) -> Result<Bytes<IO_BYTES>, Error> {
        Err(Error::NotSeekable)
    }

    fn window_page(&mut self, _: &Caller, _: u8) -> Result<Cap, Error> {
        Err(Error::NotSeekable)
    }

    fn read_window_at(&mut self, _: &Caller, _: u64, _: u32) -> Result<u32, Error> {
        Err(Error::NotSeekable)
    }

    fn process_window_page(&mut self, _: &Caller, _: u8) -> Result<Cap, Error> {
        Err(Error::NotSeekable)
    }

    fn read_shared(&mut self, _: &Caller, file: Cap, _: u32) -> Result<u32, Error> {
        drop_cap(file);
        Err(Error::NotSeekable)
    }

    fn read_shared_at(&mut self, _: &Caller, file: Cap, _: u64, _: u32) -> Result<u32, Error> {
        drop_cap(file);
        Err(Error::NotSeekable)
    }

    fn write_window(&mut self, _: &Caller, _: u32) -> Result<u32, Error> {
        Err(Error::NotSeekable)
    }

    fn write_window_at(&mut self, _: &Caller, _: u64, _: u32) -> Result<u32, Error> {
        Err(Error::NotSeekable)
    }

    fn read_window(&mut self, _: &Caller, _: u32) -> Result<u32, Error> {
        Err(Error::NotSeekable)
    }

    fn write(&mut self, _: &Caller, data: Bytes<IO_BYTES>) -> Result<u32, Error> {
        self.display.lock().write(data.as_slice());
        Ok(data.as_slice().len() as u32)
    }

    fn write_at(&mut self, caller: &Caller, _: u64, data: Bytes<IO_BYTES>) -> Result<u32, Error> {
        self.write(caller, data)
    }

    fn seek(&mut self, _: &Caller, _: i64, _: u8) -> Result<u64, Error> {
        Err(Error::NotSeekable)
    }

    fn stat(&mut self, _: &Caller) -> Result<Stat, Error> {
        Ok(Stat {
            kind: KIND_CHARACTER,
            mode: STREAM_MODE,
            links: 1,
            ..Stat::default()
        })
    }

    fn stat_at(&mut self, _: &Caller, _: Path) -> Result<Stat, Error> {
        Err(Error::NotDirectory)
    }

    fn attach_as(&mut self, caller: &Caller, token: Cap, _: Credentials) -> Result<Cap, Error> {
        self.attach(caller, token)
    }

    fn set_credentials(&mut self, _: &Caller, handle: Cap, _: Credentials) -> Result<(), Error> {
        if let Cap::Slot(slot) = handle {
            let _ = hxrt::space::destroy(slot);
        }
        Err(Error::Invalid)
    }

    fn open_image(&mut self, _: &Caller, handle: Cap) -> Result<Cap, Error> {
        if let Cap::Slot(slot) = handle {
            let _ = hxrt::space::destroy(slot);
        }
        Err(Error::Invalid)
    }

    fn image_status(&mut self, _: &Caller, handle: Cap) -> Result<Status, Error> {
        if let Cap::Slot(slot) = handle {
            let _ = hxrt::space::destroy(slot);
        }
        Err(Error::Invalid)
    }

    fn status(&mut self, _: &Caller) -> Result<Status, Error> {
        Ok(Status {
            kind: KIND_CHARACTER,
            mode: STREAM_MODE,
            links: 1,
            ..Status::default()
        })
    }

    fn status_at(&mut self, _: &Caller, _: Path) -> Result<Status, Error> {
        Err(Error::NotDirectory)
    }

    fn change_mode(&mut self, _: &Caller, _: Path, _: u16) -> Result<(), Error> {
        Err(Error::NotPermitted)
    }

    fn link(&mut self, _: &Caller, _: Path, _: Cap, _: Path) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn link_resolved(&mut self, _: &Caller, _: Path, _: Cap, _: Path) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn symlink(&mut self, _: &Caller, _: Path, _: Path) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn read_link(&mut self, _: &Caller, _: Path) -> Result<Path, Error> {
        Err(Error::NotDirectory)
    }

    fn status_link(&mut self, _: &Caller, _: Path) -> Result<Status, Error> {
        Err(Error::NotDirectory)
    }

    fn change_owner_link(&mut self, _: &Caller, _: Path, _: u32, _: u32) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn set_times_link(&mut self, _: &Caller, _: Path, _: Time, _: Time) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn sleep(&mut self, _: &Caller, _: u64, _: u64, signal: Cap) -> Result<(), Error> {
        if let Cap::Slot(slot) = signal {
            let _ = hxrt::space::destroy(slot);
        }
        Err(Error::NotMappable)
    }

    fn leave(&mut self, _: &Caller, _: u64) -> Result<bool, Error> {
        Err(Error::NotMappable)
    }

    fn wake(&mut self, _: &Caller, _: u64, _: u32) -> Result<u32, Error> {
        Err(Error::NotMappable)
    }

    fn map_page(&mut self, _: &Caller, _: u64, _: bool) -> Result<Cap, Error> {
        Err(Error::NotMappable)
    }

    fn sync(&mut self, _: &Caller) -> Result<(), Error> {
        Err(Error::Invalid)
    }

    fn sync_all(&mut self, _: &Caller) -> Result<(), Error> {
        Err(Error::Invalid)
    }

    fn set_times(&mut self, _: &Caller, _: Time, _: Time) -> Result<(), Error> {
        Err(Error::NotPermitted)
    }

    fn set_times_at(&mut self, _: &Caller, _: Path, _: Time, _: Time) -> Result<(), Error> {
        Err(Error::NotPermitted)
    }

    fn change_owner(&mut self, _: &Caller, _: Path, _: u32, _: u32) -> Result<(), Error> {
        Err(Error::NotPermitted)
    }

    fn access(&mut self, _: &Caller, _: Path, _: u8, _: bool) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn access_link(&mut self, _: &Caller, _: Path, _: u8, _: bool) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn truncate(&mut self, _: &Caller, _: u64) -> Result<(), Error> {
        Err(Error::Invalid)
    }

    fn read_dir(&mut self, _: &Caller, _: u64) -> Result<Option<DirEntry>, Error> {
        Err(Error::NotDirectory)
    }

    fn make_fifo(&mut self, _: &Caller, _: Path, _: u16) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn make_dir(&mut self, _: &Caller, _: Path, _: u16) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn remove(&mut self, _: &Caller, _: Path, _: bool) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn rename_new(&mut self, caller: &Caller, from: Path, to_dir: Cap, to: Path) -> Result<(), Error> {
        self.rename(caller, from, to_dir, to)
    }

    fn rename(&mut self, _: &Caller, _: Path, to_dir: Cap, _: Path) -> Result<(), Error> {
        if let Cap::Slot(slot) = to_dir {
            let _ = hxrt::space::destroy(slot);
        }
        Err(Error::NotDirectory)
    }

    fn fs_stat(&mut self, _: &Caller) -> Result<FsStat, Error> {
        Err(Error::Invalid)
    }

    fn lock(&mut self, _: &Caller, _: FileLock, _: bool, _: bool) -> Result<(), Error> {
        Err(Error::Invalid)
    }

    fn await_lock(&mut self, _: &Caller, _: FileLock, _: bool, _: u64, signal: Cap) -> Result<bool, Error> {
        if let Cap::Slot(slot) = signal {
            let _ = hxrt::space::destroy(slot);
        }
        Err(Error::Invalid)
    }

    fn leave_lock(&mut self, _: &Caller, _: u64) -> Result<bool, Error> {
        Err(Error::Invalid)
    }

    fn change_root(&mut self, _: &Caller) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn unveil(&mut self, _: &Caller, _: Path, _: u8) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn seal_view(&mut self, _: &Caller) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn seals(&mut self, _: &Caller) -> Result<u8, Error> {
        Err(Error::Invalid)
    }

    fn add_seals(&mut self, _: &Caller, _: u8) -> Result<(), Error> {
        Err(Error::Invalid)
    }

    fn permit_seals(&mut self, _: &Caller) -> Result<(), Error> {
        Err(Error::Invalid)
    }

    fn hold_size(&mut self, _: &Caller) -> Result<(), Error> {
        Err(Error::Invalid)
    }

    fn restrict(&mut self, _: &Caller, _: Cap, _: u32) -> Result<(), Error> {
        Err(Error::NotDirectory)
    }

    fn inherit_view(&mut self, _: &Caller, _: Cap, _: Cap, _: bool) -> Result<(), Error> {
        Err(Error::NotPermitted)
    }

    fn unlock(&mut self, _: &Caller, _: u64, _: u64, _: bool) -> Result<(), Error> {
        Err(Error::Invalid)
    }

    fn lock_obstacle(&mut self, _: &Caller, _: FileLock) -> Result<Option<FileLock>, Error> {
        Err(Error::Invalid)
    }

    fn mount_options(&mut self, _: &Caller) -> Result<MountOptions, Error> {
        Err(Error::Invalid)
    }

    fn pipe(&mut self, _: &Caller) -> Result<(Cap, Cap), Error> {
        Err(Error::Invalid)
    }

    fn socket_pair_of_kind(&mut self, _: &Caller, _: u8) -> Result<(Cap, Cap), Error> {
        Err(Error::NotSocket)
    }

    fn socket_of_kind(&mut self, _: &Caller, _: u8) -> Result<Cap, Error> {
        Err(Error::NotSocket)
    }

    fn socket_name(&mut self, _: &Caller, _: bool) -> Result<LocalName, Error> {
        Err(Error::NotSocket)
    }

    fn socket_kind(&mut self, _: &Caller) -> Result<(u8, bool), Error> {
        Err(Error::NotSocket)
    }

    fn peek(&mut self, _: &Caller, _: u32, _: u32) -> Result<Bytes<IO_BYTES>, Error> {
        Err(Error::NotSocket)
    }

    fn stage_message(&mut self, _: &Caller, _: Bytes<IO_BYTES>, _: bool) -> Result<(), Error> {
        Err(Error::NotSocket)
    }

    fn send_message(&mut self, _: &Caller, _: Bytes<IO_BYTES>, _: bool, _: bool) -> Result<u32, Error> {
        Err(Error::NotSocket)
    }

    fn send_message_to(
        &mut self,
        _: &Caller,
        socket: Cap,
        _: LocalName,
        _: Bytes<IO_BYTES>,
        _: bool,
        _: bool,
    ) -> Result<u32, Error> {
        drop_cap(socket);
        Err(Error::NotSocket)
    }

    fn receive_message(&mut self, _: &Caller, _: u32, _: bool) -> Result<(Bytes<IO_BYTES>, u32, LocalName), Error> {
        Err(Error::NotSocket)
    }

    fn message_rest(&mut self, _: &Caller) -> Result<Bytes<IO_BYTES>, Error> {
        Err(Error::NotSocket)
    }

    fn set_append(&mut self, _: &Caller, _: bool) -> Result<(), Error> {
        Ok(())
    }

    fn mounted(&mut self, _: &Caller, _: u32) -> Result<Option<Mounted>, Error> {
        Err(Error::Unsupported)
    }

    fn make_counter(&mut self, _: &Caller, _: u64, _: bool) -> Result<Cap, Error> {
        Err(Error::Unsupported)
    }

    fn make_timer(&mut self, _: &Caller, _: bool) -> Result<Cap, Error> {
        Err(Error::Unsupported)
    }

    fn set_alarm(&mut self, _: &Caller, _: Alarm) -> Result<Alarm, Error> {
        Err(Error::Invalid)
    }

    fn alarm(&mut self, _: &Caller) -> Result<(Alarm, bool), Error> {
        Err(Error::Invalid)
    }

    fn socket_pair(&mut self, _: &Caller) -> Result<(Cap, Cap), Error> {
        Err(Error::Invalid)
    }

    fn socket(&mut self, _: &Caller) -> Result<Cap, Error> {
        Err(Error::Invalid)
    }

    fn bind_socket(&mut self, _: &Caller, socket: Cap, _: Path, _: u16) -> Result<(), Error> {
        drop_cap(socket);
        Err(Error::NotDirectory)
    }

    fn listen(&mut self, _: &Caller, _: u32) -> Result<(), Error> {
        Err(Error::NotSocket)
    }

    fn accept(&mut self, _: &Caller, _: bool) -> Result<Cap, Error> {
        Err(Error::NotSocket)
    }

    fn connect_socket(&mut self, _: &Caller, socket: Cap, _: Path) -> Result<(), Error> {
        drop_cap(socket);
        Err(Error::NotDirectory)
    }

    fn send_right(&mut self, _: &Caller, right: Cap) -> Result<(), Error> {
        drop_cap(right);
        Err(Error::NotSocket)
    }

    fn peer_credentials(&mut self, _: &Caller) -> Result<Credentials, Error> {
        Err(Error::NotSocket)
    }

    fn take_right(&mut self, _: &Caller) -> Result<Option<Cap>, Error> {
        Err(Error::NotSocket)
    }

    fn shutdown(&mut self, _: &Caller, _: u8) -> Result<(), Error> {
        Err(Error::NotSocket)
    }

    fn claim(&mut self, _: &Caller, handle: Cap) -> Result<(), Error> {
        if let Cap::Slot(slot) = handle {
            let _ = hxrt::space::destroy(slot);
        }
        Err(Error::Invalid)
    }

    fn waiting(&mut self, _: &Caller) -> Result<(u32, u32), Error> {
        Ok((self.typed.lock().pending(&self.display) as u32, IO_BYTES as u32))
    }

    fn node_events(&mut self, _: &Caller, _: u64, _: u16, signal: Option<Cap>) -> Result<(u64, u16), Error> {
        signal.into_iter().for_each(drop_cap);
        Err(Error::Unsupported)
    }

    fn reap(&mut self, _: &Caller) -> Result<u32, Error> {
        Ok(0)
    }

    fn poll(&mut self, caller: &Caller, events: u16, signal: Option<Cap>) -> Result<u16, Error> {
        let watcher = match signal {
            Some(Cap::Slot(slot)) => Some(Watcher {
                owner: caller.badge,
                cap: slot,
            }),
            Some(Cap::Badge(_)) => return Err(Error::Invalid),
            None => None,
        };
        Ok(self.typed.lock().poll(events, watcher, &self.display))
    }

    fn terminal_get(&mut self, _: &Caller) -> Result<Termios, Error> {
        Ok(self.typed.lock().tty.attributes())
    }

    fn terminal_set(&mut self, _: &Caller, attributes: Termios, flush: bool) -> Result<(), Error> {
        let mut typed = self.typed.lock();
        typed.configure(attributes, flush)?;
        self.display.lock().translate_newlines(attributes.translates_newlines());
        typed.pump(&self.display);
        Ok(())
    }

    fn terminal_size(&mut self, _: &Caller) -> Result<(u16, u16), Error> {
        Ok(self.display.lock().size())
    }

    fn terminal_attach(&mut self, _: &Caller, signaler: Cap) -> Result<(), Error> {
        let Cap::Slot(slot) = signaler else {
            return Err(Error::Invalid);
        };
        if !leads_to(slot, proc::SERVICE) {
            let _ = space::destroy(slot);
            return Err(Error::NotPermitted);
        }
        self.typed.lock().attach(slot);
        Ok(())
    }

    fn terminal_set_group(&mut self, _: &Caller, group: u64) -> Result<(), Error> {
        self.typed.lock().set_foreground(group)
    }

    fn terminal_group(&mut self, _: &Caller) -> Result<u64, Error> {
        self.typed.lock().foreground()
    }

    fn terminal_resize(&mut self, _: &Caller, _: u16, _: u16) -> Result<(), Error> {
        Err(Error::NotPermitted)
    }

    fn terminal_number(&mut self, _: &Caller) -> Result<u32, Error> {
        Err(Error::NotTerminal)
    }
}
