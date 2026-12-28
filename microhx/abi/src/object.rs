#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectType {
    Untyped = 0,
    Tcb = 1,
    Endpoint = 2,
    Notification = 3,
    CNode = 4,
    Reply = 5,
    SmallFrame = 6,
    LargeFrame = 7,
    HugeFrame = 8,
    PageTable = 9,
    VSpace = 10,
    SchedContext = 11,
    IoSpace = 12,
    IoPageTable = 13,
    Vcpu = 14,
    GuestSpace = 15,
    Timer = 16,
}

impl ObjectType {
    pub const fn from_word(w: usize) -> Option<Self> {
        Some(match w {
            0 => Self::Untyped,
            1 => Self::Tcb,
            2 => Self::Endpoint,
            3 => Self::Notification,
            4 => Self::CNode,
            5 => Self::Reply,
            6 => Self::SmallFrame,
            7 => Self::LargeFrame,
            8 => Self::HugeFrame,
            9 => Self::PageTable,
            10 => Self::VSpace,
            11 => Self::SchedContext,
            12 => Self::IoSpace,
            13 => Self::IoPageTable,
            14 => Self::Vcpu,
            15 => Self::GuestSpace,
            16 => Self::Timer,
            _ => return None,
        })
    }

    pub const fn fixed_size_bits(self) -> Option<usize> {
        match self {
            Self::Untyped | Self::CNode => None,
            Self::Tcb => Some(TCB_BITS),
            Self::Endpoint => Some(ENDPOINT_BITS),
            Self::Notification => Some(NOTIFICATION_BITS),
            Self::Reply => Some(REPLY_BITS),
            Self::SchedContext => Some(SCHED_CONTEXT_BITS),
            Self::SmallFrame | Self::PageTable | Self::VSpace | Self::IoPageTable => Some(PAGE_BITS),
            Self::IoSpace => Some(IO_SPACE_BITS),
            Self::Vcpu => Some(VCPU_BITS),
            Self::GuestSpace => Some(GUEST_SPACE_BITS),
            Self::Timer => Some(TIMER_BITS),
            Self::LargeFrame => Some(LARGE_PAGE_BITS),
            Self::HugeFrame => Some(HUGE_PAGE_BITS),
        }
    }
}

#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapKind {
    Empty = 0,
    Untyped = 1,
    Endpoint = 2,
    Notification = 3,
    Reply = 4,
    CNode = 5,
    Tcb = 6,
    Frame = 7,
    PageTable = 8,
    SchedContext = 9,
    Timer = 10,
    Other = 11,
}

impl CapKind {
    pub const fn from_word(w: usize) -> Self {
        match w {
            0 => Self::Empty,
            1 => Self::Untyped,
            2 => Self::Endpoint,
            3 => Self::Notification,
            4 => Self::Reply,
            5 => Self::CNode,
            6 => Self::Tcb,
            7 => Self::Frame,
            8 => Self::PageTable,
            9 => Self::SchedContext,
            10 => Self::Timer,
            _ => Self::Other,
        }
    }
}

pub const PAGE_BITS: usize = 12;
pub const LARGE_PAGE_BITS: usize = 21;
pub const HUGE_PAGE_BITS: usize = 30;
pub const PAGE_SIZE: usize = 1 << PAGE_BITS;
pub const TCB_BITS: usize = 11;
pub const ENDPOINT_BITS: usize = 5;
pub const NOTIFICATION_BITS: usize = 6;
pub const REPLY_BITS: usize = 5;
pub const SCHED_CONTEXT_BITS: usize = 8;
pub const MIN_BUDGET_US: usize = 50;
pub const MAX_REFILLS: usize = 8;
pub const CLUSTER_CPUS: usize = usize::MAX;
pub const MAX_DOMAINS: usize = 16;
pub const MAX_SLOT_RANGE: usize = 64;
pub const MAX_DOMAIN_ENTRIES: usize = 16;
pub const SLOT_BITS: usize = 5;
pub const MIN_UNTYPED_BITS: usize = 4;
pub const MAX_UNTYPED_BITS: usize = 47;
pub const IO_PAGE_BITS: usize = 12;
pub const IO_SPACE_BITS: usize = 14;
pub const IO_LEVELS: usize = 3;
pub const IOVA_BITS: usize = 39;
pub const MAX_IO_DEVICES: usize = 4096;
pub const VCPU_BITS: usize = 14;
pub const GUEST_SPACE_BITS: usize = 14;
pub const GUEST_ADDRESS_BITS: usize = 39;
pub const TIMER_BITS: usize = 7;
pub const MIN_TIMER_PERIOD_US: usize = 50;

pub mod vm {
    pub const ATTR_EXECUTE: usize = 1;
    pub const ATTR_UNCACHED: usize = 2;
    pub const ATTR_WRITE_COMBINE: usize = 4;
}

pub mod io {
    pub const FAULT_READ: usize = 1;
    pub const FAULT_WRITE: usize = 2;
    pub const FAULT_TRANSLATION: usize = 4;
    pub const FAULT_PERMISSION: usize = 8;
    pub const FAULT_BLOCKED: usize = 16;
}

pub mod vcpu {
    pub const REG_PC: usize = 32;
    pub const REG_FLAGS: usize = 33;
    pub const REGS: usize = 34;
    pub const EXIT_HYPERCALL: usize = 1;
    pub const EXIT_GUEST_FAULT: usize = 2;
    pub const EXIT_INTERRUPT: usize = 3;
    pub const EXIT_UNHANDLED: usize = 4;
    pub const FAULT_READ: usize = 1;
    pub const FAULT_WRITE: usize = 2;
    pub const FAULT_EXEC: usize = 4;
    pub const MAP_EXEC: usize = 1;
    pub const MAP_DEVICE: usize = 2;
}

pub mod fault {
    pub const VM_FAULT: usize = 1;
    pub const UNKNOWN_SYSCALL: usize = 2;
    pub const USER_EXCEPTION: usize = 3;
    pub const CAP_FAULT: usize = 4;
    pub const TIMEOUT: usize = 5;
    pub const VM_PC: usize = 0;
    pub const VM_ADDR: usize = 1;
    pub const VM_ACCESS: usize = 2;
}

pub mod console {
    pub const NS16550_MMIO: usize = 1;
    pub const NS16550_PORT: usize = 2;
    pub const PL011: usize = 3;
    pub const NS16550_PORTS: usize = 8;
}

pub mod redirect {
    pub const RESUME: usize = 1;
    pub const SP_BELOW: usize = 2;
    pub const STACK_ALIGN: usize = 16;
    pub const INTERRUPTED: usize = 1;
    pub const FAULT: usize = 2;
}
