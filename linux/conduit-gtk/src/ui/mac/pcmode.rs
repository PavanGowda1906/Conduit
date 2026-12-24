//! PC Mode: the old page until the new one is written.

use crate::design::mac::Page;
use crate::ui::Ctx;
use std::rc::Rc;

pub fn build(ctx: &Ctx) -> Rc<Page> {
    Page::fill("PC Mode", &crate::ui::pcmode::build(ctx), true)
}
