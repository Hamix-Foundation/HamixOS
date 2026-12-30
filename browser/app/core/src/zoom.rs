pub const PLAIN_ZOOM: u32 = 100;
const ZOOMS: [u32; 15] = [30, 50, 67, 80, 90, 100, 110, 120, 133, 150, 170, 200, 240, 300, 400];

pub fn next_zoom(zoom: u32, is_larger: bool) -> u32 {
    let next = match is_larger {
        true => ZOOMS.iter().find(|z| **z > zoom),
        false => ZOOMS.iter().rfind(|z| **z < zoom),
    };
    next.copied().unwrap_or(zoom)
}

#[cfg(test)]
mod tests {
    use super::{PLAIN_ZOOM, next_zoom};

    #[test]
    fn zoom_stops_at_its_ends() {
        assert_eq!(next_zoom(PLAIN_ZOOM, true), 110);
        assert_eq!(next_zoom(PLAIN_ZOOM, false), 90);
        assert_eq!(next_zoom(400, true), 400);
        assert_eq!(next_zoom(30, false), 30);
    }
}
