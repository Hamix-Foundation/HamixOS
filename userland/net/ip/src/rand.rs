const FIRST_UNPRIVILEGED_PORT: u16 = 1024;

pub type Source = fn() -> u64;

#[derive(Debug)]
pub(crate) struct Rand {
    source: Source,
}

impl Rand {
    pub(crate) const fn new(source: Source) -> Self {
        Self { source }
    }

    pub(crate) fn rand_u32(&mut self) -> u32 {
        (self.source)() as u32
    }

    pub(crate) fn rand_u16(&mut self) -> u16 {
        (self.source)() as u16
    }

    pub(crate) fn rand_source_port(&mut self) -> u16 {
        loop {
            let port = self.rand_u16();
            if port >= FIRST_UNPRIVILEGED_PORT {
                return port;
            }
        }
    }
}
