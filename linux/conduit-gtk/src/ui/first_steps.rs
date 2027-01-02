//! The guide until a phone is paired (`UI/Home/FirstStepsView.swift` on the Mac): Home shows it in place of its cards,
//! Settings in place of the list of phones. What it says comes from `conduit_scrcpy::first_steps`; what is on the cable
//! and what is being done about it from [`crate::auto_pair`].

use crate::auto_pair;
use crate::design::icon::sym;
use crate::design::widgets::pixel::{self, PillButton, Role};
use crate::design::widgets::text;
use crate::state::{Changes, PairingActivity};
use crate::ui::{pairing, Ctx};
use conduit_scrcpy::first_steps::{self as steps, Action, Cable, PhoneMaker, Progress, Row, Work};
use gtk::{glib, prelude::*};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

/// Where the phone app is for a phone without a cable; the newest release.
const DOWNLOAD: &str = "https://github.com/PavanGowda1906/Conduit/releases/latest";
const USB_DEVICES: &str = "/sys/bus/usb/devices";

struct Guide {
    ctx: Ctx,
    list: gtk::Box,
    /// Where to get the phone app, for scanning.
    code: gtk::Box,
    ways: [gtk::Button; 2],
    shown: RefCell<Option<[Row; 3]>>,
    maker: Cell<Option<PhoneMaker>>,
    /// Looks who made what is plugged in, only while the guide can be seen.
    looking: RefCell<Option<glib::SourceId>>,
    /// The window was in front at the last look.
    in_front: Cell<bool>,
    /// This copy of Conduit brings the phone app; `None` until that was looked up.
    has_app: Cell<Option<bool>>,
}

fn vbox(gap: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, gap)
}

fn wrapped(s: &str, classes: &[&str]) -> gtk::Label {
    let l = text(s, classes);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l
}

/// What is possible with a phone whose screen is broken, behind a button.
fn broken_screen() -> gtk::Box {
    let words = vbox(8);
    words.set_visible(false);
    words.append(&wrapped(steps::BROKEN_INTRO, &["cg-body", "cg-ink-muted"]));
    for case in steps::BROKEN_CASES {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let dot = text("•", &["cg-body", "cg-ink-muted"]);
        dot.set_valign(gtk::Align::Start);
        line.append(&dot);
        line.append(&wrapped(case, &["cg-body", "cg-ink"]));
        words.append(&line);
    }
    words.append(&wrapped(steps::BROKEN_LATER, &["cg-body", "cg-ink-muted"]));
    let b = PillButton::new("", steps::BROKEN_TITLE, Role::Tonal).button;
    b.set_halign(gtk::Align::Start);
    let weak = words.downgrade();
    b.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            w.set_visible(!w.is_visible());
        }
    });
    let all = vbox(8);
    all.append(&b);
    all.append(&words);
    all
}

pub fn build(ctx: &Ctx) -> gtk::Widget {
    let root = vbox(14);
    root.append(&pixel::section_head("Set up your phone"));
    let list = pixel::group();
    root.append(&list);

    let code = vbox(8);
    code.set_visible(false);
    if let Some(picture) = pairing::texture_for(DOWNLOAD) {
        let p = gtk::Picture::for_paintable(&picture);
        p.set_size_request(168, 168);
        p.set_can_shrink(true);
        p.set_halign(gtk::Align::Start);
        p.set_alternative_text(Some("A code that opens the download page"));
        code.append(&p);
    }
    let address = wrapped(DOWNLOAD, &["cg-caption", "cg-ink-muted"]);
    address.set_selectable(true);
    code.append(&address);
    root.append(&code);

    // Without a cable.
    let other = vbox(8);
    other.append(&pixel::section_head("No cable?"));
    other.append(&wrapped(
        "Install Conduit on the phone from the download page, open it there, and pair over Wi-Fi. Both must be on the \
         same network.",
        &["cg-body", "cg-ink-muted"],
    ));
    let page = PillButton::new(sym::DOWNLOAD, "Get the phone app", Role::Tonal).button;
    let qr = PillButton::new("qr_code_2", "Pair with a QR code", Role::Tonal).button;
    let typed = PillButton::new(sym::KEYBOARD, "Pair with a code", Role::Tonal).button;
    let buttons = gtk::FlowBox::new();
    buttons.set_selection_mode(gtk::SelectionMode::None);
    // Its own way with Tab stops at a button that is off.
    buttons.set_focusable(false);
    buttons.set_halign(gtk::Align::Start);
    buttons.set_max_children_per_line(3);
    buttons.set_column_spacing(8);
    buttons.set_row_spacing(8);
    for b in [&page, &qr, &typed] {
        buttons.append(b);
        if let Some(cell) = b.parent() {
            cell.set_focusable(false);
        }
    }
    other.append(&buttons);
    root.append(&other);
    root.append(&broken_screen());

    let c = ctx.clone();
    qr.connect_clicked(move |_| pairing::present_qr(&c));
    let c = ctx.clone();
    typed.connect_clicked(move |_| pairing::present_code(&c));
    let weak = code.downgrade();
    page.connect_clicked(move |_| {
        if let Some(code) = weak.upgrade() {
            code.set_visible(!code.is_visible());
        }
    });

    let me = Rc::new(Guide {
        ctx: ctx.clone(),
        list,
        code,
        ways: [qr, typed],
        shown: RefCell::default(),
        maker: Cell::new(None),
        looking: RefCell::default(),
        in_front: Cell::new(true),
        has_app: Cell::new(None),
    });
    let weak = Rc::downgrade(&me);
    root.connect_map(move |_| {
        if let Some(g) = weak.upgrade() {
            g.watch_makers();
        }
    });
    let weak = Rc::downgrade(&me);
    root.connect_unmap(move |_| {
        if let Some(id) = weak.upgrade().and_then(|g| g.looking.take()) {
            id.remove();
        }
    });
    let weak = Rc::downgrade(&me);
    let id = ctx.state.listen(move |_, ch| {
        if ch.contains(Changes::USB | Changes::PAIRING | Changes::SETTINGS | Changes::CAPS) {
            let weak = weak.clone();
            // Not inside the update: it reads the state itself.
            glib::idle_add_local_once(move || {
                if let Some(g) = weak.upgrade() {
                    g.render();
                }
            });
        }
    });
    let state = Rc::clone(&ctx.state);
    let id = Cell::new(Some(id));
    let keep = Rc::clone(&me);
    root.connect_destroy(move |_| {
        if let Some(id) = keep.looking.take() {
            id.remove();
        }
        if let Some(id) = id.take() {
            state.unlisten(id);
        }
    });
    me.render();

    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(720);
    clamp.set_child(Some(&root));
    clamp.upcast()
}

impl Guide {
    fn watch_makers(self: &Rc<Self>) {
        self.look();
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local(Duration::from_secs(2), move || match weak.upgrade() {
            Some(g) => {
                g.look();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        if let Some(old) = self.looking.replace(Some(id)) {
            old.remove();
        }
    }

    /// The kernel's own list, a few bytes per device: it wakes nothing.
    fn look(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let ask = self.has_app.get();
        self.ctx.hub.spawn_blocking(
            move || (steps::plugged_in_maker(Path::new(USB_DEVICES)), ask.unwrap_or_else(|| auto_pair::phone_app().is_some())),
            move |(maker, has_app)| {
                if let Some(g) = weak.upgrade() {
                    g.looked(maker, has_app);
                }
            },
        );
    }

    fn looked(self: &Rc<Self>, maker: Option<PhoneMaker>, has_app: bool) {
        let known = self.has_app.replace(Some(has_app)).is_some();
        if self.maker.replace(maker) != maker || !known {
            self.render();
        }
        // The app can also get onto the phone some other way: ask it again when the user comes back here.
        let in_front = self.list.root().and_downcast::<gtk::Window>().is_some_and(|w| w.is_active());
        if in_front && !self.in_front.replace(in_front) {
            let (cable, work) = auto_pair::guide(&self.ctx, maker);
            if matches!(cable, Cable::NeedsApp { .. }) && work != Work::Installing {
                auto_pair::look_again(&self.ctx);
            }
        }
        self.in_front.set(in_front);
    }

    fn render(self: &Rc<Self>) {
        let idle = self.ctx.state.with(|d| d.pairing == PairingActivity::Idle);
        for b in &self.ways {
            b.set_sensitive(idle);
        }
        let (cable, work) = auto_pair::guide(&self.ctx, self.maker.get());
        // Not known for a moment at the start: the button then does nothing until it is.
        let rows = steps::rows(&cable, &work, self.has_app.get().unwrap_or(true));
        if self.shown.borrow().as_ref() == Some(&rows) {
            return;
        }
        while let Some(old) = self.list.first_child() {
            self.list.remove(&old);
        }
        // Not `pixel::mark_ends`: it leaves out what cannot be seen yet, and Home draws this before it shows it.
        for (i, row) in rows.iter().enumerate() {
            let w = self.row(row);
            pixel::toggle_class(&w, "px-first", i == 0);
            pixel::toggle_class(&w, "px-last", i + 1 == rows.len());
            self.list.append(&w);
        }
        self.shown.replace(Some(rows));
    }

    fn row(self: &Rc<Self>, r: &Row) -> gtk::Box {
        let now = r.progress == Progress::Now;
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        line.add_css_class("px-row");

        let mark = gtk::CenterBox::new();
        mark.add_css_class("px-circle");
        mark.add_css_class("px-small");
        pixel::toggle_class(&mark, "px-soft", now);
        mark.set_size_request(36, 36);
        mark.set_valign(gtk::Align::Start);
        if r.progress == Progress::Done {
            mark.set_center_widget(Some(&crate::design::icon::icon(sym::CHECK, 18, false)));
        } else {
            mark.set_center_widget(Some(&text(&(r.step as usize + 1).to_string(), &["cg-row-title", "cg-numeric"])));
        }
        line.append(&mark);

        let words = vbox(6);
        words.set_hexpand(true);
        words.set_valign(gtk::Align::Center);
        let title = wrapped(&r.title, &["cg-row-title", if r.progress == Progress::Later { "cg-ink-muted" } else { "cg-ink" }]);
        words.append(&title);
        if !r.detail.is_empty() {
            words.append(&wrapped(&r.detail, &["cg-body", if r.problem { "cg-ink" } else { "cg-ink-muted" }]));
        }
        for (i, to_do) in r.to_do.iter().enumerate() {
            let item = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let n = text(&format!("{}.", i + 1), &["cg-body", "cg-numeric", "cg-ink-muted"]);
            n.set_valign(gtk::Align::Start);
            item.append(&n);
            item.append(&wrapped(to_do, &["cg-body", "cg-ink"]));
            words.append(&item);
        }
        if let Some((action, label)) = &r.button {
            let symbol = match action {
                Action::Install | Action::Download => sym::DOWNLOAD,
                Action::Pair => sym::LINK,
                Action::ShowScreen => "smartphone",
                Action::CheckAgain => "",
            };
            let b = PillButton::new(symbol, label, Role::Primary).button;
            let (action, weak) = (*action, Rc::downgrade(self));
            b.connect_clicked(move |_| {
                if let Some(g) = weak.upgrade() {
                    g.run(action);
                }
            });
            let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            buttons.set_halign(gtk::Align::Start);
            buttons.set_margin_top(4);
            buttons.append(&b);
            if r.other_way {
                let other = PillButton::new("qr_code_2", "Another way", Role::Tonal).button;
                let weak = self.code.downgrade();
                other.connect_clicked(move |_| {
                    if let Some(code) = weak.upgrade() {
                        code.set_visible(true);
                    }
                });
                buttons.append(&other);
            }
            words.append(&buttons);
        }
        line.append(&words);
        if r.busy {
            let spinner = gtk::Spinner::new();
            spinner.set_valign(gtk::Align::Center);
            spinner.start();
            line.append(&spinner);
        }
        line
    }

    fn run(&self, action: Action) {
        match action {
            Action::CheckAgain => auto_pair::look_again(&self.ctx),
            Action::Install => auto_pair::install_app(),
            Action::Pair => auto_pair::pair_now(),
            Action::ShowScreen if crate::mirror::is_screen_running() => {}
            Action::ShowScreen => crate::mirror::toggle_screen(&self.ctx),
            Action::Download => self.code.set_visible(true),
        }
    }
}
