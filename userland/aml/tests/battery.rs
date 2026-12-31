use std::collections::BTreeMap;

use hxaml::{Battery, Error, Flow, Host, Interpreter, Space, Value, ports_of, soft_off, tables_of_root};

#[derive(Default)]
struct Machine {
    controller: BTreeMap<u64, u8>,
    ports: Vec<(u64, u64)>,
    time: u64,
}

impl Host for Machine {
    fn read(&mut self, space: Space, address: u64, bytes: u8) -> Result<u64, Error> {
        match (space, bytes) {
            (Space::EmbeddedController, 1) => Ok(self.controller.get(&address).copied().unwrap_or(0).into()),
            _ => Err(Error::Refused),
        }
    }

    fn write(&mut self, space: Space, address: u64, bytes: u8, value: u64) -> Result<(), Error> {
        match (space, bytes) {
            (Space::EmbeddedController, 1) => drop(self.controller.insert(address, value as u8)),
            (Space::Port, _) => self.ports.push((address, value)),
            _ => return Err(Error::Refused),
        }
        Ok(())
    }

    fn pause(&mut self, microseconds: u64) {
        self.time += microseconds;
    }

    fn now(&mut self) -> u64 {
        self.time += 1;
        self.time
    }
}

fn block(opcode: &[u8], body: &[u8]) -> Vec<u8> {
    let length = body.len() + 2;
    assert!(length < 1 << 12);
    let mut code = opcode.to_vec();
    code.extend([0x40 | (length & 0xf) as u8, (length >> 4) as u8]);
    code.extend(body);
    code
}

fn joined(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn method(name: &[u8; 4], arguments: u8, body: &[u8]) -> Vec<u8> {
    block(&[0x14], &joined(&[name, &[arguments], body]))
}

fn table(code: &[u8]) -> Vec<u8> {
    let mut table = b"DSDT".to_vec();
    table.extend((36 + code.len() as u32).to_le_bytes());
    table.push(2);
    table.resize(36, 0);
    table.extend(code);
    table
}

fn machine(code: &[u8]) -> Interpreter<Machine> {
    let mut interpreter = Interpreter::new(Machine::default());
    interpreter.load(&table(code)).expect("the table loads");
    interpreter
}

fn run(body: &[u8]) -> Result<Value, Error> {
    machine(&method(b"TEST", 0, body)).call(hxaml::ROOT, "TEST", Vec::new())
}

fn number(body: &[u8]) -> u64 {
    run(body).unwrap().as_integer().unwrap()
}

fn laptop() -> Vec<u8> {
    let region = joined(&[&[0x5b, 0x80], b"ERAM", &[3, 0, 0x0b, 0, 1]]);
    let fields = block(
        &[0x5b, 0x81],
        &joined(&[
            b"ERAM",
            &[1, 0, 0x40, 0x18],
            b"H8DR",
            &[1, 0, 63],
            b"HIID",
            &[8],
            b"SBRC",
            &[16],
            b"SBVO",
            &[16],
        ]),
    );
    let ready = method(b"_REG", 2, &joined(&[&[0x70, 0x69], b"H8DR"]));
    let state = method(
        b"_BST",
        0,
        &joined(&[
            &[0x70, 0x12, 10, 4, 0, 0, 0, 0, 0x0a, 0, 0x0a, 0],
            &[0x60, 0x70, 1],
            b"HIID",
            &[0x70],
            b"SBRC",
            &[0x88, 0x60, 0x0a, 2, 0, 0x70],
            b"SBVO",
            &[0x88, 0x60, 0x0a, 3, 0, 0xa4, 0x60],
        ]),
    );
    let battery = block(
        &[0x5b, 0x82],
        &joined(&[b"BAT0", &[0x08], b"_HID", &[0x0c, 0x41, 0xd0, 0x0c, 0x0a], &state]),
    );
    let controller = block(&[0x5b, 0x82], &joined(&[b"EC__", &region, &fields, &ready, &battery]));
    block(&[0x10], &joined(&[b"\\", b"_SB_", &controller]))
}

#[test]
fn a_battery_behind_the_controller_reports_its_charge() {
    let mut laptop = machine(&laptop());
    laptop
        .host
        .controller
        .extend([(0x39, 0x34), (0x3a, 0x12), (0x3b, 0x8b), (0x3c, 0x30)]);
    let controller = laptop.find("\\_SB.EC").unwrap();
    let switch = vec![Value::Integer(3), Value::Integer(1)];
    laptop.call(controller, "_REG", switch).unwrap();
    assert_eq!(laptop.host.controller.get(&0x30), Some(&1));
    let battery = laptop.find("\\_SB.EC.BAT0").unwrap();
    assert_eq!(laptop.path(battery), "\\_SB.EC.BAT0");
    let state = laptop.call(battery, "_BST", Vec::new()).unwrap().items().unwrap();
    let state: Vec<u64> = state.iter().filter_map(Value::as_integer).collect();
    assert_eq!(state, [0, 0, 0x1234, 0x308b]);
    assert_eq!(laptop.host.controller.get(&0x38), Some(&1));
    assert_eq!(laptop.devices().len(), 2);
}

#[test]
fn arithmetic_follows_the_specification() {
    assert_eq!(number(&[0xa4, 0x72, 0x0a, 40, 0x0a, 2, 0]), 42);
    assert_eq!(number(&[0xa4, 0x74, 0, 1, 0]), u64::MAX);
    assert_eq!(number(&[0xa4, 0x78, 0x0a, 100, 0x0a, 7, 0x60, 0]), 14);
    assert_eq!(number(&[0x78, 0x0a, 100, 0x0a, 7, 0x60, 0, 0xa4, 0x60]), 2);
    assert_eq!(number(&[0xa4, 0x79, 1, 0x0a, 64, 0]), 0);
    assert_eq!(number(&[0xa4, 0x81, 0x0a, 0x10, 0]), 5);
    assert_eq!(number(&[0xa4, 0x82, 0x0a, 0x10, 0]), 5);
    assert_eq!(number(&[0xa4, 0x5b, 0x28, 0x0a, 0x42, 0]), 42);
    assert_eq!(number(&[0xa4, 0x92, 0x93, 1, 1]), 0);
    assert_eq!(run(&[0xa4, 0x78, 1, 0, 0, 0]).err(), Some(Error::OutOfRange));
}

#[test]
fn a_loop_counts_and_breaks() {
    let body = [
        0x70, 0, 0x60, 0xa2, 11, 1, 0x75, 0x60, 0xa0, 6, 0x93, 0x60, 0x0a, 9, 0xa5, 0xa4, 0x60,
    ];
    assert_eq!(number(&body), 9);
}

#[test]
fn an_endless_loop_is_stopped() {
    assert_eq!(run(&[0xa2, 3, 1, 0xa3]).err(), Some(Error::TooLong));
}

#[test]
fn endless_recursion_is_stopped() {
    assert_eq!(run(b"TEST").err(), Some(Error::TooDeep));
}

#[test]
fn a_method_leaves_no_names_behind() {
    let mut code = method(b"MAKE", 0, &joined(&[&[0x08], b"TEMP", &[0x0a, 5, 0xa4], b"TEMP"]));
    code.extend(method(b"LOOK", 0, &joined(&[&[0xa4, 0x5b, 0x12], b"TEMP", &[0]])));
    let mut machine = machine(&code);
    let mut call = |name| machine.call(hxaml::ROOT, name, Vec::new()).unwrap().as_integer();
    assert_eq!(call("MAKE"), Some(5));
    assert_eq!(call("LOOK"), Some(0));
}

#[test]
fn known_systems_are_admitted() {
    let ask = |name: &str| number(&joined(&[&[0xa4], b"_OSI", &[0x0d], name.as_bytes(), &[0]]));
    assert_ne!(ask("Windows 2015"), 0);
    assert_eq!(ask("Linux"), 0);
}

#[test]
fn a_part_of_a_buffer_is_a_number() {
    let body = joined(&[
        &[0x70, 0x11, 7, 0x0a, 4, 1, 2, 3, 4, 0x60, 0x8b, 0x60, 1],
        b"PART",
        &[0x70, 0x0b, 0xcd, 0xab],
        b"PART",
        &[0xa4, 0x99, 0x60, 0],
    ]);
    assert_eq!(number(&body), 0x04ab_cd01);
}

#[test]
fn the_root_table_lists_addresses() {
    let mut root = b"XSDT".to_vec();
    root.resize(36, 0);
    root.extend(0x1234_5678_9abcu64.to_le_bytes());
    root.extend([0; 11]);
    assert_eq!(tables_of_root(&root), [0x1234_5678_9abc]);
    assert!(tables_of_root(&[]).is_empty());
}

#[test]
fn damaged_code_never_panics() {
    let whole = table(&laptop());
    let mut state = 0x9e37_79b9u32;
    for _ in 0..60_000 {
        let mut damaged = whole.clone();
        for _ in 0..3 {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let at = 36 + state as usize % (damaged.len() - 36);
            damaged[at] = (state >> 16) as u8;
        }
        let mut machine = Interpreter::new(Machine::default());
        let _ = machine.load(&damaged);
        for device in machine.devices() {
            for name in ["_BST", "_REG", "_STA"] {
                let _ = machine.call(device, name, vec![Value::Integer(3), Value::Integer(1)]);
            }
        }
    }
}

fn whole_battery(unit: u8) -> Vec<u8> {
    let facts = [
        &[0xa4, 0x12, 14, 5, 0x0a, unit][..],
        &[0x0b, 0x10, 0x27, 0x0b, 0x40, 0x1f, 1, 0x0b, 0xe8, 3],
    ]
    .concat();
    let state = [0xa4, 0x12, 12, 4, 1, 0x0b, 0xd0, 7, 0x0b, 0xa0, 0x0f, 0x0b, 0xe8, 3];
    let mut code = method(b"_BIF", 0, &facts);
    code.extend(method(b"_BST", 0, &state));
    code
}

#[test]
fn a_battery_knows_its_percent_health_and_time() {
    for unit in [0, 1] {
        let mut machine = machine(&whole_battery(unit));
        let battery = Battery::read(&mut machine, hxaml::ROOT).unwrap().unwrap();
        assert_eq!(battery.flow, Flow::Discharging);
        assert_eq!(
            (battery.charge, battery.full, battery.design, battery.rate),
            (4000, 8000, 10_000, 2000)
        );
        assert_eq!((battery.percent(), battery.health(), battery.minutes()), (50, 80, 120));
    }
}

#[test]
fn an_empty_bay_is_not_a_battery() {
    let mut code = whole_battery(0);
    code.extend(method(b"_STA", 0, &[0xa4, 0x0a, 0x0f]));
    assert_eq!(Battery::read(&mut machine(&code), hxaml::ROOT), Ok(None));
    assert_eq!(Battery::default().percent(), 0);
}

#[test]
fn the_soft_off_state_is_read_from_its_package() {
    let code = joined(&[&[0x08], b"_S5_", &[0x12, 8, 4, 0x0a, 5, 0x0a, 6, 0, 0]]);
    assert_eq!(soft_off(&mut machine(&code)), Ok((5, 6)));
    assert_eq!(soft_off(&mut machine(&[])), Err(Error::NotFound));
}

#[test]
fn controller_ports_come_from_its_resources() {
    let resources = [
        0x47, 1, 0x62, 0, 0x62, 0, 1, 1, 0x47, 1, 0x66, 0, 0x66, 0, 1, 1, 0x79, 0,
    ];
    assert_eq!(ports_of(&resources), [0x62, 0x66]);
    assert!(ports_of(&[0x47, 1]).is_empty());
}
