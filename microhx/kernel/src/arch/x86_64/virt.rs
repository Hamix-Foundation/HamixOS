use core::arch::{asm, global_asm};

use microhx_abi::object::vcpu;

use super::cpu::{self, KERNEL_CS, KERNEL_DS, TSS_SEL, rdmsr, wrmsr};
use crate::boot::BootParams;
use crate::mem::ptable::{Format, Perm};
use crate::mem::{PAGE_SIZE, phys_ptr, virt_to_phys};
use crate::smp::MAX_CPUS;
use crate::sync::Global;
use crate::virt::Exit;

const MSR_FEATURE_CONTROL: u32 = 0x3a;
const MSR_SYSENTER_CS: u32 = 0x174;
const MSR_SYSENTER_ESP: u32 = 0x175;
const MSR_SYSENTER_EIP: u32 = 0x176;
const MSR_VMX_BASIC: u32 = 0x480;
const MSR_VMX_PIN: u32 = 0x481;
const MSR_VMX_PROC: u32 = 0x482;
const MSR_VMX_EXIT: u32 = 0x483;
const MSR_VMX_ENTRY: u32 = 0x484;
const MSR_VMX_CR0_FIXED0: u32 = 0x486;
const MSR_VMX_CR0_FIXED1: u32 = 0x487;
const MSR_VMX_CR4_FIXED0: u32 = 0x488;
const MSR_VMX_CR4_FIXED1: u32 = 0x489;
const MSR_VMX_PROC2: u32 = 0x48b;
const MSR_VMX_EPT_CAP: u32 = 0x48c;
const MSR_VMX_TRUE_PIN: u32 = 0x48d;

const GUEST_ES_SEL: u64 = 0x800;
const GUEST_TR_SEL: u64 = 0x80e;
const HOST_ES_SEL: u64 = 0xc00;
const HOST_CS_SEL: u64 = 0xc02;
const HOST_SS_SEL: u64 = 0xc04;
const HOST_DS_SEL: u64 = 0xc06;
const HOST_FS_SEL: u64 = 0xc08;
const HOST_GS_SEL: u64 = 0xc0a;
const HOST_TR_SEL: u64 = 0xc0c;
const EPT_POINTER: u64 = 0x201a;
const GUEST_PHYSICAL_ADDRESS: u64 = 0x2400;
const VMCS_LINK: u64 = 0x2800;
const GUEST_DEBUGCTL: u64 = 0x2802;
const PIN_CONTROLS: u64 = 0x4000;
const PROC_CONTROLS: u64 = 0x4002;
const EXCEPTION_BITMAP: u64 = 0x4004;
const EXIT_CONTROLS: u64 = 0x400c;
const ENTRY_CONTROLS: u64 = 0x4012;
const PROC2_CONTROLS: u64 = 0x401e;
const INSTRUCTION_ERROR: u64 = 0x4400;
const EXIT_REASON: u64 = 0x4402;
const EXIT_INSTRUCTION_LENGTH: u64 = 0x440c;
const GUEST_ES_LIMIT: u64 = 0x4800;
const GUEST_LDTR_LIMIT: u64 = 0x480c;
const GUEST_TR_LIMIT: u64 = 0x480e;
const GUEST_GDTR_LIMIT: u64 = 0x4810;
const GUEST_IDTR_LIMIT: u64 = 0x4812;
const GUEST_ES_AR: u64 = 0x4814;
const GUEST_LDTR_AR: u64 = 0x4820;
const GUEST_TR_AR: u64 = 0x4822;
const HOST_SYSENTER_CS: u64 = 0x4c00;
const CR0_MASK: u64 = 0x6000;
const CR4_MASK: u64 = 0x6002;
const CR0_SHADOW: u64 = 0x6004;
const CR4_SHADOW: u64 = 0x6006;
const EXIT_QUALIFICATION: u64 = 0x6400;
const GUEST_CR0: u64 = 0x6800;
const GUEST_CR3: u64 = 0x6802;
const GUEST_CR4: u64 = 0x6804;
const GUEST_ES_BASE: u64 = 0x6806;
const GUEST_DR7: u64 = 0x681a;
const GUEST_RSP: u64 = 0x681c;
const GUEST_RIP: u64 = 0x681e;
const GUEST_RFLAGS: u64 = 0x6820;
const HOST_CR0: u64 = 0x6c00;
const HOST_CR3: u64 = 0x6c02;
const HOST_CR4: u64 = 0x6c04;
const HOST_FS_BASE: u64 = 0x6c06;
const HOST_GS_BASE: u64 = 0x6c08;
const HOST_TR_BASE: u64 = 0x6c0a;
const HOST_GDTR_BASE: u64 = 0x6c0c;
const HOST_IDTR_BASE: u64 = 0x6c0e;
const HOST_SYSENTER_ESP: u64 = 0x6c10;
const HOST_SYSENTER_EIP: u64 = 0x6c12;
const HOST_RIP: u64 = 0x6c16;

const PIN_EXTERNAL_INTERRUPT: u32 = 1;
const PROC_HLT: u32 = 1 << 7;
const PROC_IO: u32 = 1 << 24;
const PROC_SECONDARY: u32 = 1 << 31;
const PROC2_EPT: u32 = 1 << 1;
const PROC2_UNRESTRICTED: u32 = 1 << 7;
const EXIT_HOST_64: u32 = 1 << 9;

const CR0_PE: u64 = 1;
const CR0_TS: u64 = 1 << 3;
const CR0_ET: u64 = 1 << 4;
const CR0_PG: u64 = 1 << 31;
const CR4_VMXE: u64 = 1 << 13;

const REASON_EXTERNAL_INTERRUPT: u64 = 1;
const REASON_VMCALL: u64 = 18;
const REASON_EPT_VIOLATION: u64 = 48;
const ENTRY_FAILED: u64 = 1 << 31;

const EPT_READ: u64 = 1;
const EPT_WRITE: u64 = 2;
const EPT_EXEC: u64 = 4;
const EPT_WB: u64 = 6 << 3;
const EPT_UC: u64 = 0;
const ADDR: u64 = 0x000f_ffff_ffff_f000;

#[repr(C)]
pub struct State {
    gpr: [u64; 16],
    rip: u64,
    rsp: u64,
    rflags: u64,
    ready: bool,
}

struct Vmx {
    revision: u32,
    pin: u32,
    proc: u32,
    proc2: u32,
    exit: u32,
    entry: u32,
    cr0: u64,
    cr4: u64,
    single: bool,
    on: [bool; MAX_CPUS],
}

static VMX: Global<Vmx> = Global::new(Vmx {
    revision: 0,
    pin: 0,
    proc: 0,
    proc2: 0,
    exit: 0,
    entry: 0,
    cr0: 0,
    cr4: 0,
    single: false,
    on: [false; MAX_CPUS],
});

#[repr(C, align(4096))]
struct Region([u8; PAGE_SIZE]);

static REGIONS: Global<[Region; MAX_CPUS]> = Global::new([const { Region([0; PAGE_SIZE]) }; MAX_CPUS]);

global_asm!(
    ".pushsection .text.vmx, \"ax\"",
    ".global x86_vmx_run",
    "x86_vmx_run:",
    "push rbp",
    "push rbx",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "push rdi",
    "mov rax, 0x6c14",
    "vmwrite rax, rsp",
    "mov rax, [rdi]",
    "mov rcx, [rdi + 8]",
    "mov rdx, [rdi + 16]",
    "mov rbx, [rdi + 24]",
    "mov rbp, [rdi + 40]",
    "mov rsi, [rdi + 48]",
    "mov r8, [rdi + 64]",
    "mov r9, [rdi + 72]",
    "mov r10, [rdi + 80]",
    "mov r11, [rdi + 88]",
    "mov r12, [rdi + 96]",
    "mov r13, [rdi + 104]",
    "mov r14, [rdi + 112]",
    "mov r15, [rdi + 120]",
    "mov rdi, [rdi + 56]",
    "vmlaunch",
    "pop rdi",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop rbx",
    "pop rbp",
    "mov eax, 1",
    "ret",
    ".global x86_vmx_exit",
    "x86_vmx_exit:",
    "push rdi",
    "mov rdi, [rsp + 8]",
    "mov [rdi], rax",
    "mov [rdi + 8], rcx",
    "mov [rdi + 16], rdx",
    "mov [rdi + 24], rbx",
    "mov [rdi + 40], rbp",
    "mov [rdi + 48], rsi",
    "mov [rdi + 64], r8",
    "mov [rdi + 72], r9",
    "mov [rdi + 80], r10",
    "mov [rdi + 88], r11",
    "mov [rdi + 96], r12",
    "mov [rdi + 104], r13",
    "mov [rdi + 112], r14",
    "mov [rdi + 120], r15",
    "pop rax",
    "mov [rdi + 56], rax",
    "pop rdi",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop rbx",
    "pop rbp",
    "xor eax, eax",
    "ret",
    ".popsection",
);

unsafe extern "C" {
    fn x86_vmx_run(gpr: *mut u64) -> u64;
    fn x86_vmx_exit();
}

pub struct Stage2;

impl Format for Stage2 {
    fn table(&self, pa: usize, _level: usize) -> u64 {
        pa as u64 | EPT_READ | EPT_WRITE | EPT_EXEC
    }

    fn leaf(&self, pa: usize, perm: Perm) -> u64 {
        pa as u64
            | EPT_READ
            | if perm.write { EPT_WRITE } else { 0 }
            | if perm.exec { EPT_EXEC } else { 0 }
            | if perm.device { EPT_UC } else { EPT_WB }
    }

    fn valid(&self, e: u64) -> bool {
        e & (EPT_READ | EPT_WRITE | EPT_EXEC) != 0
    }

    fn entry_pa(&self, e: u64) -> usize {
        (e & ADDR) as usize
    }
}

fn adjust(msr: u32, want: u32) -> Option<u32> {
    let caps = rdmsr(msr);
    let v = (want | caps as u32) & (caps >> 32) as u32;
    (v & want == want).then_some(v)
}

fn vmwrite(field: u64, value: u64) {
    unsafe { asm!("vmwrite {}, {}", in(reg) field, in(reg) value, options(nostack)) };
}

fn vmread(field: u64) -> u64 {
    let v: u64;
    unsafe { asm!("vmread {}, {}", out(reg) v, in(reg) field, options(nostack)) };
    v
}

fn vmclear(pa: usize) {
    let p = pa as u64;
    unsafe { asm!("vmclear qword ptr [{}]", in(reg) &p, options(nostack)) };
}

fn vmptrld(pa: usize) {
    let p = pa as u64;
    unsafe { asm!("vmptrld qword ptr [{}]", in(reg) &p, options(nostack)) };
}

fn cr0() -> u64 {
    let v: u64;
    unsafe { asm!("mov {}, cr0", out(reg) v, options(nostack, nomem)) };
    v
}

fn cr3() -> u64 {
    let v: u64;
    unsafe { asm!("mov {}, cr3", out(reg) v, options(nostack, nomem)) };
    v
}

fn cr4() -> u64 {
    let v: u64;
    unsafe { asm!("mov {}, cr4", out(reg) v, options(nostack, nomem)) };
    v
}

pub fn probe(_params: &BootParams) -> Option<&'static str> {
    if cpu::cpuid(1, 0).ecx & (1 << 5) == 0 {
        return None;
    }
    let fc = rdmsr(MSR_FEATURE_CONTROL);
    if fc & 1 == 0 {
        wrmsr(MSR_FEATURE_CONTROL, fc | 1 | 1 << 2);
    } else if fc & (1 << 2) == 0 {
        return None;
    }
    let basic = rdmsr(MSR_VMX_BASIC);
    let true_msrs = basic & (1 << 55) != 0;
    let msr = |plain: u32| {
        if true_msrs {
            plain - MSR_VMX_PIN + MSR_VMX_TRUE_PIN
        } else {
            plain
        }
    };
    let ept = rdmsr(MSR_VMX_EPT_CAP);
    if ept & (1 << 6) == 0 || ept & (1 << 14) == 0 || ept & (1 << 20) == 0 {
        return None;
    }
    let v = VMX.get();
    v.revision = basic as u32 & 0x7fff_ffff;
    v.pin = adjust(msr(MSR_VMX_PIN), PIN_EXTERNAL_INTERRUPT)?;
    v.proc = adjust(msr(MSR_VMX_PROC), PROC_HLT | PROC_IO | PROC_SECONDARY)? & !(1 << 28);
    v.proc2 = adjust(MSR_VMX_PROC2, PROC2_EPT | PROC2_UNRESTRICTED)?;
    v.exit = adjust(msr(MSR_VMX_EXIT), EXIT_HOST_64)? & !(1 << 15);
    v.entry = adjust(msr(MSR_VMX_ENTRY), 0)? & !(1 << 9);
    let fixed0 = rdmsr(MSR_VMX_CR0_FIXED0) & !(CR0_PE | CR0_PG);
    v.cr0 = (fixed0 | CR0_PE | CR0_ET | CR0_TS) & rdmsr(MSR_VMX_CR0_FIXED1);
    v.cr4 = rdmsr(MSR_VMX_CR4_FIXED0) & rdmsr(MSR_VMX_CR4_FIXED1);
    v.single = ept & (1 << 25) != 0;
    if !enable() {
        return None;
    }
    Some("intel vmx, unrestricted 32-bit guests, ept")
}

fn enable() -> bool {
    let me = crate::smp::cpu_id();
    let v = VMX.get();
    if v.on[me] {
        return true;
    }
    let region = &mut REGIONS.get()[me];
    region.0[..4].copy_from_slice(&v.revision.to_le_bytes());
    let pa = virt_to_phys(region as *mut Region as usize) as u64;
    let fixed0 = rdmsr(MSR_VMX_CR0_FIXED0);
    let c0 = cr0();
    if c0 & fixed0 != fixed0 {
        return false;
    }
    let c4 = cr4() | CR4_VMXE;
    unsafe { asm!("mov cr4, {}", in(reg) c4, options(nostack)) };
    let ok: u8;
    unsafe { asm!("vmxon qword ptr [{}]", "setna {}", in(reg) &pa, out(reg_byte) ok, options(nostack)) };
    v.on[me] = ok == 0;
    v.on[me]
}

pub fn vmids() -> usize {
    crate::virt::MAX_SPACES
}

pub fn space_root(pa: usize) -> usize {
    pa + PAGE_SIZE
}

pub fn init_space(pa: usize) {
    let pml4 = crate::mem::ptable::table(pa);
    pml4.fill(0);
    pml4[0] = Stage2.table(pa + PAGE_SIZE, 0);
}

pub fn init_state(s: &mut State, _pa: usize) {
    s.gpr = [0; 16];
    s.rip = 0;
    s.rsp = 0;
    s.rflags = 2;
    s.ready = false;
}

pub fn reg(s: &State, i: usize) -> Option<u64> {
    match i {
        4 => Some(s.rsp),
        0..16 => Some(s.gpr[i]),
        vcpu::REG_PC => Some(s.rip),
        vcpu::REG_FLAGS => Some(s.rflags),
        _ => None,
    }
}

pub fn set_reg(s: &mut State, i: usize, v: u64) -> bool {
    match i {
        4 => s.rsp = v,
        0..16 => s.gpr[i] = v,
        vcpu::REG_PC => s.rip = v,
        vcpu::REG_FLAGS => s.rflags = (v & 0x3f_7fd7) | 2,
        _ => return false,
    }
    true
}

fn setup_guest() {
    let v = VMX.get();
    vmwrite(PIN_CONTROLS, v.pin as u64);
    vmwrite(PROC_CONTROLS, v.proc as u64);
    vmwrite(PROC2_CONTROLS, v.proc2 as u64);
    vmwrite(EXIT_CONTROLS, v.exit as u64);
    vmwrite(ENTRY_CONTROLS, v.entry as u64);
    vmwrite(EXCEPTION_BITMAP, 1 << 7);
    vmwrite(CR0_MASK, !0);
    vmwrite(CR4_MASK, !0);
    vmwrite(CR0_SHADOW, CR0_PE | CR0_ET);
    vmwrite(CR4_SHADOW, 0);
    vmwrite(GUEST_CR0, v.cr0);
    vmwrite(GUEST_CR3, 0);
    vmwrite(GUEST_CR4, v.cr4);
    vmwrite(GUEST_DR7, 0x400);
    vmwrite(GUEST_DEBUGCTL, 0);
    vmwrite(VMCS_LINK, !0);
    for seg in 0..6u64 {
        let code = seg == 1;
        vmwrite(GUEST_ES_SEL + 2 * seg, if code { 0x08 } else { 0x10 });
        vmwrite(GUEST_ES_BASE + 2 * seg, 0);
        vmwrite(GUEST_ES_LIMIT + 2 * seg, 0xffff_ffff);
        vmwrite(GUEST_ES_AR + 2 * seg, if code { 0xc09b } else { 0xc093 });
    }
    vmwrite(GUEST_ES_SEL + 12, 0);
    vmwrite(GUEST_ES_BASE + 12, 0);
    vmwrite(GUEST_LDTR_LIMIT, 0);
    vmwrite(GUEST_LDTR_AR, 1 << 16);
    vmwrite(GUEST_TR_SEL, 0);
    vmwrite(GUEST_ES_BASE + 14, 0);
    vmwrite(GUEST_TR_LIMIT, 0xff);
    vmwrite(GUEST_TR_AR, 0x8b);
    vmwrite(GUEST_ES_BASE + 16, 0);
    vmwrite(GUEST_ES_BASE + 18, 0);
    vmwrite(GUEST_GDTR_LIMIT, 0xffff);
    vmwrite(GUEST_IDTR_LIMIT, 0xffff);
}

fn setup_host() {
    let me = crate::smp::cpu_id();
    vmwrite(HOST_CR0, cr0());
    vmwrite(HOST_CR3, cr3());
    vmwrite(HOST_CR4, cr4());
    vmwrite(HOST_ES_SEL, KERNEL_DS as u64);
    vmwrite(HOST_CS_SEL, KERNEL_CS as u64);
    vmwrite(HOST_SS_SEL, KERNEL_DS as u64);
    vmwrite(HOST_DS_SEL, KERNEL_DS as u64);
    vmwrite(HOST_FS_SEL, 0);
    vmwrite(HOST_GS_SEL, 0);
    vmwrite(HOST_TR_SEL, TSS_SEL as u64);
    vmwrite(HOST_FS_BASE, rdmsr(cpu::MSR_FS_BASE));
    vmwrite(HOST_GS_BASE, rdmsr(cpu::MSR_GS_BASE));
    vmwrite(HOST_TR_BASE, cpu::tss() as *mut cpu::Tss as u64);
    vmwrite(HOST_GDTR_BASE, cpu::gdt_base(me));
    vmwrite(HOST_IDTR_BASE, super::trap::idt_base());
    vmwrite(HOST_SYSENTER_CS, rdmsr(MSR_SYSENTER_CS));
    vmwrite(HOST_SYSENTER_ESP, rdmsr(MSR_SYSENTER_ESP));
    vmwrite(HOST_SYSENTER_EIP, rdmsr(MSR_SYSENTER_EIP));
    vmwrite(HOST_RIP, x86_vmx_exit as *const () as u64);
}

fn invept(eptp: u64, single: bool) {
    let desc = [eptp, 0u64];
    let kind: u64 = if single { 1 } else { 2 };
    unsafe { asm!("invept {}, xmmword ptr [{}]", in(reg) kind, in(reg) &desc, options(nostack)) };
}

fn segments() -> (u16, u16) {
    let (ds, es): (u16, u16);
    unsafe { asm!("mov {0:x}, ds", "mov {1:x}, es", out(reg) ds, out(reg) es, options(nostack, nomem)) };
    (ds, es)
}

fn restore_segments((ds, es): (u16, u16)) {
    unsafe { asm!("mov ds, {0:x}", "mov es, {1:x}", in(reg) ds, in(reg) es, options(nostack)) };
}

pub fn run(s: &mut State, pa: usize, root: usize, _vmid: usize, fresh: bool) -> Exit {
    let unhandled = |a: u64, pc: u64| Exit {
        reason: vcpu::EXIT_UNHANDLED,
        a: a as usize,
        b: 0,
        c: pc as usize,
    };
    if !enable() {
        return unhandled(!0, s.rip);
    }
    let v = VMX.get();
    if !s.ready {
        unsafe { phys_ptr::<u32>(pa).write(v.revision) };
        vmclear(pa);
        vmptrld(pa);
        setup_guest();
        s.ready = true;
    } else {
        vmptrld(pa);
    }
    setup_host();
    let eptp = (root - PAGE_SIZE) as u64 | 3 << 3 | 6;
    vmwrite(EPT_POINTER, eptp);
    if fresh {
        invept(eptp, v.single);
    }
    vmwrite(GUEST_RIP, s.rip);
    vmwrite(GUEST_RSP, s.rsp);
    vmwrite(GUEST_RFLAGS, s.rflags);
    let saved = segments();
    let failed = unsafe { x86_vmx_run(s.gpr.as_mut_ptr()) } != 0;
    restore_segments(saved);
    if failed {
        let e = vmread(INSTRUCTION_ERROR);
        vmclear(pa);
        s.ready = false;
        return unhandled(1 << 32 | e, s.rip);
    }
    let reason = vmread(EXIT_REASON);
    let qual = vmread(EXIT_QUALIFICATION);
    let gpa = vmread(GUEST_PHYSICAL_ADDRESS);
    let len = vmread(EXIT_INSTRUCTION_LENGTH);
    s.rip = vmread(GUEST_RIP);
    s.rsp = vmread(GUEST_RSP);
    s.rflags = vmread(GUEST_RFLAGS);
    vmclear(pa);
    let pc = s.rip as usize;
    if reason & ENTRY_FAILED != 0 {
        s.ready = false;
        return unhandled(reason, s.rip);
    }
    match reason & 0xffff {
        REASON_EXTERNAL_INTERRUPT => Exit {
            reason: vcpu::EXIT_INTERRUPT,
            a: 0,
            b: 0,
            c: pc,
        },
        REASON_VMCALL => {
            s.rip += len;
            Exit {
                reason: vcpu::EXIT_HYPERCALL,
                a: s.gpr[0] as usize,
                b: s.gpr[3] as usize,
                c: pc,
            }
        }
        REASON_EPT_VIOLATION => Exit {
            reason: vcpu::EXIT_GUEST_FAULT,
            a: gpa as usize,
            b: match qual {
                q if q & 4 != 0 => vcpu::FAULT_EXEC,
                q if q & 2 != 0 => vcpu::FAULT_WRITE,
                _ => vcpu::FAULT_READ,
            },
            c: pc,
        },
        r => unhandled(r, s.rip),
    }
}
