use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeySet([u64; 4]);

impl KeySet {
    pub fn insert(&mut self, usage: u16) {
        if let Some(word) = self.0.get_mut(usize::from(usage / 64)) {
            *word |= 1 << (usage % 64);
        }
    }

    pub fn contains(&self, usage: u16) -> bool {
        self.0
            .get(usize::from(usage / 64))
            .is_some_and(|w| w & (1 << (usage % 64)) != 0)
    }

    pub fn iter(&self) -> impl Iterator<Item = u16> + '_ {
        (0..256u16).filter(|&u| self.contains(u))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyChange {
    pub code: u16,
    pub pressed: bool,
}

#[derive(Default)]
pub struct Keyboard {
    held: KeySet,
}

impl Keyboard {
    pub fn update(&mut self, now: &KeySet) -> Vec<KeyChange> {
        let released = self.held.iter().filter(|&u| !now.contains(u)).map(|u| (u, false));
        let pressed = now.iter().filter(|&u| !self.held.contains(u)).map(|u| (u, true));
        let changes = released
            .chain(pressed)
            .filter_map(|(usage, pressed)| evdev_code(usage).map(|code| KeyChange { code, pressed }))
            .collect();
        self.held = *now;
        changes
    }

    pub fn release_all(&mut self) -> Vec<KeyChange> {
        self.update(&KeySet::default())
    }
}

const NONE: u16 = 0;

const USAGE_TO_EVDEV: [u16; 0x74] = [
    NONE, NONE, NONE, NONE, 30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17,
    45, 21, 44, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 28, 1, 14, 15, 57, 12, 13, 26, 27, 43, 43, 39, 40, 41, 51, 52, 53, 58,
    59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88, 99, 70, 119, 110, 102, 104, 111, 107, 109, 106, 105, 108, 103, 69,
    98, 55, 74, 78, 96, 79, 80, 81, 75, 76, 77, 71, 72, 73, 82, 83, 86, 127, 116, 117, 183, 184, 185, 186, 187, 188,
    189, 190, 191, 192, 193, 194,
];

const MODIFIERS_TO_EVDEV: [u16; 8] = [29, 42, 56, 125, 97, 54, 100, 126];

pub fn evdev_code(usage: u16) -> Option<u16> {
    let code = match usage {
        0x7f => 113,
        0x80 => 115,
        0x81 => 114,
        0xe0..=0xe7 => MODIFIERS_TO_EVDEV[usize::from(usage - 0xe0)],
        _ => USAGE_TO_EVDEV.get(usize::from(usage)).copied().unwrap_or(NONE),
    };
    (code != NONE).then_some(code)
}
