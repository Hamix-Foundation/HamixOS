use microhx_sys::abi::bootinfo::{SLOT_CNODE, SLOT_VSPACE};
use microhx_sys::abi::object::vcpu;
use microhx_sys::abi::{CPtr, Error, ObjectType, Rights};
use microhx_sys::invoke::*;
use microhx_sys::println;

use crate::Env;

#[cfg(target_arch = "riscv64")]
const PROGRAM: &[u32] = &[
    0x0015_8513,
    0x0000_0073,
    0x0020_02b7,
    0x0002_b503,
    0x0000_0073,
    0x00b2_b423,
    0x0000_0073,
    0x0000_006f,
];
#[cfg(target_arch = "riscv64")]
const ARG: usize = 11;
#[cfg(target_arch = "riscv64")]
const RESULT: usize = 10;
#[cfg(target_arch = "riscv64")]
const RELOAD: usize = 8;

#[cfg(target_arch = "aarch64")]
const PROGRAM: &[u32] = &[
    0x9100_0420,
    0xd400_0002,
    0xd2a0_0402,
    0xf940_0040,
    0xd400_0002,
    0xf900_0441,
    0xd400_0002,
    0x1400_0000,
];
#[cfg(target_arch = "aarch64")]
const ARG: usize = 1;
#[cfg(target_arch = "aarch64")]
const RESULT: usize = 0;
#[cfg(target_arch = "aarch64")]
const RELOAD: usize = 8;

#[cfg(target_arch = "x86_64")]
const PROGRAM_BYTES: &[u8] = &[
    0x8d, 0x43, 0x01, 0x0f, 0x01, 0xc1, 0xba, 0x00, 0x00, 0x20, 0x00, 0x8b, 0x02, 0x0f, 0x01, 0xc1, 0x89, 0x5a, 0x08,
    0x0f, 0x01, 0xc1, 0xeb, 0xfe,
];
#[cfg(target_arch = "x86_64")]
const ARG: usize = 3;
#[cfg(target_arch = "x86_64")]
const RESULT: usize = 0;
#[cfg(target_arch = "x86_64")]
const RELOAD: usize = 6;

const CODE_GPA: usize = 0x0010_0000;
const DATA_GPA: usize = 0x0020_0000;
const CODE_VA: usize = 0x3700_0000;
const DATA_VA: usize = 0x3700_1000;
const VALUE: usize = 0x1234_5678;
const INPUT: usize = 41;

fn load_program(va: usize) {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        core::ptr::copy_nonoverlapping(PROGRAM_BYTES.as_ptr(), va as *mut u8, PROGRAM_BYTES.len())
    };
    #[cfg(not(target_arch = "x86_64"))]
    for (i, &w) in PROGRAM.iter().enumerate() {
        unsafe { core::ptr::write_volatile((va + 4 * i) as *mut u32, w) };
    }
}

fn map_guest(env: &mut Env, frame: CPtr, space: CPtr, gpa: usize, attrs: usize) -> usize {
    let mut tables = 0;
    loop {
        match frame_map_guest(frame, space, gpa, Rights::RW, attrs) {
            Ok(()) => return tables,
            Err(Error::FailedLookup) => {
                let pt = env.retype(ObjectType::PageTable, 0).expect("guest page table");
                page_table_map_guest(pt, space, gpa).expect("guest page table map");
                tables += 1;
            }
            Err(e) => panic!("frame_map_guest {gpa:#x}: {e:?}"),
        }
    }
}

fn run(vcpu_cap: CPtr, interrupts: &mut usize) -> VcpuExit {
    loop {
        let e = vcpu_run(vcpu_cap).expect("vcpu run");
        if e.reason != vcpu::EXIT_INTERRUPT {
            return e;
        }
        *interrupts += 1;
        check!(*interrupts < 100_000, "guest never got past interrupts at {:#x}", e.pc);
    }
}

fn copy_of(env: &mut Env, cap: CPtr) -> CPtr {
    let c = env.slot();
    cnode_copy(SLOT_CNODE, c, 64, SLOT_CNODE, cap, 64, Rights::ALL).expect("copy");
    c
}

pub fn test_vcpu(env: &mut Env) {
    let space = match env.retype(ObjectType::GuestSpace, 0) {
        Ok(s) => s,
        Err(Error::IllegalOperation) => {
            check!(
                env.retype(ObjectType::Vcpu, 0) == Err(Error::IllegalOperation),
                "vcpu without virtualization"
            );
            println!("  no hardware virtualization on this machine");
            return;
        }
        Err(e) => {
            check!(false, "guest space: {e:?}");
            return;
        }
    };
    let v = env.retype(ObjectType::Vcpu, 0).expect("vcpu");
    check!(
        vcpu_run(v) == Err(Error::FailedLookup),
        "vcpu ran without a guest space"
    );
    let r = vcpu_set_space(v, SLOT_VSPACE);
    check!(r == Err(Error::InvalidCapability), "vspace as guest space: {r:?}");
    vcpu_set_space(v, space).expect("set space");
    check!(
        vcpu_write_registers(v, vcpu::REGS, &[1]) == Err(Error::RangeError),
        "register beyond the file"
    );
    check!(
        vcpu_read_registers(v, vcpu::REGS, 1) == Err(Error::RangeError),
        "read beyond the file"
    );

    let code = env.map_new_page(CODE_VA);
    let data = env.map_new_page(DATA_VA);
    load_program(CODE_VA);
    let r = frame_map_guest(code, space, CODE_GPA, Rights::RW, vcpu::MAP_EXEC);
    check!(
        r == Err(Error::InvalidCapability),
        "frame mapped in a vspace went into a guest space: {r:?}"
    );
    let guest_code = copy_of(env, code);
    let r = frame_map_guest(guest_code, space, CODE_GPA + 1, Rights::RW, 0);
    check!(r == Err(Error::AlignmentError), "unaligned gpa: {r:?}");
    let r = frame_map_guest(guest_code, space, 1 << 39, Rights::RW, 0);
    check!(r == Err(Error::InvalidArgument), "gpa beyond 39 bits: {r:?}");
    let tables = map_guest(env, guest_code, space, CODE_GPA, vcpu::MAP_EXEC);
    let r = frame_map(guest_code, SLOT_VSPACE, CODE_VA + 0x10_0000, Rights::RW, 0);
    check!(
        r == Err(Error::InvalidCapability),
        "guest-mapped frame went into a vspace: {r:?}"
    );

    vcpu_write_registers(v, vcpu::REG_PC, &[CODE_GPA]).expect("pc");
    vcpu_write_registers(v, ARG, &[INPUT]).expect("argument");
    check!(
        vcpu_read_registers(v, ARG, 1).map(|r| r[0]) == Ok(INPUT),
        "argument register read back"
    );
    let mut interrupts = 0;
    let start = microhx_sys::debug_clock();
    let e = run(v, &mut interrupts);
    check!(
        e.reason == vcpu::EXIT_HYPERCALL && e.a == INPUT + 1 && e.pc == CODE_GPA + PROGRAM_HYPERCALL,
        "first hypercall {e:?}"
    );
    let e = run(v, &mut interrupts);
    check!(
        e.reason == vcpu::EXIT_GUEST_FAULT && e.a == DATA_GPA && e.b & vcpu::FAULT_READ != 0,
        "load from unmapped guest memory {e:?}"
    );
    unsafe { core::ptr::write_volatile(DATA_VA as *mut usize, VALUE) };
    let guest_data = copy_of(env, data);
    map_guest(env, guest_data, space, DATA_GPA, 0);
    let e = run(v, &mut interrupts);
    check!(
        e.reason == vcpu::EXIT_HYPERCALL && e.a == VALUE,
        "load after mapping {e:?}"
    );
    let e = run(v, &mut interrupts);
    check!(e.reason == vcpu::EXIT_HYPERCALL, "store {e:?}");
    let stored = unsafe { core::ptr::read_volatile((DATA_VA + 8) as *const u32) };
    check!(stored as usize == INPUT, "guest store reached {stored:#x}");
    check!(
        vcpu_read_registers(v, RESULT, 1).map(|r| r[0] & 0xffff_ffff) == Ok(VALUE),
        "result register"
    );
    let end = microhx_sys::debug_clock();
    let e = vcpu_run(v).expect("spinning guest");
    check!(
        e.reason == vcpu::EXIT_INTERRUPT,
        "a spinning guest came back with {e:?}"
    );

    frame_unmap(guest_data).expect("guest unmap");
    vcpu_write_registers(v, vcpu::REG_PC, &[CODE_GPA + RELOAD]).expect("pc back");
    let e = run(v, &mut interrupts);
    check!(
        e.reason == vcpu::EXIT_GUEST_FAULT && e.a == DATA_GPA,
        "load after unmap {e:?}"
    );
    map_guest(env, guest_data, space, DATA_GPA, 0);
    let rounds = 200;
    let bench_start = microhx_sys::debug_clock();
    for _ in 0..rounds {
        vcpu_write_registers(v, vcpu::REG_PC, &[CODE_GPA]).expect("pc");
        let e = run(v, &mut interrupts);
        check!(e.reason == vcpu::EXIT_HYPERCALL, "benchmark exit {e:?}");
    }
    let bench_end = microhx_sys::debug_clock();

    cnode_delete(SLOT_CNODE, space, 64).expect("delete guest space");
    check!(
        vcpu_run(v) == Err(Error::FailedLookup),
        "vcpu ran in a deleted guest space"
    );
    cnode_delete(SLOT_CNODE, v, 64).expect("delete vcpu");
    let freq = start.frequency;
    println!(
        "  {tables} guest page tables, hypercall, guest fault and store in {} us, {interrupts} interrupt exits, {} ns per entry and exit",
        (end.now - start.now) * 1_000_000 / freq,
        (bench_end.now - bench_start.now) * 1_000_000_000 / freq / rounds
    );
}

#[cfg(target_arch = "x86_64")]
const PROGRAM_HYPERCALL: usize = 3;
#[cfg(not(target_arch = "x86_64"))]
const PROGRAM_HYPERCALL: usize = 4;
