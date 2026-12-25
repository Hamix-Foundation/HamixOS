use alloc::vec::Vec;

use hxproto::ring::{Geometry, PAGE_BYTES};
use hxproto::selftest::{Client, Error, msg};
use hxproto::transport::{Endpoint, RingClient, RingId, RingSet};
use hxproto::{Bytes, Cap, ProtoError, RING_CLOSE, RING_OPEN, RING_PAGE, Request, Status};
use hxrt::ipc::{Msg, Notification};
use hxrt::space;
use hxrt::sys::abi::{CPtr, Error as KernelError, Rights};
use hxrt::sys::invoke::frame_unmap;
use hxrt::{println, sys, thread};

use crate::{BENCH_CALLS, CLIENT_BADGE, fail, ok};

const SMALL: Option<Geometry> = Geometry::new(0, 8);
const WIDE: Option<Geometry> = Geometry::new(3, 32);
const PIPELINED: usize = 3000;
const REOPENS: usize = 20;
const RING_WORKERS: usize = 4;
const BENCH_BATCH: usize = 32;
const SET_SERVERS: usize = 3;
const SET_RINGS: usize = 70;
const SET_ROUNDS: usize = 20;
const SCARCE_SLOTS: core::ops::RangeInclusive<usize> = 6..=12;
const SETTLE_NS: u64 = 2_000_000_000;

fn geometry(g: Option<Geometry>) -> Geometry {
    g.unwrap_or_else(|| fail())
}

fn open(c: &Client, g: Option<Geometry>) -> RingClient {
    ok(RingClient::open(c.channel(), geometry(g)), "open ring")
}

fn next(r: &mut RingClient) -> hxproto::transport::Completion {
    match ok(r.wait(), "wait") {
        Some(c) => c,
        None => {
            println!("  nothing in flight");
            fail()
        }
    }
}

pub fn run(c: &Client, ep: Endpoint) {
    println!("hxproto-test: ring geometry");
    geometries();
    println!("hxproto-test: ring batches");
    batches(c);
    println!("hxproto-test: ring pipeline");
    pipeline(c);
    println!("hxproto-test: ring errors");
    errors(c);
    println!("hxproto-test: ring reopen");
    reopen(c);
    println!("hxproto-test: ring hostile client");
    hostile(c, ep);
    println!("hxproto-test: concurrent rings");
    concurrent(ep);
    println!("hxproto-test: ring set over {SET_SERVERS} servers");
    ring_set(c);
    println!("hxproto-test: replies while the capability space grows");
    growth(c);
    println!("hxproto-test: ring benchmark");
    benchmark(c);
}

fn geometries() {
    let small = geometry(SMALL);
    check!(
        small.capacity() == 32 && small.payload_words() == 6,
        "small ring geometry"
    );
    let wide = geometry(WIDE);
    check!(
        wide.capacity() == 64 && wide.payload_words() == 30,
        "wide ring geometry"
    );
    check!(Geometry::new(5, 8).is_none(), "too many pages accepted");
    check!(
        Geometry::new(0, 6).is_none(),
        "slot size that is not a power of two accepted"
    );
    check!(Geometry::new(0, 64).is_none(), "oversized slot accepted");
}

fn batches(c: &Client) {
    let mut r = open(c, SMALL);
    let capacity = r.capacity();
    for tag in 0..capacity {
        ok(r.submit::<msg::add>(tag, &(tag as u32, 1000)), "submit");
    }
    check!(
        r.submit::<msg::add>(capacity, &(0, 0)) == Err(ProtoError::Busy),
        "ring accepted more requests than it can complete"
    );
    r.flush();
    let mut seen = Vec::new();
    while let Some(done) = ok(r.wait(), "wait") {
        let tag = done.tag;
        let value = done.reply::<msg::add>();
        check!(value == Ok(tag as u32 + 1000), "completion {tag}: {value:?}");
        seen.push(tag);
    }
    check!(
        seen == (0..capacity).collect::<Vec<_>>(),
        "completions out of order: {seen:?}"
    );
    check!(r.in_flight() == 0, "requests left in flight");
    ok(r.close(), "close");
}

fn pipeline(c: &Client) {
    let mut r = open(c, WIDE);
    let mut submitted = 0;
    let mut completed = 0;
    while completed < PIPELINED {
        while submitted < PIPELINED && r.in_flight() < r.capacity() {
            ok(r.submit::<msg::negate>(submitted, &(submitted as i64,)), "submit");
            submitted += 1;
        }
        let done = next(&mut r);
        check!(
            done.tag == completed,
            "completion {} arrived as {}",
            completed,
            done.tag
        );
        check!(
            done.reply::<msg::negate>() == Ok(-(completed as i64)),
            "negate {completed}"
        );
        completed += 1;
    }
    ok(r.close(), "close");
}

fn errors(c: &Client) {
    let mut r = open(c, SMALL);
    let short = ok(Bytes::from_slice(b"hamixos rings").ok_or(()), "bytes");
    let long = ok(Bytes::from_slice(&[7; 100]).ok_or(()), "bytes");
    ok(r.submit::<msg::add>(1, &(u32::MAX, 1)), "submit");
    ok(r.submit::<msg::whoami>(2, &()), "submit");
    ok(r.submit::<msg::reverse>(3, &(short,)), "submit");
    check!(
        r.submit::<msg::reverse>(9, &(long,)) == Err(ProtoError::TooLong),
        "oversized entry accepted"
    );
    check!(
        r.submit::<msg::give>(9, &(Cap::Slot(c.endpoint().0),)) == Err(ProtoError::Unsendable),
        "capability sent through a ring"
    );
    ok(r.submit_words(4, 99, &[]), "submit");
    ok(r.submit_words(5, RING_OPEN, &[0, 8, 0]), "submit");
    ok(r.submit_words(6, msg::add::ORDINAL, &[1, 2, 3]), "submit");
    ok(r.submit_words(7, msg::mix::ORDINAL, &[0, 0, 0, 0, 2, 0]), "submit");
    r.flush();
    let overflow = next(&mut r);
    check!(
        overflow.reply::<msg::add>() == Err(Error::Overflow),
        "overflow through a ring"
    );
    let who = next(&mut r);
    check!(who.reply::<msg::whoami>() == Ok(CLIENT_BADGE), "ring caller badge");
    let reversed = next(&mut r).reply::<msg::reverse>();
    check!(
        reversed.map(|b| b.as_slice().iter().rev().eq(short.as_slice().iter())) == Ok(true),
        "reverse through a ring"
    );
    let unknown = ProtoError::UnknownMessage.status();
    let malformed = ProtoError::Malformed.status();
    for (tag, status) in [(4, unknown), (5, unknown), (6, malformed), (7, malformed)] {
        let done = next(&mut r);
        check!(
            done.tag == tag && done.status == status,
            "tag {} status {:#x}, expected tag {tag} status {status:#x}",
            done.tag,
            done.status
        );
    }
    let raw = Error::from_status(unknown);
    check!(
        raw == Error::Protocol(ProtoError::UnknownMessage),
        "status mapping {raw:?}"
    );
    ok(r.close(), "close");
}

fn reopen(c: &Client) {
    let mut free = 0;
    for round in 0..REOPENS {
        if round == 1 {
            free = space::free_slots();
        }
        let g = if round.is_multiple_of(2) { SMALL } else { WIDE };
        let mut r = open(c, g);
        ok(r.submit::<msg::add>(round, &(round as u32, 1)), "submit");
        r.flush();
        check!(
            next(&mut r).reply::<msg::add>() == Ok(round as u32 + 1),
            "reopened ring"
        );
        if round.is_multiple_of(3) {
            drop(r);
        } else {
            ok(r.close(), "close");
        }
    }
    check!(
        space::free_slots() == free,
        "ring reopen leaked slots: {} -> {}",
        free,
        space::free_slots()
    );
}

fn hostile(c: &Client, ep: Endpoint) {
    let channel = c.channel();
    let own = ok(Notification::new(), "notification");
    let bad: Result<(usize, usize, Cap), ProtoError> = channel.call(RING_OPEN, &(9usize, 8usize, Cap::Slot(own.0)));
    check!(bad.err() == Some(ProtoError::Malformed), "bad geometry accepted");
    let opened: (usize, usize, Cap) = ok(
        channel.call::<_, _, ProtoError>(RING_OPEN, &(0usize, 8usize, Cap::Slot(own.0))),
        "open",
    );
    let (id, _, Cap::Slot(server)) = opened else { fail() };
    let other = ok(
        Client::connect(ok(ep.mint(Rights::ALL, CLIENT_BADGE + 1), "mint")),
        "connect",
    );
    let stolen: Result<Cap, ProtoError> = other.channel().call(RING_PAGE, &(id, 0usize));
    check!(
        stolen.err() == Some(ProtoError::Malformed),
        "another client got a ring page"
    );
    let beyond: Result<Cap, ProtoError> = channel.call(RING_PAGE, &(id, 2usize));
    check!(beyond.err() == Some(ProtoError::Malformed), "page beyond the ring");
    let Cap::Slot(frame) = ok(channel.call::<_, Cap, ProtoError>(RING_PAGE, &(id, 0usize)), "page") else {
        fail()
    };
    let va = ok(space::reserve(PAGE_BYTES), "reserve");
    ok(space::map_frame(frame, va, Rights::RW), "map");
    unsafe { (va as *mut usize).write_volatile(1 << 40) };
    sys::nb_send(server, &Msg::default());
    check!(c.add(20, 22) == Ok(42), "server stopped answering after a corrupt ring");
    let closed: Result<(), ProtoError> = channel.call(RING_CLOSE, &(id,));
    check!(closed.is_ok(), "close of a broken ring: {closed:?}");
    let again: Result<(), ProtoError> = channel.call(RING_CLOSE, &(id,));
    check!(again.err() == Some(ProtoError::Malformed), "ring closed twice");
    check!(
        frame_unmap(frame) == Err(KernelError::InvalidCapability),
        "client copy of a ring page survived the close"
    );
    ok(space::destroy(frame), "destroy");
    space::release(va, PAGE_BYTES);
    ok(space::destroy(server), "destroy");
    ok(own.destroy(), "destroy");
    ok(space::destroy(other.endpoint().0), "destroy");
}

fn ring_set(main: &Client) {
    let extra: Vec<_> = (1..SET_SERVERS)
        .map(|i| {
            let ep = ok(Endpoint::new(), "endpoint");
            let server = crate::start_server(ep, ok(Notification::new(), "notification"));
            let client = ok(Client::connect(ok(ep.mint(Rights::ALL, 0x300 + i), "mint")), "connect");
            (ep, server, client)
        })
        .collect();
    let channels: Vec<&Client> = core::iter::once(main).chain(extra.iter().map(|(_, _, c)| c)).collect();
    exercise_set(&channels);
    let free = space::free_slots();
    exercise_set(&channels);
    let deadline = hxrt::time::monotonic_ns().saturating_add(SETTLE_NS);
    let settled = loop {
        if space::free_slots() == free {
            break true;
        }
        if hxrt::time::monotonic_ns() >= deadline {
            break false;
        }
        sys::yield_now();
    };
    check!(
        settled,
        "ring set changed free slots: {} -> {}",
        free,
        space::free_slots()
    );
    for (ep, server, client) in extra {
        ok(client.stop(), "stop");
        server.join();
        ok(space::destroy(client.endpoint().0), "destroy");
        ok(ep.destroy(), "destroy");
    }
}

fn exercise_set(channels: &[&Client]) {
    let mut set = ok(RingSet::new(), "ring set");
    let ids: Vec<RingId> = (0..SET_RINGS)
        .map(|i| {
            ok(
                set.open(channels[i % SET_SERVERS].channel(), geometry(SMALL)),
                "open in set",
            )
        })
        .collect();
    check!(set.wait().is_none(), "an idle ring set woke up");
    for round in 0..SET_ROUNDS {
        let depth = 1 + round % 3;
        let busy: Vec<usize> = (0..SET_RINGS).filter(|i| (i + round) % 4 != 0).collect();
        for &i in &busy {
            for k in 0..depth {
                ok(
                    set.submit::<msg::add>(ids[i], i * 8 + k, &(i as u32, round as u32)),
                    "submit",
                );
            }
        }
        let mut seen = alloc::vec![0usize; SET_RINGS];
        while let Some((id, done)) = set.wait() {
            let done = ok(done, "completion");
            let ring = done.tag / 8;
            check!(id == ids[ring], "completion of ring {ring} came from {id:?}");
            check!(done.tag % 8 == seen[ring], "ring {ring} completed out of order");
            let value = done.reply::<msg::add>();
            check!(value == Ok((ring + round) as u32), "ring {ring}: {value:?}");
            seen[ring] += 1;
        }
        for (i, &n) in seen.iter().enumerate() {
            let expected = if busy.contains(&i) { depth } else { 0 };
            check!(n == expected, "round {round}: ring {i} completed {n} of {expected}");
        }
    }
    for (n, &id) in ids.iter().enumerate() {
        ok(set.close(id), "close in set");
        check!(set.close(id) == Err(ProtoError::Malformed), "ring {n} closed twice");
    }
}

fn hold_all_but(spare: usize) -> Vec<CPtr> {
    let mut held = Vec::with_capacity(space::free_slots());
    while space::free_slots() > spare {
        held.push(ok(space::alloc_slot(), "slot"));
    }
    held
}

fn completes(r: &mut RingClient) -> bool {
    let deadline = hxrt::time::monotonic_ns().saturating_add(SETTLE_NS);
    while hxrt::time::monotonic_ns() < deadline {
        if let Some(done) = ok(r.try_complete(), "completion") {
            return done.reply::<msg::add>() == Ok(5);
        }
        sys::yield_now();
    }
    false
}

fn growth(c: &Client) {
    for spare in SCARCE_SLOTS {
        let held = hold_all_but(spare);
        let mut r = open(c, SMALL);
        ok(r.submit::<msg::add>(0, &(2, 3)), "submit");
        r.flush();
        check!(completes(&mut r), "ring opened with {spare} free slots never answered");
        ok(r.close(), "close");
        held.into_iter().for_each(space::free_slot);
    }
}

fn concurrent(ep: Endpoint) {
    let workers: Vec<_> = (0..RING_WORKERS)
        .map(|i| {
            let badge = 0x200 + i;
            let client = ok(Client::connect(ok(ep.mint(Rights::ALL, badge), "mint")), "connect");
            ok(
                thread::spawn(move || {
                    let mut r = open(&client, SMALL);
                    let mut submitted = 0;
                    let mut completed = 0;
                    while completed < PIPELINED {
                        while submitted < PIPELINED && r.in_flight() < r.capacity() {
                            let request = if submitted.is_multiple_of(2) {
                                msg::add::ORDINAL
                            } else {
                                msg::whoami::ORDINAL
                            };
                            let words: &[usize] = if request == msg::whoami::ORDINAL {
                                &[]
                            } else {
                                &[submitted, i]
                            };
                            ok(r.submit_words(submitted, request, words), "submit");
                            submitted += 1;
                        }
                        let done = next(&mut r);
                        let expected = if done.tag.is_multiple_of(2) {
                            done.tag + i
                        } else {
                            badge
                        };
                        if done.tag != completed || done.status != 0 || done.words() != [expected] {
                            return false;
                        }
                        completed += 1;
                    }
                    ok(r.close(), "close");
                    ok(space::destroy(client.endpoint().0), "destroy");
                    true
                }),
                "spawn",
            )
        })
        .collect();
    for (i, w) in workers.into_iter().enumerate() {
        check!(w.join(), "ring worker {i} got a wrong completion");
    }
}

fn benchmark(c: &Client) {
    let Some(bi) = hxrt::boot_info() else { fail() };
    let frequency = bi.counter_frequency as u64;
    let mut r = open(c, WIDE);
    let start = sys::counter();
    let mut done = 0;
    while done < BENCH_CALLS {
        for tag in 0..BENCH_BATCH {
            ok(r.submit::<msg::add>(tag, &(tag as u32, 1)), "submit");
        }
        r.flush();
        for _ in 0..BENCH_BATCH {
            let c = next(&mut r);
            check!(c.reply::<msg::add>().is_ok(), "ring add");
        }
        done += BENCH_BATCH;
    }
    let ticks = sys::counter() - start;
    println!(
        "  {done} requests in batches of {BENCH_BATCH}: {} ns/request",
        sys::counter_to_ns(ticks, frequency) / done as u64
    );
    ok(r.close(), "close");
}
