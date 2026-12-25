use core::sync::atomic::{AtomicUsize, Ordering};

use microhx_sys::Msg;
use microhx_sys::abi::bootinfo::SLOT_VSPACE;
use microhx_sys::abi::object::fault;
use microhx_sys::abi::{CPtr, Error, ObjectType, Rights};
use microhx_sys::invoke::*;
use microhx_sys::println;

use super::Env;

const PAGE: usize = 4096;
const PAGES: usize = 4;
const PAGER_VA: usize = 0x3900_0000;
const FAR_VA: usize = 0x3940_0000;
const STAGE_VA: usize = 0x3a00_0000;
const PLAIN_CALL: usize = 0x51;
const WRITTEN: usize = 77;
const PATTERN: usize = 0x9a6e_0000;
const WRITE_ACCESS: usize = 1;

static SEEN: [AtomicUsize; PAGES + 1] = [const { AtomicUsize::new(0) }; PAGES + 1];
static DONE: AtomicUsize = AtomicUsize::new(0);

fn page_va(i: usize) -> usize {
    if i < PAGES { PAGER_VA + i * PAGE } else { FAR_VA }
}

extern "C" fn pager_client(ep: usize) -> ! {
    microhx_sys::call(ep, &Msg::new(PLAIN_CALL, &[0]));
    for (i, seen) in SEEN.iter().enumerate() {
        seen.store(
            unsafe { core::ptr::read_volatile(page_va(i) as *const usize) },
            Ordering::Relaxed,
        );
    }
    unsafe { core::ptr::write_volatile(PAGER_VA as *mut usize, WRITTEN) };
    microhx_sys::signal(DONE.load(Ordering::Relaxed));
    super::park()
}

fn filled(env: &mut Env, i: usize) -> CPtr {
    let frame = env.retype(ObjectType::SmallFrame, 0).unwrap();
    env.map_frame(frame, STAGE_VA);
    unsafe { core::ptr::write_volatile(STAGE_VA as *mut usize, PATTERN + i) };
    frame_unmap(frame).unwrap();
    frame
}

fn expect_fault(m: &Msg, i: usize) {
    check!(m.label() == fault::VM_FAULT, "pager got label {}", m.label());
    check!(
        m.mr[fault::VM_ADDR] == page_va(i),
        "fault {i} at {:#x}, expected {:#x}",
        m.mr[fault::VM_ADDR],
        page_va(i)
    );
    check!(
        m.mr[fault::VM_ACCESS] & WRITE_ACCESS == 0,
        "read fault {i} reported as a write"
    );
}

pub fn test_pager(env: &mut Env) {
    let mark = env.next;
    let ep = env.retype(ObjectType::Endpoint, 0).unwrap();
    let reply = env.retype(ObjectType::Reply, 0).unwrap();
    let done = env.retype(ObjectType::Notification, 0).unwrap();
    DONE.store(done, Ordering::Relaxed);
    let table_probe = env.map_new_page(PAGER_VA);
    frame_unmap(table_probe).unwrap();
    let spare = env.retype(ObjectType::SmallFrame, 0).unwrap();
    let r = frame_map_reply(spare, reply, Rights::RW, 0);
    check!(r == Err(Error::IllegalOperation), "mapped through an idle reply: {r:?}");
    let r = frame_map_reply(spare, ep, Rights::RW, 0);
    check!(
        r == Err(Error::InvalidCapability),
        "an endpoint accepted as reply: {r:?}"
    );
    let client = env.spawn(pager_client, ep, 100, ep);
    let m = microhx_sys::recv(ep, reply);
    check!(m.label() == PLAIN_CALL, "client call label {}", m.label());
    let r = frame_map_reply(spare, reply, Rights::RW, 0);
    check!(
        r == Err(Error::IllegalOperation),
        "mapped through a reply to a plain call: {r:?}"
    );
    microhx_sys::send(reply, &Msg::new(0, &[]));
    for i in 0..PAGES {
        let m = microhx_sys::recv(ep, reply);
        expect_fault(&m, i);
        let frame = filled(env, i);
        frame_map_reply(frame, reply, Rights::RW, 0).expect("map and resume");
    }
    let m = microhx_sys::recv(ep, reply);
    expect_fault(&m, PAGES);
    let frame = filled(env, PAGES);
    let r = frame_map_reply(frame, reply, Rights::RW, 0);
    check!(r == Err(Error::FailedLookup), "mapped without a page table: {r:?}");
    let pt = env.retype(ObjectType::PageTable, 0).unwrap();
    page_table_map(pt, SLOT_VSPACE, FAR_VA).unwrap();
    frame_map_reply(frame, reply, Rights::RW, 0).expect("retry after the page table");
    microhx_sys::wait(done);
    for (i, seen) in SEEN.iter().enumerate() {
        let v = seen.load(Ordering::Relaxed);
        check!(v == PATTERN + i, "page {i} read {v:#x}");
    }
    let v = unsafe { core::ptr::read_volatile(PAGER_VA as *const usize) };
    check!(v == WRITTEN, "write through a pager mapping read back {v}");
    let r = frame_map_reply(spare, reply, Rights::RW, 0);
    check!(r == Err(Error::IllegalOperation), "reply reused after resume: {r:?}");
    tcb_suspend(client).unwrap();
    println!("  {} faults served with one call each", PAGES + 1);
    env.release(mark);
}
