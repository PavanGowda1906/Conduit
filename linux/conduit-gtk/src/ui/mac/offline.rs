//! A page without a phone: what is missing, why, and the one step that helps. The texts and steps are
//! the ones of the old pages (`ui::alerts::offline_copy`), so both looks always say the same.

use crate::design::mac::{button, empty, primary};
use crate::state::NextStep;
use crate::ui::alerts::{offline_copy, run_step, step_label, Link};
use crate::ui::{pairing, Ctx};
use gtk::prelude::*;
use std::cell::RefCell;

type Said = (String, String, NextStep, Option<&'static str>);

pub(crate) struct Offline {
    pub(crate) root: gtk::Box,
    ctx: Ctx,
    path: &'static str,
    what: &'static str,
    said: RefCell<Option<Said>>,
}

impl Offline {
    /// `what` completes "its … show up here".
    pub(crate) fn new(ctx: &Ctx, path: &'static str, what: &'static str) -> Offline {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_vexpand(true);
        root.set_visible(false);
        Offline { root, ctx: ctx.clone(), path, what, said: RefCell::new(None) }
    }

    /// Shows what `link` means, or nothing while the start-up is still finding out.
    pub(crate) fn update(&self, link: Link) {
        self.root.set_opacity(if link == Link::Starting { 0.0 } else { 1.0 });
        let now: Said = self.ctx.state.with(|d| {
            let (title, body, step) = offline_copy(d, link, self.what);
            (title, body, step, step_label(d))
        });
        if self.said.borrow().as_ref() == Some(&now) {
            return;
        }
        while let Some(c) = self.root.first_child() {
            self.root.remove(&c);
        }
        let (title, body, step, label) = &now;
        let view = empty(self.path, title, body, None);
        view.set_vexpand(true);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_halign(gtk::Align::Center);
        row.set_margin_top(14);
        let add = |b: gtk::Button, f: fn(&Ctx)| {
            let ctx = self.ctx.clone();
            b.connect_clicked(move |_| f(&ctx));
            row.append(&b);
        };
        if *step == NextStep::Pair {
            add(primary("Pair a phone", None), pairing::present_qr);
            add(button("Pair with a code", None, Default::default()), pairing::present_code);
        } else {
            if let Some(l) = label {
                add(primary(l, None), run_step);
            }
            add(button("Connection settings", None, Default::default()), |c| {
                crate::ui::settings::show_category(c, "connection");
            });
        }
        view.append(&row);
        self.root.append(&view);
        self.said.replace(Some(now));
    }
}
