//! Camera: numbers and start, lens, webcam, what was taken (`mirror::mac`).

use crate::design::mac::Page;
use crate::ui::Ctx;
use std::rc::Rc;

pub fn build(ctx: &Ctx) -> Rc<Page> {
    crate::mirror::camera_page(ctx)
}
