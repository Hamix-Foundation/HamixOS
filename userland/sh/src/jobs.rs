use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use hxposix::process::{self, Pid, Status, Wait};

#[derive(Clone)]
pub struct JobContext {
    group: Arc<Mutex<Option<Pid>>>,
    pub foreground: bool,
}

impl JobContext {
    pub fn new(foreground: bool) -> Self {
        Self {
            group: Arc::new(Mutex::new(None)),
            foreground,
        }
    }

    pub fn group(&self) -> Option<Pid> {
        self.group.lock().ok().and_then(|g| *g)
    }

    pub fn claim(&self, pid: Pid) -> bool {
        match self.group.lock() {
            Ok(mut g) if g.is_none() => {
                *g = Some(pid);
                true
            }
            _ => false,
        }
    }
}

pub enum Runner {
    Process(Pid),
    Thread(JoinHandle<i32>),
}

pub struct Member {
    pub runner: Option<Runner>,
    pub status: Option<i32>,
    pub interrupted: bool,
}

impl Member {
    pub fn process(pid: Pid) -> Self {
        Self {
            runner: Some(Runner::Process(pid)),
            status: None,
            interrupted: false,
        }
    }

    pub fn thread(handle: JoinHandle<i32>) -> Self {
        Self {
            runner: Some(Runner::Thread(handle)),
            status: None,
            interrupted: false,
        }
    }

    pub fn finished(status: i32) -> Self {
        Self {
            runner: None,
            status: Some(status),
            interrupted: false,
        }
    }

    pub fn pid(&self) -> Option<Pid> {
        match &self.runner {
            Some(Runner::Process(pid)) => Some(*pid),
            _ => None,
        }
    }

    fn settle(&mut self, status: Status) {
        self.interrupted = status == Status::Signaled(hxposix::signal::SIGINT);
        self.status = Some(status.code());
        self.runner = None;
    }

    pub fn join(&mut self) {
        if let Some(Runner::Thread(handle)) = self.runner.take() {
            self.status = Some(handle.join().unwrap_or(1));
        }
    }

    fn poll(&mut self) -> Option<Status> {
        match &self.runner {
            Some(Runner::Process(pid)) => match process::wait(*pid, Wait::POLL) {
                Ok(Some((_, status @ (Status::Stopped(_) | Status::Continued)))) => Some(status),
                Ok(Some((_, status))) => {
                    self.settle(status);
                    None
                }
                Ok(None) => None,
                Err(_) => {
                    self.settle(Status::Exited(127));
                    None
                }
            },
            Some(Runner::Thread(handle)) if handle.is_finished() => {
                self.join();
                None
            }
            _ => None,
        }
    }
}

pub struct Job {
    pub id: usize,
    pub group: Option<Pid>,
    pub members: Vec<Member>,
    pub text: String,
    pub stopped: bool,
}

pub enum Outcome {
    Finished { status: i32, interrupted: bool },
    Stopped(i32),
}

impl Job {
    pub fn new(group: Option<Pid>, members: Vec<Member>, text: &str) -> Self {
        Self {
            id: 0,
            group,
            members,
            text: text.to_string(),
            stopped: false,
        }
    }

    pub fn done(&self) -> bool {
        self.members.iter().all(|m| m.runner.is_none())
    }

    pub fn status(&self) -> i32 {
        self.members.last().and_then(|m| m.status).unwrap_or(0)
    }

    pub fn wait(&mut self, stops: bool) -> Outcome {
        for member in &mut self.members {
            let Some(pid) = member.pid() else { continue };
            let how = if stops { Wait::JOB } else { Wait::BLOCK };
            match process::wait(pid, how) {
                Ok(Some((_, Status::Stopped(signal)))) => {
                    self.stopped = true;
                    return Outcome::Stopped(signal);
                }
                Ok(Some((_, status))) => member.settle(status),
                Ok(None) => {}
                Err(_) => member.settle(Status::Exited(127)),
            }
        }
        for member in &mut self.members {
            member.join();
        }
        self.stopped = false;
        Outcome::Finished {
            status: self.status(),
            interrupted: self.members.iter().any(|m| m.interrupted),
        }
    }

    pub fn poll(&mut self) {
        for member in &mut self.members {
            match member.poll() {
                Some(Status::Stopped(_)) => self.stopped = true,
                Some(Status::Continued) => self.stopped = false,
                _ => {}
            }
        }
    }

    pub fn pids(&self) -> Vec<Pid> {
        self.members.iter().filter_map(Member::pid).collect()
    }
}

#[derive(Default)]
pub struct Jobs {
    pub list: Vec<Job>,
}

impl Jobs {
    pub fn add(&mut self, mut job: Job) -> usize {
        job.id = self.list.iter().map(|j| j.id).max().unwrap_or(0) + 1;
        let id = job.id;
        self.list.push(job);
        id
    }

    pub fn current(&self) -> Option<usize> {
        self.list.last().map(|j| j.id)
    }

    pub fn previous(&self) -> Option<usize> {
        self.list.iter().rev().nth(1).map(|j| j.id)
    }

    pub fn find(&self, spec: &str) -> Option<usize> {
        let id = match spec {
            "" | "%" | "%%" | "%+" => self.current(),
            "%-" => self.previous(),
            _ => match spec.strip_prefix('%') {
                Some(n) if n.parse::<usize>().is_ok() => n.parse().ok(),
                Some(prefix) => self
                    .list
                    .iter()
                    .rev()
                    .find(|j| j.text.starts_with(prefix))
                    .map(|j| j.id),
                None => {
                    let pid: Pid = spec.parse().ok()?;
                    self.list.iter().find(|j| j.pids().contains(&pid)).map(|j| j.id)
                }
            },
        };
        id.filter(|id| self.list.iter().any(|j| j.id == *id))
    }

    pub fn take(&mut self, id: usize) -> Option<Job> {
        let at = self.list.iter().position(|j| j.id == id)?;
        Some(self.list.remove(at))
    }

    pub fn marker(&self, id: usize) -> char {
        match (Some(id) == self.current(), Some(id) == self.previous()) {
            (true, _) => '+',
            (_, true) => '-',
            _ => ' ',
        }
    }
}
