pub const BLOCK: usize = 16;
pub const KEY_BYTES: usize = 16;
const ROUNDS: usize = 10;
const PLANES: usize = 8;
const LANES: usize = 2;
const ROW_0: u32 = 0x1111_1111;
const LOW_THREE_ROWS: u32 = 0x7777_7777;
const FIRST_ROUND_CONSTANT: u8 = 1;
const FIELD_REDUCTION: u8 = 0x1b;

pub type Block = [u8; BLOCK];
type State = [u32; PLANES];

fn pack(blocks: &[Block; LANES]) -> State {
    core::array::from_fn(|plane| {
        let bytes = blocks.iter().flatten().enumerate();
        bytes.fold(0, |bits, (i, byte)| bits | u32::from(byte >> plane & 1) << i)
    })
}

fn unpack(state: &State) -> [Block; LANES] {
    core::array::from_fn(|lane| {
        core::array::from_fn(|i| {
            let at = lane * BLOCK + i;
            let planes = state.iter().enumerate();
            planes.fold(0, |byte, (plane, bits)| byte | ((bits >> at & 1) as u8) << plane)
        })
    })
}

fn substitute(q: &mut State) {
    let [x7, x6, x5, x4, x3, x2, x1, x0] = *q;
    let y14 = x3 ^ x5;
    let y13 = x0 ^ x6;
    let y9 = x0 ^ x3;
    let y8 = x0 ^ x5;
    let t0 = x1 ^ x2;
    let y1 = t0 ^ x7;
    let y4 = y1 ^ x3;
    let y12 = y13 ^ y14;
    let y2 = y1 ^ x0;
    let y5 = y1 ^ x6;
    let y3 = y5 ^ y8;
    let t1 = x4 ^ y12;
    let y15 = t1 ^ x5;
    let y20 = t1 ^ x1;
    let y6 = y15 ^ x7;
    let y10 = y15 ^ t0;
    let y11 = y20 ^ y9;
    let y7 = x7 ^ y11;
    let y17 = y10 ^ y11;
    let y19 = y10 ^ y8;
    let y16 = t0 ^ y11;
    let y21 = y13 ^ y16;
    let y18 = x0 ^ y16;

    let t2 = y12 & y15;
    let t4 = (y3 & y6) ^ t2;
    let t6 = (y4 & x7) ^ t2;
    let t7 = y13 & y16;
    let t9 = (y5 & y1) ^ t7;
    let t11 = (y2 & y7) ^ t7;
    let t12 = y9 & y11;
    let t14 = (y14 & y17) ^ t12;
    let t16 = (y8 & y10) ^ t12;
    let t21 = t4 ^ t14 ^ y20;
    let t22 = t6 ^ t16 ^ y19;
    let t23 = t9 ^ t14 ^ y21;
    let t24 = t11 ^ t16 ^ y18;

    let t25 = t21 ^ t22;
    let t26 = t21 & t23;
    let t27 = t24 ^ t26;
    let t29 = (t25 & t27) ^ t22;
    let t30 = t23 ^ t24;
    let t31 = t22 ^ t26;
    let t33 = (t31 & t30) ^ t24;
    let t34 = t23 ^ t33;
    let t35 = t27 ^ t33;
    let t36 = t24 & t35;
    let t37 = t36 ^ t34;
    let t38 = t27 ^ t36;
    let t40 = t25 ^ (t29 & t38);

    let t41 = t40 ^ t37;
    let t42 = t29 ^ t33;
    let t43 = t29 ^ t40;
    let t44 = t33 ^ t37;
    let t45 = t42 ^ t41;
    let z0 = t44 & y15;
    let z1 = t37 & y6;
    let z2 = t33 & x7;
    let z3 = t43 & y16;
    let z4 = t40 & y1;
    let z5 = t29 & y7;
    let z6 = t42 & y11;
    let z7 = t45 & y17;
    let z8 = t41 & y10;
    let z9 = t44 & y12;
    let z10 = t37 & y3;
    let z11 = t33 & y4;
    let z12 = t43 & y13;
    let z13 = t40 & y5;
    let z14 = t29 & y2;
    let z15 = t42 & y9;
    let z16 = t45 & y14;
    let z17 = t41 & y8;

    let t46 = z15 ^ z16;
    let t47 = z10 ^ z11;
    let t48 = z5 ^ z13;
    let t49 = z9 ^ z10;
    let t50 = z2 ^ z12;
    let t51 = z2 ^ z5;
    let t52 = z7 ^ z8;
    let t53 = z0 ^ z3;
    let t54 = z6 ^ z7;
    let t55 = z16 ^ z17;
    let t56 = z12 ^ t48;
    let t57 = t50 ^ t53;
    let t58 = z4 ^ t46;
    let t59 = z3 ^ t54;
    let t60 = t46 ^ t57;
    let t61 = z14 ^ t57;
    let t62 = t52 ^ t58;
    let t63 = t49 ^ t58;
    let t64 = z4 ^ t59;
    let t65 = t61 ^ t62;
    let t66 = z1 ^ t63;
    let t67 = t64 ^ t65;
    let s3 = t53 ^ t66;
    *q = [
        t48 ^ !t60,
        t56 ^ !t62,
        t47 ^ t65,
        t51 ^ t66,
        s3,
        t55 ^ !t67,
        t64 ^ !s3,
        t59 ^ t63,
    ];
}

fn undo_affine(q: &mut State) {
    let old = *q;
    for (i, plane) in q.iter_mut().enumerate() {
        *plane = old[(i + 2) % PLANES] ^ old[(i + 5) % PLANES] ^ old[(i + 7) % PLANES];
    }
    q[0] = !q[0];
    q[2] = !q[2];
}

fn unsubstitute(q: &mut State) {
    undo_affine(q);
    substitute(q);
    undo_affine(q);
}

fn turn_blocks(bits: u32, right: u32) -> u32 {
    match right {
        0 => bits,
        _ => {
            let kept = (0xffff_u32 >> right) * 0x0001_0001;
            (bits >> right & kept) | (bits << (BLOCK as u32 - right) & !kept)
        }
    }
}

fn shift_rows(q: &mut State, columns: impl Fn(u32) -> u32) {
    for plane in q {
        *plane = (0..4).fold(0, |bits, row| {
            bits | turn_blocks(*plane & ROW_0 << row, 4 * columns(row))
        });
    }
}

const fn next_row(bits: u32) -> u32 {
    (bits >> 1 & LOW_THREE_ROWS) | (bits & ROW_0) << 3
}

fn mix_columns(q: &mut State) {
    let old = *q;
    let once = old.map(next_row);
    let sums: State = core::array::from_fn(|i| old[i] ^ once[i]);
    let far = sums.map(|bits| next_row(next_row(bits)));
    let carry = sums[PLANES - 1];
    for i in 0..PLANES {
        let doubled = if i == 0 { 0 } else { sums[i - 1] };
        let reduced = if FIELD_REDUCTION >> i & 1 == 1 { carry } else { 0 };
        q[i] = doubled ^ reduced ^ once[i] ^ far[i];
    }
}

fn add_key(q: &mut State, key: &State) {
    for (plane, key) in q.iter_mut().zip(key) {
        *plane ^= key;
    }
}

fn substitute_word(word: [u8; 4]) -> [u8; 4] {
    let mut blocks = [[0; BLOCK]; LANES];
    blocks[0][..4].copy_from_slice(&word);
    let mut state = pack(&blocks);
    substitute(&mut state);
    let [block, _] = unpack(&state);
    [block[0], block[1], block[2], block[3]]
}

#[derive(Clone)]
pub struct Aes {
    keys: [State; ROUNDS + 1],
}

impl Aes {
    pub fn new(key: &[u8; KEY_BYTES]) -> Self {
        let mut round = *key;
        let mut constant = FIRST_ROUND_CONSTANT;
        let keys = core::array::from_fn(|i| {
            if i > 0 {
                let mut carried = substitute_word([round[13], round[14], round[15], round[12]]);
                carried[0] ^= constant;
                constant = (constant << 1) ^ (FIELD_REDUCTION * (constant >> 7));
                for word in round.as_chunks_mut::<4>().0 {
                    for (byte, carried) in word.iter_mut().zip(&mut carried) {
                        *byte ^= *carried;
                        *carried = *byte;
                    }
                }
            }
            pack(&[round; LANES])
        });
        Self { keys }
    }

    pub fn encrypt_pair(&self, blocks: &mut [Block; LANES]) {
        let mut state = pack(blocks);
        add_key(&mut state, &self.keys[0]);
        for (round, key) in self.keys.iter().enumerate().skip(1) {
            substitute(&mut state);
            shift_rows(&mut state, |row| row);
            if round < ROUNDS {
                mix_columns(&mut state);
            }
            add_key(&mut state, key);
        }
        *blocks = unpack(&state);
    }

    pub fn encrypt(&self, block: &Block) -> Block {
        let mut pair = [*block; LANES];
        self.encrypt_pair(&mut pair);
        pair[0]
    }

    pub fn decrypt(&self, block: &Block) -> Block {
        let mut state = pack(&[*block; LANES]);
        for (round, key) in self.keys.iter().enumerate().skip(1).rev() {
            add_key(&mut state, key);
            if round < ROUNDS {
                (0..3).for_each(|_| mix_columns(&mut state));
            }
            shift_rows(&mut state, |row| (4 - row) % 4);
            unsubstitute(&mut state);
        }
        add_key(&mut state, &self.keys[0]);
        unpack(&state)[0]
    }
}
