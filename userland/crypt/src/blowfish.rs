use crate::pi;

pub struct Blowfish {
    p: [u32; 18],
    s: [[u32; 256]; 4],
}

pub struct Stream<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Stream<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    pub fn word(&mut self) -> u32 {
        let mut w = 0;
        for _ in 0..4 {
            w = w << 8 | u32::from(self.bytes[self.at]);
            self.at = (self.at + 1) % self.bytes.len();
        }
        w
    }
}

impl Blowfish {
    pub fn initial() -> Self {
        Self { p: pi::P, s: pi::S }
    }

    fn f(&self, x: u32) -> u32 {
        let [a, b, c, d] = x.to_be_bytes();
        (self.s[0][usize::from(a)].wrapping_add(self.s[1][usize::from(b)]) ^ self.s[2][usize::from(c)])
            .wrapping_add(self.s[3][usize::from(d)])
    }

    pub fn encipher(&self, mut l: u32, mut r: u32) -> (u32, u32) {
        l ^= self.p[0];
        for i in (1..17).step_by(2) {
            r ^= self.f(l) ^ self.p[i];
            l ^= self.f(r) ^ self.p[i + 1];
        }
        (r ^ self.p[17], l)
    }

    fn mix_key(&mut self, key: &[u8]) {
        let mut stream = Stream::new(key);
        for p in &mut self.p {
            *p ^= stream.word();
        }
    }

    fn refill(&mut self, mut salt: Option<Stream>) {
        let (mut l, mut r) = (0, 0);
        let mut next = |l: &mut u32, r: &mut u32, this: &Self| {
            if let Some(s) = salt.as_mut() {
                *l ^= s.word();
                *r ^= s.word();
            }
            (*l, *r) = this.encipher(*l, *r);
        };
        for i in (0..18).step_by(2) {
            next(&mut l, &mut r, self);
            (self.p[i], self.p[i + 1]) = (l, r);
        }
        for b in 0..4 {
            for k in (0..256).step_by(2) {
                next(&mut l, &mut r, self);
                (self.s[b][k], self.s[b][k + 1]) = (l, r);
            }
        }
    }

    pub fn expand_salted(&mut self, salt: &[u8], key: &[u8]) {
        self.mix_key(key);
        self.refill(Some(Stream::new(salt)));
    }

    pub fn expand(&mut self, key: &[u8]) {
        self.mix_key(key);
        self.refill(None);
    }
}
