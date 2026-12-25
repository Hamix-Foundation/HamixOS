const ERROR_BIT: usize = 1 << (usize::BITS - 1);

pub enum Error {
    Firmware(&'static str, usize),
    Config(usize, &'static str),
    Kernel(&'static str),
    Missing(&'static str),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Self::Firmware(call, status) => write!(f, "{call} failed with status {:#x}", status & !ERROR_BIT),
            Self::Config(0, msg) => write!(f, "hxboot.cfg: {msg}"),
            Self::Config(line, msg) => write!(f, "hxboot.cfg line {line}: {msg}"),
            Self::Kernel(msg) => f.write_str(msg),
            Self::Missing(what) => write!(f, "{what} is not available"),
        }
    }
}
