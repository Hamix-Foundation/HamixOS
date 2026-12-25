pub const BLOCK: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskError {
    Io,
    OutOfRange,
}

pub trait Disk {
    fn blocks(&self) -> u64;
    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError>;
    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError>;
    fn flush(&mut self) -> Result<(), DiskError>;
}
