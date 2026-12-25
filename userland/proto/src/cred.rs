pub const KEEP_ID: u32 = u32::MAX;
pub const MAX_GROUPS: usize = 16;
pub const ROOT_ID: u32 = 0;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Credentials {
        pub uid: u32,
        pub euid: u32,
        pub suid: u32,
        pub gid: u32,
        pub egid: u32,
        pub sgid: u32,
        pub groups_len: u8,
        pub groups: [u32; MAX_GROUPS],
    }
}

impl Credentials {
    pub const ROOT: Self = Self {
        uid: ROOT_ID,
        euid: ROOT_ID,
        suid: ROOT_ID,
        gid: ROOT_ID,
        egid: ROOT_ID,
        sgid: ROOT_ID,
        groups_len: 1,
        groups: [ROOT_ID; MAX_GROUPS],
    };

    pub fn groups(&self) -> &[u32] {
        &self.groups[..usize::from(self.groups_len).min(MAX_GROUPS)]
    }

    pub const fn privileged(&self) -> bool {
        self.euid == ROOT_ID
    }

    pub fn in_group(&self, gid: u32) -> bool {
        self.egid == gid || self.groups().contains(&gid)
    }

    pub fn may_signal(&self, target: &Self) -> bool {
        self.privileged()
            || [self.uid, self.euid]
                .iter()
                .any(|&u| u == target.uid || u == target.suid)
    }

    pub fn as_real(&self) -> Self {
        Self {
            euid: self.uid,
            egid: self.gid,
            ..*self
        }
    }
}
