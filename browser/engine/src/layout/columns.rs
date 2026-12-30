use super::Layouter;
use super::frame::FrameId;

impl Layouter<'_> {
    fn breakable(&mut self, id: FrameId, origin: (f32, f32), out: &mut Vec<(FrameId, f32, f32)>) {
        for child in self.frame(id).children.clone() {
            let frame = self.frame(child);
            if frame.is_out() {
                continue;
            }
            let y = origin.1 + frame.y;
            let divides =
                !frame.is_independent() && !frame.holds_inline && frame.marker.is_none() && frame.children.len() > 1;
            let (x, bottom) = (origin.0 + frame.x, y + frame.height);
            match divides {
                true => {
                    self.frame_mut(child).flowed = None;
                    self.breakable(child, (x, y), out);
                }
                false => out.push((child, y, bottom)),
            }
        }
    }

    pub(super) fn columns_flow(&mut self, id: FrameId, width: f32) -> f32 {
        let style = self.frame(id).style.clone();
        let space = self.own_insets(id, width);
        let room = (width - space.across()).max(1.0);
        let gap = style.column_gap.map_or(style.font_size, |g| g.of(room));
        let fitting = style
            .column_width
            .map(|w| (((room + gap) / (w + gap)).floor() as u32).max(1));
        let count = match (fitting, style.column_count) {
            (Some(fit), Some(count)) => fit.min(count),
            (Some(count), None) | (None, Some(count)) => count,
            (None, None) => 1,
        };
        let column = ((room + gap) / count as f32 - gap).max(1.0);
        let total = self.fresh_flow(id, column + space.across());
        if count == 1 || self.frame(id).holds_inline {
            return total;
        }
        let mut units = Vec::new();
        self.breakable(id, (0.0, 0.0), &mut units);
        let tallest = units.iter().map(|(_, top, bottom)| bottom - top).fold(0.0, f32::max);
        let mut target = (total / count as f32).max(tallest);
        let columns_at = |target: f32| {
            let (mut used, mut start) = (1, space.top);
            for (_, _, bottom) in units.iter().map(|u| (u.0, u.1, u.2)) {
                if bottom - start > target + 0.5 {
                    used += 1;
                    start = units.iter().find(|u| u.2 == bottom).map_or(start, |u| u.1);
                }
            }
            used
        };
        for _ in 0..200 {
            if columns_at(target) <= count {
                break;
            }
            target += (total / count as f32 / 40.0).max(4.0);
        }
        let (mut index, mut start, mut height) = (0u32, space.top, 0f32);
        for (unit, top, bottom) in units {
            if bottom - start > target + 0.5 && index + 1 < count {
                index += 1;
                start = top;
            }
            height = height.max(bottom - start);
            let frame = self.frame_mut(unit);
            frame.x += index as f32 * (column + gap);
            frame.y -= start - space.top;
        }
        let mut stack: Vec<FrameId> = self.frame(id).children.clone();
        while let Some(child) = stack.pop() {
            let frame = self.frame(child);
            let divided = !frame.is_out()
                && !frame.is_independent()
                && !frame.holds_inline
                && frame.marker.is_none()
                && frame.children.len() > 1;
            if divided {
                stack.extend(frame.children.clone());
                self.frame_mut(child).height = height;
            }
        }
        height
    }
}
