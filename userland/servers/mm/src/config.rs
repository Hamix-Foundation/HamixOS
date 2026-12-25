const MIB: usize = 1 << 20;
const DEFAULT_LIMIT_MIB: usize = 64;
const MAX_LIMIT_MIB: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigError {
    Limit,
    Clients,
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub limit_bytes: usize,
    pub clients: Option<usize>,
}

impl Config {
    pub fn parse<'a>(args: impl Iterator<Item = &'a [u8]>) -> Result<Self, ConfigError> {
        let mut config = Self {
            limit_bytes: DEFAULT_LIMIT_MIB * MIB,
            clients: None,
        };
        for arg in args {
            let arg = core::str::from_utf8(arg).map_err(|_| ConfigError::Unknown)?;
            if let Some(mib) = arg.strip_prefix("limit=") {
                config.limit_bytes = mib
                    .parse::<usize>()
                    .ok()
                    .filter(|&m| m > 0 && m <= MAX_LIMIT_MIB)
                    .ok_or(ConfigError::Limit)?
                    * MIB;
            } else if let Some(n) = arg.strip_prefix("clients=") {
                config.clients = Some(n.parse().ok().filter(|&n| n > 0).ok_or(ConfigError::Clients)?);
            } else {
                return Err(ConfigError::Unknown);
            }
        }
        Ok(config)
    }
}
