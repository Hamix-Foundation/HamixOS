pub const RAX: u8 = 0;
pub const RCX: u8 = 1;
pub const RDX: u8 = 2;
pub const RSI: u8 = 6;
pub const RDI: u8 = 7;
pub const R8: u8 = 8;
pub const R9: u8 = 9;
pub const R10: u8 = 10;
pub const R11: u8 = 11;
pub const XMM0: u8 = 0;
pub const XMM1: u8 = 1;
pub const XMM2: u8 = 2;

pub const BELOW_OR_EQUAL: u8 = 0x6;
pub const ABOVE: u8 = 0x7;
pub const ABOVE_OR_EQUAL: u8 = 0x3;
pub const CARRY: u8 = 0x2;
pub const EQUAL: u8 = 0x4;
pub const NOT_EQUAL: u8 = 0x5;
pub const SIGN: u8 = 0x8;
pub const PARITY: u8 = 0xa;
pub const NOT_PARITY: u8 = 0xb;
pub const LESS_OR_EQUAL: u8 = 0xe;

#[derive(Clone, Copy)]
pub struct At {
    pub base: u8,
    pub offset: i32,
}

#[derive(Clone, Copy)]
pub struct Label(usize);

#[derive(Default)]
pub struct Assembler {
    bytes: Vec<u8>,
    labels: Vec<Option<usize>>,
    patches: Vec<(usize, usize)>,
}

impl Assembler {
    pub fn label(&mut self) -> Label {
        self.labels.push(None);
        Label(self.labels.len() - 1)
    }

    pub fn bind(&mut self, label: Label) {
        self.labels[label.0] = Some(self.bytes.len());
    }

    pub fn finish(mut self) -> Option<Vec<u8>> {
        for (at, label) in self.patches {
            let target = self.labels.get(label).copied().flatten()?;
            let distance = i32::try_from(target as i64 - (at as i64 + 4)).ok()?;
            self.bytes.get_mut(at..at + 4)?.copy_from_slice(&distance.to_le_bytes());
        }
        Some(self.bytes)
    }

    fn put(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    fn prefix(&mut self, wide: bool, reg: u8, rm: u8) {
        let rex = 0x40 | u8::from(wide) << 3 | (reg >> 3) << 2 | rm >> 3;
        if rex != 0x40 {
            self.put(&[rex]);
        }
    }

    fn memory(&mut self, legacy: &[u8], wide: bool, opcode: &[u8], reg: u8, at: At) {
        self.put(legacy);
        self.prefix(wide, reg, at.base);
        self.put(opcode);
        self.put(&[0x80 | (reg & 7) << 3 | at.base & 7]);
        self.put(&at.offset.to_le_bytes());
    }

    fn registers(&mut self, legacy: &[u8], wide: bool, opcode: &[u8], reg: u8, rm: u8) {
        self.put(legacy);
        self.prefix(wide, reg, rm);
        self.put(opcode);
        self.put(&[0xc0 | (reg & 7) << 3 | rm & 7]);
    }

    pub fn load_byte(&mut self, to: u8, at: At) {
        self.memory(&[], false, &[0x0f, 0xb6], to, at);
    }

    pub fn compare_byte(&mut self, at: At, value: u8) {
        self.memory(&[], false, &[0x80], 7, at);
        self.put(&[value]);
    }

    pub fn load_double(&mut self, to: u8, at: At) {
        self.memory(&[0xf2], false, &[0x0f, 0x10], to, at);
    }

    pub fn store_double(&mut self, at: At, from: u8) {
        self.memory(&[0xf2], false, &[0x0f, 0x11], from, at);
    }

    pub fn store_word(&mut self, at: At, value: u32) {
        self.memory(&[], true, &[0xc7], 0, at);
        self.put(&value.to_le_bytes());
    }

    pub fn store_register(&mut self, at: At, from: u8) {
        self.memory(&[], true, &[0x89], from, at);
    }

    pub fn widen_byte(&mut self, register: u8) {
        debug_assert!(register < 4);
        self.registers(&[], false, &[0x0f, 0xb6], register, register);
    }

    pub fn double(&mut self, opcode: u8, to: u8, from: u8) {
        self.registers(&[0xf2], false, &[0x0f, opcode], to, from);
    }

    pub fn compare_double(&mut self, left: u8, right: u8) {
        self.registers(&[0x66], false, &[0x0f, 0x2e], left, right);
    }

    pub fn zero_double(&mut self, to: u8) {
        self.registers(&[0x66], false, &[0x0f, 0x57], to, to);
    }

    pub fn flip_sign(&mut self, at: At) {
        self.memory(
            &[],
            false,
            &[0x80],
            6,
            At {
                base: at.base,
                offset: at.offset + 7,
            },
        );
        self.put(&[0x80]);
    }

    pub fn truncate(&mut self, to: u8, from: u8) {
        self.registers(&[0xf2], true, &[0x0f, 0x2c], to, from);
    }

    pub fn convert(&mut self, to: u8, from: u8, wide: bool) {
        self.registers(&[0xf2], wide, &[0x0f, 0x2a], to, from);
    }

    pub fn bits_of(&mut self, to: u8, from: u8) {
        self.registers(&[0x66], true, &[0x0f, 0x7e], from, to);
    }

    pub fn move_wide(&mut self, to: u8, from: u8) {
        self.registers(&[], true, &[0x89], from, to);
    }

    pub fn set_wide(&mut self, to: u8, value: u64) {
        self.prefix(true, 0, to);
        self.put(&[0xb8 + (to & 7)]);
        self.put(&value.to_le_bytes());
    }

    pub fn set_narrow(&mut self, to: u8, value: u32) {
        self.prefix(false, 0, to);
        self.put(&[0xb8 + (to & 7)]);
        self.put(&value.to_le_bytes());
    }

    pub fn integer(&mut self, opcode: u8, to: u8, from: u8, wide: bool) {
        self.registers(&[], wide, &[opcode], from, to);
    }

    pub fn shift(&mut self, operation: u8, to: u8) {
        self.registers(&[], false, &[0xd3], operation, to);
    }

    pub fn divide(&mut self, by: u8) {
        self.put(&[0x48, 0x99]);
        self.registers(&[], true, &[0xf7], 7, by);
    }

    pub fn bit_test(&mut self, mask: u8, bit: u8) {
        self.registers(&[], false, &[0x0f, 0xa3], bit, mask);
    }

    pub fn set_if(&mut self, condition: u8, to: u8) {
        debug_assert!(to < 4);
        self.registers(&[], false, &[0x0f, 0x90 | condition], 0, to);
    }

    pub fn compare_counter(&mut self, at: At, value: u8) {
        self.memory(&[], false, &[0x83], 7, at);
        self.put(&[value]);
    }

    pub fn lower_counter(&mut self, at: At) {
        self.memory(&[], false, &[0xff], 1, at);
    }

    pub fn jump(&mut self, label: Label) {
        self.put(&[0xe9]);
        self.hole(label);
    }

    pub fn jump_if(&mut self, condition: u8, label: Label) {
        self.put(&[0x0f, 0x80 | condition]);
        self.hole(label);
    }

    fn hole(&mut self, label: Label) {
        self.patches.push((self.bytes.len(), label.0));
        self.put(&[0; 4]);
    }

    pub fn leave(&mut self) {
        self.put(&[0xc3]);
    }
}
