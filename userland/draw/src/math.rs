const PI: f32 = core::f32::consts::PI;
const TAU: f32 = core::f32::consts::TAU;

pub fn floor(x: f32) -> f32 {
    let truncated = x as i64 as f32;
    match truncated > x {
        true => truncated - 1.0,
        false => truncated,
    }
}

pub fn ceil(x: f32) -> f32 {
    let truncated = x as i64 as f32;
    match truncated < x {
        true => truncated + 1.0,
        false => truncated,
    }
}

pub fn sin(x: f32) -> f32 {
    let mut r = x - floor(x / TAU) * TAU;
    if r > PI {
        r -= TAU;
    }
    let abs = |v: f32| if v < 0.0 { -v } else { v };
    let y = 4.0 / PI * r - 4.0 / (PI * PI) * r * abs(r);
    0.225 * (y * abs(y) - y) + y
}

pub fn cos(x: f32) -> f32 {
    sin(x + PI / 2.0)
}

pub fn sqrt(x: f32) -> f32 {
    const MAGIC: u32 = 0x1fbd_1df5;
    if x <= 0.0 {
        return 0.0;
    }
    let guess = f32::from_bits(MAGIC + (x.to_bits() >> 1));
    let better = 0.5 * (guess + x / guess);
    0.5 * (better + x / better)
}

pub fn atan2(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let most = ax.max(ay);
    if most <= 0.0 {
        return 0.0;
    }
    let a = ax.min(ay) / most;
    let s = a * a;
    let flat = ((-0.046_496_475 * s + 0.159_314_22) * s - 0.327_622_76) * s * a + a;
    let first = if ay > ax { PI / 2.0 - flat } else { flat };
    let upper = if x < 0.0 { PI - first } else { first };
    if y < 0.0 { -upper } else { upper }
}
