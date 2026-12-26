//! The window of the new look (`design::mac`): [`shell`] is the sidebar and the toolbar, and every page
//! has a file here with `pub fn build(ctx: &Ctx) -> Rc<Page>`, built when it is first opened.

mod app_info;
pub mod apps;
pub(crate) mod apps_css;
pub mod camera;
pub mod clipboard;
pub mod files;
pub mod glyph;
pub mod home;
pub mod motion;
pub mod notifications;
mod offline;
pub mod pcmode;
pub mod phone;
pub mod photos;
pub mod settings;
pub mod shell;
#[cfg(test)]
mod shots;
pub mod style;
pub mod welcome;

// For toolbars drawn where the shell's own is covered (the pane in a narrow window).
#[allow(unused_imports)]
pub use shell::toggle_sidebar;

use crate::design::mac::Page;
use crate::ui::{Ctx, Section};
use std::rc::Rc;

pub(super) fn build_page(ctx: &Ctx, s: Section) -> Rc<Page> {
    match s {
        Section::Home | Section::Activity => home::build(ctx),
        Section::Mirror => phone::build(ctx),
        Section::Camera => camera::build(ctx),
        Section::PcMode => pcmode::build(ctx),
        Section::Files => files::build(ctx),
        Section::Photos => photos::build(ctx),
        Section::Apps => apps::build(ctx),
        Section::Alerts => notifications::build(ctx),
        Section::Clipboard => clipboard::build(ctx),
        Section::Settings => settings::build(ctx),
    }
}
