use core::ffi::c_char;

const SEPARATOR: u8 = b'/';

static mut DOT: [c_char; 2] = [b'.' as c_char, 0];

fn dot() -> *mut c_char {
    (&raw mut DOT).cast()
}

unsafe fn bytes<'a>(path: *mut c_char) -> &'a mut [u8] {
    let len = unsafe { core::ffi::CStr::from_ptr(path) }.count_bytes();
    unsafe { core::slice::from_raw_parts_mut(path.cast::<u8>(), len) }
}

fn trimmed_end(text: &[u8]) -> usize {
    let mut end = text.len();
    while end > 1 && text[end - 1] == SEPARATOR {
        end -= 1;
    }
    end
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn basename(path: *mut c_char) -> *mut c_char {
    if path.is_null() || unsafe { *path } == 0 {
        return dot();
    }
    let text = unsafe { bytes(path) };
    let end = trimmed_end(text);
    let start = text[..end].iter().rposition(|&b| b == SEPARATOR).map_or(0, |i| i + 1);
    let start = if start == end { end - 1 } else { start };
    if end < text.len() {
        text[end] = 0;
    }
    unsafe { path.add(start) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dirname(path: *mut c_char) -> *mut c_char {
    if path.is_null() || unsafe { *path } == 0 {
        return dot();
    }
    let text = unsafe { bytes(path) };
    let end = trimmed_end(text);
    let Some(slash) = text[..end].iter().rposition(|&b| b == SEPARATOR) else {
        return dot();
    };
    let mut cut = slash;
    while cut > 0 && text[cut - 1] == SEPARATOR {
        cut -= 1;
    }
    let keep = cut.max(1);
    if keep < text.len() {
        text[keep] = 0;
    }
    path
}
