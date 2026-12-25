use crate::{Bytes, Cap};

pub const MIN_GRANT_BITS: u8 = 12;
pub const MODEL_BYTES: usize = 64;
pub const SERVER_NAME_BYTES: usize = 32;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Processor {
        pub model: Bytes<MODEL_BYTES>,
        pub cpus: u32,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Usage {
        pub limit: u64,
        pub used: u64,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ServerInfo {
        pub id: u64,
        pub memory: u64,
        pub cpu_us: u64,
        pub name: Bytes<SERVER_NAME_BYTES>,
    }
}

#[cfg(target_os = "hamixos")]
pub fn grow_from_parent() {
    use crate::Request;
    if let Some(start) = hxrt::start_info() {
        hxrt::space::set_memory_source(hxrt::space::MemorySource {
            endpoint: start.parent,
            ordinal: msg::memory::ORDINAL,
            reply: crate::REPLY,
        });
    }
}

crate::protocol! {
    name "hxroot";
    version (1, 3);
    errors {
        Quota = 1,
        NoMemory = 2,
        BadSize = 3,
        Unknown = 4,
        NotLent = 5,
    }
    messages {
        16 memory(size_bits: u8) -> Cap;
        17 usage() -> Usage;
        18 system_usage() -> Usage;
        19 processor() -> Processor;
        20 server(index: u32) -> Option<ServerInfo>;
        21 lend(size_bits: u8, id: u64) -> Cap;
        22 reclaim(id: u64) -> ();
    }
}
