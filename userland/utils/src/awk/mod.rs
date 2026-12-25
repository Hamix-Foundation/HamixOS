mod format;
mod lexer;
mod parser;
mod pattern;
mod record;
mod run;
mod streams;
mod tree;
mod value;

use run::{Machine, RESERVED};

use crate::util::{Flags, Status, Tool, read_all};

const USAGE: &str = "[-F separator] [-v name=value] ['program' | -f file] [file ...]";
const STACK_BYTES: usize = 2 << 20;
const TROUBLE: Status = 2;

struct Job {
    source: Vec<u8>,
    assignments: Vec<String>,
    operands: Vec<String>,
}

fn job(tool: &mut Tool, args: &[String]) -> Option<Job> {
    let mut flags = match Flags::parse(args, "F:v:f:") {
        Ok(flags) => flags,
        Err(e) => {
            tool.warn(e);
            tool.usage(USAGE);
            return None;
        }
    };
    let mut source = Vec::new();
    for path in flags.values('f') {
        match read_all(path) {
            Ok(text) => source.extend([text, b"\n".to_vec()].concat()),
            Err(e) => {
                tool.fail(path, &e);
                return None;
            }
        }
    }
    if !flags.has('f') {
        if flags.operands.is_empty() {
            tool.usage(USAGE);
            return None;
        }
        source = flags.operands.remove(0).into_bytes();
    }
    let separator = flags.value('F').map(|value| match value {
        "t" => "FS=\\t".to_string(),
        other => format!("FS={other}"),
    });
    let assignments = separator.into_iter().chain(flags.values('v').iter().cloned());
    Some(Job {
        source,
        assignments: assignments.collect(),
        operands: flags.operands,
    })
}

fn perform(job: &Job) -> Result<Status, String> {
    let program = parser::parse(&job.source, &RESERVED)?;
    let mut machine = Machine::new(&program, &job.operands);
    match job.assignments.iter().find(|a| !machine.assign_operand(a)) {
        Some(wrong) => Err(format!("{wrong}: not an assignment")),
        None => machine.run(),
    }
}

pub fn awk(tool: &mut Tool, args: &[String]) -> Status {
    let Some(job) = job(tool, args) else {
        return TROUBLE;
    };
    let worker = std::thread::Builder::new()
        .stack_size(STACK_BYTES)
        .spawn(move || perform(&job));
    let done = match worker.map(std::thread::JoinHandle::join) {
        Ok(Ok(done)) => done,
        Ok(Err(_)) => Err("the program stopped unexpectedly".to_string()),
        Err(e) => Err(crate::util::describe(&e)),
    };
    done.unwrap_or_else(|text| {
        tool.warn(text);
        TROUBLE
    })
}
