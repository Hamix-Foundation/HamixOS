use std::path::PathBuf;
use std::process::Command;

use hxweb_scene::Typefaces;

use crate::theme::Theme;

#[derive(Clone, Copy)]
pub enum Helper {
    Media,
    Gpu,
}

#[derive(Clone, Copy)]
pub struct Host {
    pub faces: &'static Typefaces<'static>,
    pub connections: &'static str,
    pub page: fn() -> Command,
    pub helper: fn(Helper) -> Option<PathBuf>,
    pub opener: &'static str,
    pub look: Option<fn() -> Theme>,
}
