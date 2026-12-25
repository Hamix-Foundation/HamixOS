use core::arch::asm;

pub const EXT_BASE: usize = 0x10;
pub const EXT_TIME: usize = 0x5449_4d45;
pub const EXT_IPI: usize = 0x0073_5049;
pub const EXT_HSM: usize = 0x0048_534d;
pub const EXT_SRST: usize = 0x5352_5354;
pub const EXT_DBCN: usize = 0x4442_434e;

pub struct SbiRet {
    pub error: isize,
    pub value: usize,
}

pub fn call(ext: usize, fid: usize, a0: usize, a1: usize, a2: usize) -> SbiRet {
    let (error, value);
    unsafe {
        asm!(
            "ecall",
            inlateout("a0") a0 => error,
            inlateout("a1") a1 => value,
            in("a2") a2,
            in("a6") fid,
            in("a7") ext,
            options(nostack)
        );
    }
    SbiRet { error, value }
}

pub fn probe(ext: usize) -> bool {
    call(EXT_BASE, 3, ext, 0, 0).value != 0
}

pub fn console_putchar(c: u8) {
    unsafe { asm!("ecall", inlateout("a0") c as usize => _, in("a7") 1usize, options(nostack)) }
}

pub fn send_ipi(hart: usize) {
    call(EXT_IPI, 0, 1, hart, 0);
}

pub fn set_timer(stime: u64) {
    call(EXT_TIME, 0, stime as usize, 0, 0);
}

pub const RESET_SHUTDOWN: usize = 0;
pub const RESET_COLD_REBOOT: usize = 1;

pub fn system_reset(kind: usize) {
    if probe(EXT_SRST) {
        call(EXT_SRST, 0, kind, 0, 0);
    }
}

pub fn shutdown() -> ! {
    system_reset(RESET_SHUTDOWN);
    unsafe { asm!("ecall", in("a7") 8usize, options(nostack)) };
    loop {
        unsafe { asm!("wfi", options(nostack, nomem)) }
    }
}
