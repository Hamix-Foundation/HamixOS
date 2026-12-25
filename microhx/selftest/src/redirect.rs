use core::sync::atomic::{AtomicUsize, Ordering};

use microhx_sys::abi::bootinfo::SLOT_TCB;
use microhx_sys::abi::object::redirect::{FAULT, INTERRUPTED, RESUME, SP_BELOW};
use microhx_sys::abi::{CPtr, Error, ObjectType};
use microhx_sys::invoke::*;
use microhx_sys::{Msg, println};

use super::{Env, STACK_SIZE, UNMAPPED, faulter};

const TOP: usize = 255;

const FRAME_BYTES: usize = 512;
const NOT_YET: usize = usize::MAX;
const PC: usize = 0;
const SP: usize = 1;

static DONE: AtomicUsize = AtomicUsize::new(0);
static NEVER: AtomicUsize = AtomicUsize::new(0);
static HANDLED: AtomicUsize = AtomicUsize::new(NOT_YET);
static HANDLER_SP: AtomicUsize = AtomicUsize::new(0);
static OUTCOME: AtomicUsize = AtomicUsize::new(NOT_YET);

fn block_forever() -> ! {
    loop {
        microhx_sys::wait(NEVER.load(Ordering::Relaxed));
    }
}

extern "C" fn handler(arg: usize) -> ! {
    let probe = 0u8;
    HANDLER_SP.store(core::hint::black_box(&probe) as *const u8 as usize, Ordering::Relaxed);
    HANDLED.store(arg, Ordering::Relaxed);
    microhx_sys::signal(DONE.load(Ordering::Relaxed));
    block_forever()
}

extern "C" fn receiver(ep: usize) -> ! {
    let m = microhx_sys::recv(ep, 0);
    OUTCOME.store(m.label(), Ordering::Relaxed);
    microhx_sys::signal(DONE.load(Ordering::Relaxed));
    block_forever()
}

extern "C" fn caller(ep: usize) -> ! {
    let m = microhx_sys::call(ep, &Msg::new(5, &[1]));
    OUTCOME.store(m.label(), Ordering::Relaxed);
    microhx_sys::signal(DONE.load(Ordering::Relaxed));
    block_forever()
}

fn reset() {
    HANDLED.store(NOT_YET, Ordering::Relaxed);
    OUTCOME.store(NOT_YET, Ordering::Relaxed);
}

fn sigreturn(tcb: CPtr, saved: &Redirected) {
    tcb_suspend(tcb).expect("stop the handler");
    tcb_write_registers(tcb, true, saved.regs()).expect("restore the interrupted context");
}

fn handler_pc() -> usize {
    handler as *const () as usize
}

fn interrupt_receive(env: &mut Env) {
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let (tcb, stack) = env.thread(TOP, 0);
    Env::start(tcb, receiver, stack, ep);
    microhx_sys::yield_now();
    reset();
    let saved = tcb_redirect(tcb, RESUME | SP_BELOW, handler_pc(), FRAME_BYTES, 0xabc).expect("redirect");
    check!(saved.status == INTERRUPTED, "receiver status {}", saved.status);
    let old_sp = saved.regs()[SP];
    check!(
        old_sp <= stack && old_sp > stack - STACK_SIZE,
        "saved sp {old_sp:#x} is outside the stack ending at {stack:#x}"
    );
    microhx_sys::wait(DONE.load(Ordering::Relaxed));
    check!(HANDLED.load(Ordering::Relaxed) == 0xabc, "handler did not run");
    let sp = HANDLER_SP.load(Ordering::Relaxed);
    check!(
        sp < old_sp - FRAME_BYTES && sp > old_sp - FRAME_BYTES - STACK_SIZE / 2,
        "handler ran on {sp:#x}, saved sp {old_sp:#x}"
    );
    check!(
        OUTCOME.load(Ordering::Relaxed) == NOT_YET,
        "receive finished before sigreturn"
    );
    sigreturn(tcb, &saved);
    microhx_sys::wait(DONE.load(Ordering::Relaxed));
    let outcome = OUTCOME.load(Ordering::Relaxed);
    check!(
        outcome == Error::Interrupted as usize,
        "interrupted receive returned label {outcome}"
    );
    microhx_sys::nb_send(ep, &Msg::new(9, &[]));
    check!(
        OUTCOME.load(Ordering::Relaxed) == outcome,
        "cancelled receiver still got a message"
    );
    tcb_suspend(tcb).unwrap();
}

fn interrupt_call(env: &mut Env) {
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    let (tcb, stack) = env.thread(TOP, 0);
    Env::start(tcb, caller, stack, ep);
    reset();
    let m = microhx_sys::recv(ep, reply);
    check!(m.label() == 5, "call label {}", m.label());
    let saved = tcb_redirect(tcb, SP_BELOW, handler_pc(), 0, 0xdef).expect("redirect");
    check!(saved.status == INTERRUPTED, "caller status {}", saved.status);
    microhx_sys::yield_now();
    check!(
        HANDLED.load(Ordering::Relaxed) == NOT_YET,
        "handler ran before the caller was resumed"
    );
    tcb_resume(tcb).unwrap();
    microhx_sys::wait(DONE.load(Ordering::Relaxed));
    check!(
        HANDLED.load(Ordering::Relaxed) == 0xdef,
        "handler after resume did not run"
    );
    microhx_sys::send(reply, &Msg::new(6, &[2]));
    sigreturn(tcb, &saved);
    microhx_sys::wait(DONE.load(Ordering::Relaxed));
    let outcome = OUTCOME.load(Ordering::Relaxed);
    check!(
        outcome == Error::Interrupted as usize,
        "interrupted call returned label {outcome} instead of the late reply being dropped"
    );
    tcb_suspend(tcb).unwrap();
}

fn interrupt_fault(env: &mut Env) {
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    let tcb = env.spawn(faulter, UNMAPPED, 100, ep);
    let m = microhx_sys::recv(ep, reply);
    check!(
        m.label() == microhx_sys::abi::object::fault::VM_FAULT,
        "fault label {}",
        m.label()
    );
    reset();
    let saved = tcb_redirect(tcb, RESUME | SP_BELOW, handler_pc(), FRAME_BYTES, 0x77).expect("redirect");
    check!(saved.status == FAULT, "faulting thread status {}", saved.status);
    let pc = saved.regs()[PC];
    let entry = faulter as *const () as usize;
    check!(
        (entry..entry + 4096).contains(&pc),
        "fault pc {pc:#x} is not inside the faulting function at {entry:#x}"
    );
    microhx_sys::wait(DONE.load(Ordering::Relaxed));
    check!(HANDLED.load(Ordering::Relaxed) == 0x77, "fault handler did not run");
    tcb_suspend(tcb).unwrap();
}

fn refusals(env: &mut Env) {
    let r = tcb_redirect(SLOT_TCB, RESUME, handler_pc(), 0, 0);
    check!(
        r.is_err_and(|e| e == Error::IllegalOperation),
        "redirecting itself was allowed"
    );
    let (idle, _) = env.thread(TOP, 0);
    let r = tcb_redirect(idle, RESUME, handler_pc(), 0, 0);
    check!(
        r.is_err_and(|e| e == Error::IllegalOperation),
        "redirecting an inactive thread was allowed"
    );
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let (tcb, stack) = env.thread(TOP, 0);
    Env::start(tcb, receiver, stack, ep);
    microhx_sys::yield_now();
    let r = tcb_redirect(tcb, 4, handler_pc(), 0, 0);
    check!(
        r.is_err_and(|e| e == Error::InvalidArgument),
        "unknown redirect flag accepted"
    );
    let r = tcb_redirect(tcb, SP_BELOW, handler_pc(), usize::MAX, 0);
    check!(
        r.is_err_and(|e| e == Error::RangeError),
        "stack below address zero accepted"
    );
    reset();
    microhx_sys::nb_send(ep, &Msg::new(3, &[]));
    microhx_sys::wait(DONE.load(Ordering::Relaxed));
    check!(
        OUTCOME.load(Ordering::Relaxed) == 3,
        "a refused redirect disturbed the receiver"
    );
    tcb_suspend(tcb).unwrap();
}

pub fn test_redirect(env: &mut Env) {
    let mark = env.next;
    DONE.store(env.retype(ObjectType::Notification, 0).unwrap(), Ordering::Relaxed);
    NEVER.store(env.retype(ObjectType::Notification, 0).unwrap(), Ordering::Relaxed);
    interrupt_receive(env);
    interrupt_call(env);
    interrupt_fault(env);
    refusals(env);
    println!("  receive, call and fault interrupted, handlers ran, sigreturn restored them");
    env.release(mark);
}
