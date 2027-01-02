const PLAIN_MENU: &str = "/boot/hxboot.cfg";
const MENU_A: &str = "/boot/a/hxboot.cfg";
const MENU_B: &str = "/boot/b/hxboot.cfg";

pub const MARKER: &str = "/boot/active";

pub fn menus(marker: Option<&[u8]>) -> (&'static str, Option<&'static str>) {
    match marker.map(<[u8]>::first) {
        None => (PLAIN_MENU, None),
        Some(Some(b'b')) => (MENU_B, Some(MENU_A)),
        Some(_) => (MENU_A, Some(MENU_B)),
    }
}
