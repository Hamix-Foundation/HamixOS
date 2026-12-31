use core::ffi::c_void;
use core::sync::atomic::{AtomicPtr, Ordering};

use microhx_boot::WallClock;
use microhx_boot::calendar::{Date, DateTime, NANOS_PER_SECOND};

use crate::efi::*;
pub use crate::error::Error;

static SYSTEM: AtomicPtr<SystemTable> = AtomicPtr::new(core::ptr::null_mut());
static IMAGE: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());

pub const PAGE: usize = 4096;

pub fn init(image: Handle, system: *mut SystemTable) {
    IMAGE.store(image, Ordering::Relaxed);
    SYSTEM.store(system, Ordering::Relaxed);
}

pub fn image() -> Handle {
    IMAGE.load(Ordering::Relaxed)
}

pub fn system() -> &'static SystemTable {
    unsafe { &*SYSTEM.load(Ordering::Relaxed) }
}

pub fn boot() -> &'static BootServices {
    let st = SYSTEM.load(Ordering::Relaxed);
    assert!(!st.is_null(), "boot services are gone");
    unsafe { &*(*st).boot_services }
}

pub fn forget_boot_services() {
    SYSTEM.store(core::ptr::null_mut(), Ordering::Relaxed);
}

pub fn available() -> bool {
    !SYSTEM.load(Ordering::Relaxed).is_null()
}

pub fn check(status: Status, what: &'static str) -> Result<(), Error> {
    if status == SUCCESS {
        Ok(())
    } else {
        Err(Error::Firmware(what, status))
    }
}

pub fn pages_for(bytes: usize) -> usize {
    bytes.div_ceil(PAGE)
}

pub fn allocate(kind: u32, mode: u32, address: u64, bytes: usize) -> Result<u64, Error> {
    let mut addr = address;
    let status = unsafe { (boot().allocate_pages)(mode, kind, pages_for(bytes), &mut addr) };
    check(status, "AllocatePages")?;
    Ok(addr)
}

pub fn free(address: u64, bytes: usize) {
    unsafe { (boot().free_pages)(address, pages_for(bytes)) };
}

pub fn allocate_aligned(kind: u32, bytes: usize, align: usize, below: Option<u64>) -> Result<u64, Error> {
    if align < PAGE || !align.is_power_of_two() {
        return Err(Error::Kernel("bad allocation alignment"));
    }
    let total = bytes.checked_add(align).ok_or(Error::Kernel("allocation too large"))?;
    let raw = match below {
        Some(limit) => allocate(kind, ALLOCATE_MAX_ADDRESS, limit - 1, total)?,
        None => allocate(kind, ALLOCATE_ANY_PAGES, 0, total)?,
    };
    let start = (raw as usize).next_multiple_of(align) as u64;
    let head = (start - raw) as usize;
    if head != 0 {
        free(raw, head);
    }
    let used = pages_for(bytes) * PAGE;
    let tail_start = start + used as u64;
    let tail = (raw as usize + pages_for(total) * PAGE) - tail_start as usize;
    if tail != 0 {
        free(tail_start, tail);
    }
    Ok(start)
}

pub fn protocol<T>(handle: Handle, guid: &Guid) -> Result<*mut T, Error> {
    let mut ptr: *mut c_void = core::ptr::null_mut();
    let status = unsafe { (boot().handle_protocol)(handle, guid, &mut ptr) };
    check(status, "HandleProtocol")?;
    if ptr.is_null() {
        return Err(Error::Firmware("HandleProtocol", NOT_FOUND));
    }
    Ok(ptr as *mut T)
}

pub fn locate<T>(guid: &Guid) -> Option<*mut T> {
    let mut ptr: *mut c_void = core::ptr::null_mut();
    let status = unsafe { (boot().locate_protocol)(guid, core::ptr::null_mut(), &mut ptr) };
    (status == SUCCESS && !ptr.is_null()).then_some(ptr as *mut T)
}

pub fn for_each_handle(guid: &Guid, mut visit: impl FnMut(Handle)) {
    let mut count = 0usize;
    let mut handles: *mut Handle = core::ptr::null_mut();
    let status =
        unsafe { (boot().locate_handle_buffer)(BY_PROTOCOL, guid, core::ptr::null_mut(), &mut count, &mut handles) };
    if status != SUCCESS || handles.is_null() {
        return;
    }
    (0..count).for_each(|i| visit(unsafe { *handles.add(i) }));
    free_pool(handles as *mut u8);
}

pub fn free_pool(memory: *mut u8) {
    unsafe { (boot().free_pool)(memory) };
}

pub fn random(out: &mut [u8]) -> bool {
    let Some(rng) = locate::<Rng>(&RNG) else {
        return false;
    };
    unsafe { ((*rng).get_rng)(rng, core::ptr::null(), out.len(), out.as_mut_ptr()) == SUCCESS }
}

pub fn wall_clock() -> Option<WallClock> {
    let runtime = system().runtime_services;
    if runtime.is_null() {
        return None;
    }
    let mut now = Time::default();
    let status = unsafe { ((*runtime).get_time)(&mut now, core::ptr::null_mut()) };
    let counter = microhx_sys::counter();
    if status != SUCCESS || now.nanosecond >= NANOS_PER_SECOND as u32 {
        return None;
    }
    let seconds = DateTime {
        date: Date {
            year: i64::from(now.year),
            month: u32::from(now.month),
            day: u32::from(now.day),
        },
        hour: u32::from(now.hour),
        minute: u32::from(now.minute),
        second: u32::from(now.second),
    }
    .unix_seconds()?;
    let unix_ns = seconds
        .checked_mul(NANOS_PER_SECOND as i64)?
        .checked_add(i64::from(now.nanosecond))?;
    Some(WallClock { unix_ns, counter })
}

pub fn config_table(guid: &Guid) -> Option<*mut c_void> {
    let st = system();
    if st.configuration_table.is_null() {
        return None;
    }
    let tables = unsafe { core::slice::from_raw_parts(st.configuration_table, st.number_of_table_entries) };
    tables
        .iter()
        .find(|t| t.vendor_guid == *guid)
        .map(|t| t.vendor_table)
        .filter(|p| !p.is_null())
}

pub fn disable_watchdog() {
    unsafe { (boot().set_watchdog_timer)(0, 0, 0, core::ptr::null()) };
}

pub fn stall(microseconds: usize) {
    unsafe { (boot().stall)(microseconds) };
}

pub fn read_key() -> Option<InputKey> {
    let input = system().con_in;
    if input.is_null() {
        return None;
    }
    let mut key = InputKey::default();
    let status = unsafe { ((*input).read_key_stroke)(input, &mut key) };
    (status == SUCCESS).then_some(key)
}

fn with_output(f: impl FnOnce(*mut TextOutput)) {
    if !available() {
        return;
    }
    let out = system().con_out;
    if !out.is_null() {
        f(out);
    }
}

pub fn clear_screen() {
    with_output(|out| unsafe {
        ((*out).set_attribute)(out, ATTR_NORMAL);
        ((*out).clear_screen)(out);
    });
}

pub fn set_cursor(column: usize, row: usize) {
    with_output(|out| unsafe {
        ((*out).set_cursor_position)(out, column, row);
    });
}

pub fn set_attribute(attribute: usize) {
    with_output(|out| unsafe {
        ((*out).set_attribute)(out, attribute);
    });
}

pub fn show_cursor(on: bool) {
    with_output(|out| unsafe {
        ((*out).enable_cursor)(out, on);
    });
}

pub fn load_options(buf: &mut [u8]) -> Option<&str> {
    let loaded: *mut LoadedImage = protocol(image(), &LOADED_IMAGE).ok()?;
    let (ptr, size) = unsafe {
        (
            (*loaded).load_options as *const u16,
            (*loaded).load_options_size as usize,
        )
    };
    if ptr.is_null() || size % 2 != 0 || ptr.align_offset(2) != 0 {
        return None;
    }
    let units = unsafe { core::slice::from_raw_parts(ptr, size / 2) };
    let units = units.split(|&u| u == 0).next().unwrap_or(&[]);
    if units.len() > buf.len() || !units.iter().all(|&u| (0x20..0x7f).contains(&u) || u == 0x09) {
        return None;
    }
    for (b, &u) in buf.iter_mut().zip(units) {
        *b = u as u8;
    }
    core::str::from_utf8(&buf[..units.len()]).ok()
}

#[cfg(target_arch = "x86_64")]
pub fn allocate_image(address: u64, bytes: usize) -> Result<u64, Error> {
    let Err(busy) = allocate(LOADER_CODE, ALLOCATE_ADDRESS, address, bytes) else {
        return Ok(address);
    };
    if !crate::efimap::is_released_on_exit(address, (pages_for(bytes) * PAGE) as u64)? {
        return Err(busy);
    }
    allocate_data(bytes, PAGE, Some(microhx_boot::LOW_LIMIT))
}

#[cfg(target_arch = "x86_64")]
pub fn image_range() -> Result<(u64, u64), Error> {
    let loaded: *mut LoadedImage = protocol(image(), &LOADED_IMAGE)?;
    let (base, size) = unsafe { ((*loaded).image_base as u64, (*loaded).image_size) };
    Ok((base, base.saturating_add(size)))
}

#[cfg(not(target_arch = "x86_64"))]
pub fn allocate_code(bytes: usize, align: usize) -> Result<u64, Error> {
    allocate_aligned(LOADER_CODE, bytes, align, None)
}

pub fn allocate_data(bytes: usize, align: usize, below: Option<u64>) -> Result<u64, Error> {
    allocate_aligned(LOADER_DATA, bytes, align, below)
}

pub fn write_str(s: &str) {
    if !available() || crate::splash::quiet() {
        return;
    }
    let out = system().con_out;
    if out.is_null() {
        return;
    }
    let mut buf = [0u16; 128];
    let mut n = 0;
    for c in s.chars() {
        let mut units = [0u16; 2];
        let encoded: &[u16] = if c == '\n' {
            &[b'\r' as u16, b'\n' as u16]
        } else {
            c.encode_utf16(&mut units)
        };
        if n + encoded.len() + 1 > buf.len() {
            buf[n] = 0;
            unsafe { ((*out).output_string)(out, buf.as_ptr()) };
            n = 0;
        }
        buf[n..n + encoded.len()].copy_from_slice(encoded);
        n += encoded.len();
    }
    buf[n] = 0;
    unsafe { ((*out).output_string)(out, buf.as_ptr()) };
}

const STACK_BYTES: usize = 256 << 10;

#[repr(C, align(16))]
struct Stack([u8; STACK_BYTES]);

static mut STACK: Stack = Stack([0; STACK_BYTES]);

unsafe extern "efiapi" {
    fn hxboot_on_stack(top: usize, f: extern "efiapi" fn(usize) -> usize, arg: usize) -> usize;
}

pub fn on_own_stack(f: extern "efiapi" fn(usize) -> usize, arg: usize) -> usize {
    let top = (&raw mut STACK as usize) + STACK_BYTES;
    unsafe { hxboot_on_stack(top, f, arg) }
}

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".global hxboot_on_stack",
    "hxboot_on_stack:",
    "push rbp",
    "mov rbp, rsp",
    "mov rsp, rcx",
    "sub rsp, 32",
    "mov rcx, r8",
    "call rdx",
    "mov rsp, rbp",
    "pop rbp",
    "ret",
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".global hxboot_on_stack",
    "hxboot_on_stack:",
    "stp x29, x30, [sp, #-16]!",
    "mov x29, sp",
    "mov sp, x0",
    "mov x0, x2",
    "blr x1",
    "mov sp, x29",
    "ldp x29, x30, [sp], #16",
    "ret",
);

#[cfg(target_arch = "riscv64")]
core::arch::global_asm!(
    ".global hxboot_on_stack",
    "hxboot_on_stack:",
    "addi sp, sp, -16",
    "sd ra, 8(sp)",
    "sd s0, 0(sp)",
    "mv s0, sp",
    "mv sp, a0",
    "mv a0, a2",
    "jalr a1",
    "mv sp, s0",
    "ld ra, 8(sp)",
    "ld s0, 0(sp)",
    "addi sp, sp, 16",
    "ret",
);
