use hxposix::swap;

use crate::sys::human;
use crate::util::{Flags, Status, Tool};

const KIBIBYTE: u64 = 1024;

pub fn swapinfo(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "hk") {
        Ok(flags) if flags.operands.is_empty() => flags,
        _ => return tool.usage("[-hk]"),
    };
    let usage = match swap::usage() {
        Ok(usage) => usage,
        Err(e) => {
            tool.warn(e.describe());
            return 1;
        }
    };
    let show = |bytes: u64| match flags.has('h') {
        true => human(bytes),
        false => (bytes / KIBIBYTE).to_string(),
    };
    let size = if flags.has('h') { "Size" } else { "1K-blocks" };
    println!("{:<12} {size:>12} {:>12}", "Place", "Used");
    for (place, limit, used) in [
        ("compressed", usage.memory_limit, usage.memory_used),
        ("disk", usage.disk_limit, usage.disk_used),
    ] {
        println!("{place:<12} {:>12} {:>12}", show(limit), show(used));
    }
    println!("{:<12} {:>12} {:>12}", "programs", "-", show(usage.held));
    0
}

pub fn swapctl(tool: &mut Tool, args: &[String]) -> Status {
    const USAGE: &str = "create mebibytes";
    let [action, size] = args else {
        return tool.usage(USAGE);
    };
    let Some(mebibytes) = size.parse().ok().filter(|&n: &u64| n > 0 && action == "create") else {
        return tool.usage(USAGE);
    };
    match swap::create(mebibytes) {
        Ok(()) => 0,
        Err(e) => {
            tool.warn(e.describe());
            1
        }
    }
}
