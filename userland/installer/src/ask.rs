use std::fmt::Display;

use hxauth::{password, tty};
use hxinstall_plan::{
    DiskState, FoundDisk, Layout, Listing, MEBIBYTE, Person, Plan, PlanError, check_disk_password, check_host,
    check_name, check_password,
};

const DEFAULT_HOST: &str = "hamixos";
const LEAST_SWAP: u64 = 64;
const USUAL_SWAP: u64 = 2048;
const AGREED: &str = "erase";

fn until<T, E: Display>(prompt: &str, accept: impl Fn(&str) -> Result<T, E>) -> Option<T> {
    loop {
        match accept(tty::ask(prompt)?.trim()) {
            Ok(value) => return Some(value),
            Err(e) => println!("{e}"),
        }
    }
}

fn describe(disk: &FoundDisk) -> String {
    let state = match disk.state {
        DiskState::Empty => "empty",
        DiskState::Damaged => "damaged partition table",
        DiskState::Labelled(_) => "has partitions",
        DiskState::Medium => "the installation medium",
        DiskState::ReadOnly => "read-only",
    };
    format!("{} MiB, {state}", disk.sectors / MEBIBYTE)
}

fn secret(accept: fn(&str) -> Result<(), PlanError>) -> Option<String> {
    loop {
        let typed = password::choose(|_| Ok(()))?;
        match accept(&typed) {
            Ok(()) => return Some(typed),
            Err(e) => println!("{e}"),
        }
    }
}

fn is_yes(answer: &str) -> bool {
    matches!(answer.trim(), "y" | "Y" | "yes")
}

pub fn plan(listing: &Listing) -> Option<Plan> {
    println!("\nInstall HamixOS\n\nDisks:");
    for disk in &listing.disks {
        println!("  {}) {}", disk.number, describe(disk));
    }
    let disk = until("Disk number: ", |answer| {
        let number = answer.parse().ok();
        let found = listing.disks.iter().find(|disk| Some(disk.number) == number);
        found
            .filter(|disk| disk.state.is_usable())
            .ok_or("Choose a disk from the list; the installation medium cannot be used.")
    })?;
    let room = disk.sectors.saturating_sub(listing.boot_least + listing.system_least) / MEBIBYTE;
    let offered = USUAL_SWAP.min(room / 4);
    let offered = if offered < LEAST_SWAP { 0 } else { offered };
    let swap = until(
        &format!("Swap size in MiB, 0 for none [{offered}]: "),
        |answer| match answer {
            "" => Ok(offered),
            text => match text.parse() {
                Ok(size) if size == 0 || (LEAST_SWAP..=room).contains(&size) => Ok(size),
                _ => Err(format!("Use 0 or a number from {LEAST_SWAP} to {room}.")),
            },
        },
    )?;
    let host = until(&format!("Computer name [{DEFAULT_HOST}]: "), |answer| {
        let host = if answer.is_empty() { DEFAULT_HOST } else { answer };
        check_host(host).map(|()| host.to_string())
    })?;
    let name = until("User name: ", |answer| check_name(answer).map(|()| answer.to_string()))?;
    let password = secret(check_password)?;
    let disk_password = match is_yes(&tty::ask("Encrypt the disk? [y/N]: ")?) {
        true => {
            println!("The disk password is asked on every start. Without it the data cannot be recovered.");
            Some(secret(check_disk_password)?)
        }
        false => None,
    };
    println!(
        "\nEverything on disk {} ({}) will be lost.",
        disk.number,
        describe(disk)
    );
    let agreed = tty::ask(&format!("Type {AGREED} to continue: "))?;
    (agreed.trim() == AGREED).then_some(Plan {
        disk: disk.number,
        layout: Layout::Whole { swap },
        host,
        person: Person { name, password },
        disk_password,
    })
}
