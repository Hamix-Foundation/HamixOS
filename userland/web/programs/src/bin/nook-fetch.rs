#![forbid(unsafe_code)]

use std::fs::File;
use std::io::{self, Stdout};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};

use hxfetch::Fetcher;
use hxlibc_link as _;
use hxposix::confine::pledge;
use hxtls::TrustStore;
use hxweb_wire::Request;
use nook_web::{read_frame, write_frame};

const ROOTS: &str = "/etc/ssl/cert.pem";
const RANDOM: &str = "/dev/urandom";
const PROMISES: &str = "stdio inet dns";
const WORKERS: usize = 8;
const WORKER_STACK: usize = 512 << 10;

fn work(fetcher: &Fetcher, requests: &Mutex<Receiver<Request>>, output: &Mutex<Stdout>) {
    loop {
        let next = requests.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(request) = next else {
            return;
        };
        let reply = fetcher.fetch(&request).encode();
        let mut output = output.lock().unwrap_or_else(PoisonError::into_inner);
        if write_frame(&mut *output, &reply).is_err() {
            std::process::exit(0);
        }
    }
}

fn run() -> io::Result<()> {
    let roots = std::fs::read_to_string(ROOTS).unwrap_or_default();
    let random = File::open(RANDOM)?;
    pledge(PROMISES).map_err(|e| io::Error::from_raw_os_error(e.0))?;
    let fetcher = Arc::new(Fetcher::new(TrustStore::from_pem(&roots), Box::new(random)));
    let (sender, receiver) = mpsc::channel();
    let receiver = Arc::new(Mutex::new(receiver));
    let output = Arc::new(Mutex::new(io::stdout()));
    for _ in 0..WORKERS {
        let (fetcher, receiver, output) = (fetcher.clone(), receiver.clone(), output.clone());
        let worker = std::thread::Builder::new().stack_size(WORKER_STACK);
        worker.spawn(move || work(&fetcher, &receiver, &output))?;
    }
    let mut input = io::stdin().lock();
    while let Ok(bytes) = read_frame(&mut input) {
        let Some(request) = Request::decode(&bytes) else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        if sender.send(request).is_err() {
            break;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            eprintln!("nook-fetch: {e}");
            ExitCode::FAILURE
        }
    }
}
