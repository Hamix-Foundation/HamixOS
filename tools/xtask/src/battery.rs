use std::path::PathBuf;

const BATTERY_ID: [u8; 5] = [0x0c, 0x41, 0xd0, 0x0c, 0x0a];
const RETURN: u8 = 0xa4;
const NAME: u8 = 0x08;
const METHOD: u8 = 0x14;
const SCOPE: u8 = 0x10;
const PACKAGE: u8 = 0x12;
const WORD: u8 = 0x0b;
const TEXT: u8 = 0x0d;
const DEVICE: [u8; 2] = [0x5b, 0x82];

fn block(opcode: &[u8], body: &[u8]) -> Vec<u8> {
    let length = body.len() + 2;
    let mut code = opcode.to_vec();
    code.extend([0x40 | (length & 0xf) as u8, (length >> 4) as u8]);
    code.extend(body);
    code
}

fn answering(name: &[u8; 4], answer: &[u8]) -> Vec<u8> {
    block(&[METHOD], &[name.as_slice(), &[0, RETURN], answer].concat())
}

fn numbers(numbers: &[u16]) -> Vec<u8> {
    let items = numbers.iter().flat_map(|number| {
        let [low, high] = number.to_le_bytes();
        [WORD, low, high]
    });
    let body: Vec<u8> = core::iter::once(numbers.len() as u8).chain(items).collect();
    block(&[PACKAGE], &body)
}

fn code() -> Vec<u8> {
    let battery = [
        b"BAT7".to_vec(),
        [&[NAME], &b"_HID"[..], &BATTERY_ID].concat(),
        answering(b"_STA", &[WORD, 0x1f, 0]),
        answering(b"_BIF", &numbers(&[0, 50_000, 40_000, 1, 11_400])),
        answering(b"_BST", &numbers(&[1, 10_000, 26_000, 11_800])),
    ];
    let adapter = [
        b"ACAD".to_vec(),
        [&[NAME], &b"_HID"[..], &[TEXT], b"ACPI0003\0"].concat(),
        answering(b"_PSR", &[0]),
    ];
    let devices = [block(&DEVICE, &battery.concat()), block(&DEVICE, &adapter.concat())];
    block(&[SCOPE], &[b"_SB_".to_vec(), devices.concat()].concat())
}

pub const REPORTED: &str = "hxacpi: battery 65%, state 1, 26000 of 40000 mWh, health 80%";
pub const SHOWN: &str = "nook: tray battery 65%, 2 h 36 min left";

pub fn table() -> Result<PathBuf, String> {
    let path = crate::root().join("target/system/battery.aml");
    std::fs::write(&path, code()).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}
