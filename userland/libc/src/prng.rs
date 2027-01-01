use core::ffi::{c_char, c_int, c_long, c_uint, c_ushort};

use crate::errno::{self, EINVAL, Errno};
use crate::spin::Spin;

const MODULUS: i64 = 2_147_483_647;
const MULTIPLIER: i64 = 16_807;
const QUOTIENT: i64 = 127_773;
const REMAINDER: i64 = 2_836;
const LCG_MULTIPLIER: u32 = 1_103_515_245;
const LCG_INCREMENT: u32 = 12_345;
const WARM_UP_ROUNDS: usize = 10;
const DEFAULT_WORDS: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Shape {
    degree: usize,
    separation: usize,
}

const SHAPES: [(usize, Shape); 5] = [
    (
        256,
        Shape {
            degree: 63,
            separation: 1,
        },
    ),
    (
        128,
        Shape {
            degree: 31,
            separation: 3,
        },
    ),
    (
        64,
        Shape {
            degree: 15,
            separation: 1,
        },
    ),
    (
        32,
        Shape {
            degree: 7,
            separation: 3,
        },
    ),
    (
        8,
        Shape {
            degree: 0,
            separation: 0,
        },
    ),
];

fn shape_for(size: usize) -> Option<Shape> {
    SHAPES.iter().find(|&&(least, _)| size >= least).map(|&(_, s)| s)
}

#[derive(Clone, Copy)]
struct Generator {
    words: *mut u32,
}

unsafe impl Send for Generator {}

impl Generator {
    fn word(self, i: usize) -> u32 {
        unsafe { self.words.add(i).read_unaligned() }
    }

    fn set(self, i: usize, v: u32) {
        unsafe { self.words.add(i).write_unaligned(v) }
    }

    fn shape(self) -> Shape {
        let h = self.word(0);
        Shape {
            degree: (h >> 16 & 0xff) as usize,
            separation: (h >> 24) as usize,
        }
    }

    fn positions(self) -> (usize, usize) {
        let h = self.word(0);
        ((h & 0xff) as usize, (h >> 8 & 0xff) as usize)
    }

    fn write_header(self, shape: Shape, front: usize, rear: usize) {
        let header = front as u32 | (rear as u32) << 8 | (shape.degree as u32) << 16 | (shape.separation as u32) << 24;
        self.set(0, header);
    }

    fn valid(self) -> bool {
        let shape = self.shape();
        let (front, rear) = self.positions();
        let known = SHAPES.iter().any(|&(_, s)| s == shape);
        known && (shape.degree == 0 || (front < shape.degree && rear < shape.degree))
    }

    fn seed(self, shape: Shape, seed: u32) {
        if shape.degree == 0 {
            self.write_header(shape, 0, 0);
            self.set(1, seed);
            return;
        }
        let mut value = i64::from(if seed == 0 { 1 } else { seed });
        self.set(1, value as u32);
        for i in 2..=shape.degree {
            value = MULTIPLIER * (value % QUOTIENT) - REMAINDER * (value / QUOTIENT);
            if value < 0 {
                value += MODULUS;
            }
            self.set(i, value as u32);
        }
        self.write_header(shape, shape.separation, 0);
        for _ in 0..shape.degree * WARM_UP_ROUNDS {
            self.next();
        }
    }

    fn next(self) -> c_long {
        let shape = self.shape();
        if shape.degree == 0 {
            let value = self.word(1).wrapping_mul(LCG_MULTIPLIER).wrapping_add(LCG_INCREMENT) & 0x7fff_ffff;
            self.set(1, value);
            return c_long::from(value);
        }
        let (front, rear) = self.positions();
        let sum = self.word(1 + front).wrapping_add(self.word(1 + rear));
        self.set(1 + front, sum);
        self.write_header(shape, (front + 1) % shape.degree, (rear + 1) % shape.degree);
        c_long::from(sum >> 1)
    }
}

static mut DEFAULT_STATE: [u32; DEFAULT_WORDS] = [0; DEFAULT_WORDS];

static CURRENT: Spin<Option<Generator>> = Spin::new(None);

fn default_generator() -> Generator {
    let g = Generator {
        words: (&raw mut DEFAULT_STATE).cast(),
    };
    g.seed(
        Shape {
            degree: 31,
            separation: 3,
        },
        1,
    );
    g
}

fn with<R>(f: impl FnOnce(Generator) -> R) -> R {
    CURRENT.with(|current| f(*current.get_or_insert_with(default_generator)))
}

#[unsafe(no_mangle)]
pub extern "C" fn random() -> c_long {
    with(Generator::next)
}

#[unsafe(no_mangle)]
pub extern "C" fn srandom(seed: c_uint) {
    with(|g| g.seed(g.shape(), seed));
}

fn install(generator: Generator) -> *mut c_char {
    CURRENT.with(|current| {
        let previous = current.get_or_insert_with(default_generator).words;
        *current = Some(generator);
        previous.cast()
    })
}

fn invalid() -> *mut c_char {
    crate::errno::set(crate::errno::Errno(crate::errno::EINVAL));
    core::ptr::null_mut()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn initstate(seed: c_uint, buffer: *mut c_char, size: usize) -> *mut c_char {
    let Some(shape) = shape_for(size).filter(|_| !buffer.is_null()) else {
        return invalid();
    };
    let generator = Generator { words: buffer.cast() };
    generator.seed(shape, seed);
    install(generator)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setstate(buffer: *mut c_char) -> *mut c_char {
    let generator = Generator { words: buffer.cast() };
    match !buffer.is_null() && generator.valid() {
        true => install(generator),
        false => invalid(),
    }
}

#[repr(C)]
pub struct RandomData {
    words: *mut u32,
}

unsafe fn generator_of(data: *mut RandomData) -> Result<Generator, Errno> {
    let data = unsafe { data.as_ref() }.ok_or(Errno(EINVAL))?;
    let generator = Generator { words: data.words };
    match !data.words.is_null() && generator.valid() {
        true => Ok(generator),
        false => Err(Errno(EINVAL)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn initstate_r(seed: c_uint, buffer: *mut c_char, size: usize, data: *mut RandomData) -> c_int {
    let shape = shape_for(size).filter(|_| !buffer.is_null() && !data.is_null());
    errno::status(shape.ok_or(Errno(EINVAL)).map(|shape| {
        let words = buffer.cast();
        Generator { words }.seed(shape, seed);
        unsafe { data.write(RandomData { words }) };
        0
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setstate_r(buffer: *mut c_char, data: *mut RandomData) -> c_int {
    let mut chosen = RandomData { words: buffer.cast() };
    errno::status(match data.is_null() {
        true => Err(Errno(EINVAL)),
        false => unsafe { generator_of(&raw mut chosen) }.map(|_| {
            unsafe { data.write(chosen) };
            0
        }),
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn srandom_r(seed: c_uint, data: *mut RandomData) -> c_int {
    errno::status(unsafe { generator_of(data) }.map(|generator| {
        generator.seed(generator.shape(), seed);
        0
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn random_r(data: *mut RandomData, out: *mut i32) -> c_int {
    errno::status(match out.is_null() {
        true => Err(Errno(EINVAL)),
        false => unsafe { generator_of(data) }.map(|generator| {
            unsafe { out.write(generator.next() as i32) };
            0
        }),
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn srand48_r(seed: c_long, state: *mut [c_ushort; 3]) -> c_int {
    unsafe { state.write([RAND48_LOW, seed as c_ushort, (seed >> 16) as c_ushort]) };
    0
}

unsafe fn step_of(state: *mut [c_ushort; 3]) -> u64 {
    let next = to_u48(unsafe { &*state }).wrapping_mul(RAND48_A).wrapping_add(RAND48_C) & MASK48;
    unsafe { state.write(from_u48(next)) };
    next
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn drand48_r(state: *mut [c_ushort; 3], out: *mut f64) -> c_int {
    unsafe { out.write(to_double(step_of(state))) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lrand48_r(state: *mut [c_ushort; 3], out: *mut c_long) -> c_int {
    unsafe { out.write((step_of(state) >> 17) as c_long) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mrand48_r(state: *mut [c_ushort; 3], out: *mut c_long) -> c_int {
    unsafe { out.write(c_long::from((step_of(state) >> 16) as i32)) };
    0
}

const RAND48_LOW: c_ushort = 0x330e;
const RAND48_A: u64 = 0x5_deec_e66d;
const RAND48_C: u64 = 0xb;
const MASK48: u64 = (1 << 48) - 1;

struct Rand48 {
    x: [c_ushort; 3],
    a: u64,
    c: u64,
}

static RAND48: Spin<Rand48> = Spin::new(Rand48 {
    x: [RAND48_LOW, 0xabcd, 0x1234],
    a: RAND48_A,
    c: RAND48_C,
});

fn to_u48(x: &[c_ushort; 3]) -> u64 {
    u64::from(x[0]) | u64::from(x[1]) << 16 | u64::from(x[2]) << 32
}

fn from_u48(v: u64) -> [c_ushort; 3] {
    [v as c_ushort, (v >> 16) as c_ushort, (v >> 32) as c_ushort]
}

fn step(x: &mut [c_ushort; 3]) -> u64 {
    let (a, c) = RAND48.with(|r| (r.a, r.c));
    let next = to_u48(x).wrapping_mul(a).wrapping_add(c) & MASK48;
    *x = from_u48(next);
    next
}

fn step_global() -> u64 {
    let mut x = RAND48.with(|r| r.x);
    let next = step(&mut x);
    RAND48.with(|r| r.x = x);
    next
}

fn to_double(v: u64) -> f64 {
    v as f64 / (1u64 << 48) as f64
}

#[unsafe(no_mangle)]
pub extern "C" fn drand48() -> f64 {
    to_double(step_global())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn erand48(x: *mut [c_ushort; 3]) -> f64 {
    to_double(step(unsafe { &mut *x }))
}

#[unsafe(no_mangle)]
pub extern "C" fn lrand48() -> c_long {
    (step_global() >> 17) as c_long
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nrand48(x: *mut [c_ushort; 3]) -> c_long {
    (step(unsafe { &mut *x }) >> 17) as c_long
}

#[unsafe(no_mangle)]
pub extern "C" fn mrand48() -> c_long {
    c_long::from((step_global() >> 16) as u32 as i32)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn jrand48(x: *mut [c_ushort; 3]) -> c_long {
    c_long::from((step(unsafe { &mut *x }) >> 16) as u32 as i32)
}

#[unsafe(no_mangle)]
pub extern "C" fn srand48(seed: c_long) {
    RAND48.with(|r| {
        r.x = [0x330e, seed as c_ushort, (seed >> 16) as c_ushort];
        r.a = RAND48_A;
        r.c = RAND48_C;
    });
}

static mut LAST_SEED: [c_ushort; 3] = [0; 3];

#[unsafe(no_mangle)]
pub unsafe extern "C" fn seed48(seed: *const [c_ushort; 3]) -> *mut c_ushort {
    let new = unsafe { *seed };
    let old = RAND48.with(|r| {
        let old = r.x;
        r.x = new;
        r.a = RAND48_A;
        r.c = RAND48_C;
        old
    });
    unsafe {
        LAST_SEED = old;
        (&raw mut LAST_SEED).cast()
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lcong48(parameters: *const [c_ushort; 7]) {
    let p = unsafe { *parameters };
    RAND48.with(|r| {
        r.x = [p[0], p[1], p[2]];
        r.a = to_u48(&[p[3], p[4], p[5]]);
        r.c = u64::from(p[6]);
    });
}

pub(crate) fn is_quiet() -> bool {
    CURRENT.is_free() && RAND48.is_free()
}
