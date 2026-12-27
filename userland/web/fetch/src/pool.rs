use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::Builder;

use hxweb_wire::{Destination, Origin, Request, Url};

use crate::service::Fetcher;

const WORKERS: usize = 24;
const WORKER_STACK: usize = 512 << 10;
const MOST_AT_ONE_SITE: usize = 6;

struct Job {
    request: Request,
    origin: Option<Origin>,
}

#[derive(Default)]
struct Line {
    waiting: Vec<Job>,
    busy: HashMap<Origin, usize>,
}

const fn rank(destination: Destination) -> u8 {
    match destination {
        Destination::Document => 0,
        Destination::Style | Destination::Script | Destination::Font | Destination::Frame => 1,
        Destination::Data | Destination::Media => 2,
        Destination::Image => 3,
    }
}

impl Line {
    fn has_room(&self, job: &Job) -> bool {
        let busy = job.origin.as_ref().and_then(|origin| self.busy.get(origin));
        busy.is_none_or(|count| *count < MOST_AT_ONE_SITE)
    }

    fn take(&mut self) -> Option<Job> {
        let open = self.waiting.iter().enumerate().filter(|(_, job)| self.has_room(job));
        let (at, _) = open.min_by_key(|(at, job)| (rank(job.request.destination), *at))?;
        let job = self.waiting.remove(at);
        if let Some(origin) = &job.origin {
            *self.busy.entry(origin.clone()).or_default() += 1;
        }
        Some(job)
    }

    fn finish(&mut self, origin: Option<&Origin>) {
        let Some(origin) = origin else {
            return;
        };
        if let Some(count) = self.busy.get_mut(origin) {
            *count -= 1;
            if *count == 0 {
                self.busy.remove(origin);
            }
        }
    }
}

struct Pool<W> {
    fetcher: Fetcher,
    line: Mutex<Line>,
    changed: Condvar,
    output: Mutex<W>,
    write: fn(&mut W, &[u8]) -> io::Result<()>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<W: Write> Pool<W> {
    fn next(&self) -> Job {
        let mut line = locked(&self.line);
        loop {
            if let Some(job) = line.take() {
                return job;
            }
            line = self.changed.wait(line).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn work(&self) {
        loop {
            let job = self.next();
            let reply = self.fetcher.fetch(&job.request).encode();
            locked(&self.line).finish(job.origin.as_ref());
            self.changed.notify_one();
            if (self.write)(&mut locked(&self.output), &reply).is_err() {
                std::process::exit(0);
            }
        }
    }
}

pub fn serve<R: Read, W: Write + Send + 'static>(
    fetcher: Fetcher,
    mut input: R,
    output: W,
    read: fn(&mut R) -> io::Result<Vec<u8>>,
    write: fn(&mut W, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let pool = Arc::new(Pool {
        fetcher,
        line: Mutex::default(),
        changed: Condvar::new(),
        output: Mutex::new(output),
        write,
    });
    for _ in 0..WORKERS {
        let pool = pool.clone();
        Builder::new().stack_size(WORKER_STACK).spawn(move || pool.work())?;
    }
    while let Ok(bytes) = read(&mut input) {
        let request = Request::decode(&bytes).ok_or(io::ErrorKind::InvalidData)?;
        let origin = Url::parse(&request.url).map(|url| url.origin());
        locked(&pool.line).waiting.push(Job { request, origin });
        pool.changed.notify_one();
    }
    Ok(())
}
