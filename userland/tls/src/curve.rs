use alloc::vec;
use alloc::vec::Vec;

use crate::montgomery::{Modulus, Number};

const UNCOMPRESSED: u8 = 4;

pub struct Curve<const N: usize> {
    field: Modulus<N>,
    order: Modulus<N>,
    b: Number<N>,
    base: (Number<N>, Number<N>),
}

type Point<const N: usize> = [Number<N>; 3];

fn hex<const N: usize>(limbs: [u64; N]) -> Number<N> {
    let mut limbs = limbs;
    limbs.reverse();
    Number(limbs)
}

pub fn p256() -> Option<Curve<4>> {
    Curve::new(
        hex([0xffff_ffff_0000_0001, 0, 0x0000_0000_ffff_ffff, 0xffff_ffff_ffff_ffff]),
        hex([
            0xffff_ffff_0000_0000,
            0xffff_ffff_ffff_ffff,
            0xbce6_faad_a717_9e84,
            0xf3b9_cac2_fc63_2551,
        ]),
        hex([
            0x5ac6_35d8_aa3a_93e7,
            0xb3eb_bd55_7698_86bc,
            0x651d_06b0_cc53_b0f6,
            0x3bce_3c3e_27d2_604b,
        ]),
        hex([
            0x6b17_d1f2_e12c_4247,
            0xf8bc_e6e5_63a4_40f2,
            0x7703_7d81_2deb_33a0,
            0xf4a1_3945_d898_c296,
        ]),
        hex([
            0x4fe3_42e2_fe1a_7f9b,
            0x8ee7_eb4a_7c0f_9e16,
            0x2bce_3357_6b31_5ece,
            0xcbb6_4068_37bf_51f5,
        ]),
    )
}

pub fn p384() -> Option<Curve<6>> {
    Curve::new(
        hex([
            0xffff_ffff_ffff_ffff,
            0xffff_ffff_ffff_ffff,
            0xffff_ffff_ffff_ffff,
            0xffff_ffff_ffff_fffe,
            0xffff_ffff_0000_0000,
            0x0000_0000_ffff_ffff,
        ]),
        hex([
            0xffff_ffff_ffff_ffff,
            0xffff_ffff_ffff_ffff,
            0xffff_ffff_ffff_ffff,
            0xc763_4d81_f437_2ddf,
            0x581a_0db2_48b0_a77a,
            0xecec_196a_ccc5_2973,
        ]),
        hex([
            0xb331_2fa7_e23e_e7e4,
            0x988e_056b_e3f8_2d19,
            0x181d_9c6e_fe81_4112,
            0x0314_088f_5013_875a,
            0xc656_398d_8a2e_d19d,
            0x2a85_c8ed_d3ec_2aef,
        ]),
        hex([
            0xaa87_ca22_be8b_0537,
            0x8eb1_c71e_f320_ad74,
            0x6e1d_3b62_8ba7_9b98,
            0x59f7_41e0_8254_2a38,
            0x5502_f25d_bf55_296c,
            0x3a54_5e38_7276_0ab7,
        ]),
        hex([
            0x3617_de4a_9626_2c6f,
            0x5d9e_98bf_9292_dc29,
            0xf8f4_1dbd_289a_147c,
            0xe9da_3113_b5f0_b8c0,
            0x0a60_b1ce_1d7e_819d,
            0x7a43_1d7c_90ea_0e5f,
        ]),
    )
}

impl<const N: usize> Curve<N> {
    fn new(p: Number<N>, n: Number<N>, b: Number<N>, x: Number<N>, y: Number<N>) -> Option<Self> {
        let field = Modulus::new(p)?;
        Some(Self {
            field,
            order: Modulus::new(n)?,
            b: field.enter(&b),
            base: (field.enter(&x), field.enter(&y)),
        })
    }

    fn double(&self, [x, y, z]: &Point<N>) -> Point<N> {
        let f = &self.field;
        let delta = f.mul(z, z);
        let gamma = f.mul(y, y);
        let beta = f.mul(x, &gamma);
        let product = f.mul(&f.sub(x, &delta), &f.add(x, &delta));
        let alpha = f.add(&f.add(&product, &product), &product);
        let beta4 = {
            let two = f.add(&beta, &beta);
            f.add(&two, &two)
        };
        let x3 = f.sub(&f.mul(&alpha, &alpha), &f.add(&beta4, &beta4));
        let sum = f.add(y, z);
        let z3 = f.sub(&f.sub(&f.mul(&sum, &sum), &gamma), &delta);
        let gamma2 = f.mul(&gamma, &gamma);
        let gamma8 = {
            let two = f.add(&gamma2, &gamma2);
            let four = f.add(&two, &two);
            f.add(&four, &four)
        };
        let y3 = f.sub(&f.mul(&alpha, &f.sub(&beta4, &x3)), &gamma8);
        [x3, y3, z3]
    }

    fn add(&self, a: &Point<N>, b: &Point<N>) -> Point<N> {
        let f = &self.field;
        if a[2].is_zero() {
            return *b;
        }
        if b[2].is_zero() {
            return *a;
        }
        let z1z1 = f.mul(&a[2], &a[2]);
        let z2z2 = f.mul(&b[2], &b[2]);
        let u1 = f.mul(&a[0], &z2z2);
        let u2 = f.mul(&b[0], &z1z1);
        let s1 = f.mul(&f.mul(&a[1], &b[2]), &z2z2);
        let s2 = f.mul(&f.mul(&b[1], &a[2]), &z1z1);
        let h = f.sub(&u2, &u1);
        let r = f.sub(&s2, &s1);
        if h.is_zero() {
            return match r.is_zero() {
                true => self.double(a),
                false => [f.one(), f.one(), Number::ZERO],
            };
        }
        let h2 = f.mul(&h, &h);
        let h3 = f.mul(&h2, &h);
        let v = f.mul(&u1, &h2);
        let x3 = f.sub(&f.sub(&f.mul(&r, &r), &h3), &f.add(&v, &v));
        let y3 = f.sub(&f.mul(&r, &f.sub(&v, &x3)), &f.mul(&s1, &h3));
        let z3 = f.mul(&f.mul(&a[2], &b[2]), &h);
        [x3, y3, z3]
    }

    fn decode(&self, public: &[u8]) -> Option<Point<N>> {
        let size = N * 8;
        if public.len() != 1 + 2 * size || public[0] != UNCOMPRESSED {
            return None;
        }
        let f = &self.field;
        let x = Number::from_bytes(&public[1..=size])?;
        let y = Number::from_bytes(&public[1 + size..])?;
        if !x.is_below(&f.value) || !y.is_below(&f.value) {
            return None;
        }
        let (x, y) = (f.enter(&x), f.enter(&y));
        let cube = f.mul(&f.mul(&x, &x), &x);
        let three = f.add(&f.add(&x, &x), &x);
        let right = f.add(&f.sub(&cube, &three), &self.b);
        (f.mul(&y, &y) == right).then_some([x, y, f.one()])
    }

    fn multiply(&self, point: &Point<N>, secret: &[u8]) -> Option<(Number<N>, Number<N>)> {
        let mut scalar = Number::from_bytes(secret)?;
        if !scalar.is_below(&self.order.value) {
            scalar = scalar.minus(&self.order.value).0;
        }
        let f = &self.field;
        let mut sum: Point<N> = [f.one(), f.one(), Number::ZERO];
        for i in (0..64 * N).rev() {
            sum = self.double(&sum);
            let added = self.add(&sum, point);
            sum = core::array::from_fn(|k| Number::chosen(scalar.bit(i), &added[k], &sum[k]));
        }
        if sum[2].is_zero() {
            return None;
        }
        let inverse = f.invert(&sum[2]);
        let square = f.mul(&inverse, &inverse);
        let x = f.leave(&f.mul(&sum[0], &square));
        let y = f.leave(&f.mul(&sum[1], &f.mul(&square, &inverse)));
        Some((x, y))
    }

    pub fn public(&self, secret: &[u8]) -> Option<Vec<u8>> {
        let base = [self.base.0, self.base.1, self.field.one()];
        let (x, y) = self.multiply(&base, secret)?;
        let mut out = vec![0u8; 1 + 16 * N];
        out[0] = UNCOMPRESSED;
        let (first, second) = out[1..].split_at_mut(8 * N);
        x.write_bytes(first);
        y.write_bytes(second);
        Some(out)
    }

    pub fn shared(&self, secret: &[u8], theirs: &[u8]) -> Option<Vec<u8>> {
        let (x, _) = self.multiply(&self.decode(theirs)?, secret)?;
        let mut out = vec![0u8; 8 * N];
        x.write_bytes(&mut out);
        Some(out)
    }

    pub fn verify(&self, public: &[u8], digest: &[u8], r: &[u8], s: &[u8]) -> Option<bool> {
        let n = &self.order;
        let point = self.decode(public)?;
        let (r, s) = (Number::from_bytes(r)?, Number::from_bytes(s)?);
        if r.is_zero() || s.is_zero() || !r.is_below(&n.value) || !s.is_below(&n.value) {
            return Some(false);
        }
        let digest = &digest[..digest.len().min(N * 8)];
        let mut e = Number::from_bytes(digest)?;
        if !e.is_below(&n.value) {
            e = e.minus(&n.value).0;
        }
        let w = n.invert(&n.enter(&s));
        let u1 = n.mul(&e, &w);
        let u2 = n.mul(&r, &w);
        let base = [self.base.0, self.base.1, self.field.one()];
        let both = self.add(&base, &point);
        let mut sum: Point<N> = [self.field.one(), self.field.one(), Number::ZERO];
        for i in (0..64 * N).rev() {
            sum = self.double(&sum);
            match (u1.bit(i), u2.bit(i)) {
                (true, true) => sum = self.add(&sum, &both),
                (true, false) => sum = self.add(&sum, &base),
                (false, true) => sum = self.add(&sum, &point),
                (false, false) => {}
            }
        }
        if sum[2].is_zero() {
            return Some(false);
        }
        let f = &self.field;
        let inverse = f.invert(&sum[2]);
        let x = f.leave(&f.mul(&sum[0], &f.mul(&inverse, &inverse)));
        let x = match x.is_below(&n.value) {
            true => x,
            false => x.minus(&n.value).0,
        };
        Some(x == r)
    }
}
