use core::ops::{Deref, DerefMut};

use nook_browser_core::Tab as Page;
use nook_ui::NodeId;

use crate::engine::Engine;

pub struct Tab {
    pub node: NodeId,
    pub label: NodeId,
    pub close: NodeId,
    page: Page<Engine>,
}

impl Tab {
    pub fn new((node, label, close): (NodeId, NodeId, NodeId), engine: Engine) -> Self {
        Self {
            node,
            label,
            close,
            page: Page::new(engine),
        }
    }
}

impl Deref for Tab {
    type Target = Page<Engine>;

    fn deref(&self) -> &Self::Target {
        &self.page
    }
}

impl DerefMut for Tab {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.page
    }
}
