use core::sync::atomic::{AtomicUsize, Ordering};

use microhx_sys::abi::ObjectType;
use microhx_sys::invoke::*;
use microhx_sys::{Msg, println};

use super::Env;

const TOP: usize = 255;
const NOT_YET: usize = usize::MAX;
const PATIENCE: usize = 64;

static NEVER: AtomicUsize = AtomicUsize::new(0);
static OUTCOME: AtomicUsize = AtomicUsize::new(NOT_YET);
static COUNT: AtomicUsize = AtomicUsize::new(0);

fn block_forever() -> ! {
    loop {
        microhx_sys::wait(NEVER.load(Ordering::Relaxed));
    }
}

extern "C" fn caller(ep: usize) -> ! {
    let m = microhx_sys::call(ep, &Msg::new(5, &[1]));
    OUTCOME.store(m.label(), Ordering::Relaxed);
    block_forever()
}

extern "C" fn waiter(signal: usize) -> ! {
    microhx_sys::wait(signal);
    OUTCOME.store(7, Ordering::Relaxed);
    block_forever()
}

extern "C" fn kicker(ep: usize) -> ! {
    settle();
    microhx_sys::nb_send(ep, &Msg::new(8, &[]));
    block_forever()
}

extern "C" fn counter(_: usize) -> ! {
    loop {
        COUNT.fetch_add(1, Ordering::Relaxed);
        microhx_sys::yield_now();
    }
}

fn settle() {
    for _ in 0..PATIENCE {
        microhx_sys::yield_now();
    }
}

fn eventually(done: impl Fn() -> bool) -> bool {
    for _ in 0..PATIENCE * 64 {
        if done() {
            return true;
        }
        microhx_sys::yield_now();
    }
    done()
}

fn reply_while_held(env: &mut Env) {
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    let (tcb, stack) = env.thread(TOP, 0);
    OUTCOME.store(NOT_YET, Ordering::Relaxed);
    Env::start(tcb, caller, stack, ep);
    let m = microhx_sys::recv(ep, reply);
    check!(m.label() == 5, "call label {}", m.label());
    tcb_set_held(tcb, true).expect("hold the caller");
    microhx_sys::send(reply, &Msg::new(6, &[]));
    settle();
    check!(
        OUTCOME.load(Ordering::Relaxed) == NOT_YET,
        "a held caller ran after its reply"
    );
    tcb_set_held(tcb, false).expect("release the caller");
    check!(
        eventually(|| OUTCOME.load(Ordering::Relaxed) == 6),
        "released caller got {} instead of the reply",
        OUTCOME.load(Ordering::Relaxed)
    );
    tcb_suspend(tcb).unwrap();
}

fn fast_reply_while_held(env: &mut Env) {
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let wake = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    let (tcb, stack) = env.thread(TOP, 0);
    OUTCOME.store(NOT_YET, Ordering::Relaxed);
    Env::start(tcb, caller, stack, ep);
    let m = microhx_sys::recv(ep, reply);
    check!(m.label() == 5, "call label {}", m.label());
    tcb_set_held(tcb, true).expect("hold the caller");
    let (helper, helper_stack) = env.thread(TOP, 0);
    Env::start(helper, kicker, helper_stack, wake);
    let woken = microhx_sys::reply_recv(wake, &Msg::new(6, &[]), reply);
    check!(woken.label() == 8, "woken by label {}", woken.label());
    check!(
        OUTCOME.load(Ordering::Relaxed) == NOT_YET,
        "a held caller ran after a fast reply"
    );
    tcb_set_held(tcb, false).expect("release the caller");
    check!(
        eventually(|| OUTCOME.load(Ordering::Relaxed) == 6),
        "released caller got {} instead of the fast reply",
        OUTCOME.load(Ordering::Relaxed)
    );
    tcb_suspend(helper).unwrap();
    tcb_suspend(tcb).unwrap();
}

fn signal_while_held(env: &mut Env) {
    let signal = env.retype(ObjectType::Notification, 0).unwrap();
    let (tcb, stack) = env.thread(TOP, 0);
    OUTCOME.store(NOT_YET, Ordering::Relaxed);
    Env::start(tcb, waiter, stack, signal);
    settle();
    tcb_set_held(tcb, true).expect("hold the waiter");
    microhx_sys::signal(signal);
    settle();
    check!(
        OUTCOME.load(Ordering::Relaxed) == NOT_YET,
        "a held waiter ran after a signal"
    );
    tcb_suspend(tcb).unwrap();
    tcb_resume(tcb).unwrap();
    settle();
    check!(OUTCOME.load(Ordering::Relaxed) == NOT_YET, "resume ran a held thread");
    tcb_set_held(tcb, false).expect("release the waiter");
    tcb_suspend(tcb).unwrap();
}

fn running_while_held(env: &mut Env) {
    let (tcb, stack) = env.thread(TOP, 0);
    Env::start(tcb, counter, stack, 0);
    check!(
        eventually(|| COUNT.load(Ordering::Relaxed) > 0),
        "the counter never ran"
    );
    tcb_set_held(tcb, true).expect("hold the counter");
    let frozen = COUNT.load(Ordering::Relaxed);
    settle();
    check!(
        COUNT.load(Ordering::Relaxed) == frozen,
        "a held thread kept counting: {frozen} -> {}",
        COUNT.load(Ordering::Relaxed)
    );
    tcb_set_held(tcb, true).expect("holding twice");
    tcb_set_held(tcb, false).expect("release the counter");
    check!(
        eventually(|| COUNT.load(Ordering::Relaxed) > frozen),
        "a released thread did not continue"
    );
    tcb_suspend(tcb).unwrap();
}

pub fn test_hold(env: &mut Env) {
    let mark = env.next;
    NEVER.store(env.retype(ObjectType::Notification, 0).unwrap(), Ordering::Relaxed);
    reply_while_held(env);
    fast_reply_while_held(env);
    signal_while_held(env);
    running_while_held(env);
    println!("  held threads keep their replies and signals and run again once released");
    env.release(mark);
}
