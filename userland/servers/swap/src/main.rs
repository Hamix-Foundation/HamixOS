#![no_std]
#![no_main]

extern crate alloc;

mod disk;

use alloc::vec::Vec;

use hxcipher::seal::KEY_BYTES;
use hxproto::holder::Holder;
use hxproto::swap::{self, Error, SEGMENT_BYTES, Server, Service, Usage};
use hxproto::transport::{Bulk, Listener};
use hxproto::{Caller, Cap, role, root};
use hxrt::ipc::Endpoint;
use hxrt::println;
use hxrt::sys::abi::Rights;
use hxswap_store::partition::CreateError;
use hxswap_store::store::{BLOCK, HEADER_BLOCKS, Name, SEGMENT, Store, StoreError};

use disk::Drive;

hxrt::main!(main);

const _: () = assert!(SEGMENT == SEGMENT_BYTES);

const SESSION_BADGE: usize = 1 << 61;
const INDEX_BITS: u32 = 16;
const INDEX_MASK: usize = (1 << INDEX_BITS) - 1;
const GENERATION_MASK: usize = u32::MAX as usize;
const SESSIONS_MAX: usize = 512;
const SESSIONS_PER_PROCESS: usize = 4;
const CLIENT_RIGHTS: Rights = Rights::WRITE.union(Rights::GRANT).union(Rights::GRANT_REPLY);
const MEMORY_SHARE: u64 = 4;
const FALLBACK_MEMORY: u64 = 32 << 20;
const PUTS_BETWEEN_SWEEPS: usize = 64;
const BLOCKS_PER_MEBIBYTE: u64 = (1 << 20) / BLOCK as u64;

struct Session {
    process: Option<usize>,
    generation: usize,
    window: Bulk,
    holder: Holder,
}

struct Swap {
    endpoint: Endpoint,
    store: Store<Drive>,
    drives: Vec<Drive>,
    sessions: Vec<Option<Session>>,
    generation: usize,
    puts: usize,
}

const fn owner(index: usize, generation: usize) -> u64 {
    ((generation as u64) << INDEX_BITS) | index as u64
}

fn failure(e: StoreError) -> Error {
    match e {
        StoreError::Full => Error::Full,
        StoreError::Absent => Error::Absent,
        StoreError::Lost => Error::Lost,
    }
}

impl Swap {
    fn sweep(&mut self) {
        for index in 0..self.sessions.len() {
            let gone = self.sessions[index].as_mut().is_some_and(|s| s.holder.is_gone());
            if gone && let Some(session) = self.sessions[index].take() {
                self.store.forget(owner(index, session.generation));
                session.holder.revoke();
            }
        }
    }

    fn session_of(&mut self, badge: usize) -> Result<(u64, &mut Bulk, &mut Store<Drive>), Error> {
        let (index, generation) = (badge & INDEX_MASK, badge >> INDEX_BITS & GENERATION_MASK);
        if badge & SESSION_BADGE == 0 {
            return Err(Error::NotPermitted);
        }
        match self.sessions.get_mut(index).and_then(Option::as_mut) {
            Some(session) if session.generation == generation => {
                Ok((owner(index, generation), &mut session.window, &mut self.store))
            }
            _ => Err(Error::NotPermitted),
        }
    }

    fn vacancy(&mut self) -> Result<usize, Error> {
        if let Some(index) = self.sessions.iter().position(Option::is_none) {
            return Ok(index);
        }
        if self.sessions.len() == SESSIONS_MAX {
            return Err(Error::TooManySessions);
        }
        self.sessions.try_reserve(1).map_err(|_| Error::NoMemory)?;
        self.sessions.push(None);
        Ok(self.sessions.len() - 1)
    }
}

impl Server for Swap {
    fn session(&mut self, caller: &Caller) -> Result<Cap, Error> {
        if caller.badge & SESSION_BADGE != 0 {
            return Err(Error::NotPermitted);
        }
        self.sweep();
        let process = role::process_of(caller.badge);
        let held = self.sessions.iter().flatten().filter(|s| s.process == process).count();
        if process.is_some() && held >= SESSIONS_PER_PROCESS {
            return Err(Error::TooManySessions);
        }
        let index = self.vacancy()?;
        self.generation = (self.generation + 1) & GENERATION_MASK;
        let generation = self.generation;
        let window = Bulk::create().map_err(|_| Error::NoMemory)?;
        let badge = SESSION_BADGE | generation << INDEX_BITS | index;
        let given = self.endpoint.mint(CLIENT_RIGHTS, badge).map_err(|_| Error::NoMemory)?.0;
        self.sessions[index] = Some(Session {
            process,
            generation,
            window,
            holder: Holder::new(given),
        });
        Ok(Cap::Slot(given))
    }

    fn window_page(&mut self, caller: &Caller, index: u8) -> Result<Cap, Error> {
        let (_, window, _) = self.session_of(caller.badge)?;
        window.page(index).map(Cap::Slot).ok_or(Error::Invalid)
    }

    fn put(&mut self, caller: &Caller, segment: u64) -> Result<(), Error> {
        self.puts += 1;
        if self.puts.is_multiple_of(PUTS_BETWEEN_SWEEPS) {
            self.sweep();
        }
        let (owner, window, store) = self.session_of(caller.badge)?;
        let data = window.bytes().first_chunk().ok_or(Error::Invalid)?;
        store.put(Name { owner, segment }, data).map_err(failure)
    }

    fn take(&mut self, caller: &Caller, segment: u64) -> Result<(), Error> {
        let (owner, window, store) = self.session_of(caller.badge)?;
        let out = window.bytes_mut().first_chunk_mut().ok_or(Error::Invalid)?;
        store.take(Name { owner, segment }, out).map_err(failure)
    }

    fn trade(&mut self, caller: &Caller, wanted: u64, given: u64) -> Result<(), Error> {
        let (owner, window, store) = self.session_of(caller.badge)?;
        let data = window.bytes_mut().first_chunk_mut().ok_or(Error::Invalid)?;
        let name = |segment| Name { owner, segment };
        store.trade(name(wanted), name(given), data).map_err(failure)
    }

    fn discard(&mut self, caller: &Caller, first: u64, count: u32) -> Result<(), Error> {
        let (owner, _, store) = self.session_of(caller.badge)?;
        let end = first.checked_add(count.into()).ok_or(Error::Invalid)?;
        store.discard(owner, first..end);
        Ok(())
    }

    fn usage(&mut self, _: &Caller) -> Result<Usage, Error> {
        self.sweep();
        let usage = self.store.usage();
        Ok(Usage {
            held_bytes: usage.segments * SEGMENT as u64,
            memory_bytes: usage.memory_bytes,
            memory_limit: usage.memory_limit,
            disk_used: usage.disk_blocks * BLOCK as u64,
            disk_limit: usage.disk_limit * BLOCK as u64,
        })
    }

    fn room(&mut self, _: &Caller) -> Result<u64, Error> {
        match self.store.has_disk() {
            true => Ok(0),
            false => Ok(disk::room(&self.drives).saturating_sub(HEADER_BLOCKS) / BLOCKS_PER_MEBIBYTE),
        }
    }

    fn release_disk(&mut self, caller: &Caller) -> Result<(), Error> {
        if !role::is_superuser(caller.badge) || caller.badge & SESSION_BADGE != 0 {
            return Err(Error::NotPermitted);
        }
        if !self.store.has_disk() {
            self.drives.clear();
            return Err(Error::NoDisk);
        }
        self.store.detach().then_some(()).ok_or(Error::Busy)?;
        self.drives.clear();
        println!("hxswap: the partition is released");
        Ok(())
    }

    fn create(&mut self, caller: &Caller, mebibytes: u64) -> Result<(), Error> {
        if !role::is_superuser(caller.badge) || caller.badge & SESSION_BADGE != 0 {
            return Err(Error::NotPermitted);
        }
        if self.store.has_disk() {
            return Err(Error::Exists);
        }
        let blocks = mebibytes.checked_mul(BLOCKS_PER_MEBIBYTE);
        let blocks = blocks
            .and_then(|blocks| blocks.checked_add(HEADER_BLOCKS))
            .ok_or(Error::NoRoom)?;
        let drive = disk::create(&self.drives, blocks).map_err(|e| match e {
            CreateError::NotOurDisk => Error::NoDisk,
            CreateError::Exists => Error::Exists,
            CreateError::NoRoom => Error::NoRoom,
            _ => Error::Io,
        })?;
        match self.store.attach(drive) {
            true => {
                println!("hxswap: a new partition of {mebibytes} MiB");
                Ok(())
            }
            false => Err(Error::Io),
        }
    }
}

fn memory_limit() -> usize {
    let parent = hxrt::start_info().and_then(|start| root::Client::connect(Endpoint(start.parent)).ok());
    let whole = parent
        .and_then(|root| root.system_usage().ok())
        .map(|usage| usage.limit);
    whole.map_or(FALLBACK_MEMORY, |bytes| bytes / MEMORY_SHARE) as usize
}

fn main() -> i32 {
    root::grow_from_parent();
    let Some(service) = hxrt::lookup(swap::SERVICE) else {
        println!("hxswap: no {} in the namespace", swap::SERVICE);
        return 1;
    };
    let mut key = [0; KEY_BYTES];
    hxrt::random::fill(&mut key);
    let mut store = Store::new(&key, memory_limit());
    let drives = disk::drives().unwrap_or_default();
    if let Some(drive) = disk::existing(&drives) {
        store.attach(drive);
    }
    let usage = store.usage();
    println!(
        "hxswap: {} MiB of compressed memory, {} MiB on disk",
        usage.memory_limit >> 20,
        (usage.disk_limit * BLOCK as u64) >> 20
    );
    let endpoint = Endpoint(service);
    let swap = Swap {
        endpoint,
        store,
        drives,
        sessions: Vec::new(),
        generation: 0,
        puts: 0,
    };
    match Listener::new(endpoint) {
        Ok(mut listener) => listener.serve(&mut Service(swap), |_| false),
        Err(e) => println!("hxswap: listener: {e:?}"),
    }
    1
}
