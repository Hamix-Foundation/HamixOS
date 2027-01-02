use std::panic::resume_unwind;
use std::thread;

use hxaml::{Battery, Error, Host, Interpreter, Space, Value, soft_off};

const STACK_BYTES: usize = 176 * 1024;
const PROGRAMS: u64 = 3_000;
const NAMES: [&[u8]; 9] = [
    b"AAAA",
    b"BBBB",
    b"_BST",
    b"_BIF",
    b"_STA",
    b"_CRS",
    b"\\_S5_",
    b"^CCCC",
    b"\x2eDDDDAAAA",
];
const BLOCKS: [(&[u8], &str); 12] = [
    (b"\x10", "ns"),
    (b"\x14", "nas"),
    (b"\xa0", "es"),
    (b"\xa2", "es"),
    (b"\xa1", "s"),
    (b"\x5b\x82", "ns"),
    (b"\x5b\x85", "ns"),
    (b"\x5b\x81", "nbf"),
    (b"\x5b\x86", "nnbf"),
    (b"\x5b\x87", "nnebf"),
    (b"\x11", "er"),
    (b"\x12", "cp"),
];
const PLAIN: [(&[u8], &str); 53] = [
    (b"\x00", ""),
    (b"\x01", ""),
    (b"\xff", ""),
    (b"\x0a", "b"),
    (b"\x0c", "bbbb"),
    (b"\x0e", "bbbbbbbb"),
    (b"\x0dtext\0", ""),
    (b"\x06", "nn"),
    (b"\x08", "ne"),
    (b"\x15", "nbb"),
    (b"\x5b\x01", "nb"),
    (b"\x5b\x02", "n"),
    (b"\x5b\x12", "tt"),
    (b"\x5b\x13", "eeen"),
    (b"\x5b\x22", "e"),
    (b"\x5b\x24", "t"),
    (b"\x5b\x25", "te"),
    (b"\x5b\x29", "et"),
    (b"\x5b\x80", "nbee"),
    (b"\x60", ""),
    (b"\x61", ""),
    (b"\x68", ""),
    (b"\x69", ""),
    (b"\x70", "et"),
    (b"\x70", "et"),
    (b"\x71", "t"),
    (b"\x71", "t"),
    (b"\x72", "eet"),
    (b"\x73", "eet"),
    (b"\x73", "eet"),
    (b"\x75", "t"),
    (b"\x76", "t"),
    (b"\x78", "eett"),
    (b"\x79", "eet"),
    (b"\x7a", "eet"),
    (b"\x81", "et"),
    (b"\x83", "e"),
    (b"\x84", "eet"),
    (b"\x86", "te"),
    (b"\x87", "t"),
    (b"\x88", "eet"),
    (b"\x88", "eet"),
    (b"\x89", "ebebee"),
    (b"\x8a", "een"),
    (b"\x8d", "een"),
    (b"\x8e", "t"),
    (b"\x93", "ee"),
    (b"\x96", "et"),
    (b"\x98", "et"),
    (b"\x9c", "eet"),
    (b"\x9d", "et"),
    (b"\x9e", "eeet"),
    (b"\xa4", "e"),
];

#[derive(Default)]
struct Machine {
    time: u64,
}

impl Host for Machine {
    fn read(&mut self, _: Space, address: u64, _: u8) -> Result<u64, Error> {
        Ok(address.wrapping_mul(0x9e37_79b9))
    }

    fn write(&mut self, _: Space, _: u64, _: u8, _: u64) -> Result<(), Error> {
        Ok(())
    }

    fn pause(&mut self, microseconds: u64) {
        self.time = self.time.saturating_add(microseconds);
    }

    fn now(&mut self) -> u64 {
        self.time += 1000;
        self.time
    }
}

struct Random(u64);

impl Random {
    fn word(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.word() >> 16) as usize % bound
    }

    fn part(&mut self, kind: char, depth: usize, code: &mut Vec<u8>) {
        match kind {
            'n' => code.extend(NAMES[self.below(NAMES.len())]),
            'b' if self.below(4) == 0 => code.push(0xff),
            'a' | 'b' => code.push(self.below(8) as u8),
            't' if self.below(3) == 0 => code.extend(NAMES[self.below(NAMES.len())]),
            't' => code.push([0x60, 0x61, 0x68, 0x69, 0][self.below(5)]),
            'c' => code.push(self.below(6) as u8),
            'r' => (0..self.below(12)).for_each(|_| code.push(self.word() as u8)),
            'f' => (0..self.below(4)).for_each(|at| {
                code.extend([b'F', b'L', b'D', b'0' + at as u8, self.below(64) as u8]);
            }),
            's' => (0..self.below(6)).for_each(|_| self.term(depth, code)),
            'p' => (0..self.below(4)).for_each(|_| self.term(depth, code)),
            _ => self.term(depth, code),
        }
    }

    fn term(&mut self, depth: usize, code: &mut Vec<u8>) {
        if depth == 0 {
            return code.push([0x60, 0x61, 0x68, 0x00, 0x01, 0xff][self.below(6)]);
        }
        if self.below(6) == 0 {
            return code.extend(NAMES[self.below(NAMES.len())]);
        }
        if self.below(3) != 0 {
            let (opcode, parts) = PLAIN[self.below(PLAIN.len())];
            code.extend(opcode);
            return parts.chars().for_each(|kind| self.part(kind, depth - 1, code));
        }
        let (opcode, parts) = BLOCKS[self.below(BLOCKS.len())];
        let mut body = Vec::new();
        parts.chars().for_each(|kind| self.part(kind, depth - 1, &mut body));
        code.extend(block(opcode, &body));
    }
}

fn block(opcode: &[u8], body: &[u8]) -> Vec<u8> {
    let length = body.len() + 4;
    let head = [
        0xc0 | (length & 0xf) as u8,
        (length >> 4) as u8,
        (length >> 12) as u8,
        (length >> 20) as u8,
    ];
    [opcode, &head, body].concat()
}

fn table(code: &[u8]) -> Vec<u8> {
    let mut table = b"DSDT".to_vec();
    table.extend((36 + code.len() as u32).to_le_bytes());
    table.push(2);
    table.resize(36, 0);
    table.extend(code);
    table
}

fn on_a_small_stack(work: impl FnOnce() + Send + 'static) {
    let worker = thread::Builder::new().stack_size(STACK_BYTES).spawn(work).unwrap();
    worker.join().unwrap_or_else(|panic| resume_unwind(panic));
}

fn run(body: &[u8]) -> Result<Value, Error> {
    let method = block(b"\x14", &[b"TEST\0", body].concat());
    let mut machine = Interpreter::new(Machine::default());
    machine.load(&table(&method))?;
    machine.call(hxaml::ROOT, "TEST", Vec::new())
}

#[test]
fn random_programs_never_panic() {
    on_a_small_stack(|| {
        for seed in 1..=PROGRAMS {
            let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let mut code = Vec::new();
            for name in [b"AAAA", b"_BST", b"_BIF", b"_CRS"] {
                let mut body = name.to_vec();
                body.push(random.below(3) as u8);
                (0..8).for_each(|_| random.term(5, &mut body));
                code.extend(block(b"\x14", &body));
            }
            (0..6).for_each(|_| random.term(6, &mut code));
            let mut machine = Interpreter::new(Machine::default());
            let _ = machine.load(&table(&code));
            for node in [hxaml::ROOT].into_iter().chain(machine.devices()) {
                for name in ["AAAA", "_BST", "_BIF"] {
                    let _ = machine.call(node, name, vec![Value::Integer(seed), Value::Text("x".into())]);
                }
                let _ = Battery::read(&mut machine, node);
            }
            let _ = soft_off(&mut machine);
        }
    });
}

#[test]
fn a_tower_of_packages_falls_without_a_deep_stack() {
    on_a_small_stack(|| {
        let grow = block(b"\x12", b"\x01\x60");
        let body = [b"\x70".as_slice(), &grow, b"\x60"].concat();
        assert!(run(&block(b"\xa2", &[b"\x01".as_slice(), &body].concat())).is_err());
    });
}

#[test]
fn a_text_that_doubles_is_stopped() {
    let body = [
        b"\x70\x0dtext\0\x60".as_slice(),
        &block(b"\xa2", b"\x01\x73\x60\x60\x60"),
    ]
    .concat();
    assert_eq!(run(&body).unwrap_err(), Error::TooLarge);
}

#[test]
fn a_region_of_the_whole_space_is_read() {
    let region = b"\x5b\x80RGON\x00\x00\x0e\xff\xff\xff\xff\xff\xff\xff\xff";
    let field = block(b"\x5b\x81", b"RGON\x03FLD0\x20");
    assert!(run(&[region.as_slice(), &field, b"\xa4FLD0"].concat()).is_ok());
}

#[test]
fn deep_calls_fit_the_stack_of_the_server() {
    on_a_small_stack(|| {
        let nested = [b"\x92".repeat(300), b"\x01".to_vec()].concat();
        assert_eq!(run(&nested).unwrap_err(), Error::TooDeep);
        let inner = (0..20).fold(b"TEST".to_vec(), |body, _| {
            block(b"\xa0", &[b"\x01".as_slice(), &body].concat())
        });
        assert!(run(&inner).is_err());
    });
}
