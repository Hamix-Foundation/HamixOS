#![no_std]
#![cfg_attr(target_os = "hamixos", feature(thread_local))]

mod arch;
pub mod debug;
pub mod invoke;

pub use microhx_abi as abi;
use microhx_abi::{CPtr, IpcBuffer, MessageInfo, Syscall};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Msg {
    pub info: MessageInfo,
    pub badge: usize,
    pub mr: [usize; 4],
}

impl Msg {
    pub const fn new(label: usize, mr: &[usize]) -> Self {
        let mut m = [0; 4];
        let mut i = 0;
        while i < mr.len() && i < 4 {
            m[i] = mr[i];
            i += 1;
        }
        Self {
            info: MessageInfo::new(label, 0, 0, mr.len()),
            badge: 0,
            mr: m,
        }
    }

    pub fn label(&self) -> usize {
        self.info.label()
    }
}

#[inline(always)]
fn sys(number: Syscall, cptr: CPtr, msg: &Msg, reply: CPtr) -> Msg {
    let (badge, info, mr) = arch::syscall(number as usize, cptr, msg.info.0, msg.mr, reply);
    Msg {
        info: MessageInfo(info),
        badge,
        mr,
    }
}

pub fn raw_syscall(number: usize, cptr: CPtr, info: usize, mr: [usize; 4], reply: CPtr) -> Msg {
    let (badge, info, mr) = arch::syscall(number, cptr, info, mr, reply);
    Msg {
        info: MessageInfo(info),
        badge,
        mr,
    }
}

#[inline(always)]
pub fn counter() -> u64 {
    arch::counter()
}

pub fn counter_to_ns(ticks: u64, frequency: u64) -> u64 {
    (ticks as u128 * 1_000_000_000 / frequency.max(1) as u128) as u64
}

pub fn boot_records(bi: &'static microhx_abi::BootInfo) -> microhx_abi::bootinfo::extra::Records<'static> {
    let bytes: &'static [u8] = if bi.extra == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(bi.extra as *const u8, bi.extra_size) }
    };
    microhx_abi::bootinfo::extra::Records::new(bytes)
}

pub fn call(cptr: CPtr, msg: &Msg) -> Msg {
    sys(Syscall::Call, cptr, msg, 0)
}

pub fn send(cptr: CPtr, msg: &Msg) {
    sys(Syscall::Send, cptr, msg, 0);
}

pub fn nb_send(cptr: CPtr, msg: &Msg) {
    sys(Syscall::NbSend, cptr, msg, 0);
}

pub fn recv(ep: CPtr, reply: CPtr) -> Msg {
    sys(Syscall::Recv, ep, &Msg::default(), reply)
}

pub fn nb_recv(ep: CPtr, reply: CPtr) -> Msg {
    sys(Syscall::NbRecv, ep, &Msg::default(), reply)
}

pub fn reply_recv(ep: CPtr, msg: &Msg, reply: CPtr) -> Msg {
    sys(Syscall::ReplyRecv, ep, msg, reply)
}

pub fn signal(ntfn: CPtr) {
    sys(Syscall::NbSend, ntfn, &Msg::default(), 0);
}

pub fn wait(ntfn: CPtr) -> usize {
    loop {
        if let Ok(badge) = wait_interruptible(ntfn) {
            return badge;
        }
    }
}

pub fn wait_interruptible(ntfn: CPtr) -> Result<usize, microhx_abi::Error> {
    let woken = sys(Syscall::Wait, ntfn, &Msg::default(), 0);
    match woken.label() {
        l if l == microhx_abi::Error::Interrupted as usize => Err(microhx_abi::Error::Interrupted),
        _ => Ok(woken.badge),
    }
}

pub fn poll(ntfn: CPtr) -> usize {
    sys(Syscall::NbWait, ntfn, &Msg::default(), 0).badge
}

pub fn yield_now() {
    sys(Syscall::Yield, 0, &Msg::default(), 0);
}

pub fn debug_putchar(c: u8) {
    sys(Syscall::DebugPutChar, c as usize, &Msg::default(), debug::control());
}

pub fn debug_put_string(bytes: &[u8]) {
    put_string(bytes, 0);
}

pub fn debug_echo(bytes: &[u8]) {
    put_string(bytes, microhx_abi::syscall::DEBUG_STRING_UNLOGGED);
}

fn put_string(bytes: &[u8], flags: usize) {
    use microhx_abi::syscall::{DEBUG_STRING_BYTES, LOG_BYTES_OFFSET};
    const WORD: usize = size_of::<usize>();
    let bytes = &bytes[..bytes.len().min(DEBUG_STRING_BYTES)];
    let words = bytes.len().div_ceil(WORD);
    let area = &mut ipc_buffer().msg[LOG_BYTES_OFFSET..LOG_BYTES_OFFSET + words];
    let mut saved = [0usize; DEBUG_STRING_BYTES / WORD];
    saved[..words].copy_from_slice(area);
    for (word, chunk) in area.iter_mut().zip(bytes.chunks(WORD)) {
        let mut packed = [0u8; WORD];
        packed[..chunk.len()].copy_from_slice(chunk);
        *word = usize::from_le_bytes(packed);
    }
    sys(
        Syscall::DebugPutString,
        bytes.len(),
        &Msg {
            info: MessageInfo(flags),
            ..Msg::default()
        },
        debug::control(),
    );
    area.copy_from_slice(&saved[..words]);
}

pub fn has_ipc_buffer() -> bool {
    unsafe { !IPC_BUFFER.is_null() }
}

pub struct LogChunk {
    pub start: usize,
    pub head: usize,
    pub bytes: &'static [u8],
}

pub fn debug_log_read(pos: usize) -> LogChunk {
    let r = sys(Syscall::DebugLogRead, pos, &Msg::default(), debug::control());
    let words = &ipc_buffer().msg[microhx_abi::syscall::LOG_BYTES_OFFSET..];
    let len = match r.label() {
        0 => r.mr[1].min(words.len() * 8),
        _ => 0,
    };
    LogChunk {
        start: r.mr[0],
        head: r.mr[2],
        bytes: unsafe { core::slice::from_raw_parts(words.as_ptr() as *const u8, len) },
    }
}

pub struct Clock {
    pub timer_irqs: usize,
    pub now: u64,
    pub frequency: u64,
    pub shootdown_ipis: usize,
    pub global_entries: usize,
}

pub struct Coverage {
    pub new: usize,
    pub total: usize,
    pub edges: usize,
}

pub fn debug_coverage() -> Coverage {
    debug_coverage_with(debug::control())
}

pub fn debug_coverage_with(control: CPtr) -> Coverage {
    let r = sys(Syscall::DebugCoverage, 0, &Msg::default(), control);
    Coverage {
        new: r.mr[0],
        total: r.mr[1],
        edges: r.mr[2],
    }
}

pub fn debug_clock() -> Clock {
    let r = sys(Syscall::DebugClock, 0, &Msg::default(), debug::control());
    Clock {
        timer_irqs: r.mr[0],
        now: r.mr[1] as u64,
        frequency: r.mr[2] as u64,
        shootdown_ipis: r.mr[3],
        global_entries: if r.info.length() > 4 { ipc_buffer().msg[4] } else { 0 },
    }
}

pub fn debug_console_read() -> Option<([u8; size_of::<usize>()], usize)> {
    let r = sys(Syscall::DebugConsoleRead, 0, &Msg::default(), debug::control());
    (r.label() == 0).then(|| (r.mr[1].to_le_bytes(), r.mr[0].min(size_of::<usize>())))
}

pub fn debug_idle(cpu: usize) -> Option<[usize; microhx_abi::trace::IDLE_WORDS]> {
    let r = sys(Syscall::DebugIdle, cpu, &Msg::default(), debug::control());
    (r.label() == 0 && r.info.length() == microhx_abi::trace::IDLE_WORDS).then_some(r.mr)
}

pub fn debug_counters(cpu: usize) -> Option<[usize; microhx_abi::trace::COUNTERS]> {
    use microhx_abi::trace::COUNTERS;
    let r = sys(Syscall::DebugCounters, cpu, &Msg::default(), debug::control());
    if r.label() != 0 || r.info.length() != COUNTERS {
        return None;
    }
    let mut out = [0; COUNTERS];
    out[..4].copy_from_slice(&r.mr);
    out[4..].copy_from_slice(&ipc_buffer().msg[4..COUNTERS]);
    Some(out)
}

pub struct TraceState {
    pub old_mask: usize,
    pub head: usize,
    pub thread: u32,
    pub capacity: usize,
}

pub fn debug_trace_control(mask: usize) -> TraceState {
    let r = sys(Syscall::DebugTraceControl, mask, &Msg::default(), debug::control());
    TraceState {
        old_mask: r.mr[0],
        head: r.mr[1],
        thread: r.mr[2] as u32,
        capacity: r.mr[3],
    }
}

pub struct TraceChunk {
    pub start: usize,
    pub head: usize,
    pub events: &'static [microhx_abi::trace::Event],
}

pub fn debug_trace_read(pos: usize) -> TraceChunk {
    use microhx_abi::trace::{EVENTS_OFFSET, EVENTS_PER_READ, Event};
    let r = sys(Syscall::DebugTraceRead, pos, &Msg::default(), debug::control());
    let words = &ipc_buffer().msg[EVENTS_OFFSET..];
    let n = r.mr[1].min(EVENTS_PER_READ);
    TraceChunk {
        start: r.mr[0],
        head: r.mr[2],
        events: unsafe { core::slice::from_raw_parts(words.as_ptr() as *const Event, n) },
    }
}

pub fn debug_halt() -> ! {
    sys(Syscall::DebugHalt, 0, &Msg::default(), debug::control());
    loop {
        core::hint::spin_loop();
    }
}

#[cfg_attr(target_os = "hamixos", thread_local)]
static mut IPC_BUFFER: *mut IpcBuffer = core::ptr::null_mut();

pub fn set_ipc_buffer(buf: usize) {
    unsafe { IPC_BUFFER = buf as *mut IpcBuffer };
}

pub fn ipc_buffer() -> &'static mut IpcBuffer {
    unsafe { &mut *IPC_BUFFER }
}
