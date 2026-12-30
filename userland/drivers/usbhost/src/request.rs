pub const GET_DESCRIPTOR: u8 = 6;
pub const SET_CONFIGURATION: u8 = 9;
pub const DEVICE_TO_HOST: u8 = 0x80;
pub const MAX_PAYLOAD_BYTES: usize = 8;
pub const DESCRIPTOR_DEVICE: u16 = 1;
pub const DESCRIPTOR_CONFIGURATION: u16 = 2;
const MAX_ATTEMPTS: u8 = 3;
const ERRORS_PER_WINDOW: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsbError {
    Timeout,
    Completion(u32),
    NoMemory,
    Malformed,
    Gone,
    NoInput,
    NeedsCompanion,
}

pub struct Request {
    pub kind: u8,
    pub request: u8,
    pub value: u16,
    pub index: u16,
    pub length: u16,
    pub payload: u64,
}

impl Request {
    pub const fn descriptor(kind: u16, length: u16) -> Self {
        Self {
            kind: DEVICE_TO_HOST,
            request: GET_DESCRIPTOR,
            value: kind << 8,
            index: 0,
            length,
            payload: 0,
        }
    }

    pub const fn is_incoming(&self) -> bool {
        self.kind & DEVICE_TO_HOST != 0
    }

    pub fn is_sendable(&self) -> bool {
        self.is_incoming() || usize::from(self.length) <= MAX_PAYLOAD_BYTES
    }

    pub fn packet(&self, length: u16) -> u64 {
        u64::from(self.kind)
            | u64::from(self.request) << 8
            | u64::from(self.value) << 16
            | u64::from(self.index) << 32
            | u64::from(length) << 48
    }
}

#[derive(Clone, Copy, Default)]
pub struct PortInfo {
    attempts: u8,
    pub ignored: bool,
    pub retry_at: Option<u64>,
}

impl PortInfo {
    pub fn fail(&mut self, error: UsbError, retry_at: u64) -> bool {
        self.attempts += 1;
        let is_final = matches!(
            error,
            UsbError::Malformed | UsbError::NoInput | UsbError::NeedsCompanion
        );
        self.ignored = is_final || self.attempts >= MAX_ATTEMPTS;
        if !self.ignored {
            self.retry_at = Some(retry_at);
        }
        !self.ignored
    }
}

#[derive(Default)]
pub struct ErrorWindow {
    errors: u32,
    start: u64,
}

impl ErrorWindow {
    pub fn note(&mut self, now: u64, window: u64) -> bool {
        if now.saturating_sub(self.start) > window {
            self.start = now;
            self.errors = 0;
        }
        self.errors += 1;
        self.errors > ERRORS_PER_WINDOW
    }
}
