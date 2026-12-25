use std::ffi::c_int;

use crate::{Errno, Result, ffi};

const PRIO_PROCESS: c_int = 0;
const PRIO_PGRP: c_int = 1;
const PRIO_USER: c_int = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Process(u32),
    Group(u32),
    User(u32),
}

impl Scope {
    fn parts(self) -> (c_int, c_int) {
        match self {
            Self::Process(pid) => (PRIO_PROCESS, pid as c_int),
            Self::Group(group) => (PRIO_PGRP, group as c_int),
            Self::User(uid) => (PRIO_USER, uid as c_int),
        }
    }
}

pub fn of(scope: Scope) -> Result<i32> {
    let (which, who) = scope.parts();
    Errno::clear();
    match unsafe { ffi::getpriority(which, who) } {
        -1 if Errno::last() != Errno(0) => Err(Errno::last()),
        niceness => Ok(niceness),
    }
}

pub fn set(scope: Scope, niceness: i32) -> Result<()> {
    let (which, who) = scope.parts();
    crate::check(unsafe { ffi::setpriority(which, who, niceness) }).map(|_| ())
}
