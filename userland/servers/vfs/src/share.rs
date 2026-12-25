const ROOT: u32 = 0;
const USER_SHARE: usize = 4;

pub fn has_share(holders: impl Iterator<Item = u32>, uid: u32, limit: usize) -> bool {
    uid == ROOT || holders.filter(|&holder| holder == uid).count() < limit / USER_SHARE
}
