#![forbid(unsafe_code)]

use std::fs::File;
use std::io;
use std::process::ExitCode;

use hxlibc_link as _;
use hxposix::confine::pledge;
use hxweb_net::Fetcher;
use hxweb_processes::{read_frame, write_frame};
use hxweb_tls::TrustStore;

const ROOTS: &str = "/etc/ssl/cert.pem";
const RANDOM: &str = "/dev/urandom";
const PROMISES: &str = "stdio inet dns";

fn run() -> io::Result<()> {
    let roots = std::fs::read_to_string(ROOTS).unwrap_or_default();
    let random = File::open(RANDOM)?;
    pledge(PROMISES).map_err(|e| io::Error::from_raw_os_error(e.0))?;
    let fetcher = Fetcher::new(TrustStore::from_pem(&roots), Box::new(random));
    hxweb_net::serve(fetcher, io::stdin().lock(), io::stdout(), read_frame, write_frame)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            eprintln!("hxweb-fetch: {e}");
            ExitCode::FAILURE
        }
    }
}
