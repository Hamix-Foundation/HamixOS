use alloc::vec::Vec;
use core::ffi::c_int;

use hxproto::{Cap, proc};
use hxrt::fork::{Host, Launch, Nursery, Replacement, Side};
use hxrt::space;
use hxrt::sys::abi::CPtr;
use hxrt::thread::current_tcb;

use crate::errno::{self, EAGAIN, ENOMEM, Errno};
use crate::signal::Survivor;
use crate::spin::Spin;
use crate::state;

type Handler = Option<extern "C" fn()>;

#[derive(Clone, Copy)]
struct Handlers {
    prepare: Handler,
    parent: Handler,
    child: Handler,
}

static HANDLERS: Spin<Vec<Handlers>> = Spin::new(Vec::new());
static DIVIDING: Spin<()> = Spin::new(());

#[unsafe(no_mangle)]
pub extern "C" fn pthread_atfork(prepare: Handler, parent: Handler, child: Handler) -> c_int {
    HANDLERS.with(|handlers| match handlers.try_reserve(1) {
        Ok(()) => {
            handlers.push(Handlers { prepare, parent, child });
            0
        }
        Err(_) => ENOMEM,
    })
}

struct Obstetrician {
    client: proc::Client,
}

impl Host for Obstetrician {
    fn quiet(&self) -> bool {
        let checks: [fn() -> bool; 22] = [
            state::is_quiet,
            crate::signal::is_quiet,
            crate::futex::is_quiet,
            crate::timer::is_quiet,
            crate::window::is_quiet,
            crate::event::is_quiet,
            crate::job::is_quiet,
            crate::env::is_quiet,
            crate::spawn::is_quiet,
            crate::cred::is_quiet,
            crate::accounts::is_quiet,
            crate::prng::is_quiet,
            crate::zone::is_quiet,
            crate::locale::is_quiet,
            crate::dynamic::is_quiet,
            crate::pthread::is_quiet,
            crate::named_semaphore::is_quiet,
            crate::aio::is_quiet,
            crate::gettext::is_quiet,
            crate::net::message::is_quiet,
            crate::sysv::is_quiet,
            || HANDLERS.is_free(),
        ];
        checks.iter().all(|quiet| quiet())
    }

    fn grant(&mut self, size_bits: u8) -> Option<CPtr> {
        match self.client.fork_memory(size_bits) {
            Ok(Cap::Slot(untyped)) => Some(untyped),
            _ => None,
        }
    }

    fn start(&mut self, at: &Launch) -> bool {
        self.client
            .fork_start(
                at.entry as u64,
                at.stack as u64,
                at.argument as u64,
                at.thread_pointer as u64,
            )
            .is_ok()
    }
}

fn duplicates(handles: &[CPtr], root: Option<CPtr>) -> Result<Vec<Replacement>, Errno> {
    let mut made = Vec::with_capacity(handles.len());
    for &slot in handles {
        match crate::spawn::duplicate(slot) {
            Ok(with) => {
                if let Some(root) = root {
                    let _ = state::file(root).claim(Cap::Slot(with));
                }
                made.push(Replacement { slot, with });
            }
            Err(e) => {
                made.iter().for_each(|r| state::release(r.with));
                return Err(e);
            }
        }
    }
    Ok(made)
}

fn take_over(survivor: &Survivor, streams: &[usize], old: CPtr) {
    crate::swapping::become_child();
    crate::unistd::forget_own_pid();
    crate::sysv::forget_owed();
    crate::futex::forget_waiters();
    crate::timer::forget_all();
    crate::event::forget_all();
    crate::aio::forget_all();
    crate::window::forget_all();
    hxproto::time::forget();
    crate::filelock::inherit_no_record_locks();
    crate::park::release();
    crate::pthread::become_only();
    crate::stdio::pass_on_streams(streams, old, current_tcb());
    survivor.take_over();
    let queues = state::lock().map(|mut s| s.become_child()).unwrap_or_default();
    queues.into_iter().for_each(state::release);
    crate::sysv::follow_into_child();
}

fn deliver(client: proc::Client, nursery: &Nursery, root: Option<CPtr>, handles: &[CPtr]) -> Result<Side, Errno> {
    let survivor = Survivor::calling_thread();
    let old = current_tcb();
    let streams = state::lock()?.streams.clone();
    let replacements = duplicates(handles, root)?;
    let mut host = Obstetrician { client };
    let side = hxrt::fork::fork(nursery, &mut host, &replacements).map_err(|e| match e {
        hxrt::sys::abi::Error::NotEnoughMemory => Errno(ENOMEM),
        _ => Errno(EAGAIN),
    });
    match side {
        Ok(Side::Child) => take_over(&survivor, &streams, old),
        Ok(Side::Parent) => {
            for replacement in &replacements {
                let _ = space::destroy(replacement.with);
            }
        }
        Err(_) => replacements.iter().for_each(|r| state::release(r.with)),
    }
    side
}

fn divide() -> Result<c_int, Errno> {
    let _hold = crate::swapping::hold()?;
    let inventory = state::lock()?.inventory()?;
    let client = state::proc_client(inventory.service);
    let (pid, Cap::Slot(cnode), Cap::Slot(vspace), root) = client.fork_begin()? else {
        return Err(Errno(EAGAIN));
    };
    let root = match root {
        Some(Cap::Slot(root)) => Some(root),
        _ => None,
    };
    let nursery = Nursery { cnode, vspace };
    let side = deliver(client, &nursery, root, &inventory.handles);
    if side == Ok(Side::Child) {
        return Ok(0);
    }
    for cap in [cnode, vspace].into_iter().chain(root) {
        let _ = space::destroy(cap);
    }
    if side.is_err() {
        let _ = state::proc_client(inventory.service).fork_abandon();
    }
    side?;
    c_int::try_from(pid).map_err(|_| Errno(EAGAIN))
}

fn divided() -> Result<c_int, Errno> {
    let outcome = DIVIDING.with(|()| divide());
    if outcome == Ok(0) {
        crate::signal::resume();
    }
    outcome
}

#[unsafe(no_mangle)]
pub extern "C" fn _Fork() -> c_int {
    errno::status(divided())
}

#[unsafe(no_mangle)]
pub extern "C" fn fork() -> c_int {
    let handlers = HANDLERS.with(|handlers| handlers.clone());
    handlers.iter().rev().filter_map(|h| h.prepare).for_each(|run| run());
    let outcome = divided();
    let after = |h: &Handlers| match outcome {
        Ok(0) => h.child,
        _ => h.parent,
    };
    handlers.iter().filter_map(after).for_each(|run| run());
    errno::status(outcome)
}

#[unsafe(no_mangle)]
pub extern "C" fn vfork() -> c_int {
    _Fork()
}
