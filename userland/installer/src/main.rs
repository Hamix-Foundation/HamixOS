mod ask;
mod disk;
mod fault;
mod payload;
mod progress;
mod steps;
mod tree;

use std::io::Read;
use std::process::ExitCode;

use hxinstall_plan::{LISTING_FILE, Plan};
use hxposix::{system, user};

use fault::Fault;
use progress::{Progress, publish};

const USAGE: &str = "usage: hxinstall [list | run | restart]

Without arguments hxinstall asks about everything and installs HamixOS on a whole disk.

  list     write what the disks hold to /var/run/hxinstall.disks
  run      read an installation plan from the standard input and carry it out
  restart  restart the computer";
const PLAN_MOST: u64 = 64 << 10;

fn read_plan() -> Result<Plan, Fault> {
    let mut text = String::new();
    let read = std::io::stdin().lock().take(PLAN_MOST).read_to_string(&mut text);
    read.map_err(|_| Fault::Plan(hxinstall_plan::PlanError::Malformed))?;
    Ok(Plan::parse(&text)?)
}

fn carry_out(plan: &Plan) -> Result<(), Fault> {
    let mut progress = Progress::start()?;
    let outcome = steps::install(plan, &mut progress);
    match &outcome {
        Ok(()) => progress.finish(),
        Err(fault) => progress::fail(fault),
    }
    outcome
}

fn act(arguments: &[String]) -> Result<(), Fault> {
    if user::euid() != 0 {
        return Err(Fault::NotPermitted);
    }
    match arguments {
        [] => match ask::plan(&steps::list()?) {
            Some(plan) => carry_out(&plan).map(|()| println!("Restart the computer and take the medium out.")),
            None => {
                println!("Nothing was changed.");
                Ok(())
            }
        },
        [word] if word == "list" => {
            let text = steps::list()?.render();
            print!("{text}");
            publish(LISTING_FILE, &text)
        }
        [word] if word == "run" => carry_out(&read_plan()?),
        [word] if word == "restart" => Ok(system::reboot(system::RB_AUTOBOOT)?),
        _ => {
            println!("{USAGE}");
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match act(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(fault) => {
            eprintln!("hxinstall: {fault}");
            ExitCode::FAILURE
        }
    }
}
