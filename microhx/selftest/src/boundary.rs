use microhx_sys::abi::object::{fault, vm};
use microhx_sys::abi::{ObjectType, Syscall};
use microhx_sys::invoke::*;
use microhx_sys::println;

use super::{Env, PAGE};

const YIELD: u8 = Syscall::Yield as u8;

#[cfg(target_arch = "x86_64")]
const YIELD_AT_PAGE_END: [u8; 7] = [0xb8, YIELD, 0, 0, 0, 0x0f, 0x05];

#[cfg(target_arch = "aarch64")]
const YIELD_AT_PAGE_END: [u8; 8] = two_words(0xd280_0007 | (YIELD as u32) << 5, 0xd400_0001);

#[cfg(target_arch = "riscv64")]
const YIELD_AT_PAGE_END: [u8; 8] = two_words(0x0000_0893 | (YIELD as u32) << 20, 0x0000_0073);

#[cfg(not(target_arch = "x86_64"))]
const fn two_words(first: u32, second: u32) -> [u8; 8] {
    let (a, b) = (first.to_le_bytes(), second.to_le_bytes());
    [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]]
}

pub fn test_syscall_at_top(env: &mut Env) {
    let ep = env.retype(ObjectType::Endpoint, 0).expect("endpoint");
    let reply = env.retype(ObjectType::Reply, 0).expect("reply");
    let va = env.bi.user_top - PAGE;
    let entry = env.bi.user_top - YIELD_AT_PAGE_END.len();
    let frame = env.map_new_page(va);
    unsafe {
        core::ptr::copy_nonoverlapping(YIELD_AT_PAGE_END.as_ptr(), entry as *mut u8, YIELD_AT_PAGE_END.len());
    }
    frame_unmap(frame).expect("unmap the code page");
    env.map_frame_in(microhx_sys::abi::bootinfo::SLOT_VSPACE, frame, va, vm::ATTR_EXECUTE);
    let (tcb, stack) = env.thread(100, ep);
    tcb_write_registers(tcb, true, &[entry, stack]).expect("start at the top");
    let m = microhx_sys::recv(ep, reply);
    check!(
        m.label() == fault::VM_FAULT || m.label() == fault::USER_EXCEPTION,
        "fault label {}",
        m.label()
    );
    tcb_suspend(tcb).expect("suspend");
    frame_unmap(frame).expect("unmap the code page");
}

#[cfg(target_arch = "x86_64")]
const INVALID_OPCODE: usize = 6;
#[cfg(target_arch = "x86_64")]
const GENERAL_PROTECTION: usize = 13;

#[cfg(target_arch = "x86_64")]
extern "C" fn trap_with_alignment_check(_: usize) -> ! {
    unsafe {
        core::arch::asm!(
            "pushfq",
            "or qword ptr [rsp], 0x40000",
            "popfq",
            "ud2",
            options(noreturn)
        )
    }
}

#[cfg(target_arch = "x86_64")]
extern "C" fn read_descriptor_table(_: usize) -> ! {
    let mut table = [0u8; 10];
    unsafe { core::arch::asm!("sgdt [{}]", "ud2", in(reg) table.as_mut_ptr(), options(noreturn)) }
}

#[cfg(target_arch = "x86_64")]
fn exception_of(env: &mut Env, entry: extern "C" fn(usize) -> !) -> usize {
    let ep = env.retype(ObjectType::Endpoint, 0).expect("endpoint");
    let reply = env.retype(ObjectType::Reply, 0).expect("reply");
    let tcb = env.spawn(entry, 0, 100, ep);
    let m = microhx_sys::recv(ep, reply);
    check!(m.label() == fault::USER_EXCEPTION, "fault label {}", m.label());
    tcb_suspend(tcb).expect("suspend");
    m.mr[1]
}

#[cfg(target_arch = "x86_64")]
pub fn test_user_flags_and_tables(env: &mut Env) {
    let code = exception_of(env, trap_with_alignment_check);
    check!(code == INVALID_OPCODE, "trap with AC set gave exception {code}");
    let protected = core::arch::x86_64::__cpuid_count(7, 0).ecx & (1 << 2) != 0;
    let expected = if protected { GENERAL_PROTECTION } else { INVALID_OPCODE };
    let code = exception_of(env, read_descriptor_table);
    check!(code == expected, "sgdt from user space gave exception {code}");
}
