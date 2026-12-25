#![no_std]
#![no_main]

extern crate alloc;

mod config;
mod manager;
mod protection;
mod space;

use hxproto::mm::Service;
use hxproto::root;
use hxproto::transport::Listener;
use hxrt::ipc::Endpoint;
use hxrt::println;

use config::Config;
use manager::Manager;

hxrt::main!(main);

const SERVICE: &str = "/svc/mm";
const UNRELEASED: i32 = 2;

fn main() -> i32 {
    let Some(si) = hxrt::start_info() else {
        println!("hxmm: must be started by hxroot");
        return 1;
    };
    let config = match Config::parse(hxrt::args().skip(1)) {
        Ok(c) => c,
        Err(e) => {
            println!("hxmm: bad arguments: {e:?}");
            return 1;
        }
    };
    let Some(endpoint) = hxrt::lookup(SERVICE) else {
        println!("hxmm: no {SERVICE} in the namespace");
        return 1;
    };
    let root = match root::Client::connect(Endpoint(si.parent)) {
        Ok(r) => r,
        Err(e) => {
            println!("hxmm: cannot reach hxroot: {e:?}");
            return 1;
        }
    };
    let manager = match Manager::new(root, config, si.user_top) {
        Ok(m) => m,
        Err(e) => {
            println!("hxmm: cannot start: {e:?}");
            return 1;
        }
    };
    let mut listener = match Listener::new(Endpoint(endpoint)) {
        Ok(l) => l,
        Err(e) => {
            println!("hxmm: listener: {e:?}");
            return 1;
        }
    };
    let mut service = Service(manager);
    listener.serve(&mut service, |s| s.0.finished());
    let manager = service.0;
    if manager.idle_chunks() == manager.chunks() {
        return 0;
    }
    println!(
        "hxmm: {} of {} chunks still in use after {} clients",
        manager.chunks() - manager.idle_chunks(),
        manager.chunks(),
        manager.departed()
    );
    UNRELEASED
}
