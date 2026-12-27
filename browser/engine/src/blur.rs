use hxdraw::Mask;

const BOXES: usize = 3;
const MAX_RADIUS: usize = 48;
const MAX_PIXELS: usize = 1 << 22;

pub fn blurred(mask: Mask, deviation: f32) -> Mask {
    let radius = ((deviation * 0.94 + 0.5) as usize).min(MAX_RADIUS);
    let margin = radius * BOXES;
    let (inner, rows) = (mask.width as usize, mask.height as usize);
    let (width, height) = (inner + 2 * margin, rows + 2 * margin);
    if radius == 0 || width * height > MAX_PIXELS {
        return mask;
    }
    let mut alpha = vec![0; width * height];
    for (row, line) in mask.alpha.chunks(inner.max(1)).enumerate() {
        let start = (row + margin) * width + margin;
        alpha[start..start + line.len()].copy_from_slice(line);
    }
    let mut spare = alpha.clone();
    for _ in 0..BOXES {
        for row in 0..height {
            smooth(&alpha, &mut spare, row * width, 1, width, radius);
        }
        for column in 0..width {
            smooth(&spare, &mut alpha, column, width, height, radius);
        }
    }
    Mask {
        x: mask.x - margin as i32,
        y: mask.y - margin as i32,
        width: width as u32,
        height: height as u32,
        alpha,
    }
}

fn smooth(from: &[u8], to: &mut [u8], start: usize, step: usize, count: usize, radius: usize) {
    let at = |i: usize| u32::from(from[start + i * step]);
    let span = 2 * radius as u32 + 1;
    let mut sum: u32 = (0..count.min(radius + 1)).map(at).sum();
    for i in 0..count {
        to[start + i * step] = ((sum + span / 2) / span) as u8;
        if i + radius + 1 < count {
            sum += at(i + radius + 1);
        }
        if i >= radius {
            sum -= at(i - radius);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blurred_dot_spreads_and_keeps_its_weight() {
        let dot = Mask {
            x: 10,
            y: 20,
            width: 8,
            height: 8,
            alpha: vec![255; 64],
        };
        let soft = blurred(dot, 3.0);
        assert!(soft.x < 10 && soft.y < 20 && soft.width > 8);
        let weight: u32 = soft.alpha.iter().map(|a| u32::from(*a)).sum();
        assert!(weight.abs_diff(64 * 255) < 64 * 255 / 8, "{weight}");
        assert!(soft.alpha.iter().all(|a| *a < 255));
    }
}
