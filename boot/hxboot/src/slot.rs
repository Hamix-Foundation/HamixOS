use crate::CONFIG_PATH;
use crate::fs::Volume;

const MARKER: &str = "/boot/active";
const MENU_A: &str = "/boot/a/hxboot.cfg";
const MENU_B: &str = "/boot/b/hxboot.cfg";

pub fn menus(volume: &Volume) -> (&'static str, Option<&'static str>) {
    if !volume.exists(MARKER) {
        return (CONFIG_PATH, None);
    }
    match volume.read(MARKER) {
        Ok(marker) if marker.bytes().first() == Some(&b'b') => (MENU_B, Some(MENU_A)),
        _ => (MENU_A, Some(MENU_B)),
    }
}
