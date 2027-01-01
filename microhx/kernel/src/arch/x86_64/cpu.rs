use core::arch::asm;

use crate::sync::Global;

pub const MSR_STAR: u32 = 0xc000_0081;
pub const MSR_LSTAR: u32 = 0xc000_0082;
pub const MSR_SFMASK: u32 = 0xc000_0084;
const MSR_FREQUENCY_ENABLE: u32 = 0x770;
const MSR_FREQUENCY_LIMITS: u32 = 0x771;
const MSR_FREQUENCY_REQUEST: u32 = 0x774;
const POWER_LEAF: u32 = 6;
const HAS_FREQUENCY_CONTROL: u32 = 1 << 7;
const HAS_FREQUENCY_PREFERENCE: u32 = 1 << 10;
const PREFER_BALANCE: u64 = 0x80 << 24;
pub const MSR_PAT: u32 = 0x277;
const PAT_WRITE_COMBINE_AT_PWT: u64 = 0x0007_0406_0007_0106;
pub const MSR_FS_BASE: u32 = 0xc000_0100;
pub const MSR_GS_BASE: u32 = 0xc000_0101;
pub const MSR_KERNEL_GS_BASE: u32 = 0xc000_0102;

const RFLAGS_AC: usize = 1 << 18;
const CR4_PCE: usize = 1 << 8;
const CR4_UMIP: usize = 1 << 11;
const CPUID_UMIP: u32 = 1 << 2;

pub const KERNEL_CS: u16 = 0x08;
pub const KERNEL_DS: u16 = 0x10;
pub const TSS_SEL: u16 = 0x28;

pub fn rdmsr(msr: u32) -> u64 {
    let (lo, hi): (u32, u32);
    unsafe { asm!("rdmsr", in("ecx") msr, out("eax") lo, out("edx") hi, options(nostack, nomem)) };
    (hi as u64) << 32 | lo as u64
}

pub fn wrmsr(msr: u32, v: u64) {
    unsafe { asm!("wrmsr", in("ecx") msr, in("eax") v as u32, in("edx") (v >> 32) as u32, options(nostack)) }
}

pub fn cpuid(leaf: u32, sub: u32) -> core::arch::x86_64::CpuidResult {
    core::arch::x86_64::__cpuid_count(leaf, sub)
}

pub fn user_access_open() -> bool {
    let flags: usize;
    unsafe { asm!("pushfq", "pop {}", out(reg) flags, options(preserves_flags)) };
    flags & RFLAGS_AC != 0 && features().1
}

pub fn cr2() -> usize {
    let v: usize;
    unsafe { asm!("mov {}, cr2", out(reg) v, options(nostack, nomem)) };
    v
}

#[repr(C, packed)]
pub struct Tss {
    reserved0: u32,
    pub rsp: [u64; 3],
    reserved1: u64,
    pub ist: [u64; 7],
    reserved2: u64,
    reserved3: u16,
    iomap_base: u16,
}

#[repr(C)]
pub struct PerCpu {
    pub ctx_end: usize,
    pub kstack_top: usize,
    pub scratch: usize,
    pub id: usize,
    pub kernel_cr3: usize,
    pub user_cr3: usize,
    pub tramp_top: usize,
    pub exit_cr3: usize,
    pub mitigate: usize,
    pub spec_kernel: usize,
    pub spec_user: usize,
}

const _: () = {
    assert!(core::mem::offset_of!(PerCpu, ctx_end) == 0);
    assert!(core::mem::offset_of!(PerCpu, kstack_top) == 8);
    assert!(core::mem::offset_of!(PerCpu, scratch) == 16);
    assert!(core::mem::offset_of!(PerCpu, id) == 24);
    assert!(core::mem::offset_of!(PerCpu, kernel_cr3) == 32);
    assert!(core::mem::offset_of!(PerCpu, user_cr3) == 40);
    assert!(core::mem::offset_of!(PerCpu, tramp_top) == 48);
    assert!(core::mem::offset_of!(PerCpu, exit_cr3) == 56);
    assert!(core::mem::offset_of!(PerCpu, mitigate) == 64);
    assert!(core::mem::offset_of!(PerCpu, spec_kernel) == 72);
    assert!(core::mem::offset_of!(PerCpu, spec_user) == 80);
};

const MAX: usize = crate::smp::MAX_CPUS;
const KSTACK_SIZE: usize = 32768;
const FAULT_STACK_SIZE: usize = 8192;
const TRAMP_STACK_SIZE: usize = 4096;

#[unsafe(link_section = ".entry.data")]
pub static PERCPU: Global<[PerCpu; MAX]> = Global::new(
    [const {
        PerCpu {
            ctx_end: 0,
            kstack_top: 0,
            scratch: 0,
            id: 0,
            kernel_cr3: 0,
            user_cr3: 0,
            tramp_top: 0,
            exit_cr3: 0,
            mitigate: 0,
            spec_kernel: 0,
            spec_user: 0,
        }
    }; MAX],
);
#[unsafe(link_section = ".entry.data")]
static TSS: Global<[Tss; MAX]> = Global::new(
    [const {
        Tss {
            reserved0: 0,
            rsp: [0; 3],
            reserved1: 0,
            ist: [0; 7],
            reserved2: 0,
            reserved3: 0,
            iomap_base: 104,
        }
    }; MAX],
);
#[unsafe(link_section = ".entry.data")]
static GDT: Global<[[u64; 7]; MAX]> = Global::new(
    [[
        0,
        0x00af_9a00_0000_ffff,
        0x00cf_9200_0000_ffff,
        0x00cf_f200_0000_ffff,
        0x00af_fa00_0000_ffff,
        0,
        0,
    ]; MAX],
);

#[repr(C, align(16))]
struct Stack<const N: usize>([u8; N]);
#[unsafe(link_section = ".entry.data")]
static FAULT_STACKS: Global<[Stack<FAULT_STACK_SIZE>; MAX]> =
    Global::new([const { Stack([0; FAULT_STACK_SIZE]) }; MAX]);
static KERNEL_STACKS: Global<[Stack<KSTACK_SIZE>; MAX]> = Global::new([const { Stack([0; KSTACK_SIZE]) }; MAX]);
#[unsafe(link_section = ".entry.data")]
static TRAMP_STACKS: Global<[Stack<TRAMP_STACK_SIZE>; MAX]> =
    Global::new([const { Stack([0; TRAMP_STACK_SIZE]) }; MAX]);

#[repr(C, packed)]
struct Pointer {
    limit: u16,
    base: u64,
}

unsafe extern "C" {
    static boot_stack_top: u8;
    fn x86_64_syscall_entry();
}

pub fn id() -> usize {
    let v: usize;
    unsafe { asm!("mov {}, gs:[24]", out(reg) v, options(nostack, readonly, preserves_flags)) };
    v
}

pub fn this() -> &'static mut PerCpu {
    &mut PERCPU.get()[id()]
}

pub fn tss() -> &'static mut Tss {
    &mut TSS.get()[id()]
}

pub fn gdt_base(cpu: usize) -> u64 {
    GDT.get()[cpu].as_ptr() as u64
}

pub fn kernel_stack_top() -> usize {
    this().kstack_top
}

pub fn ap_stack_top(cpu: usize) -> usize {
    KERNEL_STACKS.as_ptr() as usize + (cpu + 1) * KSTACK_SIZE
}

pub fn early(cpu: usize) {
    let p = &mut PERCPU.get()[cpu];
    p.id = cpu;
    p.kstack_top = if cpu == 0 {
        &raw const boot_stack_top as usize
    } else {
        ap_stack_top(cpu)
    };
    wrmsr(MSR_GS_BASE, p as *mut PerCpu as u64);
    wrmsr(MSR_KERNEL_GS_BASE, 0);
}

pub fn init() {
    let cpu = id();
    let tss = &mut TSS.get()[cpu] as *mut Tss as u64;
    let limit = (core::mem::size_of::<Tss>() - 1) as u64;
    let gdt = &mut GDT.get()[cpu];
    gdt[5] = (limit & 0xffff)
        | (tss & 0xff_ffff) << 16
        | 0x89 << 40
        | ((limit >> 16) & 0xf) << 48
        | ((tss >> 24) & 0xff) << 56;
    gdt[6] = tss >> 32;
    TSS.get()[cpu].ist[0] = (FAULT_STACKS.as_ptr() as usize + (cpu + 1) * FAULT_STACK_SIZE) as u64;
    let tramp = TRAMP_STACKS.as_ptr() as usize + (cpu + 1) * TRAMP_STACK_SIZE;
    PERCPU.get()[cpu].tramp_top = tramp;
    if super::mmu::kpti() {
        TSS.get()[cpu].rsp[0] = tramp as u64;
    }
    let ptr = Pointer {
        limit: (core::mem::size_of::<[u64; 7]>() - 1) as u16,
        base: gdt.as_ptr() as u64,
    };
    unsafe {
        asm!(
            "lgdt [{ptr}]",
            "push {cs}",
            "lea {tmp}, [rip + 2f]",
            "push {tmp}",
            "retfq",
            "2:",
            "mov ds, {ds:e}",
            "mov es, {ds:e}",
            "mov ss, {ds:e}",
            "ltr {tss:x}",
            ptr = in(reg) &ptr,
            cs = in(reg) KERNEL_CS as u64,
            ds = in(reg) KERNEL_DS as u32,
            tss = in(reg) TSS_SEL,
            tmp = out(reg) _,
        );
    }
    wrmsr(MSR_STAR, (0x10u64 << 48) | ((KERNEL_CS as u64) << 32));
    wrmsr(MSR_LSTAR, x86_64_syscall_entry as *const () as u64);
    wrmsr(MSR_SFMASK, 0x4_7700);
    wrmsr(MSR_PAT, PAT_WRITE_COMBINE_AT_PWT);
    let f7 = cpuid(7, 0);
    let mut cr4: usize;
    unsafe { asm!("mov {}, cr4", out(reg) cr4, options(nostack, nomem)) };
    if f7.ebx & (1 << 7) != 0 {
        cr4 |= 1 << 20;
    }
    if f7.ebx & (1 << 20) != 0 {
        cr4 |= 1 << 21;
    }
    if f7.ecx & CPUID_UMIP != 0 {
        cr4 |= CR4_UMIP;
    }
    cr4 &= !CR4_PCE;
    unsafe { asm!("mov cr4, {}", in(reg) cr4, options(nostack)) };
    super::spec::init_local();
    let_hardware_choose_frequency();
}

fn frequency_features() -> u32 {
    match cpuid(0, 0).eax >= POWER_LEAF {
        true => cpuid(POWER_LEAF, 0).eax,
        false => 0,
    }
}

pub fn chooses_frequency() -> bool {
    frequency_features() & HAS_FREQUENCY_CONTROL != 0
}

fn let_hardware_choose_frequency() {
    if !chooses_frequency() {
        return;
    }
    wrmsr(MSR_FREQUENCY_ENABLE, 1);
    let limits = rdmsr(MSR_FREQUENCY_LIMITS);
    let (highest, lowest) = (limits & 0xff, limits >> 24 & 0xff);
    let preference = match frequency_features() & HAS_FREQUENCY_PREFERENCE {
        0 => 0,
        _ => PREFER_BALANCE,
    };
    wrmsr(MSR_FREQUENCY_REQUEST, preference | highest << 8 | lowest);
}

pub fn features() -> (bool, bool) {
    let mut cr4: usize;
    unsafe { asm!("mov {}, cr4", out(reg) cr4, options(nostack, nomem)) };
    (cr4 & (1 << 20) != 0, cr4 & (1 << 21) != 0)
}
