use crate::cred::{Credentials, ROOT_ID};

const PROCESS: usize = 1 << 60;
const SUPERUSER: usize = 1 << 59;
const OPERATOR: usize = 1 << 58;
const PROCESS_BITS: u32 = 26;
const PROCESS_MASK: usize = (1 << PROCESS_BITS) - 1;
const USER_MASK: usize = u32::MAX as usize;
const OPERATOR_GROUPS: [u32; 2] = [ROOT_ID, 5];

pub fn badge_of(credentials: &Credentials, pid: u64) -> usize {
    let superuser = credentials.privileged();
    let operator = superuser || OPERATOR_GROUPS.iter().any(|&gid| credentials.in_group(gid));
    let role = |held: bool, bit: usize| if held { bit } else { 0 };
    PROCESS
        | role(superuser, SUPERUSER)
        | role(operator, OPERATOR)
        | (credentials.uid as usize) << PROCESS_BITS
        | process_tag(pid)
}

pub const fn process_tag(pid: u64) -> usize {
    pid as usize & PROCESS_MASK
}

pub const fn process_of(badge: usize) -> Option<usize> {
    match badge & PROCESS {
        0 => None,
        _ => Some(badge & PROCESS_MASK),
    }
}

pub const fn user_of(badge: usize) -> Option<u32> {
    match badge & PROCESS {
        0 => None,
        _ => Some((badge >> PROCESS_BITS & USER_MASK) as u32),
    }
}

pub const fn is_superuser(badge: usize) -> bool {
    badge & PROCESS == 0 || badge & SUPERUSER != 0
}

pub const fn is_operator(badge: usize) -> bool {
    badge & PROCESS == 0 || badge & OPERATOR != 0
}
