pub const KEY_BYTES: usize = 32;
pub const TAG_BYTES: usize = 16;

const WORDS: usize = 16;
const LANES: usize = 4;
const BLOCK_BYTES: usize = WORDS * 4;
const DOUBLE_ROUNDS: usize = 10;
const CONSTANTS: [u32; 4] = [0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574];
const LIMB_BITS: u32 = 26;
const LIMB: u32 = (1 << LIMB_BITS) - 1;

type Nonce = [u32; 3];
type Lanes = [u32; LANES];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Forged;

pub struct Key([u32; KEY_BYTES / 4]);

fn words<const N: usize>(bytes: &[u8]) -> [u32; N] {
    core::array::from_fn(|i| bytes[i * 4..].first_chunk().copied().map_or(0, u32::from_le_bytes))
}

fn add(a: &mut Lanes, b: Lanes) {
    a.iter_mut().zip(b).for_each(|(a, b)| *a = a.wrapping_add(b));
}

fn mix(a: &mut Lanes, b: Lanes, turn: u32) {
    a.iter_mut().zip(b).for_each(|(a, b)| *a = (*a ^ b).rotate_left(turn));
}

fn quarter(s: &mut [Lanes; WORDS], [a, b, c, d]: [usize; 4]) {
    for (left, right) in [(16, 12), (8, 7)] {
        let by = s[b];
        add(&mut s[a], by);
        let by = s[a];
        mix(&mut s[d], by, left);
        let by = s[d];
        add(&mut s[c], by);
        let by = s[c];
        mix(&mut s[b], by, right);
    }
}

fn blocks(key: &Key, counter: u32, nonce: Nonce) -> [[u8; BLOCK_BYTES]; LANES] {
    let mut start = [[0; LANES]; WORDS];
    let single = CONSTANTS.into_iter().chain(key.0).chain([counter]).chain(nonce);
    start
        .iter_mut()
        .zip(single)
        .for_each(|(lanes, word)| *lanes = [word; LANES]);
    start[12] = core::array::from_fn(|lane| counter.wrapping_add(lane as u32));
    let mut state = start;
    for _ in 0..DOUBLE_ROUNDS {
        (0..4).for_each(|i| quarter(&mut state, [i, i + 4, i + 8, i + 12]));
        (0..4).for_each(|i| quarter(&mut state, [i, 4 + (i + 1) % 4, 8 + (i + 2) % 4, 12 + (i + 3) % 4]));
    }
    state.iter_mut().zip(start).for_each(|(lanes, first)| add(lanes, first));
    core::array::from_fn(|lane| {
        let mut out = [0; BLOCK_BYTES];
        out.as_chunks_mut()
            .0
            .iter_mut()
            .zip(&state)
            .for_each(|(bytes, lanes)| *bytes = lanes[lane].to_le_bytes());
        out
    })
}

fn apply(key: &Key, nonce: Nonce, data: &mut [u8]) {
    for (group, part) in data.chunks_mut(LANES * BLOCK_BYTES).enumerate() {
        let stream = blocks(key, 1 + (group * LANES) as u32, nonce);
        part.iter_mut()
            .zip(stream.as_flattened())
            .for_each(|(byte, mask)| *byte ^= mask);
    }
}

struct Authenticator {
    r: [u32; 5],
    pad: [u32; 4],
    sum: [u32; 5],
}

impl Authenticator {
    fn new(key: &[u8]) -> Self {
        let r: [u32; 4] = words(key);
        Self {
            r: [
                r[0] & 0x03ff_ffff,
                (r[0] >> 26 | r[1] << 6) & 0x03ff_ff03,
                (r[1] >> 20 | r[2] << 12) & 0x03ff_c0ff,
                (r[2] >> 14 | r[3] << 18) & 0x03f0_3fff,
                r[3] >> 8 & 0x000f_ffff,
            ],
            pad: words(&key[16..]),
            sum: [0; 5],
        }
    }

    fn block(&mut self, block: &[u8; TAG_BYTES]) {
        let m: [u32; 4] = words(block);
        self.sum[0] += m[0] & LIMB;
        self.sum[1] += (m[0] >> 26 | m[1] << 6) & LIMB;
        self.sum[2] += (m[1] >> 20 | m[2] << 12) & LIMB;
        self.sum[3] += (m[2] >> 14 | m[3] << 18) & LIMB;
        self.sum[4] += m[3] >> 8 | 1 << 24;
        let (h, r) = (self.sum.map(u64::from), self.r.map(u64::from));
        let product: [u64; 5] = core::array::from_fn(|limb| {
            (0..5)
                .map(|i| match i <= limb {
                    true => h[i] * r[limb - i],
                    false => h[i] * r[5 + limb - i] * 5,
                })
                .sum()
        });
        let mut carry = 0;
        for (sum, part) in self.sum.iter_mut().zip(product) {
            let whole = part + carry;
            *sum = whole as u32 & LIMB;
            carry = whole >> LIMB_BITS;
        }
        let first = u64::from(self.sum[0]) + carry * 5;
        self.sum[0] = first as u32 & LIMB;
        self.sum[1] += (first >> LIMB_BITS) as u32;
    }

    fn padded(&mut self, data: &[u8]) {
        let (whole, rest) = data.as_chunks();
        whole.iter().for_each(|block| self.block(block));
        if !rest.is_empty() {
            let mut last = [0; TAG_BYTES];
            last[..rest.len()].copy_from_slice(rest);
            self.block(&last);
        }
    }

    fn finish(mut self) -> [u8; TAG_BYTES] {
        for _ in 0..2 {
            let mut carry = 0;
            for limb in &mut self.sum {
                *limb += carry;
                carry = *limb >> LIMB_BITS;
                *limb &= LIMB;
            }
            self.sum[0] += carry * 5;
        }
        let mut reduced = self.sum;
        let mut carry = 5;
        for limb in &mut reduced {
            *limb += carry;
            carry = *limb >> LIMB_BITS;
            *limb &= LIMB;
        }
        let keep = carry.wrapping_sub(1);
        let h: [u32; 5] = core::array::from_fn(|i| self.sum[i] & keep | reduced[i] & !keep);
        let joined = [
            h[0] | h[1] << 26,
            h[1] >> 6 | h[2] << 20,
            h[2] >> 12 | h[3] << 14,
            h[3] >> 18 | h[4] << 8,
        ];
        let mut tag = [0; TAG_BYTES];
        let mut carry = 0;
        for ((bytes, word), pad) in tag.as_chunks_mut::<4>().0.iter_mut().zip(joined).zip(self.pad) {
            let whole = u64::from(word) + u64::from(pad) + carry;
            *bytes = (whole as u32).to_le_bytes();
            carry = whole >> 32;
        }
        tag
    }
}

impl Key {
    pub fn new(bytes: &[u8; KEY_BYTES]) -> Self {
        Self(words(bytes))
    }

    fn tag(&self, nonce: Nonce, context: &[u8], sealed: &[u8]) -> [u8; TAG_BYTES] {
        let mut check = Authenticator::new(&blocks(self, 0, nonce)[0]);
        check.padded(context);
        check.padded(sealed);
        let mut lengths = [0; TAG_BYTES];
        lengths[..8].copy_from_slice(&(context.len() as u64).to_le_bytes());
        lengths[8..].copy_from_slice(&(sealed.len() as u64).to_le_bytes());
        check.block(&lengths);
        check.finish()
    }

    pub fn seal(&self, nonce: Nonce, context: &[u8], data: &mut [u8]) -> [u8; TAG_BYTES] {
        apply(self, nonce, data);
        self.tag(nonce, context, data)
    }

    pub fn open(&self, nonce: Nonce, context: &[u8], data: &mut [u8], tag: &[u8; TAG_BYTES]) -> Result<(), Forged> {
        let expected = self.tag(nonce, context, data);
        let difference = expected.iter().zip(tag).fold(0, |all, (a, b)| all | a ^ b);
        if difference != 0 {
            return Err(Forged);
        }
        apply(self, nonce, data);
        Ok(())
    }
}
