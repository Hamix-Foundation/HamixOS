use microhx_sys::Msg;
use microhx_sys::abi::object::fault::{UNKNOWN_SYSCALL, USER_EXCEPTION, VM_ADDR, VM_FAULT, VM_PC};

const EXCEPTION_CODE: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Memory,
    Alignment,
    Arithmetic,
    Instruction,
    Breakpoint,
    SystemCall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub kind: Kind,
    pub address: usize,
}

#[cfg(target_arch = "x86_64")]
const fn exception(code: usize) -> Kind {
    match code {
        0 | 16 | 19 => Kind::Arithmetic,
        1 | 3 => Kind::Breakpoint,
        6 => Kind::Instruction,
        17 => Kind::Alignment,
        _ => Kind::Memory,
    }
}

#[cfg(target_arch = "aarch64")]
const fn exception(code: usize) -> Kind {
    match code {
        0x22 | 0x26 => Kind::Alignment,
        0x2c => Kind::Arithmetic,
        0x30..=0x35 | 0x3c => Kind::Breakpoint,
        0x2f => Kind::Memory,
        _ => Kind::Instruction,
    }
}

#[cfg(target_arch = "riscv64")]
const fn exception(code: usize) -> Kind {
    match code {
        0 | 4 | 6 => Kind::Alignment,
        2 => Kind::Instruction,
        3 => Kind::Breakpoint,
        _ => Kind::Memory,
    }
}

pub fn of_message(msg: &Msg) -> Option<Fault> {
    let kind = match msg.label() {
        VM_FAULT => Kind::Memory,
        UNKNOWN_SYSCALL => Kind::SystemCall,
        USER_EXCEPTION => exception(msg.mr[EXCEPTION_CODE]),
        _ => return None,
    };
    let address = match msg.label() {
        VM_FAULT => msg.mr[VM_ADDR],
        _ => msg.mr[VM_PC],
    };
    Some(Fault { kind, address })
}
