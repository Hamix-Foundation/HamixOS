use hxdriver::pci::Function;

#[cfg(feature = "orangepi-zero2w")]
pub fn offset(function: &Function) -> usize {
    match function.read::<u16>(0) {
        hxsunxi::onboard::VENDOR => hxsunxi::usb::COMPANION_OFFSET,
        _ => 0,
    }
}

#[cfg(not(feature = "orangepi-zero2w"))]
pub fn offset(_: &Function) -> usize {
    0
}
