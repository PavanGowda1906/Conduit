//! Home: the old page until the new one is written.

use crate::design::mac::Page;
use crate::ui::Ctx;
use std::rc::Rc;

pub fn build(ctx: &Ctx) -> Rc<Page> {
    Page::fill("Home", &crate::ui::home::build(ctx), true)
}
