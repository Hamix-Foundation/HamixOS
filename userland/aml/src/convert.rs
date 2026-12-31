use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::Error;
use crate::value::Value;

pub fn integer(value: &Value) -> Result<u64, Error> {
    match value {
        Value::Integer(value) => Ok(*value),
        Value::Buffer(bytes) => Ok(from_bytes(&bytes.borrow())),
        Value::Text(text) => Ok(from_text(text)),
        _ => Err(Error::WrongType),
    }
}

fn from_bytes(bytes: &[u8]) -> u64 {
    let low = bytes.iter().take(size_of::<u64>()).enumerate();
    low.fold(0, |all, (index, &byte)| all | u64::from(byte) << (8 * index))
}

fn from_text(text: &str) -> u64 {
    let digits = text.trim_start().trim_start_matches("0x").trim_start_matches("0X");
    digits
        .chars()
        .map_while(|digit| digit.to_digit(16))
        .fold(0u64, |all, digit| all << 4 | u64::from(digit))
}

pub fn from_any_base(text: &str) -> u64 {
    let text = text.trim_start();
    if text.starts_with("0x") || text.starts_with("0X") {
        return from_text(text);
    }
    text.chars()
        .map_while(|digit| digit.to_digit(10))
        .fold(0u64, |all, digit| all.wrapping_mul(10).wrapping_add(digit.into()))
}

pub fn bytes(value: &Value, width: usize) -> Result<Vec<u8>, Error> {
    match value {
        Value::Integer(value) => Ok(value.to_le_bytes()[..width.min(size_of::<u64>())].to_vec()),
        Value::Buffer(bytes) => Ok(bytes.borrow().clone()),
        Value::Text(text) => Ok(text.bytes().chain([0]).collect()),
        _ => Err(Error::WrongType),
    }
}

pub fn text(value: &Value, width: usize, is_decimal: bool) -> Result<String, Error> {
    match value {
        Value::Integer(value) if is_decimal => Ok(format!("{value}")),
        Value::Integer(value) => Ok(format!("{value:0digits$X}", digits = width * 2)),
        Value::Text(text) => Ok(text.clone()),
        Value::Buffer(bytes) => {
            let bytes = bytes.borrow();
            let parts = bytes.iter().map(|byte| match is_decimal {
                true => format!("{byte}"),
                false => format!("{byte:02X}"),
            });
            Ok(parts.collect::<Vec<_>>().join(if is_decimal { "," } else { " " }))
        }
        _ => Err(Error::WrongType),
    }
}

pub fn like(old: &Value, new: Value, width: usize) -> Result<Value, Error> {
    match old {
        Value::Integer(_) => integer(&new).map(Value::Integer),
        Value::Text(_) => text(&new, width, false).map(Value::Text),
        Value::Buffer(old) => {
            let mut resized = bytes(&new, width)?;
            resized.resize(old.borrow().len().max(resized.len()), 0);
            Ok(Value::buffer(resized))
        }
        _ => Ok(new.detached()),
    }
}
