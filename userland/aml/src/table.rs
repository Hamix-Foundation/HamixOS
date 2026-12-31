use alloc::vec::Vec;

use crate::Error;

pub const HEADER_BYTES: usize = 36;
const REVISION: usize = 8;
const LENGTH: usize = 4;

const DSDT: usize = 40;
const SMI_COMMAND: usize = 48;
const ACPI_ENABLE: usize = 52;
const PM1A_EVENT: usize = 56;
const PM1A_CONTROL: usize = 64;
const PM1B_CONTROL: usize = 68;
const PM1_EVENT_LENGTH: usize = 88;
const WIDE_DSDT: usize = 140;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub signature: [u8; 4],
    pub length: usize,
    pub revision: u8,
}

impl Header {
    pub fn read(bytes: &[u8]) -> Result<Self, Error> {
        let header = bytes.get(..HEADER_BYTES).ok_or(Error::Truncated)?;
        let length = field(header, LENGTH, 4) as usize;
        if length < HEADER_BYTES {
            return Err(Error::Truncated);
        }
        Ok(Self {
            signature: [header[0], header[1], header[2], header[3]],
            length,
            revision: header[REVISION],
        })
    }

    pub const fn is_code(&self) -> bool {
        matches!(&self.signature, b"DSDT" | b"SSDT" | b"PSDT")
    }
}

fn field(table: &[u8], at: usize, bytes: usize) -> u64 {
    let bytes = table.get(at..at + bytes).unwrap_or_default();
    bytes.iter().rev().fold(0, |all, &byte| all << 8 | u64::from(byte))
}

pub fn tables_of_root(root: &[u8]) -> Vec<u64> {
    let step = if root.starts_with(b"XSDT") { 8 } else { 4 };
    let entries = root.get(HEADER_BYTES..).unwrap_or_default();
    entries
        .chunks_exact(step)
        .map(|entry| field(entry, 0, step))
        .filter(|&address| address != 0)
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fixed {
    pub dsdt: u64,
    pub smi_command: u16,
    pub acpi_enable: u8,
    pub event: u16,
    pub event_length: u8,
    pub control: u16,
    pub second_control: u16,
}

impl Fixed {
    pub fn read(table: &[u8]) -> Self {
        Self {
            dsdt: match field(table, WIDE_DSDT, 8) {
                0 => field(table, DSDT, 4),
                wide => wide,
            },
            smi_command: field(table, SMI_COMMAND, 4) as u16,
            acpi_enable: field(table, ACPI_ENABLE, 1) as u8,
            event: field(table, PM1A_EVENT, 4) as u16,
            event_length: field(table, PM1_EVENT_LENGTH, 1) as u8,
            control: field(table, PM1A_CONTROL, 4) as u16,
            second_control: field(table, PM1B_CONTROL, 4) as u16,
        }
    }
}
