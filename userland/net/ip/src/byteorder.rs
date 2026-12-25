pub struct NetworkEndian;

impl NetworkEndian {
    pub fn read_u16(bytes: &[u8]) -> u16 {
        u16::from_be_bytes([bytes[0], bytes[1]])
    }

    pub fn read_u24(bytes: &[u8]) -> u32 {
        u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]])
    }

    pub fn read_u32(bytes: &[u8]) -> u32 {
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    }

    pub fn read_i32(bytes: &[u8]) -> i32 {
        Self::read_u32(bytes) as i32
    }

    pub fn write_u16(bytes: &mut [u8], value: u16) {
        bytes[..2].copy_from_slice(&value.to_be_bytes());
    }

    pub fn write_u24(bytes: &mut [u8], value: u32) {
        bytes[..3].copy_from_slice(&value.to_be_bytes()[1..]);
    }

    pub fn write_u32(bytes: &mut [u8], value: u32) {
        bytes[..4].copy_from_slice(&value.to_be_bytes());
    }

    pub fn write_i32(bytes: &mut [u8], value: i32) {
        Self::write_u32(bytes, value as u32);
    }
}
