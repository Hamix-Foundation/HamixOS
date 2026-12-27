use crate::sha2::Sha512;

pub const SECRET_KEY_BYTES: usize = 32;
pub const PUBLIC_KEY_BYTES: usize = 32;
pub const SIGNATURE_BYTES: usize = 64;

type Field = [i64; 16];
type Point = [Field; 4];

const ZERO: Field = [0; 16];
const ONE: Field = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const D: Field = [
    0x78a3, 0x1359, 0x4dca, 0x75eb, 0xd8ab, 0x4141, 0x0a4d, 0x0070, 0xe898, 0x7779, 0x4079, 0x8cc7, 0xfe73, 0x2b6f,
    0x6cee, 0x5203,
];
const D2: Field = [
    0xf159, 0x26b2, 0x9b94, 0xebd6, 0xb156, 0x8283, 0x149a, 0x00e0, 0xd130, 0xeef3, 0x80f2, 0x198e, 0xfce7, 0x56df,
    0xd9dc, 0x2406,
];
const BASE_X: Field = [
    0xd51a, 0x8f25, 0x2d60, 0xc956, 0xa7b2, 0x9525, 0xc760, 0x692c, 0xdc5c, 0xfdd6, 0xe231, 0xc0a4, 0x53fe, 0xcd6e,
    0x36d3, 0x2169,
];
const BASE_Y: Field = [
    0x6658, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666,
    0x6666, 0x6666,
];
const SQRT_MINUS_ONE: Field = [
    0xa0b0, 0x4a0e, 0x1b27, 0xc4ee, 0xe478, 0xad2f, 0x1806, 0x2f43, 0xd7a7, 0x3dfb, 0x0099, 0x2b4d, 0xdf0b, 0x4fc1,
    0x2480, 0x2b83,
];
const ORDER: [i64; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
];

fn carry(o: &mut Field) {
    for i in 0..16 {
        o[i] += 1 << 16;
        let c = o[i] >> 16;
        match i {
            15 => o[0] += 38 * (c - 1),
            _ => o[i + 1] += c - 1,
        }
        o[i] -= c << 16;
    }
}

fn select(p: &mut Field, q: &mut Field, swap: i64) {
    let mask = !(swap - 1);
    for (a, b) in p.iter_mut().zip(q.iter_mut()) {
        let t = mask & (*a ^ *b);
        *a ^= t;
        *b ^= t;
    }
}

fn pack_field(n: &Field) -> [u8; 32] {
    let mut t = *n;
    carry(&mut t);
    carry(&mut t);
    carry(&mut t);
    for _ in 0..2 {
        let mut m = ZERO;
        m[0] = t[0] - 0xffed;
        for i in 1..15 {
            m[i] = t[i] - 0xffff - ((m[i - 1] >> 16) & 1);
            m[i - 1] &= 0xffff;
        }
        m[15] = t[15] - 0x7fff - ((m[14] >> 16) & 1);
        let borrow = (m[15] >> 16) & 1;
        m[14] &= 0xffff;
        select(&mut t, &mut m, 1 - borrow);
    }
    let mut out = [0u8; 32];
    for (i, limb) in t.iter().enumerate() {
        out[2 * i] = (limb & 0xff) as u8;
        out[2 * i + 1] = (limb >> 8) as u8;
    }
    out
}

fn differs(a: &Field, b: &Field) -> bool {
    !crate::equal_in_constant_time(&pack_field(a), &pack_field(b))
}

fn parity(a: &Field) -> u8 {
    pack_field(a)[0] & 1
}

fn unpack_field(bytes: &[u8; 32]) -> Field {
    let mut o = ZERO;
    for (i, limb) in o.iter_mut().enumerate() {
        *limb = i64::from(bytes[2 * i]) + (i64::from(bytes[2 * i + 1]) << 8);
    }
    o[15] &= 0x7fff;
    o
}

fn add(a: &Field, b: &Field) -> Field {
    core::array::from_fn(|i| a[i] + b[i])
}

fn sub(a: &Field, b: &Field) -> Field {
    core::array::from_fn(|i| a[i] - b[i])
}

fn mul(a: &Field, b: &Field) -> Field {
    let mut t = [0i64; 31];
    for i in 0..16 {
        for j in 0..16 {
            t[i + j] += a[i] * b[j];
        }
    }
    for i in 0..15 {
        t[i] += 38 * t[i + 16];
    }
    let mut o: Field = core::array::from_fn(|i| t[i]);
    carry(&mut o);
    carry(&mut o);
    o
}

fn square(a: &Field) -> Field {
    mul(a, a)
}

fn invert(i: &Field) -> Field {
    let mut c = *i;
    for a in (0..=253).rev() {
        c = square(&c);
        if a != 2 && a != 4 {
            c = mul(&c, i);
        }
    }
    c
}

fn power_2_252_minus_3(i: &Field) -> Field {
    let mut c = *i;
    for a in (0..=250).rev() {
        c = square(&c);
        if a != 1 {
            c = mul(&c, i);
        }
    }
    c
}

fn point_add(p: &mut Point, q: &Point) {
    let a = mul(&sub(&p[1], &p[0]), &sub(&q[1], &q[0]));
    let b = mul(&add(&p[0], &p[1]), &add(&q[0], &q[1]));
    let c = mul(&mul(&p[3], &q[3]), &D2);
    let d = mul(&p[2], &q[2]);
    let d = add(&d, &d);
    let e = sub(&b, &a);
    let f = sub(&d, &c);
    let g = add(&d, &c);
    let h = add(&b, &a);
    p[0] = mul(&e, &f);
    p[1] = mul(&h, &g);
    p[2] = mul(&g, &f);
    p[3] = mul(&e, &h);
}

fn point_swap(p: &mut Point, q: &mut Point, bit: u8) {
    for (a, b) in p.iter_mut().zip(q.iter_mut()) {
        select(a, b, i64::from(bit));
    }
}

fn pack_point(p: &Point) -> [u8; 32] {
    let zi = invert(&p[2]);
    let tx = mul(&p[0], &zi);
    let ty = mul(&p[1], &zi);
    let mut out = pack_field(&ty);
    out[31] ^= parity(&tx) << 7;
    out
}

fn scalar_mult(q: &mut Point, s: &[u8; 32]) -> Point {
    let mut p: Point = [ZERO, ONE, ONE, ZERO];
    for i in (0..=255).rev() {
        let bit = (s[i / 8] >> (i & 7)) & 1;
        point_swap(&mut p, q, bit);
        let snapshot = p;
        point_add(q, &snapshot);
        point_add(&mut p, &snapshot);
        point_swap(&mut p, q, bit);
    }
    p
}

fn scalar_base(s: &[u8; 32]) -> Point {
    let mut q: Point = [BASE_X, BASE_Y, ONE, mul(&BASE_X, &BASE_Y)];
    scalar_mult(&mut q, s)
}

fn reduce_mod_order(x: &mut [i64; 64]) -> [u8; 32] {
    for i in (32..64).rev() {
        let mut c = 0i64;
        let mut j = i - 32;
        while j < i - 12 {
            x[j] += c - 16 * x[i] * ORDER[j - (i - 32)];
            c = (x[j] + 128) >> 8;
            x[j] -= c << 8;
            j += 1;
        }
        x[j] += c;
        x[i] = 0;
    }
    let mut c = 0i64;
    for j in 0..32 {
        x[j] += c - (x[31] >> 4) * ORDER[j];
        c = x[j] >> 8;
        x[j] &= 255;
    }
    for j in 0..32 {
        x[j] -= c * ORDER[j];
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        x[i + 1] += x[i] >> 8;
        out[i] = (x[i] & 255) as u8;
    }
    out
}

fn reduce(hash: &[u8; 64]) -> [u8; 32] {
    let mut x = [0i64; 64];
    for (limb, byte) in x.iter_mut().zip(hash) {
        *limb = i64::from(*byte);
    }
    reduce_mod_order(&mut x)
}

fn below_order(s: &[u8; 32]) -> bool {
    for i in (0..32).rev() {
        let limb = i64::from(s[i]);
        if limb < ORDER[i] {
            return true;
        }
        if limb > ORDER[i] {
            return false;
        }
    }
    false
}

fn unpack_negated(bytes: &[u8; 32]) -> Option<Point> {
    let y = unpack_field(bytes);
    let y2 = square(&y);
    let num = sub(&y2, &ONE);
    let den = add(&mul(&y2, &D), &ONE);
    let den2 = square(&den);
    let den4 = square(&den2);
    let den6 = mul(&den4, &den2);
    let mut t = mul(&mul(&den6, &num), &den);
    t = power_2_252_minus_3(&t);
    t = mul(&mul(&t, &num), &mul(&den, &den2));
    let mut x = t;
    if differs(&mul(&square(&x), &den), &num) {
        x = mul(&x, &SQRT_MINUS_ONE);
    }
    if differs(&mul(&square(&x), &den), &num) {
        return None;
    }
    if parity(&x) == (bytes[31] >> 7) {
        x = sub(&ZERO, &x);
    }
    Some([x, y, ONE, mul(&x, &y)])
}

fn expand(secret: &[u8; SECRET_KEY_BYTES]) -> [u8; 64] {
    let mut hasher = Sha512::new();
    hasher.update(secret);
    let mut d = hasher.finish();
    d[0] &= 248;
    d[31] &= 127;
    d[31] |= 64;
    d
}

fn scalar(d: &[u8; 64]) -> [u8; 32] {
    core::array::from_fn(|i| d[i])
}

fn challenge(r: &[u8; 32], public: &[u8; 32], message: &[u8]) -> [u8; 32] {
    let mut hasher = Sha512::new();
    hasher.update(r);
    hasher.update(public);
    hasher.update(message);
    reduce(&hasher.finish())
}

pub fn public_key(secret: &[u8; SECRET_KEY_BYTES]) -> [u8; PUBLIC_KEY_BYTES] {
    pack_point(&scalar_base(&scalar(&expand(secret))))
}

pub fn sign(secret: &[u8; SECRET_KEY_BYTES], message: &[u8]) -> [u8; SIGNATURE_BYTES] {
    let d = expand(secret);
    let a = scalar(&d);
    let public = pack_point(&scalar_base(&a));
    let mut hasher = Sha512::new();
    hasher.update(&d[32..]);
    hasher.update(message);
    let r = reduce(&hasher.finish());
    let big_r = pack_point(&scalar_base(&r));
    let h = challenge(&big_r, &public, message);
    let mut x = [0i64; 64];
    for (limb, byte) in x.iter_mut().zip(r) {
        *limb = i64::from(byte);
    }
    for i in 0..32 {
        for j in 0..32 {
            x[i + j] += i64::from(h[i]) * i64::from(a[j]);
        }
    }
    let s = reduce_mod_order(&mut x);
    let mut signature = [0u8; SIGNATURE_BYTES];
    signature[..32].copy_from_slice(&big_r);
    signature[32..].copy_from_slice(&s);
    signature
}

pub fn verify(public: &[u8; PUBLIC_KEY_BYTES], message: &[u8], signature: &[u8; SIGNATURE_BYTES]) -> bool {
    let big_r: [u8; 32] = core::array::from_fn(|i| signature[i]);
    let s: [u8; 32] = core::array::from_fn(|i| signature[32 + i]);
    if !below_order(&s) {
        return false;
    }
    let Some(mut negated_a) = unpack_negated(public) else {
        return false;
    };
    let h = challenge(&big_r, public, message);
    let mut p = scalar_mult(&mut negated_a, &h);
    let q = scalar_base(&s);
    point_add(&mut p, &q);
    crate::equal_in_constant_time(&pack_point(&p), &big_r)
}

const LADDER_CONSTANT: Field = [0xdb41, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const X25519_BASE: [u8; 32] = {
    let mut base = [0; 32];
    base[0] = 9;
    base
};

pub fn x25519(secret: &[u8; 32], point: &[u8; 32]) -> [u8; 32] {
    let mut z = *secret;
    z[31] = (z[31] & 127) | 64;
    z[0] &= 248;
    let x = unpack_field(point);
    let (mut a, mut b, mut c, mut d) = (ONE, x, ZERO, ONE);
    for i in (0..=254).rev() {
        let bit = i64::from((z[i >> 3] >> (i & 7)) & 1);
        select(&mut a, &mut b, bit);
        select(&mut c, &mut d, bit);
        let mut e = add(&a, &c);
        a = sub(&a, &c);
        c = add(&b, &d);
        b = sub(&b, &d);
        d = square(&e);
        let f = square(&a);
        a = mul(&c, &a);
        c = mul(&b, &e);
        e = add(&a, &c);
        a = sub(&a, &c);
        b = square(&a);
        c = sub(&d, &f);
        a = mul(&c, &LADDER_CONSTANT);
        a = add(&a, &d);
        c = mul(&c, &a);
        a = mul(&d, &f);
        d = mul(&b, &x);
        b = square(&e);
        select(&mut a, &mut b, bit);
        select(&mut c, &mut d, bit);
    }
    pack_field(&mul(&a, &invert(&c)))
}

pub fn x25519_base(secret: &[u8; 32]) -> [u8; 32] {
    x25519(secret, &X25519_BASE)
}
