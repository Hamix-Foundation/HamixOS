use crate::CPtr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct MessageInfo(pub usize);

impl MessageInfo {
    pub const LENGTH_BITS: usize = 7;
    pub const EXTRA_CAPS_BITS: usize = 2;
    pub const UNWRAPPED_BITS: usize = 3;
    pub const LABEL_SHIFT: usize = Self::LENGTH_BITS + Self::EXTRA_CAPS_BITS + Self::UNWRAPPED_BITS;

    pub const fn new(label: usize, unwrapped: usize, extra_caps: usize, length: usize) -> Self {
        Self((label << Self::LABEL_SHIFT) | ((unwrapped & 0x7) << 9) | ((extra_caps & 0x3) << 7) | (length & 0x7f))
    }

    pub const fn label(self) -> usize {
        self.0 >> Self::LABEL_SHIFT
    }

    pub const fn caps_unwrapped(self) -> usize {
        (self.0 >> 9) & 0x7
    }

    pub const fn extra_caps(self) -> usize {
        (self.0 >> 7) & 0x3
    }

    pub const fn length(self) -> usize {
        self.0 & 0x7f
    }
}

pub const MSG_MAX_LENGTH: usize = 120;
pub const MSG_MAX_EXTRA_CAPS: usize = 3;
pub const IPC_BUFFER_BITS: usize = 10;
pub const RECEIVE_DEPTH_BITS: usize = 8;
pub const MSG_MAX_RECEIVE_SLOTS: usize = MSG_MAX_EXTRA_CAPS;

pub const fn receive_window(depth: usize, slots: usize) -> usize {
    depth | slots << RECEIVE_DEPTH_BITS
}

pub const fn window_depth(window: usize) -> usize {
    window & ((1 << RECEIVE_DEPTH_BITS) - 1)
}

pub const fn window_slots(window: usize) -> usize {
    match window >> RECEIVE_DEPTH_BITS {
        0 => 1,
        n if n <= MSG_MAX_RECEIVE_SLOTS => n,
        _ => 0,
    }
}

#[repr(C, align(1024))]
pub struct IpcBuffer {
    pub tag: MessageInfo,
    pub msg: [usize; MSG_MAX_LENGTH],
    pub user_data: usize,
    pub caps_or_badges: [usize; MSG_MAX_EXTRA_CAPS],
    pub receive_cnode: CPtr,
    pub receive_index: CPtr,
    pub receive_depth: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rights(pub usize);

impl Rights {
    pub const READ: Self = Self(1);
    pub const WRITE: Self = Self(2);
    pub const GRANT: Self = Self(4);
    pub const GRANT_REPLY: Self = Self(8);
    pub const NONE: Self = Self(0);
    pub const RW: Self = Self(3);
    pub const ALL: Self = Self(15);

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn intersect(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

const _: () = assert!(core::mem::size_of::<IpcBuffer>() == 1 << IPC_BUFFER_BITS);
