use alloc::collections::BTreeMap;
use core::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};

use alloc::sync::Arc;
use hxdriver::wake::Interrupt;
use hxrt::ipc::Notification;
use hxrt::sync::Mutex;
use hxrt::sys::abi::Error;
use hxrt::thread;

use crate::{EBUSY, EINVAL, ENOMEM, pci};

type Handler = unsafe extern "C" fn(c_int, *mut c_void) -> c_uint;

struct Line {
    signal: Notification,
    is_closing: AtomicBool,
    has_ended: AtomicU32,
}

type Lines = Mutex<BTreeMap<c_uint, Arc<Line>>>;

static LINES: AtomicPtr<Lines> = AtomicPtr::new(core::ptr::null_mut());

pub fn open() -> Result<(), Error> {
    let lines = alloc::boxed::Box::new(Mutex::new(BTreeMap::new())?);
    LINES.store(alloc::boxed::Box::into_raw(lines), Ordering::Release);
    Ok(())
}

fn lines() -> Option<&'static Lines> {
    unsafe { LINES.load(Ordering::Acquire).as_ref() }
}

fn serve(line: &Line, interrupt: &Interrupt, number: c_int, handler: Handler, context: *mut c_void) {
    loop {
        line.signal.wait();
        if line.is_closing.load(Ordering::SeqCst) {
            break;
        }
        interrupt.ack();
        unsafe { handler(number, context) };
    }
    line.has_ended.store(1, Ordering::SeqCst);
    crate::parking::wake_all(core::ptr::from_ref(&line.has_ended) as usize);
}

fn attach(number: c_uint, handler: Handler, context: usize) -> Result<(), c_int> {
    let lines = lines().ok_or(EINVAL)?;
    if lines.lock().contains_key(&number) {
        return Err(EBUSY);
    }
    let signal = Notification::new().map_err(|_| ENOMEM)?;
    let interrupt = pci::interrupt(number, signal).ok_or(EINVAL)?;
    let line = Arc::new(Line {
        signal,
        is_closing: AtomicBool::new(false),
        has_ended: AtomicU32::new(0),
    });
    let shared = line.clone();
    let started = thread::spawn(move || {
        serve(
            &shared,
            &interrupt,
            number.cast_signed(),
            handler,
            context as *mut c_void,
        );
    });
    started.map_err(|_| ENOMEM)?;
    lines.lock().insert(number, line);
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn request_irq(
    number: c_uint,
    handler: Handler,
    _: c_ulong,
    _: *const c_char,
    context: *mut c_void,
) -> c_int {
    attach(number, handler, context as usize).map_or_else(|error| -error, |()| 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn free_irq(number: c_uint, _: *mut c_void) -> *const c_void {
    let line = lines().and_then(|lines| lines.lock().remove(&number));
    if let Some(line) = line {
        line.is_closing.store(true, Ordering::SeqCst);
        line.signal.signal();
        let ended = &line.has_ended;
        while ended.load(Ordering::SeqCst) == 0 {
            let must_wait = || ended.load(Ordering::SeqCst) == 0;
            crate::parking::park(core::ptr::from_ref(ended) as usize, must_wait, None);
        }
    }
    core::ptr::null()
}
