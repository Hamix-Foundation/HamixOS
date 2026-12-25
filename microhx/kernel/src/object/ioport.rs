use microhx_abi::Error;

use crate::arch::ioport as hw;
use crate::cap::{Cap, Cte, cte};
use crate::sync::Global;

const PORTS: usize = 1 << 16;

static USED: Global<[u64; PORTS / 64]> = Global::new([0; PORTS / 64]);

fn range(first: u16, last: u16) -> impl Iterator<Item = usize> {
    first as usize..=last as usize
}

fn is_used(p: usize) -> bool {
    USED.get()[p / 64] & (1 << (p % 64)) != 0
}

fn mark(first: u16, last: u16, used: bool) {
    for p in range(first, last) {
        let w = &mut USED.get()[p / 64];
        if used {
            *w |= 1 << (p % 64);
        } else {
            *w &= !(1 << (p % 64));
        }
    }
}

pub fn reserve(first: u16, last: u16) {
    mark(first, last, true);
}

pub fn issue(first: u16, last: u16, control: *mut Cte, dest: *mut Cte) -> Result<(), Error> {
    if !hw::SUPPORTED {
        return Err(Error::IllegalOperation);
    }
    if first > last {
        return Err(Error::RangeError);
    }
    cte::ensure_empty(dest)?;
    if range(first, last).any(is_used) {
        return Err(Error::RevokeFirst);
    }
    mark(first, last, true);
    cte::insert(Cap::io_port(first, last), control, dest);
    Ok(())
}

pub fn finalise(cap: &Cap) {
    let (first, last) = cap.io_ports();
    mark(first, last, false);
}

fn check(cap: &Cap, port: usize, size: usize) -> Result<u16, Error> {
    let (first, last) = cap.io_ports();
    if port < first as usize || port > last as usize || last as usize - port < size - 1 {
        return Err(Error::RangeError);
    }
    Ok(port as u16)
}

pub fn read(cap: &Cap, port: usize, size: usize) -> Result<usize, Error> {
    let p = check(cap, port, size)?;
    Ok(hw::read(p, size) as usize)
}

pub fn write(cap: &Cap, port: usize, size: usize, value: usize) -> Result<(), Error> {
    let p = check(cap, port, size)?;
    hw::write(p, size, value as u32);
    Ok(())
}
