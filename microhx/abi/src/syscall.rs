#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syscall {
    Call = 1,
    Send = 2,
    NbSend = 3,
    Recv = 4,
    NbRecv = 5,
    ReplyRecv = 6,
    Wait = 7,
    NbWait = 8,
    Yield = 9,
    DebugPutChar = 32,
    DebugHalt = 33,
    DebugLogRead = 34,
    DebugClock = 35,
    DebugCounters = 36,
    DebugTraceControl = 37,
    DebugTraceRead = 38,
    DebugCoverage = 39,
    DebugIdle = 40,
    DebugPutString = 41,
    DebugConsoleRead = 42,
}

impl Syscall {
    pub const fn from_word(w: usize) -> Option<Self> {
        Some(match w {
            1 => Self::Call,
            2 => Self::Send,
            3 => Self::NbSend,
            4 => Self::Recv,
            5 => Self::NbRecv,
            6 => Self::ReplyRecv,
            7 => Self::Wait,
            8 => Self::NbWait,
            9 => Self::Yield,
            32 => Self::DebugPutChar,
            33 => Self::DebugHalt,
            34 => Self::DebugLogRead,
            35 => Self::DebugClock,
            36 => Self::DebugCounters,
            37 => Self::DebugTraceControl,
            38 => Self::DebugTraceRead,
            39 => Self::DebugCoverage,
            40 => Self::DebugIdle,
            41 => Self::DebugPutString,
            42 => Self::DebugConsoleRead,
            _ => return None,
        })
    }

    pub const fn is_debug(self) -> bool {
        matches!(
            self,
            Self::DebugPutChar
                | Self::DebugHalt
                | Self::DebugLogRead
                | Self::DebugClock
                | Self::DebugCounters
                | Self::DebugTraceControl
                | Self::DebugTraceRead
                | Self::DebugCoverage
                | Self::DebugIdle
                | Self::DebugPutString
                | Self::DebugConsoleRead
        )
    }

    pub const fn needs_debug_control(self) -> bool {
        self.is_debug() && !matches!(self, Self::DebugPutChar | Self::DebugPutString)
    }
}

pub const REG_CPTR: usize = 0;
pub const REG_INFO: usize = 1;
pub const REG_MR0: usize = 2;
pub const REG_REPLY: usize = 6;
pub const REG_DEBUG_CONTROL: usize = REG_REPLY;
pub const REG_SYSNO: usize = 7;
pub const MSG_REGS_IN_CPU: usize = 4;
pub const LOG_BYTES_OFFSET: usize = MSG_REGS_IN_CPU;
pub const DEBUG_STRING_UNLOGGED: usize = 1;
pub const DEBUG_STRING_BYTES: usize =
    (crate::message::MSG_MAX_LENGTH - LOG_BYTES_OFFSET) * core::mem::size_of::<usize>();
