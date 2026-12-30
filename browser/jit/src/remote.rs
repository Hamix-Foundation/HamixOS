use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;

use hxweb_js::Value;
use hxweb_js::jit::{Code, Compiler, Exit, Instruction, Operator, Unit, install};

use crate::compile::{MAX_UNIT, compile};
use crate::memory::{Extent, Runnable, SIZE, Writer, inherited, shared_file};

const READY: u8 = 1;
const REFUSED: u8 = 0;
const COMPILED: u8 = 1;

struct Native {
    memory: Runnable,
    extent: Extent,
    constants: Vec<f64>,
}

impl Code for Native {
    fn depth(&self) -> usize {
        self.extent.depth
    }

    fn run(&self, frame: &mut [Value], operands: usize, budget: &mut u32) -> Exit {
        let left = self.memory.call(&self.extent, &self.constants, frame, operands, budget);
        Exit {
            pc: left as u32,
            depth: (left >> 32) as u32,
        }
    }
}

struct Placed {
    extent: Extent,
    constants: Vec<f64>,
}

fn place(writer: &mut Writer, unit: &Unit) -> Option<Placed> {
    let machine = compile(unit)?;
    Some(Placed {
        extent: Extent {
            offset: writer.append(&machine.bytes)?,
            locals: machine.locals as usize,
            depth: machine.depth as usize,
        },
        constants: machine.constants,
    })
}

struct Local {
    writer: Mutex<Writer>,
    memory: Runnable,
}

impl Local {
    fn new() -> io::Result<Self> {
        let file = shared_file()?;
        let writer = Mutex::new(Writer::sealing(&file)?);
        Ok(Self {
            writer,
            memory: Runnable::new(&file)?,
        })
    }
}

impl Compiler for Local {
    fn compile(&self, unit: &Unit) -> Option<Box<dyn Code>> {
        let placed = place(&mut *self.writer.lock().ok()?, unit)?;
        Some(Box::new(Native {
            memory: self.memory,
            extent: placed.extent,
            constants: placed.constants,
        }))
    }
}

struct Link {
    child: Child,
    requests: ChildStdin,
    replies: ChildStdout,
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Remote {
    link: Mutex<Link>,
    memory: Runnable,
}

impl Remote {
    fn spawn(mut command: Command) -> io::Result<Self> {
        let file: File = shared_file()?;
        command.arg(file.as_raw_fd().to_string());
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let (Some(requests), Some(mut replies)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::Error::other("the compiler has no pipes"));
        };
        let link = Link {
            child,
            requests,
            replies: {
                if byte(&mut replies)? != READY {
                    return Err(io::Error::other("the compiler did not start"));
                }
                replies
            },
        };
        Ok(Self {
            link: Mutex::new(link),
            memory: Runnable::new(&file)?,
        })
    }

    fn ask(&self, unit: &Unit) -> io::Result<Option<Placed>> {
        let mut link = self.link.lock().map_err(|_| io::Error::other("the compiler is gone"))?;
        link.requests.write_all(&encode(unit))?;
        let replies = &mut link.replies;
        if byte(replies)? != COMPILED {
            return Ok(None);
        }
        let offset = word(replies)? as usize;
        let locals = word(replies)? as usize;
        let depth = word(replies)? as usize;
        let count = word(replies)? as usize;
        if offset >= SIZE || count > MAX_UNIT * 2 {
            return Err(io::Error::other("the compiler answered nonsense"));
        }
        let mut constants = Vec::with_capacity(count);
        for _ in 0..count {
            constants.push(f64::from_bits(long(replies)?));
        }
        Ok(Some(Placed {
            extent: Extent { offset, locals, depth },
            constants,
        }))
    }
}

impl Compiler for Remote {
    fn compile(&self, unit: &Unit) -> Option<Box<dyn Code>> {
        if unit.code.len() > MAX_UNIT {
            return None;
        }
        let placed = self.ask(unit).ok()??;
        Some(Box::new(Native {
            memory: self.memory,
            extent: placed.extent,
            constants: placed.constants,
        }))
    }
}

fn installed(compiler: impl Compiler + 'static) -> io::Result<()> {
    match install(Box::new(compiler)) {
        true => Ok(()),
        false => Err(io::ErrorKind::AlreadyExists.into()),
    }
}

pub fn start(command: Command) -> io::Result<()> {
    installed(Remote::spawn(command)?)
}

pub fn start_here() -> io::Result<()> {
    installed(Local::new()?)
}

pub fn serve(file: &str, confine: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    let file: RawFd = file.parse().map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut writer = Writer::sealing(&inherited(file))?;
    confine()?;
    let mut requests = io::stdin().lock();
    let mut replies = io::stdout().lock();
    replies.write_all(&[READY])?;
    replies.flush()?;
    while let Some(unit) = decode(&mut requests)? {
        match place(&mut writer, &unit) {
            Some(placed) => {
                let mut reply = vec![COMPILED];
                let extent = &placed.extent;
                for number in [extent.offset, extent.locals, extent.depth, placed.constants.len()] {
                    reply.extend((number as u32).to_le_bytes());
                }
                for constant in &placed.constants {
                    reply.extend(constant.to_bits().to_le_bytes());
                }
                replies.write_all(&reply)?;
            }
            None => replies.write_all(&[REFUSED])?,
        }
        replies.flush()?;
    }
    Ok(())
}

fn byte(from: &mut impl Read) -> io::Result<u8> {
    let mut bytes = [0; 1];
    from.read_exact(&mut bytes)?;
    Ok(bytes[0])
}

fn word(from: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    from.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn long(from: &mut impl Read) -> io::Result<u64> {
    let mut bytes = [0; 8];
    from.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}

fn parts(instruction: Instruction) -> (u8, u32, u64) {
    use Instruction as I;
    let operator = |o: Operator| Operator::ALL.iter().position(|&a| a == o).unwrap_or_default() as u32;
    match instruction {
        I::Load(slot) => (0, slot, 0),
        I::Store(slot) => (1, slot, 0),
        I::Take(slot) => (2, slot, 0),
        I::Number(n) => (3, 0, n.to_bits()),
        I::Undefined => (4, 0, 0),
        I::Null => (5, 0, 0),
        I::Bool(b) => (6, u32::from(b), 0),
        I::Drop => (7, 0, 0),
        I::Duplicate => (8, 0, 0),
        I::Calculate(o) => (9, operator(o), 0),
        I::CalculateWith(o, n) => (10, operator(o), n.to_bits()),
        I::Step(slot, n) => (11, slot, n.to_bits()),
        I::Increment(n) => (12, 0, n.to_bits()),
        I::Negate => (13, 0, 0),
        I::Not => (14, 0, 0),
        I::Jump(target) => (15, target, 0),
        I::JumpIf(when, target) => (16, target, u64::from(when)),
        I::JumpUnless(o, target) => (17, target, u64::from(operator(o))),
    }
}

fn instruction(tag: u8, small: u32, large: u64) -> Option<Instruction> {
    use Instruction as I;
    let operator = |at: u64| Operator::ALL.get(usize::try_from(at).ok()?).copied();
    let number = f64::from_bits(large);
    Some(match tag {
        0 => I::Load(small),
        1 => I::Store(small),
        2 => I::Take(small),
        3 => I::Number(number),
        4 => I::Undefined,
        5 => I::Null,
        6 => I::Bool(small != 0),
        7 => I::Drop,
        8 => I::Duplicate,
        9 => I::Calculate(operator(small.into())?),
        10 => I::CalculateWith(operator(small.into())?, number),
        11 => I::Step(small, number),
        12 => I::Increment(number),
        13 => I::Negate,
        14 => I::Not,
        15 => I::Jump(small),
        16 => I::JumpIf(large != 0, small),
        17 => I::JumpUnless(operator(large)?, small),
        _ => return None,
    })
}

fn encode(unit: &Unit) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(12 + unit.ends.len() * 4 + unit.code.len() * 13);
    for number in [unit.start, unit.ends.len() as u32, unit.code.len() as u32] {
        bytes.extend(number.to_le_bytes());
    }
    for end in &unit.ends {
        bytes.extend(end.to_le_bytes());
    }
    for &each in &unit.code {
        let (tag, small, large) = parts(each);
        bytes.push(tag);
        bytes.extend(small.to_le_bytes());
        bytes.extend(large.to_le_bytes());
    }
    bytes
}

fn decode(from: &mut impl Read) -> io::Result<Option<Unit>> {
    let start = match word(from) {
        Ok(start) => start,
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    };
    let nonsense = || io::Error::other("the request is malformed");
    let (ends, code) = (word(from)? as usize, word(from)? as usize);
    if ends > MAX_UNIT || code > MAX_UNIT {
        return Err(nonsense());
    }
    let ends = (0..ends).map(|_| word(from)).collect::<io::Result<Vec<_>>>()?;
    let mut list = Vec::with_capacity(code);
    for _ in 0..code {
        let (tag, small, large) = (byte(from)?, word(from)?, long(from)?);
        list.push(instruction(tag, small, large).ok_or_else(nonsense)?);
    }
    Ok(Some(Unit {
        start,
        code: list,
        ends,
    }))
}
