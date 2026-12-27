use std::fs::File;
use std::io::Write;
use std::process::ExitCode;
use std::time::Instant;

use hxweb_net::Fetcher;
use hxweb_tls::TrustStore;
use hxweb_wire::{Destination, Request};

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let (Some(roots), urls) = (args.next(), args.collect::<Vec<_>>()) else {
        eprintln!("usage: get <roots.pem> <url>...");
        return ExitCode::FAILURE;
    };
    let (Ok(pem), Ok(entropy)) = (std::fs::read_to_string(roots), File::open("/dev/urandom")) else {
        return ExitCode::FAILURE;
    };
    let fetcher = Fetcher::new(TrustStore::from_pem(&pem), Box::new(entropy));
    for url in urls {
        let started = Instant::now();
        let request = Request::get(0, Destination::Document, url.clone(), None);
        match fetcher.fetch(&request).outcome {
            Ok(response) => {
                eprintln!(
                    "{} {} bytes, {:?} {}",
                    response.status,
                    response.body.len(),
                    started.elapsed(),
                    response.url
                );
                let _ = std::io::stdout().write_all(&response.body);
            }
            Err((failure, detail)) => eprintln!("{url}: {failure:?}: {detail}"),
        }
    }
    ExitCode::SUCCESS
}
