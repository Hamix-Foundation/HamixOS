#![no_std]
#![no_main]

use hxdriver::pci::{BAR_COUNT, Config, MSIX_ENTRY_BYTES};
use hxproto::Cap;
use hxproto::device::{CONSOLE, Client, DISK, Error};
use hxrt::ipc::Endpoint;
use hxrt::println;
use hxrt::space::PAGE_SIZE;

hxrt::main!(main);

const PLATFORM: &str = "/svc/platform";
const STORAGE_CLASS: u32 = 0x01;
const FAR_PAGE: u32 = 1 << 20;
const PAGE: u64 = PAGE_SIZE as u64;

fn connect(name: &str) -> Option<Client> {
    Client::connect(Endpoint(hxrt::lookup(name)?)).ok()
}

fn expect(holds: bool, what: &'static str) -> Result<(), &'static str> {
    match holds {
        true => Ok(()),
        false => Err(what),
    }
}

fn check_disk(disk: &Client, index: u32) -> Result<bool, &'static str> {
    let bytes = disk.config(index).map_err(|_| "a disk has no configuration")?;
    let config = Config::new(bytes.as_slice()).ok_or("a short configuration space")?;
    expect(
        config.class() >> 16 == STORAGE_CLASS,
        "a disk driver sees another class",
    )?;
    let mut memory = 0;
    for bar in (0..BAR_COUNT).filter(|&bar| config.bar(bar).is_ok()) {
        memory += 1;
        expect(
            disk.page(index, bar, FAR_PAGE) == Err(Error::Denied),
            "a page past the end of a register window",
        )?;
    }
    expect(memory > 0, "a disk without register windows")?;
    expect(
        disk.page(index, BAR_COUNT, 0) == Err(Error::Absent),
        "a register window that does not exist",
    )?;
    let Some(table) = config.msix() else {
        return Ok(false);
    };
    let base = config.bar(table.bar).map_err(|_| "an interrupt table outside memory")?;
    let first = (base % PAGE + table.offset) / PAGE;
    let last = (base % PAGE + table.offset + table.entries * MSIX_ENTRY_BYTES - 1) / PAGE;
    for page in first..=last {
        expect(
            disk.page(index, table.bar, page as u32) == Err(Error::Denied),
            "a page of the interrupt table",
        )?;
    }
    Ok(true)
}

fn check() -> Result<(), &'static str> {
    let disk = connect(DISK).ok_or("no disk devices")?;
    let console = connect(CONSOLE).ok_or("no console device")?;
    expect(hxrt::lookup(PLATFORM).is_none(), "the whole platform")?;
    let disks = disk.functions().map_err(|_| "disks are not listed")?;
    expect(disks > 0, "no disk to check")?;
    let mut tables = 0;
    for index in 0..disks {
        tables += u32::from(check_disk(&disk, index)?);
    }
    expect(tables > 0, "no interrupt table to check")?;
    expect(
        disk.config(disks).err() == Some(Error::Absent),
        "a disk past the last one",
    )?;
    expect(
        disk.interrupt(disks) == Err::<Cap, _>(Error::Absent),
        "a foreign interrupt",
    )?;
    expect(disk.framebuffer().err() == Some(Error::Absent), "the screen")?;
    expect(disk.screen_page(0) == Err(Error::Absent), "a page of the screen")?;
    expect(disk.rtc().err() == Some(Error::Absent), "the clock")?;
    expect(disk.rtc_page() == Err(Error::Absent), "the clock registers")?;
    expect(disk.rtc_ports() == Err(Error::Absent), "the clock ports")?;
    expect(console.functions() == Ok(0), "PCI devices of the console")?;
    expect(console.splash().is_ok(), "the splash mode is missing")
}

fn main() -> i32 {
    match check() {
        Ok(()) => {
            println!("hxdev-probe: a driver reaches only its own devices");
            0
        }
        Err(what) => {
            println!("hxdev-probe: FAIL: {what}");
            1
        }
    }
}
