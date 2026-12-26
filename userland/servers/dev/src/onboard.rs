use alloc::vec::Vec;

use hxproto::Bytes;
use hxproto::device::{Address, CONFIG_BYTES, Error};
use hxproto::platform::Client;

use crate::class::Class;

pub enum Onboard {}

impl Onboard {
    pub fn class(&self) -> Class {
        match *self {}
    }

    pub fn address(&self) -> Address {
        match *self {}
    }

    pub fn registers(&self) -> u64 {
        match *self {}
    }

    pub fn config_bytes(&self) -> Bytes<CONFIG_BYTES> {
        match *self {}
    }

    pub fn start(&self, _: &Client) -> Result<(), Error> {
        match *self {}
    }
}

pub fn find(_: &Client) -> Vec<Onboard> {
    Vec::new()
}
