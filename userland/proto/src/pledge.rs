#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Promises(u32);

impl Promises {
    pub const NONE: Self = Self(0);
    pub const STDIO: Self = Self(1);
    pub const READ_PATH: Self = Self(1 << 1);
    pub const WRITE_PATH: Self = Self(1 << 2);
    pub const CREATE_PATH: Self = Self(1 << 3);
    pub const SPECIAL_PATH: Self = Self(1 << 4);
    pub const FILE_ATTRIBUTES: Self = Self(1 << 5);
    pub const CHANGE_OWNER: Self = Self(1 << 6);
    pub const FILE_LOCK: Self = Self(1 << 7);
    pub const LOCAL_SOCKETS: Self = Self(1 << 8);
    pub const INTERNET: Self = Self(1 << 9);
    pub const NAMES: Self = Self(1 << 10);
    pub const TERMINAL: Self = Self(1 << 11);
    pub const PROCESSES: Self = Self(1 << 12);
    pub const PROGRAMS: Self = Self(1 << 13);
    pub const IDENTITY: Self = Self(1 << 14);
    pub const ACCOUNTS: Self = Self(1 << 15);
    pub const SET_TIME: Self = Self(1 << 16);
    pub const LIST_PROCESSES: Self = Self(1 << 17);
    pub const STATISTICS: Self = Self(1 << 18);
    pub const UNVEIL: Self = Self(1 << 19);
    pub const SEND_FILES: Self = Self(1 << 20);
    pub const RECEIVE_FILES: Self = Self(1 << 21);
    pub const SOUND: Self = Self(1 << 22);
    pub const DISKS: Self = Self(1 << 23);
    pub const ALL: Self = Self((1 << 24) - 1);
    pub const ANY_PATH: Self = Self::READ_PATH.or(Self::WRITE_PATH).or(Self::CREATE_PATH);

    pub const fn or(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn meets(self, any_of: Self) -> bool {
        self.0 & any_of.0 != 0
    }

    pub const fn covers(self, other: Self) -> bool {
        other.0 & !self.0 == 0
    }

    pub const fn is_limited(self) -> bool {
        self.0 != Self::ALL.0
    }

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn from_bits(bits: u32) -> Option<Self> {
        match bits & !Self::ALL.0 {
            0 => Some(Self(bits)),
            _ => None,
        }
    }

    pub fn permit(self, rules: &[Rule], ordinal: usize, otherwise: Self) -> bool {
        if !self.is_limited() {
            return true;
        }
        let mut concerning = rules.iter().filter(|rule| rule.ordinals.contains(&ordinal)).peekable();
        match concerning.peek() {
            Some(_) => concerning.all(|rule| self.meets(rule.any_of)),
            None => otherwise == Self::NONE || self.meets(otherwise),
        }
    }
}

pub struct Rule {
    pub any_of: Promises,
    pub ordinals: &'static [usize],
}

#[macro_export]
macro_rules! rule {
    ($any_of:expr; $($message:ident),* $(,)?) => {
        $crate::pledge::Rule {
            any_of: $any_of,
            ordinals: &[$(<msg::$message as $crate::Request>::ORDINAL),*],
        }
    };
}
