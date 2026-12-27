#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Number<const N: usize>(pub [u64; N]);

impl<const N: usize> Number<N> {
    pub const ZERO: Self = Self([0; N]);

    pub fn small(value: u64) -> Self {
        let mut limbs = [0; N];
        limbs[0] = value;
        Self(limbs)
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let zeros = bytes.iter().take_while(|b| **b == 0).count();
        let bytes = &bytes[zeros..];
        if bytes.len() > N * 8 {
            return None;
        }
        let mut limbs = [0u64; N];
        for (i, byte) in bytes.iter().rev().enumerate() {
            limbs[i / 8] |= u64::from(*byte) << (8 * (i % 8));
        }
        Some(Self(limbs))
    }

    pub fn write_bytes(&self, out: &mut [u8]) {
        for (i, byte) in out.iter_mut().rev().enumerate() {
            *byte = self.0.get(i / 8).map_or(0, |limb| (limb >> (8 * (i % 8))) as u8);
        }
    }

    pub fn is_zero(&self) -> bool {
        self.0.iter().all(|&l| l == 0)
    }

    pub fn is_below(&self, other: &Self) -> bool {
        self.minus(other).1
    }

    pub fn bit(&self, index: usize) -> bool {
        self.0[index / 64] >> (index % 64) & 1 == 1
    }

    pub fn chosen(first: bool, a: &Self, b: &Self) -> Self {
        let mask = 0u64.wrapping_sub(core::hint::black_box(u64::from(first)));
        Self(core::array::from_fn(|i| (a.0[i] & mask) | (b.0[i] & !mask)))
    }

    pub fn minus(&self, other: &Self) -> (Self, bool) {
        let mut borrow = false;
        let mut out = [0u64; N];
        for (i, limb) in out.iter_mut().enumerate() {
            let (a, b1) = self.0[i].overflowing_sub(other.0[i]);
            let (a, b2) = a.overflowing_sub(u64::from(borrow));
            *limb = a;
            borrow = b1 || b2;
        }
        (Self(out), borrow)
    }

    pub fn plus(&self, other: &Self) -> (Self, bool) {
        let mut carry = false;
        let mut out = [0u64; N];
        for (i, limb) in out.iter_mut().enumerate() {
            let (a, c1) = self.0[i].overflowing_add(other.0[i]);
            let (a, c2) = a.overflowing_add(u64::from(carry));
            *limb = a;
            carry = c1 || c2;
        }
        (Self(out), carry)
    }
}

#[derive(Clone, Copy)]
pub struct Modulus<const N: usize> {
    pub value: Number<N>,
    inverse: u64,
    square: Number<N>,
    one: Number<N>,
}

impl<const N: usize> Modulus<N> {
    pub fn new(value: Number<N>) -> Option<Self> {
        if value.0[0] & 1 == 0 || value == Number::small(1) {
            return None;
        }
        let mut inverse = 1u64;
        for _ in 0..6 {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(value.0[0].wrapping_mul(inverse)));
        }
        let mut modulus = Self {
            value,
            inverse: inverse.wrapping_neg(),
            square: Number::ZERO,
            one: Number::ZERO,
        };
        let mut power = Number::small(1);
        for _ in 0..64 * N {
            power = modulus.add(&power, &power);
        }
        modulus.one = power;
        for _ in 0..64 * N {
            power = modulus.add(&power, &power);
        }
        modulus.square = power;
        Some(modulus)
    }

    pub fn one(&self) -> Number<N> {
        self.one
    }

    pub fn add(&self, a: &Number<N>, b: &Number<N>) -> Number<N> {
        let (sum, carry) = a.plus(b);
        let (reduced, borrow) = sum.minus(&self.value);
        match carry || !borrow {
            true => reduced,
            false => sum,
        }
    }

    pub fn sub(&self, a: &Number<N>, b: &Number<N>) -> Number<N> {
        let (difference, borrow) = a.minus(b);
        match borrow {
            true => difference.plus(&self.value).0,
            false => difference,
        }
    }

    pub fn mul(&self, a: &Number<N>, b: &Number<N>) -> Number<N> {
        let mut t = [0u64; N];
        let mut top = 0u64;
        for &x in &a.0 {
            let mut carry = 0u128;
            for (limb, &y) in t.iter_mut().zip(&b.0) {
                carry += u128::from(*limb) + u128::from(x) * u128::from(y);
                *limb = carry as u64;
                carry >>= 64;
            }
            let high = u128::from(top) + carry;
            let m = u128::from(t[0].wrapping_mul(self.inverse));
            let mut carry = (u128::from(t[0]) + m * u128::from(self.value.0[0])) >> 64;
            for j in 1..N {
                carry += u128::from(t[j]) + m * u128::from(self.value.0[j]);
                t[j - 1] = carry as u64;
                carry >>= 64;
            }
            let last = high + carry;
            t[N - 1] = last as u64;
            top = (last >> 64) as u64;
        }
        let out = Number(t);
        let (reduced, borrow) = out.minus(&self.value);
        match top != 0 || !borrow {
            true => reduced,
            false => out,
        }
    }

    pub fn enter(&self, a: &Number<N>) -> Number<N> {
        self.mul(a, &self.square)
    }

    pub fn leave(&self, a: &Number<N>) -> Number<N> {
        self.mul(a, &Number::small(1))
    }

    pub fn power(&self, base: &Number<N>, exponent: &Number<N>) -> Number<N> {
        let mut result = self.one;
        for i in (0..64 * N).rev() {
            result = self.mul(&result, &result);
            if exponent.bit(i) {
                result = self.mul(&result, base);
            }
        }
        result
    }

    pub fn secret_power(&self, base: &Number<N>, exponent: &Number<4>) -> Number<N> {
        let mut result = self.one;
        for i in (0..64 * 4).rev() {
            result = self.mul(&result, &result);
            let raised = self.mul(&result, base);
            result = Number::chosen(exponent.bit(i), &raised, &result);
        }
        result
    }

    pub fn invert(&self, a: &Number<N>) -> Number<N> {
        let exponent = self.value.minus(&Number::small(2)).0;
        self.power(a, &exponent)
    }
}
