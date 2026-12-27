#![forbid(unsafe_code)]

use std::fs::File;
use std::io;
use std::process::ExitCode;

use hxfetch::Fetcher;
use hxlibc_link as _;
use hxposix::confine::pledge;
use hxtls::TrustStore;
use nook_web::{read_frame, write_frame};

const ROOTS: &str = "/etc/ssl/cert.pem";
const RANDOM: &str = "/dev/urandom";
const PROMISES: &str = "stdio inet dns";

fn run() -> io::Result<()> {
    let roots = std::fs::read_to_string(ROOTS).unwrap_or_default();
    let random = File::open(RANDOM)?;
    pledge(PROMISES).map_err(|e| io::Error::from_raw_os_error(e.0))?;
    let fetcher = Fetcher::new(TrustStore::from_pem(&roots), Box::new(random));
    hxfetch::serve(fetcher, io::stdin().lock(), io::stdout(), read_frame, write_frame)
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
