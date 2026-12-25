use core::fmt;

use microhx_sys::abi::{Error, ObjectType};

use crate::sync::Mutex;

static OUTPUT: Mutex<()> = Mutex::unattached(());

pub(crate) fn init() -> Result<(), Error> {
    OUTPUT.attach(crate::space::create(ObjectType::Notification, 0)?);
    Ok(())
}

pub fn print(args: fmt::Arguments) {
    let _line = OUTPUT.lock();
    microhx_sys::debug::print(args);
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => ($crate::io::print(format_args!($($arg)*)));
}

#[macro_export]
macro_rules! println {
    () => ($crate::print!("\n"));
    ($($arg:tt)*) => ($crate::print!("{}\n", format_args!($($arg)*)));
}

pub(crate) fn locks_are_free() -> bool {
    OUTPUT.is_free()
}
