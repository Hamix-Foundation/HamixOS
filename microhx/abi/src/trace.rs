use crate::message::MSG_MAX_LENGTH;
use crate::syscall::MSG_REGS_IN_CPU;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Syscall = 1,
    Fastpath = 2,
    Switch = 3,
    Interrupt = 4,
    Fault = 5,
    Idle = 6,
    Preempt = 7,
}

impl Kind {
    pub const fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => Self::Syscall,
            2 => Self::Fastpath,
            3 => Self::Switch,
            4 => Self::Interrupt,
            5 => Self::Fault,
            6 => Self::Idle,
            7 => Self::Preempt,
            _ => return None,
        })
    }

    pub const fn bit(self) -> usize {
        1 << self as usize
    }
}

pub const ALL: usize = 0xfe;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Event {
    pub time: u64,
    pub kind: u8,
    pub cpu: u8,
    pub reserved: u16,
    pub thread: u32,
    pub arg: u64,
}

pub const EVENT_WORDS: usize = core::mem::size_of::<Event>() / 8;
pub const EVENTS_OFFSET: usize = MSG_REGS_IN_CPU;
pub const EVENTS_PER_READ: usize = (MSG_MAX_LENGTH - EVENTS_OFFSET) / EVENT_WORDS;

pub const COUNTER_SYSCALLS: usize = 0;
pub const COUNTER_FASTPATH: usize = 1;
pub const COUNTER_SWITCHES: usize = 2;
pub const COUNTER_INTERRUPTS: usize = 3;
pub const COUNTER_FAULTS: usize = 4;
pub const COUNTER_IDLE: usize = 5;
pub const COUNTER_IDLE_TIME: usize = 6;
pub const COUNTER_PREEMPTIONS: usize = 7;
pub const COUNTER_FPU_TRAPS: usize = 8;
pub const COUNTER_FPU_EAGER: usize = 9;
pub const COUNTERS: usize = 10;
pub const IDLE_DEEP_STATES: usize = 0;
pub const IDLE_POLL: usize = 1;
pub const IDLE_DEEP: usize = 2;
pub const IDLE_EARLY: usize = 3;
pub const IDLE_WORDS: usize = 4;
pub const ALL_CPUS: usize = usize::MAX;
