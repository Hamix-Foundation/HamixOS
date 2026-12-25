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
