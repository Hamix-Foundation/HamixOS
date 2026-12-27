use std::fs::File;
use std::net::TcpListener;
use std::process::Command;

use crate::{Calls, Files, confine, hide_files, limit_memory};

const ROLE: &str = "NOOK_CONFINE_ROLE";

fn in_child(test: &str) {
    let own = std::env::current_exe().expect("own path");
    let mut child = Command::new(own);
    let status = child.args(["--exact", test, "--nocapture"]).env(ROLE, test).status();
    assert!(status.expect("a child").success());
}

fn is_child(test: &str) -> bool {
    std::env::var(ROLE).is_ok_and(|role| role == test)
}

#[test]
fn a_page_reaches_nothing() {
    const TEST: &str = "tests::a_page_reaches_nothing";
    if !is_child(TEST) {
        return in_child(TEST);
    }
    hide_files(Files::Nothing).expect("landlock");
    confine(Calls::Page).expect("seccomp");
    assert!(File::open("/etc/passwd").is_err());
    assert!(TcpListener::bind("127.0.0.1:0").is_err());
    assert!(Command::new("/bin/true").status().is_err());
    let sum = std::thread::spawn(|| (0..1000u64).collect::<Vec<_>>().iter().sum::<u64>());
    assert_eq!(sum.join().expect("a thread"), 499_500);
}

#[test]
fn the_network_process_writes_no_files() {
    const TEST: &str = "tests::the_network_process_writes_no_files";
    if !is_child(TEST) {
        return in_child(TEST);
    }
    let listener = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let address = listener.local_addr().expect("an address");
    hide_files(Files::System).expect("landlock");
    confine(Calls::Network).expect("seccomp");
    assert!(File::create("/tmp/hxweb-sandbox-test").is_err());
    assert!(Command::new("/bin/true").status().is_err());
    assert!(std::net::TcpStream::connect(address).is_ok());
}

#[test]
fn memory_has_a_limit() {
    const TEST: &str = "tests::memory_has_a_limit";
    if !is_child(TEST) {
        return in_child(TEST);
    }
    limit_memory(256 << 20).expect("a limit");
    assert!(Vec::<u8>::new().try_reserve_exact(1 << 30).is_err());
}
