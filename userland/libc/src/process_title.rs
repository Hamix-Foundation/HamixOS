use alloc::vec::Vec;
use core::ffi::{CStr, VaList, c_char};

use hxproto::proc::STAGE_BYTES;

use crate::program::getprogname;
use crate::stdio::formatted;
use crate::sysctl::rename_process;

fn original() -> Vec<u8> {
    let mut line = Vec::new();
    for argument in hxrt::args() {
        line.extend_from_slice(argument);
        line.push(0);
    }
    line
}

fn titled(text: &[u8]) -> Vec<u8> {
    let mut line = match text.strip_prefix(b"-") {
        Some(bare) => bare.to_vec(),
        None => [unsafe { CStr::from_ptr(getprogname()) }.to_bytes(), b": ", text].concat(),
    };
    line.truncate(STAGE_BYTES - 1);
    line.push(0);
    line
}

unsafe fn rename(format: *const c_char, args: &mut VaList) {
    let line = match format.is_null() {
        true => original(),
        false => match unsafe { formatted(format, args) } {
            Ok(text) => titled(&text),
            Err(_) => return,
        },
    };
    let _ = rename_process(&line[..line.len().min(STAGE_BYTES)]);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setproctitle(format: *const c_char, mut args: ...) {
    unsafe { rename(format, &mut args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setproctitle_fast(format: *const c_char, mut args: ...) {
    unsafe { rename(format, &mut args) }
}
