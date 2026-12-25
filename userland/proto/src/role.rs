use crate::cred::{Credentials, ROOT_ID};

const PROCESS: usize = 1 << 60;
const SUPERUSER: usize = 1 << 59;
const OPERATOR: usize = 1 << 58;
const OPERATOR_GROUPS: [u32; 2] = [ROOT_ID, 5];

pub fn badge_of(credentials: &Credentials, pid: u64) -> usize {
    let superuser = credentials.privileged();
    let operator = superuser || OPERATOR_GROUPS.iter().any(|&gid| credentials.in_group(gid));
    let role = |held: bool, bit: usize| if held { bit } else { 0 };
    PROCESS | role(superuser, SUPERUSER) | role(operator, OPERATOR) | (pid as usize & (OPERATOR - 1))
}

pub const fn is_superuser(badge: usize) -> bool {
    badge & PROCESS == 0 || badge & SUPERUSER != 0
}

pub const fn is_operator(badge: usize) -> bool {
    badge & PROCESS == 0 || badge & OPERATOR != 0
}
