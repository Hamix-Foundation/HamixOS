use super::files::{FileError, config_value, save_setting};
use crate::panel::{EDGE_KEY, Edge, ITEMS_KEY, Panel, SIZE_KEY, Size};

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
