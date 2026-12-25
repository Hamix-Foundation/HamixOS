use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use crate::config::{Restart, Service};

pub const RESTART_LIMIT: u32 = 6;
const NANOS_PER_SECOND: u64 = 1_000_000_000;
const BRIEF_LIFE: u64 = NANOS_PER_SECOND;
const FIRST_DELAY: u64 = NANOS_PER_SECOND / 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Stopped,
    Waiting,
    Delayed { until: u64 },
    Running { pid: u64, since: u64 },
    Stopping { pid: u64, kill_at: u64 },
    Finished,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start(usize),
    Terminate(u64),
    Kill(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ended {
    pub service: usize,
    pub gave_up: bool,
}

pub struct Unit {
    pub service: Service,
    pub state: State,
    pub restarts: u32,
    needs: Vec<usize>,
    wanted: bool,
    again: bool,
    brief_runs: u32,
}

impl Unit {
    fn is_alive(&self) -> bool {
        matches!(self.state, State::Running { .. } | State::Stopping { .. })
    }

    fn satisfies(&self) -> bool {
        match self.service.oneshot {
            true => self.state == State::Finished,
            false => matches!(self.state, State::Running { .. }),
        }
    }
}

pub struct Supervisor {
    pub units: Vec<Unit>,
}

impl Supervisor {
    pub fn new(services: Vec<Service>) -> Self {
        let index = |name: &str| services.iter().position(|s| s.name == name);
        let needs: Vec<Vec<usize>> = services
            .iter()
            .map(|s| s.needs.iter().filter_map(|n| index(n)).collect())
            .collect();
        let units = services
            .into_iter()
            .zip(needs)
            .map(|(service, needs)| Unit {
                service,
                needs,
                state: State::Waiting,
                restarts: 0,
                wanted: true,
                again: false,
                brief_runs: 0,
            })
            .collect();
        Self { units }
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.units.iter().position(|u| u.service.name == name)
    }

    fn closure(&self, from: usize, linked: impl Fn(usize, usize) -> bool) -> BTreeSet<usize> {
        let mut found = BTreeSet::from([from]);
        let mut fresh = alloc::vec![from];
        while let Some(at) = fresh.pop() {
            for other in (0..self.units.len()).filter(|&other| linked(at, other)) {
                if found.insert(other) {
                    fresh.push(other);
                }
            }
        }
        found
    }

    fn requirements(&self, of: usize) -> BTreeSet<usize> {
        self.closure(of, |at, other| self.units[at].needs.contains(&other))
    }

    fn dependents(&self, of: usize) -> BTreeSet<usize> {
        self.closure(of, |at, other| self.units[other].needs.contains(&at))
    }

    pub fn start(&mut self, index: usize) {
        for i in self.requirements(index) {
            let unit = &mut self.units[i];
            unit.wanted = true;
            match unit.state {
                State::Stopping { .. } => unit.again = true,
                State::Finished if i != index => {}
                State::Running { .. } | State::Waiting => {}
                _ => {
                    unit.brief_runs = 0;
                    unit.state = State::Waiting;
                }
            }
        }
    }

    pub fn stop(&mut self, index: usize) {
        for i in self.dependents(index) {
            let unit = &mut self.units[i];
            unit.wanted = false;
            unit.again = false;
            if !unit.is_alive() && unit.state != State::Failed {
                unit.state = State::Stopped;
            }
        }
    }

    pub fn restart(&mut self, index: usize) {
        for i in self.dependents(index) {
            let unit = &mut self.units[i];
            if unit.is_alive() {
                unit.again = true;
            }
        }
        self.start(index);
    }

    pub fn stop_all(&mut self) {
        (0..self.units.len()).for_each(|i| self.stop(i));
    }

    pub fn is_settled(&self) -> bool {
        self.units.iter().all(|u| match u.state {
            State::Running { .. } | State::Stopping { .. } | State::Delayed { .. } => false,
            State::Waiting => !self.may_start(u) && self.is_blocked(u),
            State::Stopped | State::Finished | State::Failed => true,
        })
    }

    fn is_blocked(&self, unit: &Unit) -> bool {
        unit.needs.iter().any(|&n| {
            let need = &self.units[n];
            !need.satisfies()
                && match need.state {
                    State::Failed | State::Stopped | State::Finished => true,
                    State::Waiting => self.is_blocked(need),
                    _ => false,
                }
        })
    }

    pub fn any_alive(&self) -> bool {
        self.units.iter().any(Unit::is_alive)
    }

    fn may_start(&self, unit: &Unit) -> bool {
        unit.wanted && unit.needs.iter().all(|&n| self.units[n].satisfies())
    }

    fn must_stop(&self, index: usize) -> bool {
        let unit = &self.units[index];
        (!unit.wanted || unit.again)
            && !self
                .units
                .iter()
                .any(|other| other.needs.contains(&index) && other.is_alive())
    }

    pub fn next(&mut self, now: u64) -> Option<Action> {
        for i in 0..self.units.len() {
            match self.units[i].state {
                State::Delayed { until } if until <= now => self.units[i].state = State::Waiting,
                State::Running { pid, .. } if self.must_stop(i) => {
                    let grace = self.units[i].service.stop_seconds * NANOS_PER_SECOND;
                    let kill_at = now.saturating_add(grace);
                    self.units[i].state = State::Stopping { pid, kill_at };
                    return Some(Action::Terminate(pid));
                }
                State::Stopping { pid, kill_at } if kill_at <= now => {
                    self.units[i].state = State::Stopping { pid, kill_at: u64::MAX };
                    return Some(Action::Kill(pid));
                }
                _ => {}
            }
            if self.units[i].state == State::Waiting && self.may_start(&self.units[i]) {
                return Some(Action::Start(i));
            }
        }
        None
    }

    pub fn deadline(&self) -> Option<u64> {
        self.units
            .iter()
            .filter_map(|u| match u.state {
                State::Delayed { until } => Some(until),
                State::Stopping { kill_at, .. } => Some(kill_at).filter(|&at| at != u64::MAX),
                _ => None,
            })
            .min()
    }

    pub fn started(&mut self, index: usize, pid: Option<u64>, now: u64) {
        self.units[index].state = match pid {
            Some(pid) => State::Running { pid, since: now },
            None => State::Failed,
        };
    }

    pub fn exited(&mut self, pid: u64, success: bool, now: u64) -> Option<Ended> {
        let service = self.units.iter().position(|u| match u.state {
            State::Running { pid: p, .. } | State::Stopping { pid: p, .. } => p == pid,
            _ => false,
        })?;
        let unit = &mut self.units[service];
        let mut gave_up = false;
        unit.state = match unit.state {
            _ if core::mem::take(&mut unit.again) => {
                unit.brief_runs = 0;
                State::Waiting
            }
            _ if !unit.wanted => State::Stopped,
            State::Running { since, .. } if unit.service.restart.applies(success) => {
                let brief = now.saturating_sub(since) < BRIEF_LIFE;
                unit.brief_runs = if brief { unit.brief_runs + 1 } else { 0 };
                gave_up = unit.brief_runs >= RESTART_LIMIT;
                match (gave_up, unit.brief_runs) {
                    (true, _) => State::Failed,
                    (false, runs) => {
                        unit.restarts += 1;
                        let delay = runs.checked_sub(2).map_or(0, |doublings| FIRST_DELAY << doublings);
                        State::Delayed {
                            until: now.saturating_add(delay),
                        }
                    }
                }
            }
            _ if success => State::Finished,
            _ => State::Failed,
        };
        Some(Ended { service, gave_up })
    }
}

impl Restart {
    fn applies(self, success: bool) -> bool {
        match self {
            Self::Never => false,
            Self::Failure => !success,
            Self::Always => true,
        }
    }
}
