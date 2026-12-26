use alloc::sync::Arc;

use hxrt::sync::Mutex;
use hxrt::sys;

use crate::{Display, Typed};

const IDLE_POLL_NS: u64 = 40_000_000;
const TYPING_POLL_NS: u64 = 4_000_000;
const POLLS_WHILE_TYPING: u32 = 500;

pub fn follow(typed: &Arc<Mutex<Typed>>, display: &Arc<Mutex<Display>>) {
    let mut quick_polls = 0u32;
    while let Some((bytes, count)) = sys::debug_console_read() {
        if count != 0 {
            quick_polls = POLLS_WHILE_TYPING;
            typed.lock().push(&bytes[..count], display);
        }
        if count < bytes.len() {
            let pause = if quick_polls == 0 { IDLE_POLL_NS } else { TYPING_POLL_NS };
            quick_polls = quick_polls.saturating_sub(1);
            let _ = hxrt::time::sleep_ns(pause);
        }
    }
}
