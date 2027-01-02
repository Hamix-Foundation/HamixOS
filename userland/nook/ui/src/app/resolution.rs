use alloc::string::ToString;

use super::files::{FileError, config_value, save_setting};
use crate::resolution::{RESOLUTION_KEY, Resolution};

pub fn chosen_resolution() -> Option<Resolution> {
    Resolution::parse(&config_value(RESOLUTION_KEY)?)
}

pub fn save_resolution(size: Resolution) -> Result<(), FileError> {
    save_setting(RESOLUTION_KEY, &size.to_string())
}
