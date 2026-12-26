use super::eeprom::{Eeprom, MOST_POWER, PDADC_GAINS, RATES_PER_MODE};
use super::tables::{COMMON, GAIN_HIGH, GAIN_HIGH_XE, GAIN_NORMAL, GAIN_NORMAL_XE, MODE, Setting};
use crate::board::{Board, Fault};

const PHY_BASE: usize = 0x9800;
const PHY_TURBO: usize = 0x9804;
const PHY_TEST: usize = 0x9808;
const PHY_TIMING3: usize = 0x9814;
const PHY_ACTIVE: usize = 0x981c;
const PHY_RF_CONTROL2: usize = 0x9824;
const PHY_RF_CONTROL3: usize = 0x9828;
const PHY_CONVERTER: usize = 0x982c;
const PHY_CONVERTER_SERIAL: usize = 0x9830;
const PHY_RF_CONTROL4: usize = 0x9834;
const PHY_SETTLING: usize = 0x9844;
const PHY_RECEIVE_GAIN: usize = 0x9848;
const PHY_DESIRED_SIZE: usize = 0x9850;
const PHY_AGC: usize = 0x9860;
const PHY_BUSY: usize = 0x9864;
const PHY_SYNTHESIZER: usize = 0x9874;
const PHY_RECEIVE_DELAY: usize = 0x9914;
const PHY_BALANCE: usize = 0x9920;
const PHY_CHAIN_SWITCH: usize = 0x9960;
const PHY_COMMON_SWITCH: usize = 0x9964;
const PHY_BUS_REQUEST: usize = 0x997c;
const PHY_RECEIVE_CHAINS: usize = 0x99a4;
const PHY_DIVERSITY: usize = 0x99ac;
const PHY_EXTENSION_BUSY: usize = 0x99b8;
const PHY_SHORT_GUARD: usize = 0x99d0;
const PHY_BUS_GRANT: usize = 0x9c20;
const PHY_MODE: usize = 0xa200;
const PHY_CCK_CONTROL: usize = 0xa204;
const PHY_CCK_DETECT: usize = 0xa208;
const PHY_GAIN: usize = 0xa20c;
const PHY_DETECTOR_GAINS: usize = 0xa258;
const PHY_DETECTOR_EDGES: usize = 0xa26c;
const PHY_POWER_CONTROL7: usize = 0xa274;
const PHY_DETECTOR_VALUES: usize = 0xa280;
const PHY_GAIN_TABLE: usize = 0xa300;
const PHY_LEAK_CONTROL: usize = 0xa358;
const PHY_LEAK_TABLE: usize = 0xa35c;
const PHY_CALIBRATION_CHAINS: usize = 0xa39c;
const PHY_CHAIN_STEP: usize = 0x1000;

const POWER_OFDM_LOW: usize = 0x9934;
const POWER_OFDM_HIGH: usize = 0x9938;
const POWER_LIMIT: usize = 0x993c;
const POWER_CCK_LOW: usize = 0xa234;
const POWER_CCK_HIGH: usize = 0xa238;
const POWER_HT_LOW: usize = 0xa38c;
const POWER_HT_HIGH: usize = 0xa390;

const SCALE_BLOCKS: [(usize, u32); 6] = [
    (0xa278, 0x0210_8421),
    (0xa394, 0x0210_8421),
    (0xa3dc, 0x0210_8421),
    (0xa27c, 0x0000_8021),
    (0xa398, 0x0000_0021),
    (0xa3e0, 0x0000_0021),
];

const ANALOG_FIRST: u16 = 0x7800;
const ANALOG_END: u16 = 0x78a0;
const ANALOG_PAUSE: u32 = 100;
const ANALOG_RF1: usize = 0x7820;
const ANALOG_RF2: usize = 0x7824;
const ANALOG_RF3: usize = 0x7828;
const ANALOG_RF4: usize = 0x782c;
const ANALOG_RF5: usize = 0x7830;
const ANALOG_RF6: usize = 0x7834;
const ANALOG_RF7: usize = 0x7838;
const ANALOG_RF8: usize = 0x783c;
const ANALOG_RF9: usize = 0x7840;
const ANALOG_BASEBAND: usize = 0x7854;
const ANALOG_TOP2: usize = 0x7868;
const ANALOG_TOP3: usize = 0x786c;

const MODE_DYNAMIC: u32 = 4;
const TURBO_HT: u32 = 0x40 | 0x80 | 0x100 | 0x200;
const TURBO_DYNAMIC_WIDTH: u32 = 0x4;
const TURBO_FIFO: u32 = 0x800;
const AGC_CALIBRATE: u32 = 1;
const AGC_NOISE: u32 = 1 << 1;
const AGC_NOISE_ENABLE: u32 = 1 << 15;
const AGC_FILTER: u32 = 1 << 16;
const AGC_NOISE_HOLD: u32 = 1 << 17;
const CONVERTER_OFF: u32 = 1 << 15;
const LEAK_PARALLEL: u32 = 1;
const LEAK_ENABLE: u32 = 1 << 1;
const LEAK_REDO: u32 = 1;
const DETECTOR_CALIBRATE: u32 = 1 << 22;
const LEAK_CURRENT: u32 = 0x700;
const LEAK_CURRENT_NORMAL: u32 = 0x400;
const LEAK_CURRENT_XE: u32 = 0x500;
const JAPAN_SPREADING: u32 = 0x10;
const LAST_CHANNEL: u8 = 14;
const LAST_CHANNEL_FREQUENCY: u16 = 2484;
const NOISE_NOMINAL: i32 = -118;
const NOISE_CEILING: i32 = -50;
const NOISE_MASK: u32 = 0x1ff;
const LEGAL_POWER: u8 = 30;
const POWER_TABLE_OFFSET: u8 = 10;
const COEFFICIENT_SCALE: u32 = 24;
const CLOCK_SCALED: u32 = 0x6400_0000;

const SETTLE_POLLS: u32 = 1000;
const SETTLE_INTERVAL: u32 = 100;
const ACTIVATE_DELAY: u32 = 100;
const NOISE_POLLS: u32 = 250;

#[derive(Clone, Copy)]
struct Field {
    at: usize,
    mask: u32,
}

const fn field(at: usize, mask: u32) -> Field {
    Field { at, mask }
}

impl Field {
    fn put(self, board: &impl Board, value: u32) {
        let placed = value << self.mask.trailing_zeros() & self.mask;
        board.change32(self.at, self.mask, placed);
    }

    fn get(self, board: &impl Board) -> u32 {
        (board.read32(self.at) & self.mask) >> self.mask.trailing_zeros()
    }
}

const OUTPUT_FIELDS: [Field; 5] = [
    field(ANALOG_RF3, 0x00e0_0000),
    field(ANALOG_RF3, 0x001c_0000),
    field(ANALOG_RF3, 0x0003_8000),
    field(ANALOG_RF3, 0x0000_7000),
    field(ANALOG_RF3, 0x0000_0e00),
];
const FIRST_FIELDS: [Field; 5] = [
    field(ANALOG_RF3, 0x0000_01c0),
    field(ANALOG_RF3, 0x0000_0038),
    field(ANALOG_RF3, 0x0000_0007),
    field(ANALOG_RF4, 0xe000_0000),
    field(ANALOG_RF4, 0x1c00_0000),
];
const SECOND_FIELDS: [Field; 5] = [
    field(ANALOG_RF4, 0x0380_0000),
    field(ANALOG_RF4, 0x0070_0000),
    field(ANALOG_RF4, 0x000e_0000),
    field(ANALOG_RF4, 0x0001_c000),
    field(ANALOG_RF4, 0x0000_3800),
];
const AMPLIFIER_OFFSET: Field = field(ANALOG_RF6, 0x03f0_0000);
const AMPLIFIER_COMPENSATION: Field = field(ANALOG_RF6, 0x0000_7800);
const AMPLIFIER_LOW_BIT: Field = field(ANALOG_RF3, 0x0200_0000);
const AMPLIFIER_ANSWER: Field = field(ANALOG_RF9, 1);
const AMPLIFIER_PREPARED: [(Field, u32); 12] = [
    (field(ANALOG_TOP3, 0x0080_0000), 1),
    (field(ANALOG_BASEBAND, 0x0000_0020), 1),
    (field(ANALOG_BASEBAND, 0x0000_0080), 1),
    (field(ANALOG_BASEBAND, 0x0000_0100), 1),
    (field(ANALOG_RF2, 0x0000_1000), 0),
    (field(ANALOG_RF7, 0x0000_0002), 0),
    (field(ANALOG_RF1, 0x0000_0800), 0),
    (field(ANALOG_RF1, 0x0200_0000), 0),
    (field(ANALOG_RF1, 0x0100_0000), 0),
    (field(ANALOG_RF1, 0x0080_0000), 0),
    (field(ANALOG_RF8, 0x0001_c000), 7),
    (field(ANALOG_RF7, 0xe000_0000), 0),
];
const AMPLIFIER_SAVED: [usize; 7] = [
    ANALOG_TOP3,
    ANALOG_BASEBAND,
    ANALOG_RF1,
    ANALOG_RF2,
    ANALOG_TOP2,
    ANALOG_RF8,
    ANALOG_RF7,
];
const AMPLIFIER_TOP2: u32 = 0xca03_58a0;
const AMPLIFIER_OFFSET_SHIFT: u32 = 20;
const AMPLIFIER_OFFSET_BITS: u32 = 6;
const AMPLIFIER_COMPENSATION_FULL: u32 = 0xf;
const AMPLIFIER_POWER: u32 = 1;
const TEST_AMPLIFIER: u32 = 1 << 27;

pub fn frequency(channel: u8) -> u16 {
    match channel {
        LAST_CHANNEL => LAST_CHANNEL_FREQUENCY,
        _ => 2407 + 5 * u16::from(channel),
    }
}

fn write_table(board: &impl Board, table: &[Setting]) {
    for &(register, value) in table {
        board.write32(register.into(), value);
        if (ANALOG_FIRST..ANALOG_END).contains(&register) {
            board.pause(ANALOG_PAUSE);
        }
    }
}

pub struct Tuning<'a> {
    pub eeprom: &'a Eeprom,
    pub is_xe: bool,
}

pub fn silence(board: &impl Board) {
    board.write32(PHY_ACTIVE, 0);
}

pub fn load(board: &impl Board, tuning: &Tuning) {
    board.write32(PHY_BASE, 7);
    board.write32(PHY_CONVERTER_SERIAL, 0);
    write_table(board, &MODE);
    let gain = match (tuning.eeprom.is_high_power(), tuning.is_xe) {
        (true, true) => &GAIN_HIGH_XE,
        (true, false) => &GAIN_HIGH,
        (false, true) => &GAIN_NORMAL_XE,
        (false, false) => &GAIN_NORMAL,
    };
    write_table(board, gain);
    write_table(board, &COMMON);
}

pub fn prepare(board: &impl Board, tuning: &Tuning, channel: u8) {
    set_width(board);
    board.write32(PHY_RECEIVE_CHAINS, 1);
    board.write32(PHY_CALIBRATION_CHAINS, 1);
    set_power(board, tuning.eeprom, channel);
    board.write32(PHY_MODE, MODE_DYNAMIC);
    set_slope(board, channel);
    set_board(board, tuning.eeprom);
}

fn set_width(board: &impl Board) {
    let fifo = board.read32(PHY_TURBO) & TURBO_FIFO;
    board.write32(PHY_TURBO, TURBO_HT | fifo);
}

fn set_power(board: &impl Board, eeprom: &Eeprom, channel: u8) {
    let frequency = frequency(channel);
    let overlap = (board.read32(PHY_DETECTOR_EDGES) & 0xf) as u8;
    let detector = eeprom.detector(frequency, overlap);
    field(PHY_DETECTOR_GAINS, 0x0000_c000).put(board, detector.gains);
    field(PHY_DETECTOR_GAINS, 0x0003_0000).put(board, detector.first_gain);
    field(PHY_DETECTOR_GAINS, 0x000c_0000).put(board, detector.second_gain);
    field(PHY_DETECTOR_GAINS, 0x0030_0000).put(board, 0);
    let edges = (0..PDADC_GAINS).fold(u32::from(detector.overlap & 0xf), |word, i| {
        word | u32::from(detector.boundaries[i] & MOST_POWER) << (4 + 6 * i)
    });
    board.write32(PHY_DETECTOR_EDGES, edges);
    for (i, values) in detector.values.as_chunks::<4>().0.iter().enumerate() {
        board.write32(PHY_DETECTOR_VALUES + 4 * i, u32::from_le_bytes(*values));
    }
    let allowed = |power: u8| (power.min(LEGAL_POWER) + POWER_TABLE_OFFSET).min(MOST_POWER);
    let [slow, fast36, fast48, fast54]: [u8; RATES_PER_MODE] = eeprom.ofdm_power(frequency).map(allowed);
    let [cck1, cck2, cck5, cck11]: [u8; RATES_PER_MODE] = eeprom.cck_power(frequency).map(allowed);
    let powers = [
        (POWER_OFDM_LOW, [slow; 4]),
        (POWER_OFDM_HIGH, [slow, fast36, fast48, fast54]),
        (POWER_CCK_LOW, [cck1, slow, cck2, cck2]),
        (POWER_CCK_HIGH, [cck5, cck5, cck11, cck11]),
        (POWER_HT_LOW, [fast54; 4]),
        (POWER_HT_HIGH, [fast54; 4]),
    ];
    for (register, levels) in powers {
        board.write32(register, u32::from_le_bytes(levels));
    }
    board.write32(POWER_LIMIT, MOST_POWER.into());
}

fn slope(coefficient: u32) -> (u32, u32) {
    let exponent = 14 + COEFFICIENT_SCALE - coefficient.max(2).ilog2();
    let rounded = coefficient + (1 << (COEFFICIENT_SCALE - exponent - 1));
    (rounded >> (COEFFICIENT_SCALE - exponent), exponent - 16)
}

fn set_slope(board: &impl Board, channel: u8) {
    let coefficient = CLOCK_SCALED / u32::from(frequency(channel));
    let (mantissa, exponent) = slope(coefficient);
    field(PHY_TIMING3, 0xfffe_0000).put(board, mantissa);
    field(PHY_TIMING3, 0x0001_e000).put(board, exponent);
    let (mantissa, exponent) = slope(9 * coefficient / 10);
    field(PHY_SHORT_GUARD, 0x0007_fff0).put(board, mantissa);
    field(PHY_SHORT_GUARD, 0x0000_000f).put(board, exponent);
}

fn set_gain(board: &impl Board, eeprom: &Eeprom) {
    let (in_phase, quadrature) = eeprom.balance();
    field(PHY_BALANCE, 0x7e0).put(board, in_phase.into());
    field(PHY_BALANCE, 0x01f).put(board, quadrature.into());
    let has_steps = eeprom.revision() >= 3;
    let attenuation = if has_steps { eeprom.attenuation() } else { 23 };
    let ((first, first_margin), (second, second_margin)) = (eeprom.first_step(), eeprom.second_step());
    for chain in [0, PHY_CHAIN_STEP] {
        if has_steps {
            field(PHY_GAIN + chain, 0x0001_f000).put(board, first_margin.into());
            field(PHY_GAIN + chain, 0x0000_003f).put(board, first.into());
            field(PHY_GAIN + chain, 0x003e_0000).put(board, second_margin.into());
            field(PHY_GAIN + chain, 0x0000_0fc0).put(board, second.into());
        }
        field(PHY_RECEIVE_GAIN + chain, 0x0000_3f80).put(board, attenuation.into());
        field(PHY_RECEIVE_GAIN + chain, 0x001f_c000).put(board, eeprom.margin().into());
    }
}

fn set_board(board: &impl Board, eeprom: &Eeprom) {
    board.write32(PHY_COMMON_SWITCH, eeprom.common_switch());
    board.write32(PHY_CHAIN_SWITCH, eeprom.chain_switch());
    set_gain(board, eeprom);
    if let Some(diversity) = eeprom.diversity() {
        let (control, antennas) = (u32::from(diversity.control), u32::from(diversity.antennas));
        field(PHY_DIVERSITY, 0x0100_0000).put(board, control);
        field(PHY_DIVERSITY, 0x0600_0000).put(board, antennas);
        field(PHY_DIVERSITY, 0x1800_0000).put(board, antennas >> 2);
        field(PHY_DIVERSITY, 0x2000_0000).put(board, control >> 1);
        field(PHY_DIVERSITY, 0x4000_0000).put(board, control >> 2);
        field(PHY_CCK_DETECT, 0x2000).put(board, control >> 3);
    }
    let drive = eeprom.drive();
    let groups = [
        (&OUTPUT_FIELDS, drive.output),
        (&FIRST_FIELDS, drive.first),
        (&SECOND_FIELDS, drive.second),
    ];
    for (fields, values) in groups {
        for (target, value) in fields.iter().zip(values) {
            target.put(board, value.into());
            board.pause(ANALOG_PAUSE);
        }
    }
    field(PHY_SETTLING, 0x3f80).put(board, eeprom.switch_settling().into());
    field(PHY_DESIRED_SIZE, 0xff).put(board, eeprom.converter_size().into());
    let (off, on) = (eeprom.end_to_amplifier_off(), eeprom.frame_to_amplifier_on());
    board.write32(PHY_RF_CONTROL4, u32::from_le_bytes([on, on, off, off]));
    field(PHY_RF_CONTROL3, 0x00ff_0000).put(board, eeprom.end_to_receive_on().into());
    field(PHY_BUSY, 0x000f_f000).put(board, eeprom.busy_threshold().into());
    field(PHY_EXTENSION_BUSY, 0xff).put(board, eeprom.busy_threshold().into());
    if eeprom.revision() >= 2 {
        field(PHY_RF_CONTROL2, 0x00ff).put(board, eeprom.frame_to_data().into());
        field(PHY_RF_CONTROL2, 0xff00).put(board, eeprom.frame_to_power().into());
    }
    let scale = u32::from(eeprom.desired_scale());
    if eeprom.has_plain_gain() && scale != 0 {
        for (register, places) in SCALE_BLOCKS {
            board.change32(register, places * 0x1f, places * scale);
        }
    }
}

pub fn set_channel(board: &impl Board, channel: u8) {
    let frequency = u32::from(frequency(channel));
    let spreading = if channel == LAST_CHANNEL { JAPAN_SPREADING } else { 0 };
    board.change32(PHY_CCK_CONTROL, JAPAN_SPREADING, spreading);
    let kept = board.read32(PHY_SYNTHESIZER) & 0xc000_0000;
    let selection = (frequency << 16) / 15;
    board.write32(PHY_SYNTHESIZER, kept | 1 << 29 | 1 << 28 | selection);
}

fn settle_synthesizer(board: &impl Board) {
    let delay = board.read32(PHY_RECEIVE_DELAY) & 0x3fff;
    board.pause(delay / 10 + ACTIVATE_DELAY);
}

pub fn activate(board: &impl Board, tuning: &Tuning) -> Result<(), Fault> {
    board.write32(PHY_ACTIVE, 1);
    settle_synthesizer(board);
    calibrate_leak(board, tuning.is_xe)?;
    if !tuning.eeprom.is_high_power() {
        calibrate_amplifier(board);
    }
    calibrate_noise(board);
    Ok(())
}

pub fn retune(board: &impl Board, eeprom: &Eeprom, channel: u8) -> Result<(), Fault> {
    board.write32(PHY_BUS_REQUEST, 1);
    let is_granted = board.settles(SETTLE_POLLS, SETTLE_INTERVAL, |b| b.read32(PHY_BUS_GRANT) & 1 != 0);
    if !is_granted {
        return Err(Fault::Unresponsive);
    }
    set_width(board);
    set_channel(board, channel);
    set_power(board, eeprom, channel);
    set_slope(board, channel);
    settle_synthesizer(board);
    board.write32(PHY_BUS_REQUEST, 0);
    calibrate_noise(board);
    Ok(())
}

fn calibrate(board: &impl Board) -> Result<(), Fault> {
    board.change32(PHY_AGC, 0, AGC_CALIBRATE);
    match board.settles(SETTLE_POLLS, SETTLE_INTERVAL, |b| {
        b.read32(PHY_AGC) & AGC_CALIBRATE == 0
    }) {
        true => Ok(()),
        false => Err(Fault::Unresponsive),
    }
}

fn calibrate_once(board: &impl Board) -> Result<(), Fault> {
    board.change32(PHY_LEAK_CONTROL, 0, LEAK_ENABLE | LEAK_PARALLEL);
    board.change32(PHY_TURBO, 0, TURBO_DYNAMIC_WIDTH);
    board.change32(PHY_AGC, AGC_FILTER, 0);
    board.change32(PHY_DETECTOR_GAINS, DETECTOR_CALIBRATE, 0);
    calibrate(board)?;
    board.change32(PHY_TURBO, TURBO_DYNAMIC_WIDTH, 0);
    board.change32(PHY_LEAK_CONTROL, LEAK_ENABLE | LEAK_PARALLEL, 0);
    board.change32(PHY_CONVERTER, CONVERTER_OFF, 0);
    board.change32(PHY_AGC, 0, AGC_FILTER);
    board.change32(PHY_DETECTOR_GAINS, 0, DETECTOR_CALIBRATE);
    calibrate(board)?;
    board.change32(PHY_CONVERTER, 0, CONVERTER_OFF);
    board.change32(PHY_LEAK_CONTROL, LEAK_ENABLE, 0);
    board.change32(PHY_AGC, AGC_FILTER, 0);
    Ok(())
}

fn calibrate_leak(board: &impl Board, is_xe: bool) -> Result<(), Fault> {
    calibrate_once(board)?;
    let last_gain = field(PHY_POWER_CONTROL7, 0x0007_e000).get(board) as usize;
    let used = (0..=last_gain).fold(0u32, |used, i| {
        used | 1 << field(PHY_GAIN_TABLE + 4 * i, 0x1e).get(board)
    });
    let missing: u32 = (0..used.count_ones() as usize)
        .map(|i| {
            let found = board.read32(PHY_LEAK_TABLE + 4 * i);
            u32::from(found & 0x07ff_0000 == 0) + u32::from((found & 0xffd0) >> 5 == 0)
        })
        .sum();
    if missing <= LEAK_REDO {
        return Ok(());
    }
    let before = board.read32(ANALOG_RF5);
    let current = if is_xe { LEAK_CURRENT_XE } else { LEAK_CURRENT_NORMAL };
    board.write32(ANALOG_RF5, before & !LEAK_CURRENT | current);
    let again = calibrate_once(board);
    board.write32(ANALOG_RF5, before);
    again
}

fn calibrate_amplifier(board: &impl Board) {
    let saved = AMPLIFIER_SAVED.map(|register| board.read32(register));
    board.change32(ANALOG_RF6, AMPLIFIER_POWER, 0);
    board.change32(PHY_TEST, 0, TEST_AMPLIFIER);
    for (target, value) in AMPLIFIER_PREPARED {
        target.put(board, value);
    }
    let compensation = AMPLIFIER_COMPENSATION.get(board);
    AMPLIFIER_COMPENSATION.put(board, AMPLIFIER_COMPENSATION_FULL);
    board.write32(ANALOG_TOP2, AMPLIFIER_TOP2);
    board.pause(30);
    AMPLIFIER_OFFSET.put(board, 0);
    AMPLIFIER_LOW_BIT.put(board, 0);
    for bit in (0..AMPLIFIER_OFFSET_BITS).rev() {
        let place = 1 << (AMPLIFIER_OFFSET_SHIFT + bit);
        board.change32(ANALOG_RF6, 0, place);
        board.pause(1);
        let answer = AMPLIFIER_ANSWER.get(board);
        board.change32(ANALOG_RF6, place, answer * place);
    }
    AMPLIFIER_LOW_BIT.put(board, 1);
    board.pause(1);
    AMPLIFIER_LOW_BIT.put(board, AMPLIFIER_ANSWER.get(board));
    board.change32(ANALOG_RF6, 0, AMPLIFIER_POWER);
    board.change32(PHY_TEST, TEST_AMPLIFIER, 0);
    for (register, value) in AMPLIFIER_SAVED.into_iter().zip(saved) {
        board.write32(register, value);
    }
    AMPLIFIER_COMPENSATION.put(board, compensation);
}

fn put_noise(board: &impl Board, level: i32) {
    board.change32(PHY_BUSY, NOISE_MASK, (level << 1) as u32 & NOISE_MASK);
}

fn calibrate_noise(board: &impl Board) {
    put_noise(board, NOISE_NOMINAL);
    board.change32(PHY_AGC, AGC_NOISE | AGC_NOISE_ENABLE | AGC_NOISE_HOLD, 0);
    board.change32(PHY_AGC, 0, AGC_NOISE);
    if board.settles(NOISE_POLLS, SETTLE_INTERVAL, |b| b.read32(PHY_AGC) & AGC_NOISE == 0) {
        put_noise(board, NOISE_CEILING);
    }
    board.change32(PHY_AGC, AGC_NOISE_HOLD, AGC_NOISE_ENABLE | AGC_NOISE);
}
