//! Phone: numbers and start, captures, notifications, drop zone (`mirror::mac`).

use crate::design::mac::Page;
use crate::ui::Ctx;
use std::rc::Rc;

pub fn build(ctx: &Ctx) -> Rc<Page> {
    crate::mirror::phone_page(ctx)
}
