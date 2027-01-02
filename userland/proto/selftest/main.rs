#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use hxproto::cred::Credentials;
use hxproto::drafts::Drafts;
use hxproto::selftest::{Client, DATA_BYTES, Error, Extent, Grant, NAME_BYTES, PROTOCOL, Record, Server, Service, msg};
use hxproto::transport::{Endpoint, Listener};
use hxproto::window::ShellRight;
use hxproto::{Bytes, Caller, Cap, Deferred, HELLO, ProtoError, REPLY, Request, Wire, role};
use hxrt::ipc::{Msg, Notification};
use hxrt::space;
use hxrt::sys::abi::{MessageInfo, Rights};
use hxrt::sys::invoke::{platform_control_power_off, platform_control_reset};
use hxrt::thread::{self, JoinHandle};
use hxrt::{println, sys};

hxrt::main!(main);

const PASS: &str = "HXPROTO-TEST: PASS";
const FAIL: &str = "HXPROTO-TEST: FAIL";
const STOP: &str = "hxproto-test: platform stop";

pub(crate) const CLIENT_BADGE: usize = 0x11;
const TAKE_BADGE: usize = 1 << 4;
const GIVE_BADGE: usize = 1 << 2;
const CAP_ROUNDS: usize = 100;
const WORKERS: usize = 4;
const WORKER_CALLS: usize = 2000;
pub(crate) const BENCH_CALLS: usize = 4000;

macro_rules! check {
    ($cond:expr, $($arg:tt)*) => {
        if !$cond {
            println!("  check failed: {}", format_args!($($arg)*));
            fail();
        }
    };
}

mod rings;

fn fail() -> ! {
    println!("{FAIL}");
    hxrt::abort()
}

fn ok<T, E: core::fmt::Debug>(r: Result<T, E>, what: &str) -> T {
    r.unwrap_or_else(|e| {
        println!("  {what}: {e:?}");
        fail()
    })
}

struct State {
    stopped: bool,
    signal: Notification,
    pending: Vec<(Deferred, u32)>,
}

impl Server for State {
    fn add(&mut self, _: &Caller, a: u32, b: u32) -> Result<u32, Error> {
        a.checked_add(b).ok_or(Error::Overflow)
    }

    fn negate(&mut self, _: &Caller, value: i64) -> Result<i64, Error> {
        value.checked_neg().ok_or(Error::Overflow)
    }

    fn reverse(&mut self, _: &Caller, data: Bytes<DATA_BYTES>) -> Result<Bytes<DATA_BYTES>, Error> {
        let reversed: Vec<u8> = data.as_slice().iter().rev().copied().collect();
        Bytes::from_slice(&reversed).ok_or(Error::Protocol(ProtoError::TooLong))
    }

    fn whoami(&mut self, caller: &Caller) -> Result<usize, Error> {
        match caller.badge {
            0 => Err(Error::Denied),
            b => Ok(b),
        }
    }

    fn give(&mut self, _: &Caller, cap: Cap) -> Result<Option<usize>, Error> {
        match cap {
            Cap::Slot(c) => {
                Notification(c).signal();
                space::destroy(c).map_err(|_| Error::Protocol(ProtoError::Transport))?;
                Ok(None)
            }
            Cap::Badge(b) => Ok(Some(b)),
        }
    }

    fn take(&mut self, _: &Caller) -> Result<Cap, Error> {
        Ok(Cap::Slot(self.signal.0))
    }

    fn mix(
        &mut self,
        _: &Caller,
        bytes: [u8; 4],
        flag: bool,
        small: Option<i8>,
    ) -> Result<(u16, bool, Option<i8>), Error> {
        Ok((
            u16::from_le_bytes([bytes[0], bytes[3]]),
            !flag,
            small.map(i8::wrapping_neg),
        ))
    }

    fn later(&mut self, caller: &Caller, value: u32) -> Result<u32, Error> {
        let deferred = caller.defer().ok_or(Error::Denied)?;
        self.pending.push((deferred, value));
        Ok(0)
    }

    fn waiting(&mut self, _: &Caller) -> Result<u32, Error> {
        Ok(self.pending.len() as u32)
    }

    fn release(&mut self, _: &Caller) -> Result<u32, Error> {
        let n = self.pending.len() as u32;
        for (deferred, value) in self.pending.drain(..) {
            deferred.reply::<msg::later>(value.checked_add(1).ok_or(Error::Overflow));
        }
        Ok(n)
    }

    fn abandon(&mut self, _: &Caller) -> Result<u32, Error> {
        let n = self.pending.len() as u32;
        self.pending.clear();
        Ok(n)
    }

    fn stop(&mut self, _: &Caller) -> Result<(), Error> {
        self.stopped = true;
        Ok(())
    }

    fn inspect(&mut self, _: &Caller, record: Record) -> Result<Record, Error> {
        let name: Vec<u8> = record.name.as_slice().iter().rev().copied().collect();
        Ok(Record {
            id: record.id.checked_add(1).ok_or(Error::Overflow)?,
            offset: record.offset.checked_neg().ok_or(Error::Overflow)?,
            name: Bytes::from_slice(&name).ok_or(Error::Protocol(ProtoError::TooLong))?,
            extents: [record.extents[1], record.extents[0]],
            parent: match record.parent {
                Some(_) => None,
                None => Some(record.extents[0]),
            },
            hidden: !record.hidden,
        })
    }

    fn grant(&mut self, caller: &Caller, grant: Grant) -> Result<(u8, Option<usize>), Error> {
        Ok((grant.tag, self.give(caller, grant.cap)?))
    }

    fn trio(
        &mut self,
        caller: &Caller,
        a: Cap,
        b: Cap,
        c: Cap,
    ) -> Result<(Option<usize>, Option<usize>, Option<usize>), Error> {
        Ok((self.give(caller, a)?, self.give(caller, b)?, self.give(caller, c)?))
    }

    fn deal(&mut self, _: &Caller) -> Result<(Cap, Cap, Cap), Error> {
        let cap = Cap::Slot(self.signal.0);
        Ok((cap, cap, cap))
    }
}

pub(crate) fn start_server(ep: Endpoint, signal: Notification) -> JoinHandle<()> {
    ok(
        thread::spawn(move || {
            let mut listener = ok(Listener::new(ep), "listener");
            let mut service = Service(State {
                stopped: false,
                signal,
                pending: Vec::new(),
            });
            listener.serve(&mut service, |s| s.0.stopped);
        }),
        "spawn server",
    )
}

fn main() -> i32 {
    println!(
        "hxproto-test: {} cpu(s), {} free slots",
        space::cpus(),
        space::free_slots()
    );
    let ep = ok(Endpoint::new(), "endpoint");
    let taken = ok(Notification::new(), "notification");
    let server = start_server(ep, ok(taken.mint(TAKE_BADGE), "mint"));
    let client = ok(
        Client::connect(ok(ep.mint(Rights::ALL, CLIENT_BADGE), "mint")),
        "connect",
    );
    println!("hxproto-test: scalars");
    scalars(&client);
    println!("hxproto-test: badges");
    badges(&client, ep);
    println!("hxproto-test: roles");
    roles();
    shell_right();
    drafts_of_the_gone();
    println!("hxproto-test: bytes");
    bytes(&client);
    println!("hxproto-test: structures");
    structures(&client);
    println!("hxproto-test: capabilities");
    capabilities(&client, taken);
    several_capabilities(&client, taken);
    println!("hxproto-test: malformed requests");
    malformed(ep);
    println!("hxproto-test: versions");
    versions(ep, taken);
    println!("hxproto-test: concurrent clients");
    concurrent(ep);
    println!("hxproto-test: deferred replies");
    deferred(ep);
    println!("hxproto-test: benchmark");
    benchmark(&client);
    rings::run(&client, ep);
    ok(client.stop(), "stop");
    server.join();
    println!("{PASS}");
    stop()
}

fn scalars(c: &Client) {
    check!(c.add(2, 3) == Ok(5), "add");
    check!(c.add(u32::MAX, 1) == Err(Error::Overflow), "add overflow");
    check!(c.negate(-5) == Ok(5), "negate");
    check!(c.negate(i64::MIN) == Err(Error::Overflow), "negate overflow");
    let mixed = c.mix([0x34, 9, 9, 0x12], true, Some(-128));
    check!(mixed == Ok((0x1234, false, Some(-128))), "mix {mixed:?}");
    let mixed = c.mix([0, 0, 0, 0], false, None);
    check!(mixed == Ok((0, true, None)), "mix {mixed:?}");
}

fn badges(c: &Client, ep: Endpoint) {
    check!(c.whoami() == Ok(CLIENT_BADGE), "badged client");
    let plain = ok(Client::connect(ep), "connect unbadged");
    check!(plain.whoami() == Err(Error::Denied), "unbadged client");
}

fn drafts_of_the_gone() {
    let mut drafts = Drafts::new(16);
    check!(
        drafts.stage(1, b"kept", true).is_ok() && drafts.stage(2, b"lost", true).is_ok(),
        "two drafts are staged"
    );
    drafts.retain(|owner| owner == 1);
    check!(
        drafts.finish(1, b"!", true).is_ok_and(|m| m == b"kept!"),
        "a living owner keeps its draft"
    );
    check!(
        drafts.finish(2, b"!", true).is_ok_and(|m| m == b"!"),
        "the draft of a gone owner is freed"
    );
}

fn shell_right() {
    let shell = role::badge_of(&Credentials::ROOT, 7);
    let other = role::badge_of(&Credentials::ROOT, 8);
    let mut right = ShellRight::default();
    check!(
        right.admits(shell) && right.admits(other),
        "with no shell appointed anyone manages"
    );
    right.appoint(7);
    check!(
        right.admits(shell) && !right.admits(other) && !right.admits(CLIENT_BADGE),
        "only the appointed shell manages"
    );
    right.appoint(0);
    check!(right.admits(other), "a released right is free again");
}

fn roles() {
    const HANDLE: usize = 1 << 62;
    const SESSION: usize = 1 << 40;
    let root = role::badge_of(&Credentials::ROOT, 7);
    let person = Credentials {
        uid: 1001,
        euid: 1001,
        suid: 1001,
        gid: 1001,
        egid: 1001,
        sgid: 1001,
        groups_len: 0,
        ..Credentials::ROOT
    };
    let person = role::badge_of(&person, 8);
    check!(
        role::is_superuser(root) && role::is_operator(root),
        "root is privileged"
    );
    check!(
        !role::is_superuser(person) && !role::is_operator(person),
        "a person is not"
    );
    check!(
        role::user_of(person) == Some(1001) && role::process_of(person) == Some(8),
        "a person is known"
    );
    check!(
        role::is_superuser(0) && role::is_superuser(CLIENT_BADGE),
        "system servers are trusted"
    );
    for minted in [HANDLE, HANDLE | 5 << 24 | 3, SESSION, SESSION + 9] {
        check!(
            !role::is_superuser(minted) && !role::is_operator(minted),
            "a handle gives no rights"
        );
        check!(role::user_of(minted).is_none(), "a handle has no user");
    }
}

fn bytes(c: &Client) {
    for len in [0, 1, 7, 8, 9, 31, 32, 33, 255, DATA_BYTES - 1, DATA_BYTES] {
        let data: Vec<u8> = (0..len).map(|i| (i * 7 + 3) as u8).collect();
        let sent = ok(Bytes::<DATA_BYTES>::from_slice(&data).ok_or(()), "bytes");
        let back = ok(c.reverse(sent), "reverse");
        check!(back.as_slice().iter().eq(data.iter().rev()), "reverse of {len} bytes");
    }
    check!(Bytes::<4>::from_slice(&[0; 5]).is_none(), "oversized bytes accepted");
}

fn record(id: u16, name: &[u8], parent: Option<Extent>) -> Record {
    Record {
        id,
        offset: -7,
        name: Bytes::from_slice(name).unwrap_or_else(|| fail()),
        extents: [
            Extent {
                start: u64::MAX,
                len: 1,
            },
            Extent {
                start: 0,
                len: u32::MAX,
            },
        ],
        parent,
        hidden: false,
    }
}

fn structures(c: &Client) {
    check!(
        Record::MAX_WORDS == 2 + 1 + NAME_BYTES.div_ceil(8) + 4 + 3 + 1,
        "record words {}",
        Record::MAX_WORDS
    );
    check!(Record::CAPS == 0 && Grant::CAPS == 1, "structure caps");
    let full = [b'n'; NAME_BYTES];
    for (name, parent) in [
        (&b""[..], None),
        (&b"abc"[..], Some(Extent { start: 5, len: 6 })),
        (&full[..], None),
    ] {
        let sent = record(41, name, parent);
        let got = ok(c.inspect(sent), "inspect");
        let reversed: Vec<u8> = name.iter().rev().copied().collect();
        check!(
            got.id == 42 && got.offset == 7 && got.name.as_slice() == &reversed[..],
            "inspect scalars {got:?}"
        );
        check!(
            got.extents == [sent.extents[1], sent.extents[0]] && got.hidden,
            "inspect extents {got:?}"
        );
        check!(
            got.parent == parent.xor(Some(sent.extents[0])),
            "inspect parent {got:?}"
        );
        let back = ok(c.inspect(got), "inspect back");
        check!(back.extents == sent.extents && !back.hidden, "inspect back {back:?}");
    }
    check!(
        c.inspect(record(u16::MAX, b"", None)) == Err(Error::Overflow),
        "inspect overflow"
    );
}

fn several_capabilities(c: &Client, taken: Notification) {
    let target = ok(Notification::new(), "notification");
    let mut free = 0;
    for round in 0..CAP_ROUNDS {
        if round == 1 {
            free = space::free_slots();
        }
        let given: [Notification; 3] = core::array::from_fn(|i| ok(target.mint(1 << i), "mint"));
        let [a, b, d] = given.map(|n| Cap::Slot(n.0));
        let sent = c.trio(a, b, d);
        check!(sent == Ok((None, None, None)), "trio {sent:?}");
        check!(target.poll() == 0b111, "not every given notification was signalled");
        given.into_iter().for_each(|n| ok(n.destroy(), "destroy"));
        let (a, b, d) = ok(c.deal(), "deal");
        for cap in [a, b, d] {
            let Cap::Slot(copy) = cap else { fail() };
            Notification(copy).signal();
            check!(taken.poll() == TAKE_BADGE, "dealt capability is not the server's");
            ok(space::destroy(copy), "destroy");
        }
    }
    check!(space::free_slots() == free, "several capabilities leaked slots");
    let own = Cap::Slot(c.endpoint().0);
    let one = ok(target.mint(1), "mint");
    let mixed = c.trio(own, Cap::Slot(one.0), own);
    check!(
        mixed == Ok((Some(CLIENT_BADGE), None, Some(CLIENT_BADGE))),
        "own endpoint between capabilities {mixed:?}"
    );
    check!(target.poll() == 1, "the capability between two badges was lost");
    ok(one.destroy(), "destroy");
    ok(target.destroy(), "destroy");
}

fn capabilities(c: &Client, taken: Notification) {
    let target = ok(Notification::new(), "notification");
    let mut free = 0;
    for round in 0..CAP_ROUNDS {
        if round == 1 {
            free = space::free_slots();
        }
        let given = ok(target.mint(GIVE_BADGE), "mint");
        check!(c.give(Cap::Slot(given.0)) == Ok(None), "give");
        check!(target.poll() == GIVE_BADGE, "given notification was not signalled");
        ok(given.destroy(), "destroy");
        let Cap::Slot(copy) = ok(c.take(), "take") else { fail() };
        Notification(copy).signal();
        check!(taken.poll() == TAKE_BADGE, "taken notification is not the server's");
        ok(space::destroy(copy), "destroy");
    }
    check!(
        space::free_slots() == free,
        "slots leaked: {} -> {}",
        free,
        space::free_slots()
    );
    let own = c.endpoint();
    check!(
        c.give(Cap::Slot(own.0)) == Ok(Some(CLIENT_BADGE)),
        "own endpoint is not unwrapped"
    );
    check!(
        c.give(Cap::Badge(1)) == Err(Error::Protocol(ProtoError::Unsendable)),
        "badge sent as a capability"
    );
    let free = space::free_slots();
    for tag in 0..CAP_ROUNDS as u8 {
        let given = ok(target.mint(GIVE_BADGE), "mint");
        let granted = c.grant(Grant {
            tag,
            cap: Cap::Slot(given.0),
        });
        check!(granted == Ok((tag, None)), "grant {granted:?}");
        check!(target.poll() == GIVE_BADGE, "granted notification was not signalled");
        ok(given.destroy(), "destroy");
    }
    check!(space::free_slots() == free, "grants leaked slots");
    check!(
        c.grant(Grant {
            tag: 9,
            cap: Cap::Slot(own.0)
        }) == Ok((9, Some(CLIENT_BADGE))),
        "own endpoint in a structure is not unwrapped"
    );
    check!(
        c.grant(Grant {
            tag: 1,
            cap: Cap::Badge(1)
        }) == Err(Error::Protocol(ProtoError::Unsendable)),
        "badge in a structure sent as a capability"
    );
    ok(target.destroy(), "destroy");
}

fn raw(ep: Endpoint, label: usize, words: &[usize]) -> Msg {
    let spill = &mut sys::ipc_buffer().msg;
    for (i, &w) in words.iter().enumerate().skip(4) {
        spill[i] = w;
    }
    ep.call(&Msg::new(label, words))
}

fn expect_status(r: &Msg, status: usize, what: &str) {
    check!(r.label() == REPLY | status, "{what}: reply label {:#x}", r.label());
}

fn malformed(ep: Endpoint) {
    let malformed = ProtoError::Malformed.status();
    expect_status(&raw(ep, msg::add::ORDINAL, &[1]), malformed, "missing argument");
    expect_status(
        &raw(ep, msg::add::ORDINAL, &[1 << 40, 1]),
        malformed,
        "u32 out of range",
    );
    expect_status(&raw(ep, msg::add::ORDINAL, &[1, 2, 3]), malformed, "trailing word");
    expect_status(
        &raw(ep, 99, &[]),
        ProtoError::UnknownMessage.status(),
        "unknown ordinal",
    );
    expect_status(
        &raw(ep, msg::mix::ORDINAL, &[0, 0, 0, 0, 2, 0]),
        malformed,
        "bool out of range",
    );
    expect_status(
        &raw(ep, msg::reverse::ORDINAL, &[3, 0xff00_0000_0063_6261]),
        malformed,
        "bytes padding",
    );
    expect_status(
        &raw(ep, msg::reverse::ORDINAL, &[DATA_BYTES + 1]),
        malformed,
        "bytes length",
    );
    let record_words = |id: usize, offset: usize, extent_len: usize, tag: usize, hidden: usize| {
        Vec::from([id, offset, 0, 3, extent_len, 5, 6, tag, hidden])
    };
    for (words, what) in [
        (record_words(1, 2, 4, 0, 2), "structure bool"),
        (record_words(1 << 16, 2, 4, 0, 0), "structure u16"),
        (record_words(1, 1 << 40, 4, 0, 0), "structure i32"),
        (record_words(1, 2, 1 << 40, 0, 0), "nested structure u32"),
        (record_words(1, 2, 4, 2, 0), "structure option tag"),
    ] {
        expect_status(&raw(ep, msg::inspect::ORDINAL, &words), malformed, what);
    }
    let r = raw(ep, msg::inspect::ORDINAL, &[1, (-2isize) as usize, 0, 3, 4, 5, 6, 0, 0]);
    expect_status(&r, 0, "raw inspect");
    check!(
        r.info.length() == 11 && r.mr[..2] == [2, 2],
        "raw inspect {:?} length {}",
        r.mr,
        r.info.length()
    );
    expect_status(
        &raw(ep, msg::inspect::ORDINAL, &[1, 2, 0, 3, 4, 5, 6, 0]),
        malformed,
        "structure missing field",
    );
    expect_status(
        &raw(ep, msg::inspect::ORDINAL, &[1, 2, 0, 3, 4, 5, 6, 0, 0, 0]),
        malformed,
        "structure trailing word",
    );
    let r = raw(ep, msg::add::ORDINAL, &[40, 2]);
    expect_status(&r, 0, "raw add");
    check!(r.mr[0] == 42 && r.info.length() == 1, "raw add result");
    let free = space::free_slots();
    for _ in 0..CAP_ROUNDS {
        let stray = ok(Notification::new(), "notification");
        sys::ipc_buffer().caps_or_badges[0] = stray.0;
        let r = ep.call(&Msg {
            info: MessageInfo::new(msg::add::ORDINAL, 0, 1, 2),
            badge: 0,
            mr: [1, 2, 0, 0],
        });
        expect_status(&r, malformed, "unexpected capability");
        ok(stray.destroy(), "destroy");
    }
    check!(space::free_slots() == free, "unexpected capabilities leaked slots");
}

fn versions(ep: Endpoint, not_an_endpoint: Notification) {
    let version = ProtoError::Version.status();
    let (id, major, minor) = (PROTOCOL.id, PROTOCOL.major, PROTOCOL.minor);
    expect_status(&raw(ep, HELLO, &[id ^ 1, major, 0]), version, "foreign protocol");
    expect_status(&raw(ep, HELLO, &[id, major + 1, 0]), version, "newer major");
    expect_status(&raw(ep, HELLO, &[id, major, minor + 1]), version, "newer minor");
    let r = raw(ep, HELLO, &[id, major, minor]);
    expect_status(&r, 0, "hello");
    check!(r.mr[..3] == [id, major, minor], "hello reply {:?}", r.mr);
    let wrong = Client::connect(Endpoint(not_an_endpoint.0));
    check!(
        wrong.err() == Some(Error::Protocol(ProtoError::Transport)),
        "notification accepted as a server"
    );
}

fn concurrent(ep: Endpoint) {
    let workers: Vec<_> = (0..WORKERS)
        .map(|i| {
            let badge = 0x100 + i;
            let client = ok(Client::connect(ok(ep.mint(Rights::ALL, badge), "mint")), "connect");
            ok(
                thread::spawn(move || {
                    for n in 0..WORKER_CALLS as u32 {
                        if client.add(n, badge as u32) != Ok(n + badge as u32) || client.whoami() != Ok(badge) {
                            return false;
                        }
                    }
                    ok(space::destroy(client.endpoint().0), "destroy");
                    true
                }),
                "spawn",
            )
        })
        .collect();
    for (i, w) in workers.into_iter().enumerate() {
        check!(w.join(), "worker {i} got a wrong reply");
    }
}

const DEFERRED_CLIENTS: usize = 3;
const PAYLOAD_CALLS: usize = 200;
const DEFERRED_ROUNDS: usize = 4;

fn await_waiting(c: &Client, n: u32) {
    while c.waiting() != Ok(n) {
        sys::yield_now();
    }
}

fn later_clients(ep: Endpoint, count: usize) -> Vec<(u32, JoinHandle<Result<u32, Error>>)> {
    (0..count)
        .map(|i| {
            let client = ok(Client::connect(ok(ep.mint(Rights::ALL, 0x200 + i), "mint")), "connect");
            let value = 40 + i as u32;
            let worker = ok(
                thread::spawn(move || {
                    let got = client.later(value);
                    ok(space::destroy(client.endpoint().0), "destroy");
                    got
                }),
                "spawn",
            );
            (value, worker)
        })
        .collect()
}

fn intact_payloads(c: &Client) {
    let data: [u8; DATA_BYTES] = core::array::from_fn(|i| i as u8);
    let mirrored: [u8; DATA_BYTES] = core::array::from_fn(|i| (DATA_BYTES - 1 - i) as u8);
    for _ in 0..PAYLOAD_CALLS {
        let sent = Bytes::from_slice(&data).unwrap_or_else(|| fail());
        let got = ok(c.reverse(sent), "reverse");
        check!(
            got.as_slice() == mirrored,
            "a request was damaged after a deferred reply"
        );
    }
}

fn deferred(ep: Endpoint) {
    let c = ok(Client::connect(ok(ep.mint(Rights::ALL, 0x1ff), "mint")), "connect");
    for _ in 0..DEFERRED_ROUNDS {
        let workers = later_clients(ep, DEFERRED_CLIENTS);
        intact_payloads(&c);
        await_waiting(&c, DEFERRED_CLIENTS as u32);
        check!(c.add(2, 3) == Ok(5), "server answers while replies are deferred");
        check!(c.release() == Ok(DEFERRED_CLIENTS as u32), "release count");
        for (value, w) in workers {
            let got = w.join();
            check!(got == Ok(value + 1), "deferred reply for {value}: {got:?}");
        }
    }
    let workers = later_clients(ep, 1);
    await_waiting(&c, 1);
    check!(c.abandon() == Ok(1), "abandon count");
    for (_, w) in workers {
        let got = w.join();
        check!(
            got == Err(Error::Protocol(ProtoError::Broken)),
            "abandoned deferral gives {got:?}"
        );
    }
    check!(c.waiting() == Ok(0), "nothing left waiting");
    ok(space::destroy(c.endpoint().0), "destroy");
}

fn benchmark(c: &Client) {
    let Some(bi) = hxrt::boot_info() else { fail() };
    let frequency = bi.counter_frequency as u64;
    let start = sys::counter();
    for i in 0..BENCH_CALLS as u32 {
        check!(c.add(i, 1) == Ok(i + 1), "add");
    }
    let typed = sys::counter() - start;
    let ep = c.endpoint();
    let start = sys::counter();
    for i in 0..BENCH_CALLS {
        check!(ep.call(&Msg::new(msg::add::ORDINAL, &[i, 1])).mr[0] == i + 1, "raw add");
    }
    let raw = sys::counter() - start;
    let per_call = |ticks: u64| sys::counter_to_ns(ticks, frequency) / BENCH_CALLS as u64;
    println!(
        "  {BENCH_CALLS} calls: typed client {} ns/call, raw messages {} ns/call",
        per_call(typed),
        per_call(raw)
    );
}

fn stop() -> ! {
    let Some(bi) = hxrt::boot_info() else { fail() };
    println!("{STOP}");
    let power = platform_control_power_off(bi.platform_control);
    let reset = platform_control_reset(bi.platform_control);
    println!("  platform control returned: power off {power:?}, reset {reset:?}");
    fail()
}
