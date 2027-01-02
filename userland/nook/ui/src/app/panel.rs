use super::files::{FileError, config_value, save_setting};
use crate::panel::{EDGE_KEY, Edge, HIDES_KEY, ITEMS_KEY, Panel, SIZE_KEY, Size};
use crate::strip::Strip;

const YES: &str = "yes";
const NO: &str = "no";

pub fn chosen_panel() -> Panel {
    Panel::parse(&config_value(ITEMS_KEY).unwrap_or_default())
}

pub fn save_panel(panel: &Panel) -> Result<(), FileError> {
    save_setting(ITEMS_KEY, &panel.text())
}

pub fn chosen_edge() -> Edge {
    Edge::named(&config_value(EDGE_KEY).unwrap_or_default())
}

pub fn save_edge(edge: Edge) -> Result<(), FileError> {
    save_setting(EDGE_KEY, edge.id())
}

pub fn chosen_size() -> Size {
    Size::named(&config_value(SIZE_KEY).unwrap_or_default())
}

pub fn save_size(size: Size) -> Result<(), FileError> {
    save_setting(SIZE_KEY, size.id())
}

pub fn panel_hides() -> bool {
    config_value(HIDES_KEY).is_some_and(|value| value == YES)
}

pub fn save_hiding(hides: bool) -> Result<(), FileError> {
    save_setting(HIDES_KEY, if hides { YES } else { NO })
}

pub fn chosen_strip(screen: (u32, u32)) -> Strip {
    Strip::new(screen, chosen_edge(), chosen_size().thickness(), panel_hides())
}
