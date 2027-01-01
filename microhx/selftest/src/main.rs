#![no_std]
#![no_main]

use core::sync::atomic::{AtomicUsize, Ordering};

use microhx_sys::abi::bootinfo::*;
use microhx_sys::abi::object::{CLUSTER_CPUS, MAX_SLOT_RANGE, fault, vm};
use microhx_sys::abi::{BootInfo, CPtr, CapKind, Error, MessageInfo, ObjectType, Rights, Syscall};
use microhx_sys::invoke::*;
use microhx_sys::{Msg, println};

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".section .text._start",
    ".global _start",
    "_start:",
    "xor ebp, ebp",
    "call rust_start",
    "ud2"
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".section .text._start",
    ".global _start",
    "_start:",
    "mov x29, xzr",
    "bl rust_start",
    "brk #0"
);

#[cfg(target_arch = "riscv64")]
core::arch::global_asm!(
    ".section .text._start",
    ".global _start",
    "_start:",
    "mv fp, zero",
    "call rust_start",
    "unimp"
);

static TOP_PRIORITY: AtomicUsize = AtomicUsize::new(255);

fn top() -> usize {
    TOP_PRIORITY.load(Ordering::Relaxed)
}

fn level(nominal: usize) -> usize {
    nominal.min(255) * top() / 255
}

unsafe extern "C" {
    static __image_end: u8;
}

const IMAGE_BASE: usize = 0x40_0000;
const STACK_SIZE: usize = 16384;
const THREAD_IPC_BASE: usize = 0x2000_0000;
const UNMAPPED: usize = 0x10;

#[repr(C, align(4096))]
struct Stack([u8; STACK_SIZE]);

const STACKS_LEN: usize = 96;
static mut STACKS: [Stack; STACKS_LEN] = [const { Stack([0; STACK_SIZE]) }; STACKS_LEN];

struct Env {
    bi: &'static BootInfo,
    next: CPtr,
    ut: CPtr,
    threads: usize,
}

impl Env {
    fn slot(&mut self) -> CPtr {
        assert!(self.next < self.bi.empty.end, "out of slots");
        self.next += 1;
        self.next - 1
    }

    fn release(&mut self, mark: CPtr) {
        for slot in (mark..self.next).rev() {
            cnode_delete(SLOT_CNODE, slot, 64).unwrap_or_else(|e| panic!("release slot {slot}: {e:?}"));
        }
        self.next = mark;
    }

    fn retype(&mut self, ty: ObjectType, bits: usize) -> Result<CPtr, Error> {
        let s = self.slot();
        untyped_retype(self.ut, ty, bits, SLOT_CNODE, 0, 0, s, 1)?;
        Ok(s)
    }

    fn map_new_page(&mut self, va: usize) -> CPtr {
        let frame = self.retype(ObjectType::SmallFrame, 0).expect("frame");
        self.map_frame(frame, va);
        frame
    }

    fn map_frame(&mut self, frame: CPtr, va: usize) {
        self.map_frame_in(SLOT_VSPACE, frame, va, 0);
    }

    fn map_frame_in(&mut self, vspace: CPtr, frame: CPtr, va: usize, attrs: usize) {
        loop {
            match frame_map(frame, vspace, va, Rights::RW, attrs) {
                Ok(()) => return,
                Err(Error::FailedLookup) => {
                    let pt = self.retype(ObjectType::PageTable, 0).expect("page table");
                    page_table_map(pt, vspace, va).expect("page table map");
                }
                Err(e) => panic!("frame_map {va:#x}: {e:?}"),
            }
        }
    }

    fn new_vspace(&mut self, with_image: bool) -> CPtr {
        let vs = self.retype(ObjectType::VSpace, 0).expect("vspace");
        asid_pool_assign(SLOT_ASID_POOL, vs).expect("vspace asid");
        if with_image {
            let end = (&raw const __image_end) as usize;
            assert!(
                (end - IMAGE_BASE).div_ceil(4096) <= self.bi.user_image_frames.len(),
                "image is larger than its frames"
            );
            let stacks = (&raw const STACKS) as usize;
            self.share_image(vs, IMAGE_BASE, stacks);
            self.share_image(vs, stacks + STACKS_LEN * STACK_SIZE, end);
        }
        vs
    }

    fn share_image(&mut self, vs: CPtr, lo: usize, hi: usize) {
        for va in (lo & !4095..hi).step_by(4096) {
            let copy = self.slot();
            cnode_copy(
                SLOT_CNODE,
                copy,
                64,
                SLOT_CNODE,
                self.bi.user_image_frames.start + (va - IMAGE_BASE) / 4096,
                64,
                Rights::RW,
            )
            .expect("copy image frame");
            self.map_frame_in(vs, copy, va, vm::ATTR_EXECUTE);
        }
    }

    fn cluster_of(&self, cpu: usize) -> usize {
        if self.bi.clusters < 2 {
            0
        } else {
            self.bi.cpu_cluster[cpu] as usize
        }
    }

    fn cpus(&self) -> usize {
        (0..self.bi.num_nodes).take_while(|&c| self.cluster_of(c) == 0).count()
    }

    fn untyped_in(&self, cluster: usize) -> Option<CPtr> {
        let list = &self.bi.untyped_list[..self.bi.untyped.len()];
        list.iter()
            .enumerate()
            .filter(|(_, u)| u.is_device == 0 && (self.bi.clusters < 2 || u.cluster as usize == cluster))
            .max_by_key(|(_, u)| u.size_bits)
            .map(|(i, _)| self.bi.untyped.start + i)
    }

    fn in_cluster<R>(&mut self, cluster: usize, f: impl FnOnce(&mut Env) -> R) -> R {
        let saved = self.ut;
        self.ut = self.untyped_in(cluster).expect("no untyped memory in the cluster");
        let r = f(self);
        self.ut = saved;
        r
    }

    fn control(&self, cpu: usize) -> CPtr {
        self.bi.sched_control.start + cpu
    }

    fn thread(&mut self, prio: usize, fault_ep: CPtr) -> (CPtr, usize) {
        let t = self.thread_on(prio, fault_ep, 0);
        (t.tcb, t.stack)
    }

    fn thread_on(&mut self, prio: usize, fault_ep: CPtr, cpu: usize) -> Thread {
        self.thread_in(prio, fault_ep, cpu, SLOT_VSPACE)
    }

    fn thread_in(&mut self, prio: usize, fault_ep: CPtr, cpu: usize, vspace: CPtr) -> Thread {
        let prio = level(prio);
        let i = self.threads;
        assert!(i < STACKS_LEN, "out of thread stacks");
        self.threads += 1;
        let tcb = self.retype(ObjectType::Tcb, 0).expect("tcb");
        if vspace != SLOT_VSPACE {
            let stack = unsafe { (&raw const STACKS[i]) as usize };
            self.share_image(vspace, stack, stack + STACK_SIZE);
        }
        let ipc_va = THREAD_IPC_BASE + i * 0x1000;
        let frame = self.retype(ObjectType::SmallFrame, 0).expect("frame");
        self.map_frame_in(vspace, frame, ipc_va, 0);
        tcb_configure(tcb, fault_ep, SLOT_CNODE, vspace, ipc_va, frame).expect("tcb configure");
        let sc = self.retype(ObjectType::SchedContext, 0).expect("sched context");
        sched_control_configure(self.control(cpu), sc, SLICE_US, SLICE_US, 0, 0).expect("sched control");
        tcb_set_sched_params(tcb, prio, prio, sc).expect("tcb sched params");
        Thread {
            tcb,
            sc,
            stack: unsafe { (&raw mut STACKS[i]) as usize + STACK_SIZE },
        }
    }

    fn start(tcb: CPtr, entry: extern "C" fn(usize) -> !, stack: usize, arg: usize) {
        tcb_write_registers(tcb, true, &[entry as *const () as usize, stack, arg]).expect("tcb write registers");
    }

    fn spawn(&mut self, entry: extern "C" fn(usize) -> !, arg: usize, prio: usize, fault_ep: CPtr) -> CPtr {
        let (tcb, stack) = self.thread(prio, fault_ep);
        Self::start(tcb, entry, stack, arg);
        tcb
    }

    fn spawn_on(
        &mut self,
        entry: extern "C" fn(usize) -> !,
        arg: usize,
        prio: usize,
        fault_ep: CPtr,
        cpu: usize,
    ) -> Thread {
        let t = self.thread_on(prio, fault_ep, cpu);
        Self::start(t.tcb, entry, t.stack, arg);
        t
    }
}

struct Thread {
    tcb: CPtr,
    sc: CPtr,
    stack: usize,
}

const SLICE_US: usize = 20_000;

macro_rules! check {
    ($cond:expr, $($arg:tt)*) => {
        if !$cond {
            println!("  check failed: {}", format_args!($($arg)*));
            $crate::fail();
        }
    };
}

mod boundary;
mod console;
mod handoff;
mod hold;
mod pager;
mod pci;
mod redirect;
mod timers;
mod vcpu;

fn fail() -> ! {
    println!("MICROHX-SELFTEST: FAIL");
    microhx_sys::debug_halt()
}

#[unsafe(no_mangle)]
extern "C" fn rust_start(bi: &'static BootInfo) -> ! {
    microhx_sys::set_ipc_buffer(bi.ipc_buffer);
    microhx_sys::debug::set_control(bi.debug_control);
    println!("selftest: hello from user space");
    check!(bi.magic == BOOTINFO_MAGIC, "boot info magic {:#x}", bi.magic);
    check!(
        microhx_sys::abi::compatible(bi.abi_version),
        "kernel abi {}.{} cannot run a root task built for {}.{}",
        bi.abi_version >> 16,
        bi.abi_version & 0xffff,
        microhx_sys::abi::VERSION_MAJOR,
        microhx_sys::abi::VERSION_MINOR
    );
    check!(
        (15..=255).contains(&bi.max_priority),
        "boot info max priority {}",
        bi.max_priority
    );
    TOP_PRIORITY.store(bi.max_priority, Ordering::Relaxed);
    println!(
        "selftest: priorities 0..={}, root CNode 2^{} slots, {} domain(s)",
        bi.max_priority, bi.cnode_bits, bi.domains
    );
    let untypeds = &bi.untyped_list[..bi.untyped.len()];
    let total: usize = untypeds
        .iter()
        .filter(|u| u.is_device == 0)
        .map(|u| 1usize << u.size_bits)
        .sum();
    let (best, _) = untypeds
        .iter()
        .enumerate()
        .filter(|(_, u)| u.is_device == 0 && (bi.clusters < 2 || u.cluster == 0))
        .max_by_key(|(_, u)| u.size_bits)
        .expect("no untyped memory");
    println!(
        "selftest: {} untyped caps, {} KiB, largest 2^{} bytes, {} free slots",
        untypeds.len(),
        total / 1024,
        untypeds[best].size_bits,
        bi.empty.len()
    );
    let mut env = Env {
        bi,
        next: bi.empty.start,
        ut: bi.untyped.start + best,
        threads: 0,
    };

    run("kernel log", &mut env, test_kernel_log);
    run("debug control", &mut env, console::test_debug_control);
    run("boot records", &mut env, handoff::test_records);
    run("initrd archive", &mut env, handoff::test_initrd);
    run("initrd memory returned", &mut env, handoff::test_initrd_memory);
    run("user-space counter", &mut env, handoff::test_counter);
    run("platform control", &mut env, handoff::test_platform_control);
    run("retype", &mut env, test_retype);
    run("ipc call/reply", &mut env, test_ipc);
    run("badged endpoints", &mut env, test_badge);
    run("notifications", &mut env, test_notification);
    run("server with a bound notification", &mut env, test_bound_server);
    run("fault delivery", &mut env, test_fault);
    run("thread redirect for signals", &mut env, redirect::test_redirect);
    run("held threads for job control", &mut env, hold::test_hold);
    run("pager fault reply with mapping", &mut env, pager::test_pager);
    run("user timers", &mut env, timers::test_timers);
    run_and_release("revoke", &mut env, test_revoke);
    run("address space tags", &mut env, test_address_space_tags);
    run_and_release("cnode rotate and swap", &mut env, test_rotate);
    run_and_release("cnode describe", &mut env, test_describe);
    run_and_release("caps in replies", &mut env, test_reply_caps);
    run_and_release("lost fault handler", &mut env, test_lost_fault_handler);
    run_and_release("slot ranges", &mut env, test_slot_ranges);
    run_and_release(
        "system call at the top of the address space",
        &mut env,
        boundary::test_syscall_at_top,
    );
    #[cfg(target_arch = "x86_64")]
    run_and_release(
        "user flags and descriptor tables",
        &mut env,
        boundary::test_user_flags_and_tables,
    );
    run_and_release("preemption", &mut env, test_preemption);
    run_and_release("unspent slice after a wake-up", &mut env, test_unspent_slice);
    run("tickless idle and solo run", &mut env, test_tickless);
    run_and_release("cpu use and runnable threads", &mut env, test_cpu_use);
    run("priority limits", &mut env, test_priority_limits);
    run("sched control and binding", &mut env, test_sched_control);
    run("mcs budget enforcement", &mut env, test_budget);
    run_and_release("consumed time without contention", &mut env, test_solo_consumed);
    run_and_release("process cpu accounts", &mut env, test_sched_account);
    run_and_release("sched context yield to", &mut env, test_yield_to);
    run_and_release(
        "passive server on a donated sched context",
        &mut env,
        test_passive_server,
    );
    run_and_release("sched context lent by a notification", &mut env, test_notification_sc);
    run_and_release("timeout faults", &mut env, test_timeout_fault);
    run("io ports", &mut env, test_io_ports);
    run("device memory", &mut env, test_device_memory);
    run("firmware tables", &mut env, test_firmware_tables);
    run("hardware interrupts and msi", &mut env, test_hw_interrupts);
    run("pci device msi", &mut env, pci::test_pci_msi);
    run("iommu dma confinement", &mut env, pci::test_iommu_dma);
    run_and_release("vcpu guests", &mut env, vcpu::test_vcpu);
    run("deep cnode chain deletion", &mut env, test_cnode_chain);
    run_and_release("preemptible delete, revoke and reset", &mut env, test_preempt);
    run_and_release("syscall fuzzing", &mut env, test_fuzz);
    run("ipc benchmark", &mut env, bench_ipc);
    run("ipc benchmark with a passive server", &mut env, bench_ipc_passive);
    run("ipc benchmark across address spaces", &mut env, bench_ipc_cross);
    run("address space size", &mut env, test_user_top);
    run("write-combining mapping", &mut env, test_write_combine);
    run_and_release("tls base", &mut env, test_tls);
    run_and_release("fpu context", &mut env, test_fpu);
    run_and_release("vector state", &mut env, test_vector);
    run("ipc benchmark with an fpu owner", &mut env, bench_ipc);
    run_and_release("kernel trace and counters", &mut env, test_trace);
    run_and_release("scheduling domains", &mut env, test_domains);
    run_and_release("idle states and prediction", &mut env, test_idle);
    if env.cpus() > 1 {
        println!("selftest: {} cpus", env.cpus());
        run_and_release("smp cross-cpu ipc", &mut env, test_smp_ipc);
        run_and_release("smp parallel run and remote suspend", &mut env, test_smp_parallel);
        run_and_release("smp tlb shootdown", &mut env, test_smp_shootdown);
        run_and_release("smp targeted shootdown", &mut env, test_smp_targeted_shootdown);
        run_and_release("smp fpu migration", &mut env, test_smp_fpu_migration);
        run_and_release("smp load balancing", &mut env, test_smp_balance);
        run_and_release("smp wake-affine calls", &mut env, test_smp_wake_affine);
    }
    if bi.clusters > 1 {
        println!("selftest: {} clusters on {} cpus", bi.clusters, bi.num_nodes);
        run("clustered multikernel", &mut env, test_clusters);
    }

    run("screen handoff", &mut env, console::test_screen_handoff);
    run("console handoff", &mut env, console::test_console_handoff);
    println!("MICROHX-SELFTEST: PASS");
    handoff::stop(&env)
}

fn run(name: &str, env: &mut Env, f: fn(&mut Env)) {
    println!("selftest: {name} ...");
    f(env);
    println!("selftest: {name} ok");
}

fn run_and_release(name: &str, env: &mut Env, f: fn(&mut Env)) {
    let mark = env.next;
    run(name, env, f);
    env.release(mark);
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn kernel_log(text: &mut [u8; 8192]) -> usize {
    let mut len = 0;
    let mut pos = 0;
    loop {
        let c = microhx_sys::debug_log_read(pos);
        check!(c.start >= pos, "log went backwards: {} < {pos}", c.start);
        if c.bytes.is_empty() {
            check!(c.start == c.head, "empty read before the log head");
            break;
        }
        let n = c.bytes.len().min(text.len() - len);
        text[len..len + n].copy_from_slice(&c.bytes[..n]);
        len += n;
        pos = c.start + c.bytes.len();
        if len == text.len() {
            break;
        }
    }
    len
}

fn test_kernel_log(_: &mut Env) {
    let mut text = [0u8; 8192];
    let len = kernel_log(&mut text);
    let text = &text[..len];
    check!(
        contains(text, b"HamixOS microkernel"),
        "banner missing from the kernel log"
    );
    check!(
        contains(text, b"root task: entry"),
        "root task line missing from the kernel log"
    );
    check!(
        contains(text, b"ram      ["),
        "debug level lines are not kept in the log"
    );
    #[cfg(not(target_arch = "riscv64"))]
    check!(
        contains(text, b"spectre: "),
        "speculation mitigations missing from the kernel log"
    );
    let far = microhx_sys::debug_log_read(usize::MAX);
    check!(
        far.bytes.is_empty() && far.start == far.head,
        "read past the head returned data"
    );
}

fn test_retype(env: &mut Env) {
    for ty in [
        ObjectType::Endpoint,
        ObjectType::Notification,
        ObjectType::Reply,
        ObjectType::Tcb,
    ] {
        env.retype(ty, 0).expect("retype");
    }
    env.retype(ObjectType::CNode, 4).expect("cnode");
    let s = env.retype(ObjectType::Endpoint, 0).unwrap();
    let r = untyped_retype(env.ut, ObjectType::Endpoint, 0, SLOT_CNODE, 0, 0, s, 1);
    check!(r == Err(Error::DeleteFirst), "retype into an occupied slot gave {r:?}");
    let r = untyped_retype(env.ut, ObjectType::CNode, 0, SLOT_CNODE, 0, 0, env.next, 1);
    check!(r == Err(Error::RangeError), "zero sized cnode gave {r:?}");
    let frame = env.map_new_page(0x3000_0000);
    let pa = frame_address(frame).expect("frame address");
    check!(pa != 0 && pa & 0xfff == 0, "frame address {pa:#x}");
    unsafe {
        core::ptr::write_volatile(0x3000_0000 as *mut usize, 0x5a5a);
        check!(
            core::ptr::read_volatile(0x3000_0000 as *const usize) == 0x5a5a,
            "mapped page readback"
        );
    }
}

static SERVER_EP: AtomicUsize = AtomicUsize::new(0);
static SERVER_REPLY: AtomicUsize = AtomicUsize::new(0);

extern "C" fn echo_server(_: usize) -> ! {
    let ep = SERVER_EP.load(Ordering::Relaxed);
    let reply = SERVER_REPLY.load(Ordering::Relaxed);
    let mut m = microhx_sys::recv(ep, reply);
    loop {
        let out = Msg::new(m.label() + 1, &[m.mr[0] + 1, m.badge, m.mr[1].wrapping_mul(3), m.mr[3]]);
        m = microhx_sys::reply_recv(ep, &out, reply);
    }
}

static BOUND_EP: AtomicUsize = AtomicUsize::new(0);
static BOUND_REPLY: AtomicUsize = AtomicUsize::new(0);
static BOUND_SEEN: AtomicUsize = AtomicUsize::new(0);
const BOUND_SELF_SIGNAL: usize = 3;
const BOUND_CALLS: usize = 200;

extern "C" fn bound_server(own: usize) -> ! {
    let ep = BOUND_EP.load(Ordering::Relaxed);
    let reply = BOUND_REPLY.load(Ordering::Relaxed);
    let mut m = microhx_sys::recv(ep, reply);
    loop {
        if m.info.0 == 0 {
            BOUND_SEEN.store(m.badge, Ordering::Relaxed);
            m = microhx_sys::recv(ep, reply);
            continue;
        }
        if m.label() == BOUND_SELF_SIGNAL {
            microhx_sys::signal(own);
        }
        let out = Msg::new(0, &[m.mr[0] + 1, BOUND_SEEN.load(Ordering::Relaxed)]);
        m = microhx_sys::reply_recv(ep, &out, reply);
    }
}

fn test_bound_server(env: &mut Env) {
    use microhx_sys::abi::trace;
    const OUTSIDE: usize = 0x5;
    const SELF: usize = 0x30;
    let mark = env.next;
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    let outside = env.slot();
    cnode_mint(SLOT_CNODE, outside, 64, SLOT_CNODE, n, 64, Rights::WRITE, OUTSIDE).expect("mint");
    let own = env.slot();
    cnode_mint(SLOT_CNODE, own, 64, SLOT_CNODE, n, 64, Rights::WRITE, SELF).expect("mint");
    BOUND_EP.store(ep, Ordering::Relaxed);
    BOUND_REPLY.store(reply, Ordering::Relaxed);
    BOUND_SEEN.store(0, Ordering::Relaxed);
    let server = env.spawn_on(bound_server, own, 255, 0, 0);
    tcb_bind_notification(server.tcb, n).expect("bind");
    let call = |label: usize, i: usize| {
        let r = microhx_sys::call(ep, &Msg::new(label, &[i]));
        check!(r.label() == 0 && r.mr[0] == i + 1, "bound server call {i}: {r:?}");
        r.mr[1]
    };
    call(0, 0);
    let before = microhx_sys::debug_counters(trace::ALL_CPUS);
    for i in 0..BOUND_CALLS {
        call(0, i);
    }
    let after = microhx_sys::debug_counters(trace::ALL_CPUS);
    if let (Some(b), Some(a)) = (before, after) {
        let fast = a[trace::COUNTER_FASTPATH] - b[trace::COUNTER_FASTPATH];
        check!(
            fast >= 2 * BOUND_CALLS,
            "{fast} fastpath entries for {BOUND_CALLS} calls to a server with an idle bound notification"
        );
    }
    microhx_sys::signal(outside);
    let seen = call(0, 1);
    check!(
        seen == OUTSIDE,
        "signal to a server waiting in recv delivered badge {seen:#x}"
    );
    call(BOUND_SELF_SIGNAL, 2);
    let seen = call(0, 3);
    check!(
        seen == SELF,
        "notification active at reply_recv delivered badge {seen:#x}"
    );
    tcb_suspend(server.tcb).unwrap();
    env.release(mark);
}

fn test_ipc(env: &mut Env) {
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    SERVER_EP.store(ep, Ordering::Relaxed);
    SERVER_REPLY.store(reply, Ordering::Relaxed);
    env.spawn(echo_server, 0, 200, 0);
    for i in 0..2000usize {
        let r = microhx_sys::call(ep, &Msg::new(7, &[i, i, 0, !i]));
        check!(
            r.label() == 8 && r.mr[0] == i + 1 && r.mr[2] == i * 3 && r.mr[3] == !i,
            "round {i}: {r:?}"
        );
        check!(r.mr[1] == 0, "unbadged call delivered badge {}", r.mr[1]);
    }
}

fn test_badge(env: &mut Env) {
    let ep = SERVER_EP.load(Ordering::Relaxed);
    let badged = env.slot();
    cnode_mint(SLOT_CNODE, badged, 64, SLOT_CNODE, ep, 64, Rights::ALL, 0x42).expect("mint");
    let r = microhx_sys::call(badged, &Msg::new(1, &[10]));
    check!(r.mr[0] == 11 && r.mr[1] == 0x42, "badged call: {r:?}");
    let again = env.slot();
    let e = cnode_mint(SLOT_CNODE, again, 64, SLOT_CNODE, badged, 64, Rights::ALL, 0x43);
    check!(e == Err(Error::InvalidArgument), "re-badging gave {e:?}");
    let readonly = env.slot();
    cnode_copy(SLOT_CNODE, readonly, 64, SLOT_CNODE, ep, 64, Rights::READ).expect("copy");
    let r = microhx_sys::call(readonly, &Msg::new(1, &[10]));
    check!(
        r.label() == Error::InvalidCapability as usize,
        "send without write right: {r:?}"
    );
}

static NTFN: AtomicUsize = AtomicUsize::new(0);

extern "C" fn signaller(arg: usize) -> ! {
    microhx_sys::signal(NTFN.load(Ordering::Relaxed) + arg);
    microhx_sys::signal(NTFN.load(Ordering::Relaxed) + arg + 1);
    loop {
        microhx_sys::yield_now();
    }
}

fn test_notification(env: &mut Env) {
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    let first = env.slot();
    let second = env.slot();
    cnode_mint(SLOT_CNODE, first, 64, SLOT_CNODE, n, 64, Rights::WRITE, 0b0001).unwrap();
    cnode_mint(SLOT_CNODE, second, 64, SLOT_CNODE, n, 64, Rights::WRITE, 0b0100).unwrap();
    check!(microhx_sys::poll(n) == 0, "fresh notification is not idle");
    NTFN.store(0, Ordering::Relaxed);
    let t = env.spawn(signaller, first, 100, 0);
    let mut seen = 0;
    while seen != 0b0101 {
        seen |= microhx_sys::wait(n);
    }
    tcb_suspend(t).unwrap();
}

extern "C" fn faulter(addr: usize) -> ! {
    unsafe { core::ptr::write_volatile(addr as *mut usize, 1) };
    loop {
        microhx_sys::yield_now();
    }
}

fn test_fault(env: &mut Env) {
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    let t = env.spawn(faulter, UNMAPPED, 100, ep);
    let m = microhx_sys::recv(ep, reply);
    check!(m.label() == fault::VM_FAULT, "fault label {}", m.label());
    check!(m.mr[1] == UNMAPPED, "fault address {:#x}", m.mr[1]);
    check!(m.mr[2] & 1 == 1, "fault was not reported as a write");
    let regs = tcb_read_registers(t, 3).unwrap();
    check!(
        regs.mr[2] == UNMAPPED,
        "faulting thread argument register {:#x}",
        regs.mr[2]
    );
    tcb_suspend(t).unwrap();
}

const TAG_VA: usize = 0x3300_0000;
const TAG_ROUNDS: usize = 64;
const KERNEL_TAG_PERIOD: usize = 255;
const FILLER_BITS: usize = 8;
const _: () = assert!(KERNEL_TAG_PERIOD <= 1 << FILLER_BITS);

extern "C" fn tag_probe(ep: usize) -> ! {
    loop {
        let v = unsafe { core::ptr::read_volatile(TAG_VA as *const usize) };
        microhx_sys::call(ep, &Msg::new(0, &[v]));
    }
}

fn tag_frame(env: &mut Env, value: usize) -> CPtr {
    let frame = env.map_new_page(TAG_VA);
    unsafe { core::ptr::write_volatile(TAG_VA as *mut usize, value) };
    frame_unmap(frame).expect("unmap tag frame");
    frame
}

fn test_address_space_tags(env: &mut Env) {
    let mark = env.next;
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let other_ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    let other_reply = env.retype(ObjectType::Reply, 0).unwrap();
    let frames = [tag_frame(env, 0xa11ce), tag_frame(env, 0xb0b)];
    let values = [0xa11ce, 0xb0b];
    let collider_frame = tag_frame(env, 0xc0111de);
    let vs = env.new_vspace(true);
    env.map_frame_in(vs, frames[0], TAG_VA, 0);
    let t = env.thread_in(100, ep, 0, vs);
    Env::start(t.tcb, tag_probe, t.stack, ep);
    let mut m = microhx_sys::recv(ep, reply);
    let mut current = 0;
    for round in 0..TAG_ROUNDS {
        check!(
            m.mr[0] == values[current],
            "round {round}: probe read {:#x}, expected {:#x}",
            m.mr[0],
            values[current]
        );
        frame_unmap(frames[current]).expect("unmap");
        current ^= 1;
        env.map_frame_in(vs, frames[current], TAG_VA, 0);
        m = microhx_sys::reply_recv(ep, &Msg::new(0, &[]), reply);
    }
    let fillers = env.retype(ObjectType::CNode, FILLER_BITS).expect("filler cnode");
    let filler = env.slot();
    for i in 0..KERNEL_TAG_PERIOD - 1 {
        untyped_retype(env.ut, ObjectType::VSpace, 0, SLOT_CNODE, 0, 0, filler, 1).expect("filler vspace");
        asid_pool_assign(SLOT_ASID_POOL, filler).expect("filler asid");
        cnode_move(fillers, i, FILLER_BITS, SLOT_CNODE, filler, 64).expect("park a filler vspace");
    }
    let collider = env.new_vspace(true);
    env.map_frame_in(collider, collider_frame, TAG_VA, 0);
    let u = env.thread_in(100, ep, 0, collider);
    Env::start(u.tcb, tag_probe, u.stack, other_ep);
    for _ in 0..4 {
        check!(
            m.mr[0] == values[current],
            "probe read {:#x} after a collision, expected {:#x}",
            m.mr[0],
            values[current]
        );
        let c = microhx_sys::recv(other_ep, other_reply);
        check!(c.mr[0] == 0xc0111de, "collider read {:#x}", c.mr[0]);
        frame_unmap(frames[current]).expect("unmap");
        current ^= 1;
        env.map_frame_in(vs, frames[current], TAG_VA, 0);
        microhx_sys::send(other_reply, &Msg::new(0, &[]));
        m = microhx_sys::reply_recv(ep, &Msg::new(0, &[]), reply);
    }
    tcb_suspend(t.tcb).unwrap();
    tcb_suspend(u.tcb).unwrap();
    for i in 0..KERNEL_TAG_PERIOD - 1 {
        cnode_delete(fillers, i, FILLER_BITS).expect("delete filler vspace");
    }
    cnode_delete(SLOT_CNODE, collider, 64).expect("delete collider");
    cnode_delete(SLOT_CNODE, vs, 64).expect("delete vspace");
    env.release(mark);
}

fn test_revoke(env: &mut Env) {
    let child = env.retype(ObjectType::Untyped, 16).unwrap();
    let eps: [CPtr; 4] = core::array::from_fn(|_| env.slot());
    untyped_retype(child, ObjectType::Endpoint, 0, SLOT_CNODE, 0, 0, eps[0], 4).expect("retype from child");
    let r = untyped_retype(child, ObjectType::Untyped, 20, SLOT_CNODE, 0, 0, env.next, 1);
    check!(r == Err(Error::NotEnoughMemory), "oversized retype gave {r:?}");
    cnode_revoke(SLOT_CNODE, child, 64).expect("revoke");
    for &e in &eps {
        let r = microhx_sys::call(e, &Msg::new(0, &[]));
        check!(
            r.label() == Error::InvalidCapability as usize,
            "endpoint {e} survived revoke"
        );
    }
    untyped_retype(child, ObjectType::Endpoint, 0, SLOT_CNODE, 0, 0, eps[0], 4).expect("retype after revoke");
    cnode_delete(SLOT_CNODE, eps[0], 64).expect("delete");
    let r = microhx_sys::call(eps[0], &Msg::new(0, &[]));
    check!(
        r.label() == Error::InvalidCapability as usize,
        "deleted endpoint still answers"
    );
}

fn badge_of(cptr: CPtr) -> usize {
    microhx_sys::call(cptr, &Msg::new(1, &[0])).mr[1]
}

fn test_rotate(env: &mut Env) {
    let ep = SERVER_EP.load(Ordering::Relaxed);
    let [a, b, c, d] = core::array::from_fn(|_| env.slot());
    cnode_mint(SLOT_CNODE, a, 64, SLOT_CNODE, ep, 64, Rights::ALL, 0xa).unwrap();
    cnode_mint(SLOT_CNODE, b, 64, SLOT_CNODE, ep, 64, Rights::ALL, 0xb).unwrap();
    cnode_swap(SLOT_CNODE, a, b, 64).expect("swap");
    check!(
        badge_of(a) == 0xb && badge_of(b) == 0xa,
        "swap left badges {:#x} {:#x}",
        badge_of(a),
        badge_of(b)
    );
    cnode_rotate(SLOT_CNODE, c, 64, SLOT_CNODE, a, 64, 0, SLOT_CNODE, b, 64, 0).expect("rotate");
    check!(badge_of(c) == 0xb && badge_of(a) == 0xa, "rotate moved the wrong caps");
    let r = microhx_sys::call(b, &Msg::new(1, &[0]));
    check!(
        r.label() == Error::InvalidCapability as usize,
        "rotate source slot is not empty"
    );
    let r = cnode_rotate(SLOT_CNODE, c, 64, SLOT_CNODE, a, 64, 0, SLOT_CNODE, b, 64, 0);
    check!(r == Err(Error::DeleteFirst), "rotate into an occupied slot gave {r:?}");
    let r = cnode_rotate(SLOT_CNODE, d, 64, SLOT_CNODE, a, 64, 0, SLOT_CNODE, a, 64, 0);
    check!(
        r == Err(Error::IllegalOperation),
        "rotate with pivot == source gave {r:?}"
    );
    let r = cnode_rotate(SLOT_CNODE, d, 64, SLOT_CNODE, b, 64, 0, SLOT_CNODE, a, 64, 0);
    check!(r == Err(Error::FailedLookup), "rotate with an empty pivot gave {r:?}");
    let plain = env.slot();
    cnode_copy(SLOT_CNODE, plain, 64, SLOT_CNODE, ep, 64, Rights::ALL).unwrap();
    let r = cnode_mutate(SLOT_CNODE, d, 64, SLOT_CNODE, plain, 64, 0x5);
    check!(r == Err(Error::IllegalOperation), "mutate that sets a badge gave {r:?}");
    let r = cnode_rotate(SLOT_CNODE, d, 64, SLOT_CNODE, c, 64, 0, SLOT_CNODE, plain, 64, 0x5);
    check!(r == Err(Error::IllegalOperation), "rotate that sets a badge gave {r:?}");
    cnode_delete(SLOT_CNODE, plain, 64).unwrap();
    let child = env.retype(ObjectType::Untyped, 12).unwrap();
    let eps: [CPtr; 2] = core::array::from_fn(|_| env.slot());
    untyped_retype(child, ObjectType::Endpoint, 0, SLOT_CNODE, 0, 0, eps[0], 2).unwrap();
    cnode_swap(SLOT_CNODE, eps[0], child, 64).expect("swap untyped with its child");
    cnode_swap(SLOT_CNODE, eps[0], eps[1], 64).expect("swap neighbours");
    cnode_revoke(SLOT_CNODE, eps[1], 64).expect("revoke swapped untyped");
    for s in [eps[0], child] {
        let r = microhx_sys::call(s, &Msg::new(0, &[]));
        check!(
            r.label() == Error::InvalidCapability as usize,
            "child in slot {s} survived revoke of its swapped parent"
        );
    }
    untyped_retype(eps[1], ObjectType::Endpoint, 0, SLOT_CNODE, 0, 0, eps[0], 1).expect("reuse after revoke");
}

static ASKED: AtomicUsize = AtomicUsize::new(0);
static RECEIVE_INTO: AtomicUsize = AtomicUsize::new(0);
static ANSWERED: AtomicUsize = AtomicUsize::new(0);
static ASKER_BUFFER: AtomicUsize = AtomicUsize::new(0);

extern "C" fn asker(ep: usize) -> ! {
    let buf = unsafe { &mut *(ASKER_BUFFER.load(Ordering::Acquire) as *mut microhx_sys::abi::IpcBuffer) };
    buf.receive_cnode = SLOT_CNODE;
    buf.receive_index = RECEIVE_INTO.load(Ordering::Acquire);
    buf.receive_depth = 64;
    let r = microhx_sys::call(ep, &Msg::new(1, &[]));
    ASKED.store(r.info.extra_caps(), Ordering::Release);
    microhx_sys::signal(ANSWERED.load(Ordering::Acquire));
    loop {
        microhx_sys::yield_now();
    }
}

fn caps_answered(env: &mut Env, rights: Rights) -> usize {
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    let gift = env.retype(ObjectType::Notification, 0).unwrap();
    let (through, into) = (env.slot(), env.slot());
    cnode_copy(SLOT_CNODE, through, 64, SLOT_CNODE, ep, 64, rights).expect("copy");
    let answered = env.retype(ObjectType::Notification, 0).unwrap();
    ANSWERED.store(answered, Ordering::Release);
    RECEIVE_INTO.store(into, Ordering::Release);
    ASKER_BUFFER.store(THREAD_IPC_BASE + env.threads * PAGE, Ordering::Release);
    let t = env.spawn(asker, through, 100, 0);
    microhx_sys::recv(ep, reply);
    microhx_sys::ipc_buffer().caps_or_badges[0] = gift;
    let mut answer = Msg::new(0, &[]);
    answer.info = MessageInfo::new(0, 0, 1, 0);
    microhx_sys::send(reply, &answer);
    microhx_sys::wait(answered);
    tcb_suspend(t).unwrap();
    ASKED.load(Ordering::Acquire)
}

fn test_reply_caps(env: &mut Env) {
    let plain = caps_answered(env, Rights::WRITE);
    check!(plain == 0, "{plain} caps came back through a plain endpoint");
    let trusting = caps_answered(env, Rights::WRITE.union(Rights::GRANT_REPLY));
    check!(trusting == 1, "{trusting} caps came back with GRANT_REPLY");
}

fn test_lost_fault_handler(env: &mut Env) {
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let handler = env.slot();
    cnode_mint(SLOT_CNODE, handler, 64, SLOT_CNODE, ep, 64, Rights::ALL, 5).expect("mint");
    let t = env.spawn(faulter, UNMAPPED, 100, handler);
    let later = env.retype(ObjectType::Notification, 0).unwrap();
    NTFN.store(0, Ordering::Relaxed);
    let after = env.spawn(signaller, later, 90, 0);
    microhx_sys::wait(later);
    tcb_suspend(after).unwrap();
    cnode_revoke(SLOT_CNODE, ep, 64).expect("revoke");
    cnode_delete(SLOT_CNODE, ep, 64).expect("delete");
    let regs = tcb_read_registers(t, 3).unwrap();
    check!(
        regs.mr[2] == UNMAPPED,
        "the thread lost its registers with its handler: {:#x}",
        regs.mr[2]
    );
}

fn test_describe(env: &mut Env) {
    let describe = |slot: CPtr| cnode_describe(SLOT_CNODE, slot, 64);
    let empty = env.slot();
    let got = describe(empty).expect("describe an empty slot");
    check!(
        got.kind == CapKind::Empty && got.mapped_at.is_none(),
        "empty slot is {got:?}"
    );
    let kinds = [
        (ObjectType::Endpoint, CapKind::Endpoint),
        (ObjectType::Notification, CapKind::Notification),
        (ObjectType::Reply, CapKind::Reply),
        (ObjectType::Tcb, CapKind::Tcb),
        (ObjectType::SchedContext, CapKind::SchedContext),
        (ObjectType::Timer, CapKind::Timer),
        (ObjectType::PageTable, CapKind::PageTable),
        (ObjectType::SmallFrame, CapKind::Frame),
    ];
    for (object, kind) in kinds {
        let slot = env.retype(object, 0).expect("object");
        let got = describe(slot).expect("describe an object");
        check!(
            got.kind == kind && Some(got.size_bits) == object.fixed_size_bits() && got.mapped_at.is_none(),
            "{object:?} is {got:?}"
        );
    }
    let frame = env.retype(ObjectType::SmallFrame, 0).expect("frame");
    let va = env.bi.user_top - PAGE;
    env.map_frame(frame, va);
    let mapped = describe(frame).map(|d| d.mapped_at);
    check!(mapped == Ok(Some(va)), "mapped frame is at {mapped:?}");
    frame_unmap(frame).expect("unmap");
    let unmapped = describe(frame).map(|d| d.mapped_at);
    check!(unmapped == Ok(None), "unmapped frame is at {unmapped:?}");
    let endpoint = env.retype(ObjectType::Endpoint, 0).expect("endpoint");
    let (minted, copy) = (env.slot(), env.slot());
    cnode_mint(SLOT_CNODE, minted, 64, SLOT_CNODE, endpoint, 64, Rights::ALL, 77).expect("mint");
    let lent = |slot: CPtr| describe(slot).map(|d| d.lent);
    check!(
        lent(endpoint) == Ok(true),
        "an original with a minted child is not lent"
    );
    check!(lent(minted) == Ok(false), "a minted endpoint without copies is lent");
    cnode_copy(SLOT_CNODE, copy, 64, SLOT_CNODE, minted, 64, Rights::WRITE).expect("copy");
    check!(lent(minted) == Ok(true), "a copied endpoint is not lent");
    cnode_delete(SLOT_CNODE, copy, 64).expect("delete");
    check!(
        lent(minted) == Ok(false),
        "the endpoint is still lent after its copy is gone"
    );
    let same = |one: CPtr, other: CPtr| cnode_same_object(SLOT_CNODE, one, other, 64);
    let stranger = env.retype(ObjectType::Endpoint, 0).expect("endpoint");
    check!(
        same(endpoint, minted) == Ok(true),
        "a minted endpoint is another object"
    );
    check!(same(stranger, minted) == Ok(false), "two endpoints are one object");
    check!(same(frame, minted) == Ok(false), "a frame is an endpoint");
    check!(same(empty, empty) == Ok(false), "empty slots hold one object");
    microhx_sys::signal(stranger);
    let r = cnode_describe(SLOT_CNODE, 0, 65);
    check!(r.is_err(), "describe at a wrong depth gave {r:?}");
}

fn test_slot_ranges(env: &mut Env) {
    const COUNT: usize = 40;
    let base = env.bi.user_top - (COUNT + 1) * PAGE;
    let table_probe = env.retype(ObjectType::SmallFrame, 0).expect("probe");
    env.map_frame(table_probe, base);
    frame_unmap(table_probe).expect("unmap the probe");
    let range = |first: CPtr, count: usize| SlotRange {
        root: SLOT_CNODE,
        first,
        depth: 64,
        count,
    };
    let frames = range(env.next, COUNT);
    env.next += COUNT;
    untyped_retype(env.ut, ObjectType::SmallFrame, 0, SLOT_CNODE, 0, 0, frames.first, COUNT).expect("frames");
    let mapped = cnode_map_frames(frames, SLOT_VSPACE, base, Rights::RW, 0);
    check!(mapped == Ok(COUNT), "mapping a range gave {mapped:?}");
    let word = |i: usize| (base + i * PAGE) as *mut usize;
    (0..COUNT).for_each(|i| unsafe { word(i).write_volatile(i + 1) });
    let copies = range(env.next, COUNT);
    env.next += COUNT;
    let copied = cnode_copy_range(copies, SLOT_CNODE, frames.first, 64, Rights::READ);
    check!(copied == Ok(COUNT), "copying a range gave {copied:?}");
    let again = cnode_copy_range(copies, SLOT_CNODE, frames.first, 64, Rights::READ);
    check!(again == Err(Error::DeleteFirst), "copying over a range gave {again:?}");
    let taken = cnode_map_frames(range(copies.first + 1, 2), SLOT_VSPACE, base, Rights::READ, 0);
    check!(
        taken == Err(Error::DeleteFirst),
        "mapping over other frames gave {taken:?}"
    );
    cnode_unmap_frames(frames).expect("unmap a range");
    let left = (0..COUNT)
        .filter(|&i| cnode_describe(SLOT_CNODE, frames.first + i, 64).is_ok_and(|found| found.mapped_at.is_some()));
    check!(left.count() == 0, "frames of an unmapped range still name an address");
    let mapped = cnode_map_frames(copies, SLOT_VSPACE, base, Rights::READ, 0);
    check!(mapped == Ok(COUNT), "mapping the copies gave {mapped:?}");
    let kept = (0..COUNT).all(|i| unsafe { word(i).read_volatile() } == i + 1);
    check!(kept, "copied frames show other memory");
    cnode_delete_range(copies).expect("delete a range");
    cnode_delete_range(copies).expect("delete an empty range");
    let partial = range(frames.first, COUNT);
    frame_map(frames.first + 3, SLOT_VSPACE, base + COUNT * PAGE, Rights::RW, 0).expect("map one elsewhere");
    let mapped = cnode_map_frames(partial, SLOT_VSPACE, base, Rights::RW, 0);
    check!(mapped == Ok(3), "a range with a mapped frame gave {mapped:?}");
    let not_frames = cnode_unmap_frames(range(copies.first, 1));
    check!(
        not_frames == Err(Error::InvalidCapability),
        "unmapping empty slots gave {not_frames:?}"
    );
    for count in [0, MAX_SLOT_RANGE + 1] {
        let r = cnode_delete_range(range(copies.first, count));
        check!(r == Err(Error::RangeError), "a range of {count} gave {r:?}");
    }
    let r = cnode_delete_range(range(usize::MAX, 2));
    check!(r.is_err(), "a range past the end gave {r:?}");
}

static COUNTERS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static DONE: AtomicUsize = AtomicUsize::new(0);

extern "C" fn spinner(me: usize) -> ! {
    let other = 1 - me;
    loop {
        COUNTERS[me].fetch_add(1, Ordering::Relaxed);
        if COUNTERS[other].load(Ordering::Relaxed) > 1000 && COUNTERS[me].load(Ordering::Relaxed) > 1000 {
            break;
        }
    }
    if DONE.fetch_add(1, Ordering::AcqRel) == 1 {
        microhx_sys::signal(NTFN.load(Ordering::Relaxed));
    }
    loop {
        core::hint::spin_loop();
    }
}

fn test_preemption(env: &mut Env) {
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    NTFN.store(n, Ordering::Relaxed);
    let before = microhx_sys::debug_clock().timer_irqs;
    let a = env.spawn(spinner, 0, 10, 0);
    let b = env.spawn(spinner, 1, 10, 0);
    microhx_sys::wait(n);
    tcb_suspend(a).unwrap();
    tcb_suspend(b).unwrap();
    let slices = microhx_sys::debug_clock().timer_irqs - before;
    check!(
        slices > 0,
        "equal-priority spinners shared the cpu without a timer interrupt"
    );
    println!("  {slices} time-slice interrupts");
    println!(
        "  spinners ran {} and {} iterations under preemption",
        COUNTERS[0].load(Ordering::Relaxed),
        COUNTERS[1].load(Ordering::Relaxed)
    );
}

const WAKE_ROUNDS: usize = 40;
const HOGS: usize = 2;
static WAKE: AtomicUsize = AtomicUsize::new(0);
static WOKEN: AtomicUsize = AtomicUsize::new(0);
static BURN_US: AtomicUsize = AtomicUsize::new(0);
static HOG_TURNS: [AtomicUsize; HOGS] = [const { AtomicUsize::new(0) }; HOGS];

extern "C" fn counting_hog(me: usize) -> ! {
    loop {
        HOG_TURNS[me].fetch_add(1, Ordering::Relaxed);
    }
}

fn burn(micros: usize) {
    let start = microhx_sys::debug_clock();
    let end = start.now + start.frequency * micros as u64 / 1_000_000;
    while microhx_sys::debug_clock().now < end {}
}

extern "C" fn brief_worker(_: usize) -> ! {
    loop {
        microhx_sys::wait(WAKE.load(Ordering::Relaxed));
        burn(BURN_US.load(Ordering::Relaxed));
        microhx_sys::signal(WOKEN.load(Ordering::Relaxed));
    }
}

fn wake_rounds(burn_us: usize) -> usize {
    BURN_US.store(burn_us, Ordering::Relaxed);
    let start = microhx_sys::debug_clock();
    for _ in 0..WAKE_ROUNDS {
        microhx_sys::signal(WAKE.load(Ordering::Relaxed));
        microhx_sys::wait(WOKEN.load(Ordering::Relaxed));
    }
    ((microhx_sys::debug_clock().now - start.now) * 1_000_000 / start.frequency) as usize
}

fn test_unspent_slice(env: &mut Env) {
    for ntfn in [&WAKE, &WOKEN] {
        ntfn.store(env.retype(ObjectType::Notification, 0).unwrap(), Ordering::Relaxed);
    }
    let worker = env.spawn(brief_worker, 0, 10, 0);
    let hogs: [CPtr; HOGS] = core::array::from_fn(|i| env.spawn(counting_hog, i, 10, 0));
    let brief = wake_rounds(0);
    let before: [usize; HOGS] = core::array::from_fn(|i| HOG_TURNS[i].load(Ordering::Relaxed));
    let greedy = wake_rounds(SLICE_US / 2);
    let ran: [usize; HOGS] = core::array::from_fn(|i| HOG_TURNS[i].load(Ordering::Relaxed) - before[i]);
    for tcb in hogs.into_iter().chain([worker]) {
        tcb_suspend(tcb).unwrap();
    }
    let behind_hogs = WAKE_ROUNDS * HOGS * SLICE_US;
    check!(
        brief < behind_hogs / 4,
        "a brief worker waited {brief} us for {WAKE_ROUNDS} wake-ups, a full rotation each time is {behind_hogs} us"
    );
    check!(
        ran.iter().all(|&n| n > 0) && greedy > behind_hogs / 4,
        "a worker that burns its slice starved the hogs: {ran:?} iterations in {greedy} us"
    );
    println!("  {WAKE_ROUNDS} wake-ups next to {HOGS} hogs: {brief} us brief, {greedy} us burning half a slice");
}

fn test_tickless(_: &mut Env) {
    let start = microhx_sys::debug_clock();
    let end = start.now + start.frequency / 5;
    let mut c = microhx_sys::debug_clock();
    while c.now < end {
        c = microhx_sys::debug_clock();
    }
    let irqs = c.timer_irqs - start.timer_irqs;
    check!(irqs == 0, "{irqs} timer interrupts while running alone for 200 ms");
    println!(
        "  200 ms alone at {} MHz without a single timer interrupt",
        start.frequency / 1_000_000
    );
}

fn test_priority_limits(env: &mut Env) {
    let tcb = env.retype(ObjectType::Tcb, 0).unwrap();
    tcb_set_priority(tcb, top() - 1, level(100)).expect("lowering is allowed");
    let r = tcb_set_priority(tcb, top() + 1, 0);
    check!(r == Err(Error::RangeError), "priority above the root limit gave {r:?}");
    let r = tcb_set_priority(tcb, 0, top() + 1);
    check!(r == Err(Error::RangeError), "mcp above the root limit gave {r:?}");
    let r = tcb_write_registers(tcb, false, &[0x1234, 0x8000, 7]);
    check!(r.is_ok(), "write registers: {r:?}");
    let regs = tcb_read_registers(tcb, 3).unwrap();
    check!(
        regs.mr[0] == 0x1234 && regs.mr[1] == 0x8000 && regs.mr[2] == 7,
        "register round trip {regs:?}"
    );
}

static TLS_WORDS: [AtomicUsize; 2] = [AtomicUsize::new(0x7151_0001), AtomicUsize::new(0x7151_0002)];
static TLS_SEEN: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

#[cfg(target_arch = "x86_64")]
fn tls_word() -> usize {
    let v;
    unsafe { core::arch::asm!("mov {}, qword ptr fs:[0]", out(reg) v, options(nostack, readonly)) };
    v
}

#[cfg(target_arch = "aarch64")]
fn tls_word() -> usize {
    let v;
    unsafe { core::arch::asm!("mrs {0}, tpidr_el0", "ldr {0}, [{0}]", out(reg) v, options(nostack, readonly)) };
    v
}

#[cfg(target_arch = "riscv64")]
fn tls_word() -> usize {
    let v;
    unsafe { core::arch::asm!("ld {}, 0(tp)", out(reg) v, options(nostack, readonly)) };
    v
}

extern "C" fn tls_reader(i: usize) -> ! {
    TLS_SEEN[i].store(tls_word(), Ordering::Release);
    microhx_sys::signal(NTFN.load(Ordering::Relaxed));
    loop {
        microhx_sys::yield_now();
    }
}

fn test_write_combine(env: &mut Env) {
    let mark = env.next;
    let frame = env.retype(ObjectType::SmallFrame, 0).unwrap();
    let va = env.bi.user_top - 4 * PAGE;
    env.map_frame_in(SLOT_VSPACE, frame, va, vm::ATTR_WRITE_COMBINE);
    let p = va as *mut u64;
    for i in 0..512 {
        unsafe { core::ptr::write_volatile(p.add(i), i as u64 * 0x0101_0101) };
    }
    let mismatched = (0..512).find(|&i| unsafe { core::ptr::read_volatile(p.add(i)) } != i as u64 * 0x0101_0101);
    check!(mismatched.is_none(), "write-combining page mismatch at {mismatched:?}");
    frame_unmap(frame).expect("unmap the write-combining page");
    env.release(mark);
}

fn test_user_top(env: &mut Env) {
    let top = env.bi.user_top;
    check!(
        top.is_power_of_two() && top >= 1 << 38,
        "user address space ends at {top:#x}"
    );
    let mark = env.next;
    let frame = env.retype(ObjectType::SmallFrame, 0).unwrap();
    let r = frame_map(frame, SLOT_VSPACE, top, Rights::RW, 0);
    check!(r == Err(Error::InvalidArgument), "frame at the user top gave {r:?}");
    let r = frame_map(frame, SLOT_VSPACE, top.wrapping_neg(), Rights::RW, 0);
    check!(r == Err(Error::InvalidArgument), "frame in the kernel half gave {r:?}");
    let va = top - PAGE;
    env.map_frame(frame, va);
    let p = va as *mut u64;
    unsafe {
        core::ptr::write_volatile(p, 0x6d69_6372_6f68_7821);
        core::ptr::write_volatile(p.add(511), !0);
    }
    let (a, b) = unsafe { (core::ptr::read_volatile(p), core::ptr::read_volatile(p.add(511))) };
    check!(
        a == 0x6d69_6372_6f68_7821 && b == !0,
        "top page reads back {a:#x} {b:#x}"
    );
    frame_unmap(frame).expect("unmap the top page");
    let other = env.retype(ObjectType::SmallFrame, 0).unwrap();
    let r = frame_map(other, SLOT_VSPACE, va, Rights::RW, 0);
    check!(r.is_ok(), "another frame at the unmapped top page gave {r:?}");
    let fresh = unsafe { core::ptr::read_volatile(p) };
    check!(fresh == 0, "the top page still shows the unmapped frame: {fresh:#x}");
    env.release(mark);
    let (size, unit) = if top >= 1 << 50 {
        (top >> 50, "PiB")
    } else if top >= 1 << 40 {
        (top >> 40, "TiB")
    } else {
        (top >> 30, "GiB")
    };
    println!("  {size} {unit} of user address space, last page at {va:#x}");
}

fn test_tls(env: &mut Env) {
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    NTFN.store(n, Ordering::Relaxed);
    for i in 0..2 {
        let (tcb, stack) = env.thread(100, 0);
        tcb_set_tls_base(tcb, &TLS_WORDS[i] as *const AtomicUsize as usize).expect("set tls base");
        Env::start(tcb, tls_reader, stack, i);
        microhx_sys::wait(n);
        tcb_suspend(tcb).unwrap();
        let seen = TLS_SEEN[i].load(Ordering::Acquire);
        let want = TLS_WORDS[i].load(Ordering::Relaxed);
        check!(
            seen == want,
            "thread {i} read {seen:#x} through its tls base, expected {want:#x}"
        );
    }
}

#[cfg(target_arch = "x86_64")]
fn fpu_load(v: usize) {
    unsafe {
        core::arch::asm!(
            "movq xmm0, {a}",
            "movq xmm9, {b}",
            "movq xmm15, {a}",
            a = in(reg) v,
            b = in(reg) !v,
            options(nostack, nomem)
        )
    };
}

#[cfg(target_arch = "x86_64")]
fn fpu_read() -> [usize; 3] {
    let (r0, r1, r2);
    unsafe {
        core::arch::asm!(
            "movq {0}, xmm0",
            "movq {1}, xmm9",
            "movq {2}, xmm15",
            out(reg) r0,
            out(reg) r1,
            out(reg) r2,
            options(nostack, nomem)
        )
    };
    [r0, r1, r2]
}

#[cfg(target_arch = "aarch64")]
fn fpu_load(v: usize) {
    unsafe {
        core::arch::asm!(
            ".arch_extension fp",
            ".arch_extension simd",
            "fmov d0, {a}",
            "fmov d9, {b}",
            "fmov d31, {a}",
            a = in(reg) v,
            b = in(reg) !v,
            options(nostack, nomem)
        )
    };
}

#[cfg(target_arch = "aarch64")]
fn fpu_read() -> [usize; 3] {
    let (r0, r1, r2);
    unsafe {
        core::arch::asm!(
            ".arch_extension fp",
            ".arch_extension simd",
            "fmov {0}, d0",
            "fmov {1}, d9",
            "fmov {2}, d31",
            out(reg) r0,
            out(reg) r1,
            out(reg) r2,
            options(nostack, nomem)
        )
    };
    [r0, r1, r2]
}

#[cfg(target_arch = "riscv64")]
fn fpu_load(v: usize) {
    unsafe {
        core::arch::asm!(
            ".option push",
            ".option arch, +d",
            "fmv.d.x f0, {a}",
            "fmv.d.x f9, {b}",
            "fmv.d.x f31, {a}",
            ".option pop",
            a = in(reg) v,
            b = in(reg) !v,
            options(nostack, nomem)
        )
    };
}

#[cfg(target_arch = "riscv64")]
fn fpu_read() -> [usize; 3] {
    let (r0, r1, r2);
    unsafe {
        core::arch::asm!(
            ".option push",
            ".option arch, +d",
            "fmv.x.d {0}, f0",
            "fmv.x.d {1}, f9",
            "fmv.x.d {2}, f31",
            ".option pop",
            out(reg) r0,
            out(reg) r1,
            out(reg) r2,
            options(nostack, nomem)
        )
    };
    [r0, r1, r2]
}

const FPU_ROUNDS: usize = 300;
static FPU_RESULT: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

extern "C" fn fpu_worker(i: usize) -> ! {
    let fresh = fpu_read();
    let mut result = if fresh == [0; 3] { 1 } else { 2 };
    let seed = 0x1234_5678_0000_0000 * (i + 1);
    for round in 0..FPU_ROUNDS {
        let v = seed + round;
        fpu_load(v);
        microhx_sys::yield_now();
        for _ in 0..round % 7 * 100 {
            core::hint::spin_loop();
        }
        if fpu_read() != [v, !v, v] {
            result = 3;
            break;
        }
    }
    FPU_RESULT[i].store(result, Ordering::Release);
    microhx_sys::signal(NTFN.load(Ordering::Relaxed));
    loop {
        microhx_sys::yield_now();
    }
}

fn test_fpu(env: &mut Env) {
    use microhx_sys::abi::trace::{ALL_CPUS, COUNTER_FPU_EAGER, COUNTER_FPU_TRAPS};
    let before = microhx_sys::debug_counters(ALL_CPUS).expect("counters");
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    NTFN.store(n, Ordering::Relaxed);
    let mine = 0x0bad_cafe_dead_beef;
    fpu_load(mine);
    let a = env.spawn(fpu_worker, 0, 50, 0);
    let b = env.spawn(fpu_worker, 1, 50, 0);
    while FPU_RESULT.iter().any(|r| r.load(Ordering::Acquire) == 0) {
        microhx_sys::wait(n);
        check!(fpu_read() == [mine, !mine, mine], "root fpu registers were clobbered");
    }
    tcb_suspend(a).unwrap();
    tcb_suspend(b).unwrap();
    for (i, r) in FPU_RESULT.iter().enumerate() {
        match r.load(Ordering::Acquire) {
            1 => {}
            2 => check!(false, "thread {i} saw leftover fpu state at start"),
            v => check!(false, "thread {i} lost its fpu registers ({v})"),
        }
    }
    let after = microhx_sys::debug_counters(ALL_CPUS).expect("counters");
    let traps = after[COUNTER_FPU_TRAPS] - before[COUNTER_FPU_TRAPS];
    let eager = after[COUNTER_FPU_EAGER] - before[COUNTER_FPU_EAGER];
    println!("  {traps} fpu traps, {eager} eager restores for two threads alternating on the fpu");
    check!(traps + eager >= 2 * FPU_ROUNDS, "only {} fpu switches", traps + eager);
    if eager != 0 {
        check!(traps * 4 <= eager, "{traps} fpu traps against {eager} eager restores");
    }
    FPU_ADAPTIVE.store((traps != 0 && eager != 0) as usize, Ordering::Relaxed);
}

#[cfg(target_arch = "aarch64")]
fn vector_fill(seed: usize) {
    unsafe {
        core::arch::asm!(
            ".arch_extension sve",
            "index z0.b, {s:w}, #1",
            "index z31.b, {s:w}, #3",
            s = in(reg) seed,
            options(nostack, nomem)
        )
    };
}

#[cfg(target_arch = "aarch64")]
fn vector_dump(buf: &mut [u8; VECTOR_BUF]) -> usize {
    let vl: usize;
    unsafe {
        core::arch::asm!(
            ".arch_extension sve",
            "rdvl {vl}, #1",
            "cmp {vl}, {max}",
            "b.hi 2f",
            "str z0, [{b}]",
            "str z31, [{b}, #1, mul vl]",
            "2:",
            vl = out(reg) vl,
            max = in(reg) VECTOR_BUF / 2,
            b = in(reg) buf.as_mut_ptr(),
            options(nostack)
        )
    };
    vl
}

#[cfg(target_arch = "riscv64")]
fn vector_fill(seed: usize) {
    unsafe {
        core::arch::asm!(
            ".option push",
            ".option arch, +v",
            "vsetvli {t}, zero, e8, m8, ta, ma",
            "vid.v v0",
            "vadd.vx v0, v0, {s}",
            "li {t}, 3",
            "vid.v v24",
            "vmul.vx v24, v24, {t}",
            "vadd.vx v24, v24, {s}",
            ".option pop",
            s = in(reg) seed,
            t = out(reg) _,
            options(nostack, nomem)
        )
    };
}

#[cfg(target_arch = "riscv64")]
fn vector_dump(buf: &mut [u8; VECTOR_BUF]) -> usize {
    let group: usize;
    unsafe {
        core::arch::asm!(
            ".option push",
            ".option arch, +v",
            "csrr {g}, vlenb",
            "slli {g}, {g}, 3",
            "bgtu {g}, {max}, 2f",
            "vs8r.v v0, ({b})",
            "add {t}, {b}, {g}",
            "vs8r.v v24, ({t})",
            "2:",
            ".option pop",
            g = out(reg) group,
            t = out(reg) _,
            max = in(reg) VECTOR_BUF / 2,
            b = in(reg) buf.as_mut_ptr(),
            options(nostack)
        )
    };
    group
}

#[cfg(target_arch = "x86_64")]
fn vector_fill(_seed: usize) {}

#[cfg(target_arch = "x86_64")]
fn vector_dump(_buf: &mut [u8; VECTOR_BUF]) -> usize {
    0
}

const VECTOR_BUF: usize = 1024;
const VECTOR_ROUNDS: usize = 100;
static VECTOR_RESULT: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

fn vector_matches(buf: &[u8; VECTOR_BUF], n: usize, seed: usize) -> bool {
    (0..n).all(|j| buf[j] == (seed + j) as u8 && buf[n + j] == (seed + 3 * j) as u8)
}

extern "C" fn vector_worker(i: usize) -> ! {
    let mut buf = [0xa5u8; VECTOR_BUF];
    let n = vector_dump(&mut buf);
    let mut result = if n == 0 || 2 * n > VECTOR_BUF {
        4
    } else if buf[..2 * n].iter().all(|&b| b == 0) {
        1
    } else {
        2
    };
    for round in 0..VECTOR_ROUNDS {
        if result != 1 {
            break;
        }
        let seed = i * 101 + round * 7;
        vector_fill(seed);
        microhx_sys::yield_now();
        for _ in 0..round % 5 * 100 {
            core::hint::spin_loop();
        }
        buf.fill(0);
        let n = vector_dump(&mut buf);
        if !vector_matches(&buf, n, seed) {
            result = 3;
        }
    }
    VECTOR_RESULT[i].store(result, Ordering::Release);
    microhx_sys::signal(NTFN.load(Ordering::Relaxed));
    loop {
        microhx_sys::yield_now();
    }
}

extern "C" fn vector_trespasser(_: usize) -> ! {
    let mut buf = [0u8; VECTOR_BUF];
    vector_dump(&mut buf);
    loop {
        microhx_sys::yield_now();
    }
}

fn test_vector(env: &mut Env) {
    let bytes = env.bi.vector_bytes;
    let probe = env.retype(ObjectType::Tcb, 0).unwrap();
    let frame = env.retype(ObjectType::SmallFrame, 0).unwrap();
    if bytes == 0 {
        let r = tcb_set_vector_state(probe, Some(frame));
        check!(
            r == Err(Error::IllegalOperation),
            "vector state without a vector unit gave {r:?}"
        );
        println!("  no vector unit");
        return;
    }
    check!(bytes <= 4096, "vector state of {bytes} bytes does not fit a page");
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    let r = tcb_set_vector_state(probe, Some(n));
    check!(
        r == Err(Error::InvalidCapability),
        "notification as vector state gave {r:?}"
    );
    tcb_set_vector_state(probe, Some(frame)).expect("bind vector state");
    tcb_set_vector_state(probe, None).expect("unbind vector state");
    NTFN.store(n, Ordering::Relaxed);
    let mut workers = [0; 2];
    for (i, w) in workers.iter_mut().enumerate() {
        let (tcb, stack) = env.thread(50, 0);
        let area = env.retype(ObjectType::SmallFrame, 0).unwrap();
        tcb_set_vector_state(tcb, Some(area)).expect("bind vector state");
        Env::start(tcb, vector_worker, stack, i);
        *w = tcb;
    }
    let fpu = env.spawn(fpu_worker, 0, 50, 0);
    while VECTOR_RESULT.iter().any(|r| r.load(Ordering::Acquire) == 0) {
        microhx_sys::wait(n);
    }
    workers.iter().chain([&fpu]).for_each(|&t| tcb_suspend(t).unwrap());
    for (i, r) in VECTOR_RESULT.iter().enumerate() {
        match r.load(Ordering::Acquire) {
            1 => {}
            2 => check!(false, "vector thread {i} saw leftover vector state at start"),
            3 => check!(false, "vector thread {i} lost its vector registers"),
            v => check!(false, "vector thread {i} could not read its vector length ({v})"),
        }
    }
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    let t = env.spawn(vector_trespasser, 0, 100, ep);
    let m = microhx_sys::recv(ep, reply);
    check!(
        m.label() == fault::USER_EXCEPTION,
        "vector use without vector state gave fault {}",
        m.label()
    );
    tcb_suspend(t).unwrap();
    println!("  {bytes} bytes of vector state per thread, two threads alternating, fpu thread alongside");
}

fn spawn_on(
    env: &mut Env,
    entry: extern "C" fn(usize) -> !,
    arg: usize,
    prio: usize,
    fault_ep: CPtr,
    cpu: usize,
) -> CPtr {
    env.spawn_on(entry, arg, prio, fault_ep, cpu).tcb
}

fn test_sched_control(env: &mut Env) {
    check!(
        env.bi.sched_control.len() == env.bi.num_nodes,
        "{} sched control caps for {} cpus",
        env.bi.sched_control.len(),
        env.bi.num_nodes
    );
    let n = env.cpus();
    let sc = env.retype(ObjectType::SchedContext, 0).unwrap();
    let last = env.control(n - 1);
    check!(
        sched_control_configure(last, sc, 1_000, 10_000, 2, 0).is_ok(),
        "configure on the last cpu rejected"
    );
    for (budget, period, extra) in [(20_000, 10_000, 0), (10, 10_000, 0), (1_000, 10_000, 100)] {
        let r = sched_control_configure(last, sc, budget, period, extra, 0);
        check!(
            r == Err(Error::RangeError),
            "budget {budget} period {period} refills {extra} gave {r:?}"
        );
    }
    check!(sched_context_consumed(sc) == Ok(0), "fresh sched context consumed time");
    let (limited, tighter) = (env.slot(), env.slot());
    let limit = |to, from, us| cnode_mint(SLOT_CNODE, to, 64, SLOT_CNODE, from, 64, Rights::ALL, us);
    check!(limit(limited, last, 5_000).is_ok(), "limiting a sched control");
    let r = sched_control_configure(limited, sc, 5_001, 5_001, 0, 0);
    check!(r == Err(Error::RangeError), "a period over the limit gave {r:?}");
    let r = sched_control_configure(limited, sc, 5_000, 5_000, 0, 0);
    check!(r.is_ok(), "a period at the limit gave {r:?}");
    let r = limit(tighter, limited, 6_000);
    check!(r == Err(Error::IllegalOperation), "loosening a limit gave {r:?}");
    check!(limit(tighter, limited, 0).is_ok(), "copying a limited sched control");
    let r = sched_control_configure(tighter, sc, 6_000, 6_000, 0, 0);
    check!(r == Err(Error::RangeError), "a copy lost its limit: {r:?}");
    let a = env.retype(ObjectType::Tcb, 0).unwrap();
    let b = env.retype(ObjectType::Tcb, 0).unwrap();
    tcb_set_sched_params(a, level(10), level(10), sc).expect("bind through sched params");
    let r = tcb_set_sched_params(b, level(10), level(10), sc);
    check!(
        r == Err(Error::IllegalOperation),
        "second thread on one sched context gave {r:?}"
    );
    let r = sched_context_bind(sc, b);
    check!(
        r == Err(Error::IllegalOperation),
        "binding a bound sched context gave {r:?}"
    );
    let r = sched_context_unbind_object(sc, b);
    check!(
        r == Err(Error::IllegalOperation),
        "unbinding a foreign thread gave {r:?}"
    );
    sched_context_unbind_object(sc, a).expect("unbind");
    sched_context_bind(sc, b).expect("rebind");
    sched_context_unbind(sc).expect("unbind all");
}

static BUDGET_SPINS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn budget_spinner(_: usize) -> ! {
    loop {
        BUDGET_SPINS.fetch_add(1, Ordering::Relaxed);
    }
}

static PARK: AtomicUsize = AtomicUsize::new(0);
static YIELD_TARGET_SC: AtomicUsize = AtomicUsize::new(0);
static YIELD_TARGET_RAN: AtomicUsize = AtomicUsize::new(0);
static YIELD_DENIED: AtomicUsize = AtomicUsize::new(0);
static YIELD_SEEN: AtomicUsize = AtomicUsize::new(0);

fn park() -> ! {
    loop {
        microhx_sys::wait(PARK.load(Ordering::Relaxed));
    }
}

extern "C" fn solo_spinner(ntfn: usize) -> ! {
    let c = microhx_sys::debug_clock();
    let end = c.now + c.frequency * 3 / 100;
    while microhx_sys::debug_clock().now < end {}
    microhx_sys::signal(ntfn);
    park()
}

fn test_solo_consumed(env: &mut Env) {
    PARK.store(env.retype(ObjectType::Notification, 0).unwrap(), Ordering::Relaxed);
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    let t = env.thread_on(200, 0, 0);
    let _ = sched_context_consumed(t.sc);
    Env::start(t.tcb, solo_spinner, t.stack, n);
    microhx_sys::wait(n);
    let used = sched_context_consumed(t.sc).unwrap();
    tcb_suspend(t.tcb).unwrap();
    println!("  a lone round-robin thread spinning for 30 ms was charged {used} us");
    check!(
        (25_000..=200_000).contains(&used),
        "lone thread was charged {used} us instead of about 30000"
    );
}

fn spin_charged(t: &Thread, ntfn: CPtr) {
    Env::start(t.tcb, solo_spinner, t.stack, ntfn);
    microhx_sys::wait(ntfn);
    tcb_suspend(t.tcb).unwrap();
}

fn test_sched_account(env: &mut Env) {
    PARK.store(env.retype(ObjectType::Notification, 0).unwrap(), Ordering::Relaxed);
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    let account = env.retype(ObjectType::SchedContext, 0).unwrap();
    let other = env.retype(ObjectType::SchedContext, 0).unwrap();
    let t = env.thread_on(200, 0, 0);
    check!(
        sched_context_set_account(account, account) == Err(Error::IllegalOperation),
        "a sched context became its own account"
    );
    check!(sched_context_total(account) == Ok(0), "fresh account has time");
    check!(
        sched_context_set_account(t.sc, account).is_ok(),
        "joining an account failed"
    );
    check!(
        sched_context_set_account(other, account).is_ok(),
        "second member refused"
    );
    check!(
        sched_context_set_account(account, other) == Err(Error::IllegalOperation),
        "an account joined another account"
    );
    check!(
        sched_context_set_account(other, t.sc) == Err(Error::IllegalOperation),
        "a member became an account"
    );
    spin_charged(&t, n);
    let own = sched_context_total(t.sc).unwrap();
    let pooled = sched_context_total(account).unwrap();
    println!("  a member spinning for 30 ms: own {own} us, account {pooled} us");
    check!(
        (25_000..=200_000).contains(&own),
        "member was charged {own} us instead of about 30000"
    );
    check!(
        pooled >= own,
        "account holds {pooled} us, less than its member's {own} us"
    );
    cnode_delete(SLOT_CNODE, other, 64).expect("delete a member");
    cnode_delete(SLOT_CNODE, account, 64).expect("delete an account with a live member");
    spin_charged(&t, n);
    let after = sched_context_total(t.sc).unwrap();
    check!(
        after > own,
        "member stopped counting after its account went away: {after} us"
    );
}

extern "C" fn yield_target(_: usize) -> ! {
    YIELD_TARGET_RAN.store(1, Ordering::Release);
    park()
}

extern "C" fn yielder(ntfn: usize) -> ! {
    let denied = matches!(sched_context_yield_to(SLOT_SCHED_CONTEXT), Err(Error::IllegalOperation));
    YIELD_DENIED.store(1 + denied as usize, Ordering::Release);
    let r = sched_context_yield_to(YIELD_TARGET_SC.load(Ordering::Relaxed));
    let seen = match r {
        Ok(_) => 1 + YIELD_TARGET_RAN.load(Ordering::Acquire),
        Err(_) => 0,
    };
    YIELD_SEEN.store(seen, Ordering::Release);
    microhx_sys::signal(ntfn);
    park()
}

extern "C" fn spin_forever(_: usize) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

fn test_cpu_use(env: &mut Env) {
    let control = env.control(0);
    let before = sched_control_cpu_use(control).expect("cpu use");
    let busy = [env.spawn(spin_forever, 0, 50, 0), env.spawn(spin_forever, 0, 60, 0)];
    let during = sched_control_cpu_use(control).expect("cpu use of a busy cpu");
    for tcb in busy {
        tcb_suspend(tcb).unwrap();
    }
    let after = sched_control_cpu_use(control).expect("cpu use of a quiet cpu");
    check!(
        during.others_runnable == before.others_runnable + 2,
        "two runnable threads moved the count from {} to {}",
        before.others_runnable,
        during.others_runnable
    );
    check!(
        after.others_runnable == before.others_runnable,
        "suspended threads still count: {}",
        after.others_runnable
    );
    check!(during.uptime_us >= before.uptime_us, "uptime went back");
}

fn test_yield_to(env: &mut Env) {
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    let target = env.thread_on(100, 0, 0);
    YIELD_TARGET_SC.store(target.sc, Ordering::Relaxed);
    let y = env.spawn(yielder, n, 100, 0);
    Env::start(target.tcb, yield_target, target.stack, 0);
    microhx_sys::wait(n);
    tcb_suspend(y).unwrap();
    tcb_suspend(target.tcb).unwrap();
    check!(
        YIELD_DENIED.load(Ordering::Acquire) == 2,
        "yield to a sched context above the caller's mcp was not refused"
    );
    match YIELD_SEEN.load(Ordering::Acquire) {
        2 => {}
        1 => check!(false, "yield to returned before the target ran"),
        _ => check!(false, "yield to failed"),
    }
}

fn test_budget(env: &mut Env) {
    let t = env.thread_on(254, 0, 0);
    sched_control_configure(env.control(0), t.sc, 2_000, 10_000, 4, 0).expect("sporadic");
    Env::start(t.tcb, budget_spinner, t.stack, 0);
    let _ = sched_context_consumed(t.sc);
    let start = microhx_sys::debug_clock();
    let window = start.frequency * 3 / 10;
    tcb_set_priority(SLOT_TCB, level(100), top()).expect("lower root");
    let mut rounds = 0usize;
    while microhx_sys::debug_clock().now < start.now + window {
        rounds += 1;
    }
    tcb_set_priority(SLOT_TCB, top(), top()).expect("raise root");
    let used = sched_context_consumed(t.sc).unwrap();
    tcb_suspend(t.tcb).unwrap();
    println!("  2 ms / 10 ms thread above the root task used {used} us of 300 ms, root ran {rounds} rounds");
    check!(BUDGET_SPINS.load(Ordering::Relaxed) > 0, "budgeted thread never ran");
    check!(rounds > 0, "root task starved under a budgeted thread");
    check!(
        (30_000..=90_000).contains(&used),
        "budgeted thread used {used} us instead of about 60000"
    );
}

static IDLE_NTFN: AtomicUsize = AtomicUsize::new(0);
static IDLE_ROUNDS: AtomicUsize = AtomicUsize::new(0);
static IDLE_GAP_US: AtomicUsize = AtomicUsize::new(0);
static IDLE_SENT: AtomicUsize = AtomicUsize::new(0);

extern "C" fn idle_long_gaps(_: usize) -> ! {
    let start = microhx_sys::debug_clock();
    let end = start.now + start.frequency / 5;
    while microhx_sys::debug_clock().now < end {
        BUDGET_SPINS.fetch_add(1, Ordering::Relaxed);
    }
    microhx_sys::signal(IDLE_NTFN.load(Ordering::Relaxed));
    park()
}

extern "C" fn idle_short_gaps(_: usize) -> ! {
    let freq = microhx_sys::debug_clock().frequency;
    let gap = freq * IDLE_GAP_US.load(Ordering::Relaxed) as u64 / 1_000_000;
    for _ in 0..IDLE_ROUNDS.load(Ordering::Relaxed) {
        let t = microhx_sys::debug_clock().now;
        while microhx_sys::debug_clock().now < t + gap {}
        IDLE_SENT.fetch_add(1, Ordering::Release);
        microhx_sys::signal(IDLE_NTFN.load(Ordering::Relaxed));
    }
    park()
}

fn test_idle(env: &mut Env) {
    use microhx_sys::abi::trace;
    let Some(first) = microhx_sys::debug_idle(0) else {
        check!(false, "no idle statistics for cpu 0");
        return;
    };
    check!(
        microhx_sys::debug_idle(4096).is_none(),
        "idle statistics for a cpu that does not exist"
    );
    let deep = first[trace::IDLE_DEEP_STATES];
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    IDLE_NTFN.store(n, Ordering::Relaxed);
    let before = (
        microhx_sys::debug_counters(0).unwrap(),
        microhx_sys::debug_idle(0).unwrap(),
    );
    let t = env.thread_on(200, 0, 0);
    sched_control_configure(env.control(0), t.sc, 1_000, 20_000, 0, 0).expect("sporadic");
    Env::start(t.tcb, idle_long_gaps, t.stack, 0);
    microhx_sys::wait(n);
    tcb_suspend(t.tcb).unwrap();
    let after = (
        microhx_sys::debug_counters(0).unwrap(),
        microhx_sys::debug_idle(0).unwrap(),
    );
    let long_idle = after.0[trace::COUNTER_IDLE] - before.0[trace::COUNTER_IDLE];
    let long_deep = after.1[trace::IDLE_DEEP] - before.1[trace::IDLE_DEEP];
    println!("  {deep} deep state(s); 1 ms / 20 ms thread: {long_idle} idle entries, {long_deep} deep");
    check!(
        long_idle >= 5,
        "cpu 0 idled {long_idle} times in 200 ms of a 1 ms / 20 ms thread"
    );
    if deep > 0 {
        check!(
            long_deep * 2 >= long_idle,
            "only {long_deep} of {long_idle} long idle periods went deep"
        );
    } else {
        check!(long_deep == 0, "{long_deep} deep entries without deep states");
    }
    if env.cpus() < 2 || deep == 0 {
        return;
    }
    const ROUNDS: usize = 300;
    IDLE_ROUNDS.store(ROUNDS, Ordering::Relaxed);
    IDLE_GAP_US.store(100, Ordering::Relaxed);
    let before = (
        microhx_sys::debug_counters(0).unwrap(),
        microhx_sys::debug_idle(0).unwrap(),
    );
    IDLE_SENT.store(0, Ordering::Relaxed);
    let helper = env.spawn_on(idle_short_gaps, 0, 200, 0, 1);
    while IDLE_SENT.load(Ordering::Acquire) < ROUNDS {
        microhx_sys::wait(n);
    }
    tcb_suspend(helper.tcb).unwrap();
    let after = (
        microhx_sys::debug_counters(0).unwrap(),
        microhx_sys::debug_idle(0).unwrap(),
    );
    let short_idle = after.0[trace::COUNTER_IDLE] - before.0[trace::COUNTER_IDLE];
    let short_deep = after.1[trace::IDLE_DEEP] - before.1[trace::IDLE_DEEP];
    let poll = after.1[trace::IDLE_POLL] - before.1[trace::IDLE_POLL];
    let early = after.1[trace::IDLE_EARLY] - before.1[trace::IDLE_EARLY];
    println!(
        "  100 us wake-ups from cpu 1: {short_idle} idle entries, {short_deep} deep, {poll} poll, {early} cut short"
    );
    check!(
        short_deep * 2 < short_idle.max(1),
        "prediction kept choosing deep states for 100 us gaps: {short_deep} of {short_idle}"
    );
}

fn test_passive_server(env: &mut Env) {
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    SERVER_EP.store(ep, Ordering::Relaxed);
    SERVER_REPLY.store(reply, Ordering::Relaxed);
    let last = env.cpus() - 1;
    let server = env.spawn_on(echo_server, 0, 200, 0, last);
    let r = microhx_sys::call(ep, &Msg::new(7, &[1, 0, 0, 0]));
    check!(r.mr[0] == 2, "active server answered {r:?}");
    sched_context_unbind(server.sc).expect("make the server passive");
    let _ = sched_context_consumed(server.sc);
    for i in 0..1000usize {
        let r = microhx_sys::call(ep, &Msg::new(7, &[i, i, 0, !i]));
        check!(
            r.label() == 8 && r.mr[0] == i + 1 && r.mr[2] == i * 3,
            "passive round {i}: {r:?}"
        );
    }
    let badged = env.slot();
    cnode_mint(SLOT_CNODE, badged, 64, SLOT_CNODE, ep, 64, Rights::ALL, 0x51).expect("mint");
    let r = microhx_sys::call(badged, &Msg::new(7, &[41, 0, 0, 0]));
    check!(r.mr[0] == 42 && r.mr[1] == 0x51, "badged passive call answered {r:?}");
    check!(
        sched_context_consumed(server.sc) == Ok(0),
        "passive server charged its own sched context"
    );
    tcb_suspend(server.tcb).unwrap();
}

static NS_N: AtomicUsize = AtomicUsize::new(0);
static NS_DONE: AtomicUsize = AtomicUsize::new(0);
static NS_COUNT: AtomicUsize = AtomicUsize::new(0);

extern "C" fn ntfn_handler(_: usize) -> ! {
    loop {
        microhx_sys::wait(NS_N.load(Ordering::Relaxed));
        NS_COUNT.fetch_add(1, Ordering::Relaxed);
        microhx_sys::signal(NS_DONE.load(Ordering::Relaxed));
    }
}

fn test_notification_sc(env: &mut Env) {
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    let done = env.retype(ObjectType::Notification, 0).unwrap();
    NS_N.store(n, Ordering::Relaxed);
    NS_DONE.store(done, Ordering::Relaxed);
    let h = env.spawn_on(ntfn_handler, 0, 255, 0, 0);
    microhx_sys::yield_now();
    sched_context_unbind(h.sc).expect("unbind handler");
    sched_context_bind(h.sc, n).expect("bind to notification");
    for i in 1..=5 {
        microhx_sys::signal(n);
        microhx_sys::wait(done);
        let seen = NS_COUNT.load(Ordering::Relaxed);
        check!(seen == i, "handler ran {seen} times after {i} signals");
    }
    sched_context_unbind_object(h.sc, n).expect("unbind notification");
    microhx_sys::signal(n);
    for _ in 0..10 {
        microhx_sys::yield_now();
    }
    check!(
        NS_COUNT.load(Ordering::Relaxed) == 5,
        "handler ran without a sched context"
    );
    tcb_suspend(h.tcb).unwrap();
}

const PAGE: usize = 4096;
const PHYS_NODES: usize = 512;
const PHYS_VA: usize = 0x3400_0000;
const PHYS_VA_END: usize = 0x3600_0000;

#[derive(Clone, Copy)]
struct PhysNode {
    base: usize,
    bits: usize,
    cap: CPtr,
    root: bool,
    child: usize,
    frame: CPtr,
    va: usize,
}

struct Phys {
    nodes: [PhysNode; PHYS_NODES],
    count: usize,
    next_va: usize,
}

struct PhysCell(core::cell::UnsafeCell<Phys>);

unsafe impl Sync for PhysCell {}

static PHYS: PhysCell = PhysCell(core::cell::UnsafeCell::new(Phys {
    nodes: [PhysNode {
        base: 0,
        bits: 0,
        cap: 0,
        root: false,
        child: 0,
        frame: 0,
        va: 0,
    }; PHYS_NODES],
    count: 0,
    next_va: PHYS_VA,
}));

fn phys() -> &'static mut Phys {
    unsafe { &mut *PHYS.0.get() }
}

impl Phys {
    fn push(&mut self, base: usize, bits: usize, cap: CPtr, root: bool) -> Option<usize> {
        if self.count == PHYS_NODES {
            return None;
        }
        self.nodes[self.count] = PhysNode {
            base,
            bits,
            cap,
            root,
            child: 0,
            frame: 0,
            va: 0,
        };
        self.count += 1;
        Some(self.count - 1)
    }
}

fn phys_leaf(env: &mut Env, pa: usize) -> Option<usize> {
    let p = phys();
    let contains = |base: usize, bits: usize| base <= pa && pa - base < 1usize << bits;
    let found = p.nodes[..p.count]
        .iter()
        .position(|n| n.root && contains(n.base, n.bits));
    let mut idx = match found {
        Some(i) => i,
        None => {
            let list = &env.bi.untyped_list[..env.bi.untyped.len()];
            let i = list
                .iter()
                .position(|u| u.is_device != 0 && contains(u.paddr, u.size_bits as usize))?;
            p.push(
                list[i].paddr,
                list[i].size_bits as usize,
                env.bi.untyped.start + i,
                true,
            )?
        }
    };
    while p.nodes[idx].bits > 12 {
        let node = p.nodes[idx];
        let half = 1usize << (node.bits - 1);
        if node.child == 0 {
            if p.count + 2 > PHYS_NODES {
                return None;
            }
            let low = env.slot();
            env.slot();
            untyped_retype(node.cap, ObjectType::Untyped, node.bits - 1, SLOT_CNODE, 0, 0, low, 2).ok()?;
            let child = p.push(node.base, node.bits - 1, low, false)?;
            p.push(node.base + half, node.bits - 1, low + 1, false)?;
            p.nodes[idx].child = child;
        }
        idx = p.nodes[idx].child + usize::from(pa - node.base >= half);
    }
    Some(idx)
}

fn device_frame(env: &mut Env, pa: usize) -> Option<CPtr> {
    let idx = phys_leaf(env, pa)?;
    let p = phys();
    if p.nodes[idx].frame == 0 {
        let frame = env.slot();
        untyped_retype(p.nodes[idx].cap, ObjectType::SmallFrame, 0, SLOT_CNODE, 0, 0, frame, 1).ok()?;
        p.nodes[idx].frame = frame;
    }
    Some(p.nodes[idx].frame)
}

fn phys_va(env: &mut Env, page: usize) -> Option<usize> {
    let frame = device_frame(env, page)?;
    let idx = phys_leaf(env, page).unwrap();
    let p = phys();
    if p.nodes[idx].va == 0 {
        if p.next_va >= PHYS_VA_END {
            return None;
        }
        let va = p.next_va;
        p.next_va += PAGE;
        env.map_frame(frame, va);
        p.nodes[idx].va = va;
    }
    Some(phys().nodes[idx].va)
}

fn phys_read(env: &mut Env, pa: usize, out: &mut [u8]) -> bool {
    let mut done = 0;
    while done < out.len() {
        let Some(at) = pa.checked_add(done) else { return false };
        let page = at & !(PAGE - 1);
        let Some(va) = phys_va(env, page) else {
            return false;
        };
        let n = (PAGE - (at - page)).min(out.len() - done);
        for i in 0..n {
            out[done + i] = unsafe { core::ptr::read_volatile((va + at - page + i) as *const u8) };
        }
        done += n;
    }
    true
}

fn le32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}

fn le64(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes(b[off..off + 8].try_into().unwrap())
}

fn test_firmware_tables(env: &mut Env) {
    if env.bi.fdt != 0 {
        let tree = unsafe { core::slice::from_raw_parts(env.bi.fdt as *const u8, env.bi.fdt_size) };
        let magic = u32::from_be_bytes(tree[..4].try_into().unwrap());
        let total = u32::from_be_bytes(tree[4..8].try_into().unwrap()) as usize;
        check!(magic == 0xd00d_feed, "device tree copy magic {magic:#x}");
        check!(
            total == env.bi.fdt_size,
            "device tree size {total} vs {}",
            env.bi.fdt_size
        );
        println!("  device tree copy at {:#x}, {} bytes", env.bi.fdt, total);
    }
    check!(
        cfg!(not(target_arch = "x86_64")) || env.bi.acpi_rsdp != 0,
        "no acpi on x86_64"
    );
    check!(
        env.bi.fdt != 0 || env.bi.acpi_rsdp != 0,
        "neither a device tree nor acpi reached the root task"
    );
    if env.bi.acpi_rsdp == 0 {
        return;
    }
    let mut rsdp = [0u8; 36];
    check!(phys_read(env, env.bi.acpi_rsdp, &mut rsdp), "rsdp unreadable");
    check!(&rsdp[..8] == b"RSD PTR ", "bad rsdp signature");
    check!(
        rsdp[..20].iter().fold(0u8, |a, &b| a.wrapping_add(b)) == 0,
        "bad rsdp checksum"
    );
    let (root, wide) = if rsdp[15] >= 2 && le64(&rsdp, 24) != 0 {
        (le64(&rsdp, 24) as usize, true)
    } else {
        (le32(&rsdp, 16) as usize, false)
    };
    let mut header = [0u8; 36];
    check!(phys_read(env, root, &mut header), "root table unreadable");
    let len = (le32(&header, 4) as usize).clamp(36, 36 + 64 * 8);
    let mut table = [0u8; 36 + 64 * 8];
    check!(phys_read(env, root, &mut table[..len]), "root table unreadable");
    let step = if wide { 8 } else { 4 };
    let mut tables = 0;
    let mut ecam = None;
    for off in (36..len).step_by(step) {
        let pa = if wide {
            le64(&table, off) as usize
        } else {
            le32(&table, off) as usize
        };
        let mut h = [0u8; 36];
        if !phys_read(env, pa, &mut h) {
            continue;
        }
        tables += 1;
        if &h[..4] == b"MCFG" && le32(&h, 4) >= 60 {
            let mut entry = [0u8; 16];
            if phys_read(env, pa + 44, &mut entry) {
                ecam = Some((le64(&entry, 0) as usize, entry[10]));
            }
        }
    }
    check!(tables > 0, "acpi root table lists no tables");
    let Some((base, bus_start)) = ecam else {
        println!("  acpi: {tables} tables, no mcfg");
        return;
    };
    check!(bus_start == 0, "ecam starts at bus {bus_start}");
    let mut id = [0u8; 4];
    check!(phys_read(env, base, &mut id), "ecam at {base:#x} unreadable");
    let (vendor, device) = (u16::from_le_bytes([id[0], id[1]]), u16::from_le_bytes([id[2], id[3]]));
    check!(
        vendor != 0xffff && vendor != 0,
        "no pci host bridge at {base:#x}: {vendor:#x}"
    );
    println!("  acpi: {tables} tables, mcfg ecam at {base:#x}, host bridge {vendor:04x}:{device:04x}");
}

const DEVICE_VA: usize = 0x3200_0000;

#[cfg(target_arch = "x86_64")]
const PROBE: (&str, usize, u32, u32) = ("hpet", 0xfed0_0000, 0xffff_0000, 0x8086_0000);
#[cfg(target_arch = "aarch64")]
const PROBE: (&str, usize, u32, u32) = ("virtio-mmio", 0x0a00_0000, u32::MAX, 0x7472_6976);
#[cfg(target_arch = "riscv64")]
const PROBE: (&str, usize, u32, u32) = ("virtio-mmio", 0x1000_1000, u32::MAX, 0x7472_6976);

fn test_device_memory(env: &mut Env) {
    let list = &env.bi.untyped_list[..env.bi.untyped.len()];
    let devices = list.iter().filter(|u| u.is_device != 0).count();
    check!(devices > 0, "no device untyped handed to the root task");
    let ram_hit = list.iter().find(|u| u.is_device != 0).and_then(|d| {
        list.iter().find(|r| {
            r.is_device == 0 && r.paddr < d.paddr + (1 << d.size_bits) && d.paddr < r.paddr + (1 << r.size_bits)
        })
    });
    check!(ram_hit.is_none(), "device untyped overlaps ram");
    let dev_idx = list.iter().position(|u| u.is_device != 0).unwrap();
    let tcb_slot = env.slot();
    let r = untyped_retype(
        env.bi.untyped.start + dev_idx,
        ObjectType::Tcb,
        0,
        SLOT_CNODE,
        0,
        0,
        tcb_slot,
        1,
    );
    check!(
        r == Err(Error::InvalidArgument),
        "kernel object from device memory gave {r:?}"
    );
    let (name, pa, mask, want) = PROBE;
    let Some(frame) = device_frame(env, pa) else {
        check!(false, "no device untyped covers the {name} at {pa:#x}");
        return;
    };
    check!(
        frame_address(frame) == Ok(pa),
        "device frame landed at {:?}",
        frame_address(frame)
    );
    env.map_frame(frame, DEVICE_VA);
    let v = unsafe { core::ptr::read_volatile(DEVICE_VA as *const u32) };
    check!(v & mask == want, "{name} id register reads {v:#x}");
    frame_unmap(frame).expect("unmap device frame");
    println!("  {devices} device untyped caps, {name} at {pa:#x} reads {v:#x}");
}

#[cfg(target_arch = "x86_64")]
fn rtc_read(ports: CPtr, reg: u8) -> u8 {
    io_port_out8(ports, 0x70, reg).expect("rtc select");
    io_port_in8(ports, 0x71).expect("rtc read")
}

#[cfg(target_arch = "x86_64")]
fn rtc_write(ports: CPtr, reg: u8, v: u8) {
    io_port_out8(ports, 0x70, reg).expect("rtc select");
    io_port_out8(ports, 0x71, v).expect("rtc write");
}

#[cfg(target_arch = "riscv64")]
const MSI_PROBE: usize = 200;
#[cfg(target_arch = "riscv64")]
const GOLDFISH_RTC: (usize, usize) = (0x0010_1000, 11);

#[cfg(not(target_arch = "x86_64"))]
fn test_hw_interrupts(env: &mut Env) {
    let msi = env.slot();
    #[cfg(target_arch = "riscv64")]
    let probe = MSI_PROBE;
    #[cfg(not(target_arch = "riscv64"))]
    let probe = 1024;
    let r = irq_control_get_msi(SLOT_IRQ_CONTROL, probe, 0, SLOT_CNODE, msi, 64);
    let issued = match r {
        Err(Error::IllegalOperation) => None,
        Ok((addr, data)) => {
            if cfg!(target_arch = "riscv64") {
                check!(addr != 0 && addr & (PAGE - 1) == 0, "imsic interrupt file {addr:#x}");
                check!(data == probe, "msi data {data:#x} for irq {probe}");
            } else {
                check!(addr & 0xffff == 0x40, "its translater {addr:#x}");
                check!(data == 0, "its event {data:#x} for irq {probe}");
            }
            let other = env.slot();
            let r = irq_control_get_msi(SLOT_IRQ_CONTROL, probe, 0, SLOT_CNODE, other, 64);
            check!(r == Err(Error::RevokeFirst), "msi issued twice: {r:?}");
            let r = irq_control_get_msi(SLOT_IRQ_CONTROL, 5, 0, SLOT_CNODE, other, 64);
            check!(r == Err(Error::RangeError), "wired line as msi gave {r:?}");
            let r = irq_control_get(SLOT_IRQ_CONTROL, probe + 1, SLOT_CNODE, other, 64);
            check!(
                r == Err(Error::IllegalOperation) || r == Err(Error::RangeError),
                "msi id as wired line gave {r:?}"
            );
            cnode_delete(SLOT_CNODE, msi, 64).expect("delete msi");
            Some((addr, data))
        }
        Err(e) => {
            check!(false, "msi request failed with {e:?}");
            None
        }
    };
    #[cfg(target_arch = "riscv64")]
    test_goldfish_rtc(env, issued);
    #[cfg(not(target_arch = "riscv64"))]
    let _ = (env, issued);
}

#[cfg(target_arch = "riscv64")]
fn test_goldfish_rtc(env: &mut Env, msi: Option<(usize, usize)>) {
    let (pa, irq) = GOLDFISH_RTC;
    let va = phys_va(env, pa).expect("goldfish rtc page");
    let read = |off: usize| unsafe { core::ptr::read_volatile((va + off) as *const u32) };
    let write = |off: usize, v: u32| unsafe { core::ptr::write_volatile((va + off) as *mut u32, v) };
    let handler = env.slot();
    irq_control_get(SLOT_IRQ_CONTROL, irq, SLOT_CNODE, handler, 64).expect("rtc irq");
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    irq_handler_set_notification(handler, n).expect("rtc notification");
    write(0x10, 1);
    let start = microhx_sys::debug_clock();
    for _ in 0..8 {
        let low = read(0x00) as u64;
        let now = (read(0x04) as u64) << 32 | low;
        let alarm = now + 500_000;
        write(0x0c, (alarm >> 32) as u32);
        write(0x08, alarm as u32);
        microhx_sys::wait(n);
        write(0x1c, 1);
        irq_handler_ack(handler).expect("ack");
    }
    let end = microhx_sys::debug_clock();
    write(0x10, 0);
    write(0x14, 1);
    write(0x1c, 1);
    cnode_delete(SLOT_CNODE, handler, 64).expect("delete handler");
    let us = (end.now - start.now) * 1_000_000 / start.frequency;
    match msi {
        Some((addr, _)) => {
            println!("  8 goldfish rtc alarms through the aplic and imsic in {us} us, msi file {addr:#x}")
        }
        None => println!("  8 goldfish rtc alarms through the wired interrupt controller in {us} us"),
    }
}

#[cfg(target_arch = "x86_64")]
fn test_hw_interrupts(env: &mut Env) {
    let msi = env.slot();
    let r = irq_control_get_msi(SLOT_IRQ_CONTROL, 64, 0, SLOT_CNODE, msi, 64);
    let (addr, data) = r.expect("msi vector");
    check!(addr & 0xfff0_0000 == 0xfee0_0000, "msi address {addr:#x}");
    check!(data == 64 + 32, "msi data {data:#x}");
    let other = env.slot();
    let r = irq_control_get_msi(SLOT_IRQ_CONTROL, 64, 0, SLOT_CNODE, other, 64);
    check!(r == Err(Error::RevokeFirst), "msi vector issued twice: {r:?}");
    let r = irq_control_get_msi(SLOT_IRQ_CONTROL, 10, 0, SLOT_CNODE, other, 64);
    check!(r == Err(Error::RangeError), "ioapic line as msi gave {r:?}");
    let r = irq_control_get(SLOT_IRQ_CONTROL, 70, SLOT_CNODE, other, 64);
    check!(
        r == Err(Error::IllegalOperation),
        "msi vector as ioapic line gave {r:?}"
    );

    let ports = env.slot();
    io_port_control_issue(SLOT_IO_PORT_CONTROL, 0x70, 0x71, SLOT_CNODE, ports, 64).expect("rtc ports");
    let handler = env.slot();
    irq_control_get(SLOT_IRQ_CONTROL, 8, SLOT_CNODE, handler, 64).expect("rtc irq");
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    irq_handler_set_notification(handler, n).expect("rtc notification");
    let b = rtc_read(ports, 0x0b);
    rtc_write(ports, 0x0b, b | 0x40);
    rtc_read(ports, 0x0c);
    let start = microhx_sys::debug_clock();
    for _ in 0..8 {
        microhx_sys::wait(n);
        rtc_read(ports, 0x0c);
        irq_handler_ack(handler).expect("ack");
    }
    let end = microhx_sys::debug_clock();
    rtc_write(ports, 0x0b, b & !0x40);
    rtc_read(ports, 0x0c);
    cnode_delete(SLOT_CNODE, handler, 64).expect("delete handler");
    cnode_delete(SLOT_CNODE, ports, 64).expect("delete ports");
    cnode_delete(SLOT_CNODE, msi, 64).expect("delete msi");
    let us = (end.now - start.now) * 1_000_000 / start.frequency;
    println!("  8 rtc periodic interrupts through the ioapic in {us} us, msi {addr:#x}/{data:#x}");
}

const CHAIN_LEN: usize = 3000;

fn test_cnode_chain(env: &mut Env) {
    let pool = env.retype(ObjectType::Untyped, 18).expect("chain untyped");
    let head = env.slot();
    let fresh = env.slot();
    untyped_retype(pool, ObjectType::CNode, 1, SLOT_CNODE, 0, 0, head, 1).expect("first link");
    for i in 1..CHAIN_LEN {
        untyped_retype(pool, ObjectType::CNode, 1, SLOT_CNODE, 0, 0, fresh, 1).expect("link");
        cnode_move(fresh, 0, 1, SLOT_CNODE, head, 64).unwrap_or_else(|e| panic!("link {i}: {e:?}"));
        cnode_move(SLOT_CNODE, head, 64, SLOT_CNODE, fresh, 64).expect("new head");
    }
    let tcb = env.retype(ObjectType::Tcb, 0).unwrap();
    cnode_move(SLOT_CNODE, fresh, 64, SLOT_CNODE, head, 64).expect("park head");
    tcb_set_space(tcb, 0, fresh, SLOT_VSPACE).expect("tcb holds the chain");
    cnode_delete(SLOT_CNODE, fresh, 64).expect("drop the chain head");
    cnode_delete(SLOT_CNODE, tcb, 64).expect("delete a tcb owning a chain of cnodes");
    cnode_revoke(SLOT_CNODE, pool, 64).expect("revoke the pool");
    untyped_retype(pool, ObjectType::CNode, 12, SLOT_CNODE, 0, 0, head, 1).expect("pool reusable");
    cnode_delete(SLOT_CNODE, head, 64).unwrap();
    println!("  {CHAIN_LEN} nested cnodes torn down through a tcb");
}

const PREEMPT_BITS: usize = 14;
const PREEMPT_VA: usize = 0x3500_0000;
static SPIN: AtomicUsize = AtomicUsize::new(0);

extern "C" fn preempt_spinner(_: usize) -> ! {
    loop {
        SPIN.fetch_add(1, Ordering::Relaxed);
    }
}

fn fill_notifications(pool: CPtr, node: CPtr) {
    for chunk in 0..(1 << PREEMPT_BITS) / 256 {
        untyped_retype(
            pool,
            ObjectType::Notification,
            0,
            SLOT_CNODE,
            node,
            64,
            chunk * 256,
            256,
        )
        .unwrap_or_else(|e| panic!("notifications {chunk}: {e:?}"));
    }
}

fn timed(f: impl FnOnce()) -> (u64, usize, usize) {
    use microhx_sys::abi::trace;
    let before = microhx_sys::debug_counters(trace::ALL_CPUS).expect("counters")[trace::COUNTER_PREEMPTIONS];
    let spin = SPIN.load(Ordering::Relaxed);
    let start = microhx_sys::debug_clock();
    f();
    let end = microhx_sys::debug_clock();
    let spun = SPIN.load(Ordering::Relaxed) - spin;
    let after = microhx_sys::debug_counters(trace::ALL_CPUS).expect("counters")[trace::COUNTER_PREEMPTIONS];
    (
        (end.now - start.now) * 1_000_000 / start.frequency,
        after - before,
        spun,
    )
}

fn test_preempt(env: &mut Env) {
    let pool = env.retype(ObjectType::Untyped, 21).expect("preempt pool");
    let node = env.slot();
    untyped_retype(pool, ObjectType::CNode, PREEMPT_BITS, SLOT_CNODE, 0, 0, node, 1).expect("big cnode");
    fill_notifications(pool, node);

    let sp = env.thread_on(254, 0, 0);
    sched_control_configure(env.control(0), sp.sc, 300, 2_000, 2, 0).expect("spinner sc");
    tcb_set_priority(SLOT_TCB, level(100), top()).expect("lower root");
    Env::start(sp.tcb, preempt_spinner, sp.stack, 0);

    let (del_us, del_pre, del_spun) = timed(|| cnode_delete(SLOT_CNODE, node, 64).expect("delete the big cnode"));
    let r = untyped_retype(pool, ObjectType::CNode, PREEMPT_BITS, SLOT_CNODE, 0, 0, node, 1);
    check!(r.is_ok(), "pool after deleting its only cnode: {r:?}");
    let (rev_us, rev_pre, _) = timed(|| cnode_revoke(SLOT_CNODE, pool, 64).expect("revoke the pool"));

    untyped_retype(pool, ObjectType::CNode, PREEMPT_BITS, SLOT_CNODE, 0, 0, node, 1).expect("cnode again");
    fill_notifications(pool, node);
    let (rev2_us, rev2_pre, _) = timed(|| cnode_revoke(SLOT_CNODE, pool, 64).expect("revoke a full pool"));
    let r = cnode_delete(SLOT_CNODE, node, 64);
    check!(r.is_ok(), "slot of a revoked cnode: {r:?}");

    let frame = env.slot();
    untyped_retype(pool, ObjectType::LargeFrame, 0, SLOT_CNODE, 0, 0, frame, 1).expect("dirty frame");
    env.map_frame(frame, PREEMPT_VA);
    unsafe { core::ptr::write_bytes(PREEMPT_VA as *mut u8, 0xa5, 1 << 21) };
    cnode_revoke(SLOT_CNODE, pool, 64).expect("revoke the dirty frame");
    let (reset_us, reset_pre, _) = timed(|| {
        untyped_retype(pool, ObjectType::LargeFrame, 0, SLOT_CNODE, 0, 0, frame, 1).expect("frame after reset")
    });
    env.map_frame(frame, PREEMPT_VA);
    let words = unsafe { core::slice::from_raw_parts(PREEMPT_VA as *const u64, (1 << 21) / 8) };
    let dirty = words.iter().position(|&w| w != 0);
    check!(
        dirty.is_none(),
        "reset left {:#x} at word {}",
        words[dirty.unwrap_or(0)],
        dirty.unwrap_or(0)
    );
    cnode_revoke(SLOT_CNODE, pool, 64).expect("revoke the clean frame");
    tcb_suspend(sp.tcb).unwrap();
    tcb_set_priority(SLOT_TCB, top(), top()).expect("raise root");

    println!(
        "  {} slots: delete {del_us} us ({del_pre} preemptions, spinner {}), revoke {rev_us}/{rev2_us} us ({rev_pre}/{rev2_pre}), 2 MiB reset {reset_us} us ({reset_pre})",
        1 << PREEMPT_BITS,
        if del_spun > 0 { "ran" } else { "idle" }
    );
    let total = del_pre + rev2_pre + reset_pre;
    let long = del_us.max(rev2_us).max(reset_us);
    check!(long < 4_000 || total > 0, "no preemption in {long} us of kernel work");
    check!(
        del_pre == 0 || del_spun > 0,
        "preempted delete did not let the spinner run"
    );
}

const FUZZ_BITS: usize = 6;
const FUZZ_DEBUG_SLOT: usize = (1 << FUZZ_BITS) - 1;
const FUZZ_TARGET: usize = parse_env(option_env!("MICROHX_FUZZ"), 40_000);
const FUZZ_SEED: usize = parse_env(option_env!("MICROHX_FUZZ_SEED"), 1);
const FUZZ_GUIDED: bool = parse_env(option_env!("MICROHX_FUZZ_GUIDED"), 1) != 0;

const fn parse_env(v: Option<&str>, default: usize) -> usize {
    let Some(v) = v else { return default };
    let b = v.as_bytes();
    let mut n = 0;
    let mut i = 0;
    while i < b.len() {
        n = n * 10 + (b[i] - b'0') as usize;
        i += 1;
    }
    n
}

const FUZZ_GROUPS: [&[usize]; 13] = [
    &[1],
    &[16, 17, 18, 19, 20, 21, 22],
    &[0],
    &[0],
    &[0],
    &[0],
    &[2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 15],
    &[65, 66, 67, 68],
    &[34, 35, 36],
    &[32, 33],
    &[38],
    &[64],
    &[1],
];
const FUZZERS: usize = 4;
static FUZZ_ITER: [AtomicUsize; FUZZERS] = [const { AtomicUsize::new(0) }; FUZZERS];
static FUZZ_OK: AtomicUsize = AtomicUsize::new(0);
static FUZZ_BUF: [AtomicUsize; FUZZERS] = [const { AtomicUsize::new(0) }; FUZZERS];
static TICK_N: AtomicUsize = AtomicUsize::new(0);

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn arg(&mut self) -> usize {
        match self.below(10) {
            0 => self.next() as usize,
            1 => 1 << self.below(64),
            2 => self.below(16) << 12,
            3 => 64,
            4 => usize::MAX,
            5 => self.below(13),
            6 => self.below(25),
            _ => self.below(1 << FUZZ_BITS),
        }
    }
}

const FUZZ_LABELS: [usize; 54] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 15, 16, 17, 18, 19, 20, 21, 22, 32, 33, 34, 35, 36, 37, 38, 48, 49,
    50, 51, 52, 64, 65, 66, 67, 68, 80, 81, 82, 83, 84, 85, 86, 1, 16, 17, 20, 21, 65, 99, 4096,
];

const FUZZ_SYSCALLS: [Syscall; 10] = [
    Syscall::Call,
    Syscall::Call,
    Syscall::Call,
    Syscall::Call,
    Syscall::Call,
    Syscall::Call,
    Syscall::NbSend,
    Syscall::NbRecv,
    Syscall::NbWait,
    Syscall::Yield,
];

const FUZZ_BLOCKING: [Syscall; 5] = [
    Syscall::Send,
    Syscall::Recv,
    Syscall::ReplyRecv,
    Syscall::Wait,
    Syscall::Call,
];

use microhx_sys::abi::message::MSG_MAX_EXTRA_CAPS;

#[derive(Clone, Copy)]
struct FuzzCall {
    block: bool,
    number: usize,
    cptr: usize,
    info: usize,
    reply: usize,
    mr: [usize; 4],
    msg: [usize; 12],
    caps: [usize; MSG_MAX_EXTRA_CAPS],
}

const FUZZ_FIELDS: usize = 4 + 4 + 12 + MSG_MAX_EXTRA_CAPS;
const CORPUS_LEN: usize = 64;

struct Corpus {
    calls: [FuzzCall; CORPUS_LEN],
    len: usize,
    next: usize,
}

struct Corpora(core::cell::UnsafeCell<[Corpus; FUZZERS]>);

unsafe impl Sync for Corpora {}

static CORPORA: Corpora = Corpora(core::cell::UnsafeCell::new(
    [const {
        Corpus {
            calls: [FuzzCall {
                block: false,
                number: 0,
                cptr: 0,
                info: 0,
                reply: 0,
                mr: [0; 4],
                msg: [0; 12],
                caps: [0; MSG_MAX_EXTRA_CAPS],
            }; CORPUS_LEN],
            len: 0,
            next: 0,
        }
    }; FUZZERS],
));
static FUZZ_FOUND: AtomicUsize = AtomicUsize::new(0);

impl FuzzCall {
    fn fresh(rng: &mut Rng) -> Self {
        let mut msg = [0; 12];
        msg.iter_mut().for_each(|m| *m = rng.arg());
        let mut caps = [0; MSG_MAX_EXTRA_CAPS];
        caps.iter_mut().for_each(|c| *c = rng.below(1 << FUZZ_BITS));
        let blocking = rng.below(300) == 0;
        let number = if blocking {
            FUZZ_BLOCKING[rng.below(FUZZ_BLOCKING.len())]
        } else {
            FUZZ_SYSCALLS[rng.below(FUZZ_SYSCALLS.len())]
        } as usize;
        let smart = rng.below(2) == 0;
        let slot = 1 + rng.below(12);
        let label = if smart {
            let g = FUZZ_GROUPS[slot];
            g[rng.below(g.len())]
        } else {
            FUZZ_LABELS[rng.below(FUZZ_LABELS.len())]
        };
        let info = if rng.below(20) == 0 {
            rng.next() as usize
        } else {
            MessageInfo::new(label, 0, rng.below(4), rng.below(14)).0
        };
        let cptr = if smart {
            slot
        } else if rng.below(30) == 0 {
            rng.arg()
        } else {
            rng.below(16)
        };
        let mr = [rng.arg(), rng.arg(), rng.arg(), rng.arg()];
        Self {
            block: blocking,
            number,
            cptr,
            info,
            reply: rng.below(16),
            mr,
            msg,
            caps,
        }
    }

    fn blocking(&self) -> bool {
        self.block
    }

    fn mutate(&mut self, rng: &mut Rng) {
        for _ in 0..1 + rng.below(3) {
            let field = rng.below(FUZZ_FIELDS);
            let value = match rng.below(4) {
                0 => None,
                _ => Some(rng.arg()),
            };
            let target = match field {
                0 => {
                    self.number = FUZZ_SYSCALLS[rng.below(FUZZ_SYSCALLS.len())] as usize;
                    continue;
                }
                1 => &mut self.cptr,
                2 => {
                    let m = MessageInfo(self.info);
                    self.info = match rng.below(3) {
                        0 => MessageInfo::new(FUZZ_LABELS[rng.below(FUZZ_LABELS.len())], 0, m.extra_caps(), m.length()),
                        1 => MessageInfo::new(m.label(), 0, rng.below(4), rng.below(14)),
                        _ => MessageInfo(self.info ^ 1 << rng.below(64)),
                    }
                    .0;
                    continue;
                }
                3 => &mut self.reply,
                f if f < 8 => &mut self.mr[f - 4],
                f if f < 20 => &mut self.msg[f - 8],
                f => &mut self.caps[f - 20],
            };
            *target = value.unwrap_or(*target ^ 1 << rng.below(64));
        }
    }

    fn run(&self, buf: &mut microhx_sys::abi::IpcBuffer) -> Msg {
        buf.msg[4..16].copy_from_slice(&self.msg);
        buf.caps_or_badges.copy_from_slice(&self.caps);
        let mut cptr = self.cptr;
        if !self.blocking() && self.number == Syscall::Call as usize && (cptr == 2 || cptr == 3) {
            cptr += 8;
        }
        microhx_sys::raw_syscall(self.number, cptr, self.info, self.mr, self.reply)
    }
}

extern "C" fn fuzzer(arg: usize) -> ! {
    let (seed, me) = (arg >> 8, arg & 0xff);
    let mut rng = Rng((seed as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let buf = unsafe { &mut *(FUZZ_BUF[me].load(Ordering::Relaxed) as *mut microhx_sys::abi::IpcBuffer) };
    let corpus = unsafe { &mut (*CORPORA.0.get())[me] };
    let guided = FUZZ_GUIDED && microhx_sys::debug_coverage_with(FUZZ_DEBUG_SLOT).edges != 0;
    loop {
        let call = if guided && corpus.len != 0 && rng.below(2) == 0 {
            let mut c = corpus.calls[rng.below(corpus.len)];
            c.mutate(&mut rng);
            c
        } else {
            FuzzCall::fresh(&mut rng)
        };
        if call.run(buf).label() == 0 {
            FUZZ_OK.fetch_add(1, Ordering::Relaxed);
        }
        if guided && microhx_sys::debug_coverage_with(FUZZ_DEBUG_SLOT).new != 0 && !call.blocking() {
            corpus.calls[corpus.next] = call;
            corpus.next = (corpus.next + 1) % CORPUS_LEN;
            corpus.len = (corpus.len + 1).min(CORPUS_LEN);
            FUZZ_FOUND.fetch_add(1, Ordering::Relaxed);
        }
        FUZZ_ITER[me].fetch_add(1, Ordering::Relaxed);
    }
}

extern "C" fn ticker(period: usize) -> ! {
    let n = TICK_N.load(Ordering::Relaxed);
    loop {
        let start = microhx_sys::debug_clock();
        let end = start.now + period as u64;
        while microhx_sys::debug_clock().now < end {}
        microhx_sys::signal(n);
    }
}

struct FuzzObjects {
    cnode: CPtr,
    objects: [CPtr; 9],
    control: CPtr,
}

fn fuzz_populate(env: &mut Env, f: &FuzzObjects) {
    for slot in 0..1 << FUZZ_BITS {
        let _ = cnode_revoke(f.cnode, slot, 64);
        let _ = cnode_delete(f.cnode, slot, 64);
    }
    cnode_copy(f.cnode, 1, 64, SLOT_CNODE, f.cnode, 64, Rights::ALL).expect("fuzz cnode self");
    for (i, &o) in f.objects.iter().enumerate() {
        cnode_copy(f.cnode, 2 + i, 64, SLOT_CNODE, o, 64, Rights::ALL).expect("fuzz object");
    }
    cnode_copy(f.cnode, 11, 64, SLOT_CNODE, f.control, 64, Rights::ALL).expect("fuzz sched control");
    cnode_copy(
        f.cnode,
        FUZZ_DEBUG_SLOT,
        64,
        SLOT_CNODE,
        env.bi.debug_control,
        64,
        Rights::ALL,
    )
    .expect("fuzz debug control");
    untyped_retype(env.ut, ObjectType::Untyped, 16, f.cnode, 0, 0, 12, 1).expect("fuzz untyped");
}

fn test_fuzz(env: &mut Env) {
    let vspace = env.retype(ObjectType::VSpace, 0).unwrap();
    asid_pool_assign(SLOT_ASID_POOL, vspace).expect("fuzz vspace asid");
    let sc = env.retype(ObjectType::SchedContext, 0).unwrap();
    sched_control_configure(env.control(0), sc, 1_000, 5_000, 2, 0x5).expect("fuzz sc");
    let badged = env.slot();
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    cnode_mint(SLOT_CNODE, badged, 64, SLOT_CNODE, ep, 64, Rights::ALL, 0x99).unwrap();
    let objects = [
        ep,
        badged,
        env.retype(ObjectType::Notification, 0).unwrap(),
        env.retype(ObjectType::Reply, 0).unwrap(),
        env.retype(ObjectType::Tcb, 0).unwrap(),
        sc,
        env.retype(ObjectType::SmallFrame, 0).unwrap(),
        {
            let pt = env.retype(ObjectType::PageTable, 0).unwrap();
            page_table_map(pt, vspace, 0x4000_0000).expect("fuzz page table");
            pt
        },
        vspace,
    ];
    let count = env.bi.num_nodes.min(FUZZERS);
    let mut sets: [Option<FuzzObjects>; FUZZERS] = [const { None }; FUZZERS];
    let mut threads: [Option<Thread>; FUZZERS] = [const { None }; FUZZERS];
    for cpu in 0..count {
        let raw = env.retype(ObjectType::CNode, FUZZ_BITS).unwrap();
        let cnode = env.slot();
        cnode_mint(SLOT_CNODE, cnode, 64, SLOT_CNODE, raw, 64, Rights::ALL, 64 - FUZZ_BITS).expect("guarded cnode");
        let f = FuzzObjects {
            cnode,
            objects,
            control: env.control(cpu),
        };
        fuzz_populate(env, &f);
        let fz = env.in_cluster(env.cluster_of(cpu), |e| e.thread_on(100, 0, cpu));
        FUZZ_BUF[cpu].store(THREAD_IPC_BASE + (env.threads - 1) * 0x1000, Ordering::Relaxed);
        tcb_set_space(fz.tcb, 0, cnode, SLOT_VSPACE).expect("fuzzer cspace");
        sets[cpu] = Some(f);
        threads[cpu] = Some(fz);
    }

    let tick = env.retype(ObjectType::Notification, 0).unwrap();
    TICK_N.store(tick, Ordering::Relaxed);
    let clock = microhx_sys::debug_clock();
    let tk = env.thread_on(254, 0, 0);
    sched_control_configure(env.control(0), tk.sc, 1_000, 10_000, 2, 0).expect("ticker sc");
    Env::start(tk.tcb, ticker, tk.stack, (clock.frequency / 100) as usize);

    let baseline = microhx_sys::debug_coverage().total;
    let mut seeds = [0usize; FUZZERS];
    for (cpu, t) in threads.iter().enumerate().take(count) {
        let t = t.as_ref().unwrap();
        seeds[cpu] = FUZZ_SEED + cpu * 1_000_003;
        Env::start(t.tcb, fuzzer, t.stack, seeds[cpu] << 8 | cpu);
    }
    let total = || FUZZ_ITER.iter().map(|c| c.load(Ordering::Relaxed)).sum::<usize>();
    let deadline = clock.now + clock.frequency * (20 + FUZZ_TARGET as u64 / 2_000);
    let mut last = [0usize; FUZZERS];
    let mut restarts = 0;
    loop {
        microhx_sys::wait(tick);
        if total() >= FUZZ_TARGET || microhx_sys::debug_clock().now > deadline {
            break;
        }
        for cpu in 0..count {
            let it = FUZZ_ITER[cpu].load(Ordering::Relaxed);
            if it != last[cpu] {
                last[cpu] = it;
                continue;
            }
            let t = threads[cpu].as_ref().unwrap();
            tcb_suspend(t.tcb).expect("stop fuzzer");
            fuzz_populate(env, sets[cpu].as_ref().unwrap());
            seeds[cpu] += 1;
            restarts += 1;
            Env::start(t.tcb, fuzzer, t.stack, seeds[cpu] << 8 | cpu);
        }
    }
    for t in threads.iter().take(count) {
        tcb_suspend(t.as_ref().unwrap().tcb).unwrap();
    }
    tcb_suspend(tk.tcb).unwrap();
    for f in sets.iter().take(count) {
        fuzz_populate(env, f.as_ref().unwrap());
    }
    let it = total();
    println!(
        "  {it} random syscalls on {count} cpu(s), {} succeeded, {restarts} restarts after a fuzzer blocked",
        FUZZ_OK.load(Ordering::Relaxed)
    );
    let cov = microhx_sys::debug_coverage();
    if cov.edges != 0 {
        println!(
            "  kernel edge coverage {} of {} ({}%), fuzzing added {}, {} inputs kept for new edges",
            cov.total,
            cov.edges,
            cov.total * 100 / cov.edges,
            cov.total - baseline,
            FUZZ_FOUND.load(Ordering::Relaxed)
        );
        check!(
            !FUZZ_GUIDED || FUZZ_FOUND.load(Ordering::Relaxed) > 0,
            "coverage guidance found nothing"
        );
    }
    for (cpu, c) in FUZZ_ITER.iter().enumerate().take(count) {
        let n = c.load(Ordering::Relaxed);
        check!(n > 0, "fuzzer on cpu {cpu} made no calls");
    }
    check!(it >= FUZZ_TARGET, "fuzzers made only {it} of {FUZZ_TARGET} calls");
    let n = env.retype(ObjectType::Notification, 0).expect("retype after fuzzing");
    let badged = env.slot();
    cnode_mint(SLOT_CNODE, badged, 64, SLOT_CNODE, n, 64, Rights::ALL, 0x2a).expect("mint after fuzzing");
    microhx_sys::signal(badged);
    check!(microhx_sys::poll(n) == 0x2a, "notification broken after fuzzing");
}

fn test_io_ports(env: &mut Env) {
    let rtc = env.slot();
    let r = io_port_control_issue(SLOT_IO_PORT_CONTROL, 0x70, 0x71, SLOT_CNODE, rtc, 64);
    if !cfg!(target_arch = "x86_64") {
        check!(r.is_err(), "io ports issued on an architecture without them");
        return;
    }
    r.expect("issue rtc ports");
    io_port_out8(rtc, 0x70, 0x0b).expect("select status register b");
    let status = io_port_in8(rtc, 0x71).expect("read status register b");
    check!(status != 0xff, "rtc status register b reads as floating bus");
    let r = io_port_in8(rtc, 0x72);
    check!(r == Err(Error::RangeError), "port outside the cap gave {r:?}");
    let r = io_port_in16(rtc, 0x71);
    check!(r == Err(Error::RangeError), "word access past the cap gave {r:?}");
    let other = env.slot();
    let r = io_port_control_issue(SLOT_IO_PORT_CONTROL, 0x71, 0x72, SLOT_CNODE, other, 64);
    check!(r == Err(Error::RevokeFirst), "overlapping issue gave {r:?}");
    let r = io_port_control_issue(SLOT_IO_PORT_CONTROL, 0x3f8, 0x3f8, SLOT_CNODE, other, 64);
    check!(r == Err(Error::RevokeFirst), "kernel console port issued: {r:?}");
    let copy = env.slot();
    cnode_copy(SLOT_CNODE, copy, 64, SLOT_CNODE, rtc, 64, Rights::ALL).expect("copy io port cap");
    cnode_delete(SLOT_CNODE, rtc, 64).expect("delete original");
    check!(io_port_in8(copy, 0x71).is_ok(), "copy stopped working");
    let r = io_port_control_issue(SLOT_IO_PORT_CONTROL, 0x70, 0x71, SLOT_CNODE, other, 64);
    check!(r == Err(Error::RevokeFirst), "range freed while a copy lives: {r:?}");
    cnode_delete(SLOT_CNODE, copy, 64).expect("delete copy");
    io_port_control_issue(SLOT_IO_PORT_CONTROL, 0x70, 0x71, SLOT_CNODE, other, 64).expect("reissue after delete");
    cnode_delete(SLOT_CNODE, other, 64).expect("release rtc ports");
    println!("  rtc status register b = {status:#04x}");
}

extern "C" fn hog(_: usize) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

fn test_timeout_fault(env: &mut Env) {
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    let t = env.thread_on(100, 0, 0);
    sched_control_configure(env.control(0), t.sc, 1_000, 20_000, 2, 0x7e).expect("sporadic");
    tcb_set_timeout_endpoint(t.tcb, ep).expect("timeout endpoint");
    Env::start(t.tcb, hog, t.stack, 0);
    let m = microhx_sys::recv(ep, reply);
    check!(m.label() == fault::TIMEOUT, "timeout fault label {}", m.label());
    check!(m.mr[0] == 0x7e, "timeout fault badge {:#x}", m.mr[0]);
    check!(m.mr[1] >= 500, "timeout fault after only {} us", m.mr[1]);
    let first = m.mr[1];
    let m = microhx_sys::reply_recv(ep, &Msg::new(0, &[]), reply);
    check!(m.label() == fault::TIMEOUT, "second timeout fault label {}", m.label());
    check!(m.mr[1] > first, "consumed time did not grow: {first} -> {}", m.mr[1]);
    println!("  timeout faults after {first} us and {} us of budget", m.mr[1]);
    tcb_suspend(t.tcb).unwrap();
}

fn test_smp_ipc(env: &mut Env) {
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    SERVER_EP.store(ep, Ordering::Relaxed);
    SERVER_REPLY.store(reply, Ordering::Relaxed);
    let server = spawn_on(env, echo_server, 0, 200, 0, 1);
    for i in 0..2000usize {
        let r = microhx_sys::call(ep, &Msg::new(7, &[i, i, 0, !i]));
        check!(
            r.label() == 8 && r.mr[0] == i + 1 && r.mr[2] == i * 3 && r.mr[3] == !i,
            "cross-cpu round {i}: {r:?}"
        );
    }
    tcb_suspend(server).unwrap();
}

static PAR_COUNTER: AtomicUsize = AtomicUsize::new(0);

extern "C" fn par_spinner(_: usize) -> ! {
    loop {
        PAR_COUNTER.fetch_add(1, Ordering::Relaxed);
    }
}

fn spin_until(limit: usize, mut cond: impl FnMut() -> bool) -> bool {
    for _ in 0..limit {
        if cond() {
            return true;
        }
        core::hint::spin_loop();
    }
    false
}

fn test_smp_parallel(env: &mut Env) {
    let last = env.cpus() - 1;
    let t = spawn_on(env, par_spinner, 0, 10, 0, last);
    let start = PAR_COUNTER.load(Ordering::Relaxed);
    let moved = spin_until(500_000_000, || PAR_COUNTER.load(Ordering::Relaxed) > start + 100_000);
    check!(
        moved,
        "thread on cpu {last} made no progress while the root task was spinning"
    );
    tcb_suspend(t).unwrap();
    let frozen = PAR_COUNTER.load(Ordering::Relaxed);
    spin_until(2_000_000, || false);
    let after = PAR_COUNTER.load(Ordering::Relaxed);
    check!(
        after == frozen,
        "suspended remote thread kept running ({frozen} -> {after})"
    );
}

const SHOOT_VA: usize = 0x3100_0000;
static SHOOT_READS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn page_reader(va: usize) -> ! {
    loop {
        let v = unsafe { core::ptr::read_volatile(va as *const usize) };
        SHOOT_READS.fetch_add(v, Ordering::Relaxed);
    }
}

fn test_smp_shootdown(env: &mut Env) {
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    let frame = env.map_new_page(SHOOT_VA);
    unsafe { core::ptr::write_volatile(SHOOT_VA as *mut usize, 1) };
    let t = spawn_on(env, page_reader, SHOOT_VA, 10, ep, 1);
    let started = spin_until(500_000_000, || SHOOT_READS.load(Ordering::Relaxed) > 10_000);
    check!(started, "reader on cpu 1 never read the page");
    let ipis = microhx_sys::debug_clock().shootdown_ipis;
    frame_unmap(frame).expect("unmap");
    check!(
        microhx_sys::debug_clock().shootdown_ipis > ipis,
        "unmapping a page in use on cpu 1 sent no shootdown"
    );
    let m = microhx_sys::recv(ep, reply);
    check!(m.label() == fault::VM_FAULT, "reader got fault label {}", m.label());
    check!(m.mr[1] == SHOOT_VA, "reader faulted at {:#x}", m.mr[1]);
    tcb_suspend(t).unwrap();
    let before = SHOOT_READS.load(Ordering::Relaxed);
    spin_until(1_000_000, || false);
    check!(
        SHOOT_READS.load(Ordering::Relaxed) == before,
        "reader kept reading after the page was unmapped"
    );
}

extern "C" fn root_spinner(_: usize) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

fn test_smp_targeted_shootdown(env: &mut Env) {
    let mark = env.next;
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    let frames = [tag_frame(env, 0x1111), tag_frame(env, 0x2222)];
    let values = [0x1111, 0x2222];
    let local_only = env.new_vspace(false);
    let scratch = env.retype(ObjectType::SmallFrame, 0).unwrap();
    env.map_frame_in(local_only, scratch, TAG_VA, 0);
    let ipis = microhx_sys::debug_clock().shootdown_ipis;
    frame_unmap(scratch).expect("unmap");
    env.map_frame_in(local_only, scratch, TAG_VA, 0);
    frame_unmap(scratch).expect("unmap");
    let sent = microhx_sys::debug_clock().shootdown_ipis - ipis;
    check!(
        sent == 0,
        "unmapping in a space no other cpu has used sent {sent} shootdown ipis"
    );
    let vs = env.new_vspace(true);
    env.map_frame_in(vs, frames[0], TAG_VA, 0);
    let spinner = env.spawn_on(root_spinner, 0, 5, 0, 1);
    let probe = env.thread_in(100, ep, 1, vs);
    Env::start(probe.tcb, tag_probe, probe.stack, ep);
    let mut m = microhx_sys::recv(ep, reply);
    let mut current = 0;
    for round in 0..TAG_ROUNDS {
        check!(
            m.mr[0] == values[current],
            "round {round}: probe on cpu 1 read {:#x}, expected {:#x}",
            m.mr[0],
            values[current]
        );
        frame_unmap(frames[current]).expect("unmap");
        current ^= 1;
        env.map_frame_in(vs, frames[current], TAG_VA, 0);
        m = microhx_sys::reply_recv(ep, &Msg::new(0, &[]), reply);
    }
    tcb_suspend(spinner.tcb).unwrap();
    m = microhx_sys::reply_recv(ep, &Msg::new(0, &[]), reply);
    check!(m.mr[0] == values[current], "probe on cpu 1 read {:#x}", m.mr[0]);
    let before = microhx_sys::debug_clock().shootdown_ipis;
    frame_unmap(frames[current]).expect("unmap");
    check!(
        microhx_sys::debug_clock().shootdown_ipis > before,
        "cpu 1 still in the space got no shootdown"
    );
    tcb_suspend(probe.tcb).unwrap();
    cnode_delete(SLOT_CNODE, vs, 64).expect("delete vspace");
    cnode_delete(SLOT_CNODE, local_only, 64).expect("delete vspace");
    env.release(mark);
}

static MIG_STOP: AtomicUsize = AtomicUsize::new(0);
static MIG_RESULT: AtomicUsize = AtomicUsize::new(0);
static MIG_ROUNDS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn fpu_migrant(_: usize) -> ! {
    let mut v = 0x5eed_0000_0000_0001usize;
    let mut result = 1;
    while MIG_STOP.load(Ordering::Acquire) == 0 {
        fpu_load(v);
        for _ in 0..50 {
            core::hint::spin_loop();
        }
        if fpu_read() != [v, !v, v] {
            result = 2;
            break;
        }
        v = v.wrapping_mul(6364136223846793005).wrapping_add(1);
        MIG_ROUNDS.fetch_add(1, Ordering::Relaxed);
    }
    MIG_RESULT.store(result, Ordering::Release);
    loop {
        microhx_sys::yield_now();
    }
}

static BALANCE: [AtomicUsize; 8] = [const { AtomicUsize::new(0) }; 8];

extern "C" fn balance_spinner(i: usize) -> ! {
    loop {
        BALANCE[i].fetch_add(1, Ordering::Relaxed);
    }
}

fn spin_for_ms(ms: u64) {
    let c = microhx_sys::debug_clock();
    let end = c.now + c.frequency * ms / 1000;
    while microhx_sys::debug_clock().now < end {}
}

fn balanced(env: &mut Env, i: usize, home: usize, cpus: usize, prio: usize) -> Thread {
    let t = env.thread_on(prio, 0, home);
    sched_control_configure_on(env.control(home), t.sc, SLICE_US, SLICE_US, 0, 0, cpus).expect("balanced sc");
    BALANCE[i].store(0, Ordering::Relaxed);
    Env::start(t.tcb, balance_spinner, t.stack, i);
    t
}

fn test_smp_balance(env: &mut Env) {
    let n = env.cpus().min(8);
    let all = (1usize << n) - 1;
    let sc = env.retype(ObjectType::SchedContext, 0).unwrap();
    let r = sched_control_configure_on(env.control(0), sc, SLICE_US, SLICE_US, 0, 0, all & !1);
    check!(
        r == Err(Error::InvalidArgument),
        "cpu mask without the home cpu gave {r:?}"
    );
    let r = sched_control_configure_on(env.control(0), sc, SLICE_US, SLICE_US, 0, 0, 1 << 40 | 1);
    check!(
        r == Err(Error::InvalidArgument),
        "cpu mask beyond the kernel limit gave {r:?}"
    );
    let threads: [Option<Thread>; 8] =
        core::array::from_fn(|i| (i < n).then(|| balanced(env, i, 0, CLUSTER_CPUS, 100)));
    spin_for_ms(100);
    let ran = (0..n).filter(|&i| BALANCE[i].load(Ordering::Relaxed) > 0).count();
    for t in threads.iter().flatten() {
        tcb_suspend(t.tcb).unwrap();
    }
    println!("  {n} threads homed on cpu 0 behind a busy root task: {ran} ran");
    check!(
        ran >= n - 1,
        "only {ran} of {n} balanced threads ran while cpus 1.. were idle"
    );
    if n < 3 {
        return;
    }
    let blockers: [Option<Thread>; 8] =
        core::array::from_fn(|c| (1..n).contains(&c).then(|| env.spawn_on(park_spinner, 0, 150, 0, c)));
    spin_for_ms(20);
    let b = balanced(env, 0, 1, all & !1, 100);
    spin_for_ms(30);
    let before = BALANCE[0].load(Ordering::Relaxed);
    let freed = blockers[n - 1].as_ref().unwrap();
    tcb_suspend(freed.tcb).unwrap();
    spin_for_ms(50);
    let after = BALANCE[0].load(Ordering::Relaxed);
    tcb_suspend(b.tcb).unwrap();
    for t in blockers.iter().flatten() {
        tcb_suspend(t.tcb).unwrap();
    }
    println!(
        "  thread queued behind busy cpus: {before} spins, {after} after cpu {} went idle",
        n - 1
    );
    check!(before == 0, "balanced thread ran while every allowed cpu was busy");
    check!(after > 0, "idle cpu {} did not pull the waiting thread", n - 1);
}

fn test_smp_wake_affine(env: &mut Env) {
    const ROUNDS: usize = 500;
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    SERVER_EP.store(ep, Ordering::Relaxed);
    SERVER_REPLY.store(reply, Ordering::Relaxed);
    let hog = env.spawn_on(park_spinner, 0, 250, 0, 1);
    let server = env.thread_on(200, 0, 1);
    sched_control_configure_on(env.control(1), server.sc, SLICE_US, SLICE_US, 0, 0, CLUSTER_CPUS)
        .expect("movable server");
    Env::start(server.tcb, echo_server, server.stack, 0);
    let mut answered = 0;
    for i in 0..ROUNDS {
        let r = microhx_sys::call(ep, &Msg::new(7, &[i, i, 0, !i]));
        if r.label() == 8 && r.mr[0] == i + 1 {
            answered += 1;
        }
    }
    tcb_suspend(server.tcb).unwrap();
    tcb_suspend(hog.tcb).unwrap();
    println!("  {answered} of {ROUNDS} calls answered by a movable server whose home cpu is busy");
    check!(
        answered == ROUNDS,
        "a movable server answered only {answered} of {ROUNDS} calls"
    );
}

extern "C" fn park_spinner(_: usize) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

fn test_smp_fpu_migration(env: &mut Env) {
    let n = env.cpus();
    let mine = 0x0123_4567_89ab_cdef;
    fpu_load(mine);
    let th = env.spawn_on(fpu_migrant, 0, 255, 0, 1);
    let t = th.tcb;
    for k in 0..300 {
        let cpu = if n > 2 { 1 + k % (n - 1) } else { k % 2 };
        sched_control_configure(env.control(cpu), th.sc, SLICE_US, SLICE_US, 0, 0).expect("migrate");
        let seen = MIG_ROUNDS.load(Ordering::Relaxed);
        if cpu == 0 {
            microhx_sys::yield_now();
        } else {
            spin_until(50_000_000, || MIG_ROUNDS.load(Ordering::Relaxed) > seen + 3);
        }
        if MIG_RESULT.load(Ordering::Acquire) != 0 {
            break;
        }
    }
    MIG_STOP.store(1, Ordering::Release);
    sched_control_configure(env.control(0), th.sc, SLICE_US, SLICE_US, 0, 0).expect("bring back");
    while MIG_RESULT.load(Ordering::Acquire) == 0 {
        microhx_sys::yield_now();
    }
    tcb_suspend(t).unwrap();
    check!(
        MIG_RESULT.load(Ordering::Acquire) == 1,
        "fpu registers lost while migrating"
    );
    check!(
        fpu_read() == [mine, !mine, mine],
        "root fpu registers changed during migration"
    );
    println!(
        "  {} fpu rounds checked across 300 migrations on {n} cpus",
        MIG_ROUNDS.load(Ordering::Relaxed)
    );
}

#[cfg(target_arch = "x86_64")]
fn cycles() -> u64 {
    let (lo, hi): (u32, u32);
    unsafe { core::arch::asm!("lfence", "rdtsc", out("eax") lo, out("edx") hi, options(nostack, nomem)) };
    (hi as u64) << 32 | lo as u64
}

#[cfg(target_arch = "aarch64")]
fn cycles() -> u64 {
    let v: u64;
    unsafe { core::arch::asm!("isb", "mrs {}, cntvct_el0", out(reg) v, options(nostack, nomem)) };
    v
}

#[cfg(target_arch = "riscv64")]
fn cycles() -> u64 {
    let v: u64;
    unsafe { core::arch::asm!("rdcycle {}", out(reg) v, options(nostack, nomem)) };
    v
}

static DOM_EP: AtomicUsize = AtomicUsize::new(0);
static DOM_REPLY: AtomicUsize = AtomicUsize::new(0);
static DOM_SPINS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn domain_server(_: usize) -> ! {
    let ep = DOM_EP.load(Ordering::Relaxed);
    let reply = DOM_REPLY.load(Ordering::Relaxed);
    let mut m = microhx_sys::recv(ep, reply);
    loop {
        m = microhx_sys::reply_recv(ep, &Msg::new(0, &[m.mr[0] + 1]), reply);
    }
}

extern "C" fn domain_spinner(_: usize) -> ! {
    loop {
        DOM_SPINS.fetch_add(1, Ordering::Relaxed);
    }
}

fn test_domains(env: &mut Env) {
    let domains = env.bi.domains;
    check!((1..=16).contains(&domains), "boot info domains {domains}");
    let tcb = env.retype(ObjectType::Tcb, 0).unwrap();
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    let r = domain_set_set(SLOT_DOMAIN_SET, domains, tcb);
    check!(r == Err(Error::InvalidArgument), "domain past the last gave {r:?}");
    let r = domain_set_set(SLOT_DOMAIN_SET, 0, n);
    check!(
        r == Err(Error::InvalidCapability),
        "domain of a notification gave {r:?}"
    );
    let r = domain_set_schedule(SLOT_DOMAIN_SET, &[]);
    check!(r == Err(Error::InvalidArgument), "empty domain schedule gave {r:?}");
    let r = domain_set_schedule(SLOT_DOMAIN_SET, &[(0, 10_000), (domains, 10_000)]);
    check!(
        r == Err(Error::InvalidArgument),
        "schedule with a missing domain gave {r:?}"
    );
    let r = domain_set_schedule(SLOT_DOMAIN_SET, &[(0, 1_000); 17]);
    check!(r == Err(Error::InvalidArgument), "schedule of 17 entries gave {r:?}");
    domain_set_set(SLOT_DOMAIN_SET, 0, tcb).expect("domain 0");
    if domains == 1 {
        println!("  one domain in this profile, only arguments checked");
        return;
    }
    let r = domain_set_schedule(SLOT_DOMAIN_SET, &[(0, 10_000), (1, 10)]);
    check!(r == Err(Error::RangeError), "10 us domain slot gave {r:?}");

    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    DOM_EP.store(ep, Ordering::Relaxed);
    DOM_REPLY.store(reply, Ordering::Relaxed);
    let t = env.thread_on(254, 0, 0);
    domain_set_set(SLOT_DOMAIN_SET, 1, t.tcb).expect("thread domain");
    tcb_set_priority(SLOT_TCB, level(100), top()).expect("lower root");
    Env::start(t.tcb, domain_spinner, t.stack, 0);

    let start = microhx_sys::debug_clock();
    let ms = start.frequency / 1000;
    while microhx_sys::debug_clock().now < start.now + 20 * ms {}
    check!(
        DOM_SPINS.load(Ordering::Relaxed) == 0,
        "a higher-priority thread of domain 1 ran outside its domain"
    );

    domain_set_schedule(SLOT_DOMAIN_SET, &[(0, 10_000), (1, 10_000)]).expect("two domains");
    let start = microhx_sys::debug_clock().now;
    let window = 300 * ms;
    let (mut prev, mut away, mut longest) = (start, 0, 0);
    while prev < start + window {
        let now = microhx_sys::debug_clock().now;
        let gap = now - prev;
        if gap > ms / 2 {
            away += gap;
            longest = longest.max(gap);
        }
        prev = now;
    }
    tcb_suspend(t.tcb).unwrap();
    let spins = DOM_SPINS.load(Ordering::Relaxed);
    Env::start(t.tcb, domain_server, t.stack, 0);
    let mut quickest = u64::MAX;
    let mut worst = 0;
    for i in 0..5usize {
        let t0 = microhx_sys::debug_clock().now;
        let r = microhx_sys::call(ep, &Msg::new(0, &[i]));
        let took = microhx_sys::debug_clock().now - t0;
        check!(r.mr[0] == i + 1, "cross-domain call {i}: {r:?}");
        quickest = quickest.min(took);
        worst = worst.max(took);
    }
    domain_set_schedule(SLOT_DOMAIN_SET, &[(0, 0)]).expect("back to domain 0");
    tcb_suspend(t.tcb).unwrap();
    tcb_set_priority(SLOT_TCB, top(), top()).expect("raise root");

    let share = away * 100 / (prev - start);
    println!(
        "  10 ms / 10 ms domains: root away {share}% of 300 ms, longest gap {} us, spinner {spins} rounds",
        longest * 1000 / ms
    );
    println!(
        "  cross-domain call took {}..{} us",
        quickest * 1000 / ms,
        worst * 1000 / ms
    );
    check!(spins > 0, "domain 1 never ran");
    check!(
        (30..=70).contains(&share),
        "root was away {share}% instead of about 50%"
    );
    check!(
        (5 * ms..=40 * ms).contains(&longest),
        "longest gap {} us instead of about 10000",
        longest * 1000 / ms
    );
    check!(
        quickest >= 8 * ms,
        "a call into domain 1 returned within {} us",
        quickest * 1000 / ms
    );
}

fn test_trace(env: &mut Env) {
    use microhx_sys::abi::trace::{self, Kind};
    const CALLS: usize = 40;
    const YIELDS: usize = 10;
    let before = microhx_sys::debug_counters(trace::ALL_CPUS).expect("kernel counters");
    check!(
        before[trace::COUNTER_SYSCALLS] > 0
            && before[trace::COUNTER_FASTPATH] > 0
            && before[trace::COUNTER_SWITCHES] > 0
            && before[trace::COUNTER_INTERRUPTS] > 0,
        "counters since boot {before:?}"
    );
    check!(microhx_sys::debug_counters(0).is_some(), "no counters for cpu 0");
    check!(
        microhx_sys::debug_counters(4096).is_none(),
        "counters for a cpu that does not exist"
    );
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    SERVER_EP.store(ep, Ordering::Relaxed);
    SERVER_REPLY.store(reply, Ordering::Relaxed);
    env.spawn(echo_server, 0, 200, 0);
    let start = microhx_sys::debug_trace_control(trace::ALL);
    if start.capacity == 0 {
        println!("  tracing is not built into this kernel");
        return;
    }
    for i in 0..CALLS {
        let r = microhx_sys::call(ep, &Msg::new(7, &[i, i, 0, !i]));
        check!(r.label() == 8 && r.mr[0] == i + 1, "traced call {i}: {r:?}");
    }
    for _ in 0..YIELDS {
        microhx_sys::yield_now();
    }
    let stop = microhx_sys::debug_trace_control(0);
    check!(stop.old_mask == trace::ALL, "trace mask {:#x}", stop.old_mask);
    let after = microhx_sys::debug_counters(trace::ALL_CPUS).expect("kernel counters");
    check!(
        after[trace::COUNTER_SYSCALLS] >= before[trace::COUNTER_SYSCALLS] + CALLS + YIELDS
            && after[trace::COUNTER_SWITCHES] >= before[trace::COUNTER_SWITCHES] + 2 * CALLS,
        "counters {before:?} -> {after:?}"
    );
    let me = start.thread;
    let (mut calls, mut yields, mut back) = (0, 0, 0);
    let mut last = [0u64; 256];
    let mut pos = start.head;
    loop {
        let c = microhx_sys::debug_trace_read(pos);
        check!(c.start == pos, "trace lost events: asked {pos}, got {}", c.start);
        if c.events.is_empty() {
            break;
        }
        for e in c.events {
            let kind = Kind::from_u8(e.kind);
            check!(kind.is_some(), "unknown trace event {e:?}");
            let cpu = e.cpu as usize;
            check!(e.time >= last[cpu], "time went backwards on cpu {cpu}: {e:?}");
            last[cpu] = e.time;
            match kind {
                Some(Kind::Syscall) if e.thread == me && e.arg == Syscall::Call as u64 => calls += 1,
                Some(Kind::Syscall) if e.thread == me && e.arg == Syscall::Yield as u64 => yields += 1,
                Some(Kind::Switch) if e.arg == me as u64 => back += 1,
                _ => {}
            }
        }
        pos += c.events.len();
    }
    check!(pos == stop.head, "trace ended at {pos}, head {}", stop.head);
    check!(
        calls == CALLS && yields == YIELDS && back >= CALLS,
        "traced {calls} calls, {yields} yields, {back} switches back"
    );
    microhx_sys::yield_now();
    let idle = microhx_sys::debug_trace_control(0);
    check!(idle.head == stop.head, "disabled trace grew to {}", idle.head);
    println!(
        "  {} events traced; since boot {} syscalls, {} fastpath, {} switches, {} interrupts, {} faults",
        stop.head - start.head,
        after[trace::COUNTER_SYSCALLS],
        after[trace::COUNTER_FASTPATH],
        after[trace::COUNTER_SWITCHES],
        after[trace::COUNTER_INTERRUPTS],
        after[trace::COUNTER_FAULTS]
    );
}

static BENCH_EP: AtomicUsize = AtomicUsize::new(0);
static BENCH_REPLY: AtomicUsize = AtomicUsize::new(0);
static BENCH_BASE: AtomicUsize = AtomicUsize::new(0);
static FPU_ADAPTIVE: AtomicUsize = AtomicUsize::new(0);

extern "C" fn bench_server(_: usize) -> ! {
    let ep = BENCH_EP.load(Ordering::Relaxed);
    let reply = BENCH_REPLY.load(Ordering::Relaxed);
    let mut m = microhx_sys::recv(ep, reply);
    loop {
        m = microhx_sys::reply_recv(
            ep,
            &Msg::new(m.label(), &[m.mr[0] + 1, m.badge, m.mr[2], m.mr[3]]),
            reply,
        );
    }
}

const BENCH_ROUNDS: usize = 20_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bench {
    Active,
    Passive,
    CrossSpace,
}

fn bench_ipc(env: &mut Env) {
    bench(env, Bench::Active);
}

fn bench_ipc_passive(env: &mut Env) {
    bench(env, Bench::Passive);
}

fn bench_ipc_cross(env: &mut Env) {
    bench(env, Bench::CrossSpace);
}

const BENCH_SERIES: usize = 3;
const MEDIAN_SAMPLES: usize = 64;

struct Series {
    best: u64,
    median: u64,
    average: u64,
}

fn series(ep: usize) -> Series {
    let mut best = u64::MAX;
    let mut sorted = [0u64; MEDIAN_SAMPLES];
    let start = cycles();
    for i in 0..BENCH_ROUNDS {
        let t0 = cycles();
        let r = microhx_sys::call(ep, &Msg::new(0, &[i]));
        let dt = cycles() - t0;
        check!(r.mr[0] == i + 1, "benchmark reply {} for {i}", r.mr[0]);
        best = best.min(dt);
        if let Some(sample) = sorted.get_mut(i) {
            *sample = dt;
        }
    }
    let average = (cycles() - start) / BENCH_ROUNDS as u64;
    sorted.sort_unstable();
    Series {
        best,
        median: sorted[MEDIAN_SAMPLES / 2],
        average,
    }
}

fn bench(env: &mut Env, kind: Bench) {
    let mark = env.next;
    let passive = kind == Bench::Passive;
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    BENCH_EP.store(ep, Ordering::Relaxed);
    BENCH_REPLY.store(reply, Ordering::Relaxed);
    let server_thread = if kind == Bench::CrossSpace {
        let vs = env.new_vspace(true);
        let t = env.thread_in(255, 0, 0, vs);
        Env::start(t.tcb, bench_server, t.stack, 0);
        t
    } else {
        env.spawn_on(bench_server, 0, 255, 0, 0)
    };
    let server = server_thread.tcb;
    microhx_sys::call(ep, &Msg::new(0, &[0]));
    if passive {
        sched_context_unbind(server_thread.sc).expect("passive bench server");
    }
    let first = series(ep);
    let (avg, median) = (first.average, first.median);
    let mut best = first.best;
    let base = BENCH_BASE.load(Ordering::Relaxed) as u64;
    let fpu_bound = kind == Bench::Active && base != 0 && FPU_ADAPTIVE.load(Ordering::Relaxed) != 0;
    for _ in 1..BENCH_SERIES {
        if !fpu_bound || best * 2 <= base * 3 {
            break;
        }
        best = best.min(series(ep).best);
    }
    let badged = env.slot();
    cnode_mint(SLOT_CNODE, badged, 64, SLOT_CNODE, ep, 64, Rights::ALL, 0x77).expect("mint");
    for i in 0..100usize {
        let r = microhx_sys::call(badged, &Msg::new(5, &[i, 0, !i, i * 7]));
        check!(
            r.label() == 5 && r.mr == [i + 1, 0x77, !i, i * 7],
            "short badged call {i}: {r:?}"
        );
    }
    tcb_suspend(server).unwrap();
    let n = env.retype(ObjectType::Notification, 0).unwrap();
    let mut null_best = u64::MAX;
    for _ in 0..BENCH_ROUNDS {
        let t0 = cycles();
        microhx_sys::poll(n);
        null_best = null_best.min(cycles() - t0);
    }
    println!("  null syscall (notification poll): min {null_best} counter ticks");
    if kind == Bench::CrossSpace {
        if let Some(percent) = (best * 100).checked_div(base) {
            println!("  {percent}% of the round trip inside one address space");
        }
    } else if !passive {
        if let Some(percent) = (best * 100).checked_div(base) {
            println!("  {percent}% of the first round trip");
            check!(
                !fpu_bound || best * 2 <= base * 3,
                "round trip {best} in {BENCH_SERIES} series against {base} before another thread owned the fpu"
            );
        } else {
            BENCH_BASE.store(best as usize, Ordering::Relaxed);
        }
    }
    println!("  call + reply_recv round trip: min {best}, median of first 64 {median}, average {avg} counter ticks");
    env.release(mark);
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("selftest panic: {info}");
    fail()
}

const CLUSTER_ROUNDS: usize = 3000;
static CL_EP: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static CL_REPLY: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static CL_GATE: AtomicUsize = AtomicUsize::new(0);
static CL_DONE: AtomicUsize = AtomicUsize::new(0);
static CL_CALLS: AtomicUsize = AtomicUsize::new(0);
static CL_BAD: AtomicUsize = AtomicUsize::new(0);

extern "C" fn cluster_server(k: usize) -> ! {
    let ep = CL_EP[k].load(Ordering::Relaxed);
    let reply = CL_REPLY[k].load(Ordering::Relaxed);
    let mut m = microhx_sys::recv(ep, reply);
    loop {
        m = microhx_sys::reply_recv(ep, &Msg::new(0, &[m.mr[0] + 1]), reply);
    }
}

extern "C" fn cluster_client(_: usize) -> ! {
    microhx_sys::wait(CL_GATE.load(Ordering::Relaxed));
    let ep = CL_EP[1].load(Ordering::Relaxed);
    for i in 0..CLUSTER_ROUNDS {
        let r = microhx_sys::call(ep, &Msg::new(0, &[i]));
        if r.mr[0] != i + 1 {
            CL_BAD.fetch_add(1, Ordering::Relaxed);
        }
        CL_CALLS.fetch_add(1, Ordering::Relaxed);
    }
    microhx_sys::signal(CL_DONE.load(Ordering::Relaxed));
    loop {
        microhx_sys::wait(CL_GATE.load(Ordering::Relaxed));
    }
}

fn raw(number: Syscall, cptr: CPtr) -> usize {
    microhx_sys::raw_syscall(number as usize, cptr, 0, [0; 4], 0).label()
}

fn test_clusters(env: &mut Env) {
    let remote = (0..env.bi.num_nodes)
        .find(|&c| env.cluster_of(c) == 1)
        .expect("no cpu in cluster 1");
    let partner = (remote + 1..env.bi.num_nodes)
        .find(|&c| env.cluster_of(c) == 1)
        .unwrap_or(remote);
    let ep1 = env.in_cluster(1, |e| e.retype(ObjectType::Endpoint, 0).unwrap());
    let reply1 = env.in_cluster(1, |e| e.retype(ObjectType::Reply, 0).unwrap());
    let gate = env.in_cluster(1, |e| e.retype(ObjectType::Notification, 0).unwrap());
    let r = microhx_sys::call(ep1, &Msg::new(0, &[1]));
    check!(
        r.label() == Error::IllegalOperation as usize,
        "call into another cluster gave {}",
        r.label()
    );
    let r = raw(Syscall::NbWait, gate);
    check!(
        r == Error::IllegalOperation as usize,
        "polling a notification of another cluster gave {r}"
    );
    let sc = env.retype(ObjectType::SchedContext, 0).unwrap();
    let r = sched_control_configure_on(env.control(remote), sc, SLICE_US, SLICE_US, 0, 0, 1 << remote | 1);
    check!(r == Err(Error::InvalidArgument), "cpu mask across clusters gave {r:?}");
    sched_control_configure(env.control(remote), sc, SLICE_US, SLICE_US, 0, 0).expect("remote sc");
    let local_tcb = env.retype(ObjectType::Tcb, 0).unwrap();
    let r = tcb_set_sched_params(local_tcb, level(100), level(100), sc);
    check!(
        r == Err(Error::InvalidArgument),
        "binding a cluster 1 sched context to a cluster 0 thread gave {r:?}"
    );
    let ntfn0 = env.retype(ObjectType::Notification, 0).unwrap();
    let remote_tcb = env.in_cluster(1, |e| e.retype(ObjectType::Tcb, 0).unwrap());
    let r = tcb_bind_notification(remote_tcb, ntfn0);
    check!(
        r == Err(Error::InvalidArgument),
        "binding a notification across clusters gave {r:?}"
    );

    let ep0 = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply0 = env.retype(ObjectType::Reply, 0).unwrap();
    let done = env.retype(ObjectType::Notification, 0).unwrap();
    for (k, ep, reply) in [(0, ep0, reply0), (1, ep1, reply1)] {
        CL_EP[k].store(ep, Ordering::Relaxed);
        CL_REPLY[k].store(reply, Ordering::Relaxed);
    }
    CL_GATE.store(gate, Ordering::Relaxed);
    CL_DONE.store(done, Ordering::Relaxed);
    let near = env.cpus() - 1;
    let s0 = env.spawn_on(cluster_server, 0, 200, 0, near);
    let s1 = env.in_cluster(1, |e| e.spawn_on(cluster_server, 1, 200, 0, remote));
    let c1 = env.in_cluster(1, |e| e.spawn_on(cluster_client, 0, 150, 0, partner));
    let before = microhx_sys::debug_clock();
    microhx_sys::signal(gate);
    for i in 0..CLUSTER_ROUNDS {
        let r = microhx_sys::call(ep0, &Msg::new(0, &[i]));
        check!(r.mr[0] == i + 1, "cluster 0 round {i}: {r:?}");
    }
    microhx_sys::wait(done);
    let after = microhx_sys::debug_clock();
    let global = after.global_entries - before.global_entries;
    for t in [s0.tcb, s1.tcb, c1.tcb] {
        tcb_suspend(t).unwrap();
    }
    println!(
        "  {} calls in cluster 0 and {} in cluster 1 (cpus {remote}, {partner}), {global} kernel entries took every lock",
        CLUSTER_ROUNDS,
        CL_CALLS.load(Ordering::Relaxed)
    );
    check!(
        CL_CALLS.load(Ordering::Relaxed) == CLUSTER_ROUNDS && CL_BAD.load(Ordering::Relaxed) == 0,
        "cluster 1 ipc went wrong: {} calls, {} bad replies",
        CL_CALLS.load(Ordering::Relaxed),
        CL_BAD.load(Ordering::Relaxed)
    );
    check!(
        global < CLUSTER_ROUNDS / 10,
        "{global} global kernel entries for {} cluster-local calls",
        2 * CLUSTER_ROUNDS
    );
}
