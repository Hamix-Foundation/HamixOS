use alloc::vec::Vec;

use crate::Rect;

const FINE: u32 = 16;
const MOST_LINES: usize = 4;

pub fn whole_scale(part: u32, whole: u32) -> u64 {
    (u64::from(part) << FINE) / u64::from(whole.max(1))
}

fn scaled(length: u32, scale: u64) -> u32 {
    ((u64::from(length) * scale) >> FINE).max(1) as u32
}

fn lines_of(areas: &[Rect], per_line: usize) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..areas.len()).collect();
    order.sort_by_key(|&i| 2 * areas[i].y + areas[i].height as i32);
    let across = |line: &[usize]| {
        let mut line = line.to_vec();
        line.sort_by_key(|&i| 2 * areas[i].x + areas[i].width as i32);
        line
    };
    order.chunks(per_line.max(1)).map(across).collect()
}

fn fitting(lines: &[Vec<usize>], areas: &[Rect], room: Rect, gap: u32) -> u64 {
    let width_scale = |line: &Vec<usize>| {
        let wide: u32 = line.iter().map(|&i| areas[i].width).sum();
        whole_scale(room.width.saturating_sub(gap * (line.len() as u32 - 1)), wide)
    };
    let tall: u32 = lines.iter().map(|line| tallest(line, areas)).sum();
    let height_scale = whole_scale(room.height.saturating_sub(gap * (lines.len() as u32 - 1)), tall);
    lines.iter().map(width_scale).fold(height_scale, u64::min)
}

fn tallest(line: &[usize], areas: &[Rect]) -> u32 {
    line.iter().map(|&i| areas[i].height).max().unwrap_or(0)
}

pub fn spread(areas: &[Rect], room: Rect, gap: u32, most: u64) -> Vec<Rect> {
    let count = areas.len();
    let mut best: Option<(u64, Vec<Vec<usize>>)> = None;
    for wanted in 1..=count.min(MOST_LINES) {
        let lines = lines_of(areas, count.div_ceil(wanted));
        let scale = fitting(&lines, areas, room, gap).min(most);
        if best.as_ref().is_none_or(|(before, _)| scale > *before) {
            best = Some((scale, lines));
        }
    }
    let mut places = areas.to_vec();
    let Some((scale, lines)) = best else {
        return places;
    };
    let heights: Vec<u32> = lines.iter().map(|line| scaled(tallest(line, areas), scale)).collect();
    let tall = heights.iter().sum::<u32>() + gap * (lines.len() as u32 - 1);
    let mut top = room.y + (room.height as i32 - tall as i32) / 2;
    for (line, height) in lines.iter().zip(heights) {
        let wide: u32 = line.iter().map(|&i| scaled(areas[i].width, scale)).sum();
        let wide = wide + gap * (line.len() as u32 - 1);
        let mut left = room.x + (room.width as i32 - wide as i32) / 2;
        for &i in line {
            let size = (scaled(areas[i].width, scale), scaled(areas[i].height, scale));
            places[i] = Rect::new(left, top + (height as i32 - size.1 as i32) / 2, size.0, size.1);
            left += (size.0 + gap) as i32;
        }
        top += (height + gap) as i32;
    }
    places
}
