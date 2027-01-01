use alloc::boxed::Box;
use alloc::collections::VecDeque;
use core::ffi::{c_char, c_int, c_uint};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};

use hxrt::sync::Mutex;
use hxrt::sys::abi::Error;
use hxrt::thread;

use crate::parking;

#[repr(C)]
pub struct WorkStruct {
    function: Option<unsafe extern "C" fn(*mut WorkStruct)>,
    queue: AtomicPtr<WorkqueueStruct>,
}

struct Tasks {
    waiting: VecDeque<usize>,
    running: usize,
}

pub struct WorkqueueStruct {
    tasks: Mutex<Tasks>,
    turn: AtomicU32,
    finished: AtomicU32,
    is_closing: AtomicBool,
    has_ended: AtomicU32,
}

static SYSTEM: AtomicPtr<WorkqueueStruct> = AtomicPtr::new(null_mut());

fn address(word: &AtomicU32) -> usize {
    core::ptr::from_ref(word) as usize
}

fn sleep_while(word: &AtomicU32, seen: u32) {
    parking::park(address(word), || word.load(Ordering::SeqCst) == seen, None);
}

fn advance(word: &AtomicU32) {
    word.fetch_add(1, Ordering::SeqCst);
    parking::wake_all(address(word));
}

impl WorkqueueStruct {
    fn open() -> Result<*mut Self, Error> {
        let queue = Box::into_raw(Box::new(Self {
            tasks: Mutex::new(Tasks {
                waiting: VecDeque::new(),
                running: 0,
            })?,
            turn: AtomicU32::new(0),
            finished: AtomicU32::new(0),
            is_closing: AtomicBool::new(false),
            has_ended: AtomicU32::new(0),
        }));
        let shared: &'static Self = unsafe { &*queue };
        if let Err(e) = thread::spawn(move || shared.run()) {
            drop(unsafe { Box::from_raw(queue) });
            return Err(e);
        }
        Ok(queue)
    }

    fn run(&self) {
        loop {
            let seen = self.turn.load(Ordering::SeqCst);
            let next = {
                let mut tasks = self.tasks.lock();
                let next = tasks.waiting.pop_front();
                tasks.running = next.unwrap_or(0);
                next
            };
            match next {
                Some(work) => {
                    let work = work as *mut WorkStruct;
                    if let Some(function) = unsafe { (*work).function } {
                        unsafe { function(work) };
                    }
                    self.tasks.lock().running = 0;
                    advance(&self.finished);
                }
                None if self.is_closing.load(Ordering::SeqCst) => break,
                None => sleep_while(&self.turn, seen),
            }
        }
        advance(&self.has_ended);
    }

    fn put(&self, work: *mut WorkStruct) -> bool {
        let mut tasks = self.tasks.lock();
        if tasks.waiting.contains(&(work as usize)) {
            return false;
        }
        tasks.waiting.push_back(work as usize);
        drop(tasks);
        advance(&self.turn);
        true
    }

    fn drop_waiting(&self, work: *mut WorkStruct) -> bool {
        let mut tasks = self.tasks.lock();
        let before = tasks.waiting.len();
        tasks.waiting.retain(|&waiting| waiting != work as usize);
        tasks.waiting.len() != before
    }

    fn wait_while(&self, is_busy: impl Fn(&Tasks) -> bool) -> bool {
        let mut has_waited = false;
        loop {
            let seen = self.finished.load(Ordering::SeqCst);
            if !is_busy(&self.tasks.lock()) {
                return has_waited;
            }
            has_waited = true;
            sleep_while(&self.finished, seen);
        }
    }
}

pub fn open() -> Result<(), Error> {
    SYSTEM.store(WorkqueueStruct::open()?, Ordering::Release);
    Ok(())
}

unsafe fn queue_of(work: *mut WorkStruct) -> Option<&'static WorkqueueStruct> {
    unsafe { (*work).queue.load(Ordering::Acquire).as_ref() }
}

#[unsafe(no_mangle)]
pub extern "C" fn lkpi_system_queue() -> *mut WorkqueueStruct {
    SYSTEM.load(Ordering::Acquire)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn alloc_workqueue(
    _name: *const c_char,
    _flags: c_uint,
    _most: c_int,
    _: ...
) -> *mut WorkqueueStruct {
    WorkqueueStruct::open().unwrap_or_default()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn destroy_workqueue(queue: *mut WorkqueueStruct) {
    let Some(shared) = (unsafe { queue.as_ref() }) else {
        return;
    };
    shared.is_closing.store(true, Ordering::SeqCst);
    advance(&shared.turn);
    while shared.has_ended.load(Ordering::SeqCst) == 0 {
        sleep_while(&shared.has_ended, 0);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn queue_work(queue: *mut WorkqueueStruct, work: *mut WorkStruct) -> bool {
    let Some(shared) = (unsafe { queue.as_ref() }) else {
        return false;
    };
    unsafe { (*work).queue.store(queue, Ordering::Release) };
    shared.put(work)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn flush_work(work: *mut WorkStruct) -> bool {
    let is_busy = |tasks: &Tasks| tasks.running == work as usize || tasks.waiting.contains(&(work as usize));
    unsafe { queue_of(work) }.is_some_and(|queue| queue.wait_while(is_busy))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cancel_work_sync(work: *mut WorkStruct) -> bool {
    let Some(queue) = (unsafe { queue_of(work) }) else {
        return false;
    };
    let was_waiting = queue.drop_waiting(work);
    queue.wait_while(|tasks| tasks.running == work as usize);
    was_waiting
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn flush_workqueue(queue: *mut WorkqueueStruct) {
    if let Some(queue) = unsafe { queue.as_ref() } {
        queue.wait_while(|tasks| tasks.running != 0 || !tasks.waiting.is_empty());
    }
}
