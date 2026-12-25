const MIB: u64 = 1 << 20;
const DEFAULT_OVERLAY_FILES: u64 = 8192;
const DEFAULT_TMP_MIB: u64 = 4;
const MAX_TMP_MIB: u64 = 1 << 12;
const DEFAULT_TMP_FILES: u64 = 1024;
const DEFAULT_SHM_MIB: u64 = 32;
const DEFAULT_SHM_FILES: u64 = 256;
const DEFAULT_HANDLES: usize = 16384;
const MAX_HANDLES: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigError {
    Tmp,
    TmpFiles,
    Shm,
    Handles,
    Sessions,
    Overlay,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub overlay_bytes: Option<u64>,
    pub overlay_files: u64,
    pub tmp_bytes: u64,
    pub tmp_files: u64,
    pub shm_bytes: u64,
    pub shm_files: u64,
    pub handles: usize,
    pub sessions: Option<usize>,
}

fn positive<T: core::str::FromStr + PartialOrd + Default>(
    text: &str,
    max: T,
    error: ConfigError,
) -> Result<T, ConfigError> {
    text.parse::<T>()
        .ok()
        .filter(|v| *v > T::default() && *v <= max)
        .ok_or(error)
}

impl Config {
    pub fn parse<'a>(args: impl Iterator<Item = &'a [u8]>) -> Result<Self, ConfigError> {
        let mut config = Self {
            overlay_bytes: None,
            overlay_files: DEFAULT_OVERLAY_FILES,
            tmp_bytes: DEFAULT_TMP_MIB * MIB,
            tmp_files: DEFAULT_TMP_FILES,
            shm_bytes: DEFAULT_SHM_MIB * MIB,
            shm_files: DEFAULT_SHM_FILES,
            handles: DEFAULT_HANDLES,
            sessions: None,
        };
        for arg in args {
            let arg = core::str::from_utf8(arg).map_err(|_| ConfigError::Unknown)?;
            if let Some(v) = arg.strip_prefix("tmp=") {
                config.tmp_bytes = positive(v, MAX_TMP_MIB, ConfigError::Tmp)? * MIB;
            } else if let Some(v) = arg.strip_prefix("tmpfiles=") {
                config.tmp_files = positive(v, u32::MAX as u64, ConfigError::TmpFiles)?;
            } else if let Some(v) = arg.strip_prefix("shm=") {
                config.shm_bytes = positive(v, MAX_TMP_MIB, ConfigError::Shm)? * MIB;
            } else if let Some(v) = arg.strip_prefix("handles=") {
                config.handles = positive(v, MAX_HANDLES, ConfigError::Handles)?;
            } else if let Some(v) = arg.strip_prefix("overlay=") {
                config.overlay_bytes = Some(positive(v, MAX_TMP_MIB, ConfigError::Overlay)? * MIB);
            } else if let Some(v) = arg.strip_prefix("overlayfiles=") {
                config.overlay_files = positive(v, u32::MAX as u64, ConfigError::Overlay)?;
            } else if let Some(v) = arg.strip_prefix("sessions=") {
                config.sessions = Some(positive(v, usize::MAX, ConfigError::Sessions)?);
            } else {
                return Err(ConfigError::Unknown);
            }
        }
        Ok(config)
    }
}
