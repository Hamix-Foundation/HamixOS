use hxproto::mm::{Error, PROT_ALL, PROT_EXEC, PROT_WRITE};
use hxrt::sys::abi::Rights;
use hxrt::sys::abi::object::vm;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Protection(u8);

impl Protection {
    pub fn new(bits: u8) -> Result<Self, Error> {
        let writable_code = bits & PROT_WRITE != 0 && bits & PROT_EXEC != 0;
        if bits & !PROT_ALL != 0 || writable_code {
            return Err(Error::BadProtection);
        }
        Ok(Self(bits))
    }

    pub fn accessible(bits: u8) -> Result<Self, Error> {
        Self::new(bits).and_then(|p| if p.is_none() { Err(Error::BadProtection) } else { Ok(p) })
    }

    pub fn is_none(self) -> bool {
        self.0 == 0
    }

    pub fn rights(self) -> Rights {
        if self.0 & PROT_WRITE != 0 {
            Rights::RW
        } else {
            Rights::READ
        }
    }

    pub fn attrs(self) -> usize {
        if self.0 & PROT_EXEC != 0 { vm::ATTR_EXECUTE } else { 0 }
    }
}
