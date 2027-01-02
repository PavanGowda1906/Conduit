//! Controllers and stream numbers in Settings (`MirrorPreferencesSection` on the Mac).

use super::*;
use crate::embed::host;
use crate::mirror::{at_open, broken};

pub(crate) fn when_app_opens_row(ctx: &Ctx) -> gtk::ListBoxRow {
    let on = at_open::wanted(&ctx.settings.borrow().extra);
    switch_row(
        ctx,
        "mirror_when_app_opens",
        sym::SCREEN,
        "Turn on Mirror when app opens",
        "Open Conduit, and the phone's screen comes by itself once the phone is connected. Also after you log in, if Conduit opens then",
        on,
        |s, v| at_open::set_wanted(&mut s.extra, v),
        |_, _| {},
    )
}

/// For the look without "Set up your phone", which has this switch too. There is none without a phone.
pub(crate) fn broken_screen_row(ctx: &Ctx) -> gtk::ListBoxRow {
    let (r, sw) = plain_switch_row("broken_screen", "mobile_off", broken::TITLE, "", false);
    let row = r.row.clone();
    let following = Rc::new(Cell::new(false));
    let show = {
        let (ctx, sw, following) = (ctx.clone(), sw.downgrade(), Rc::clone(&following));
        move || {
            let Some(sw) = sw.upgrade() else { return };
            let on = broken::is_on(&ctx);
            r.row.set_visible(on.is_some());
            let on = on == Some(true);
            r.set_subtitle(&if on { broken::when_on(None) } else { broken::WHEN_OFF.into() });
            following.set(true);
            sw.set_active(on);
            following.set(false);
        }
    };
    show();
    let id = ctx.state.listen(move |_, ch| {
        if ch.contains(Changes::SETTINGS | Changes::PAIRING) {
            show();
        }
    });
    let (state, id) = (Rc::clone(&ctx.state), Cell::new(Some(id)));
    row.connect_destroy(move |_| {
        if let Some(id) = id.take() {
            state.unlisten(id);
        }
    });
    let ctx = ctx.clone();
    sw.connect_active_notify(move |sw| {
        if !following.get() {
            let (ctx, on) = (ctx.clone(), sw.is_active());
            glib::idle_add_local_once(move || broken::switch(&ctx, on));
        }
    });
    row
}

pub(super) fn rows(ctx: &Ctx, list: &gtk::ListBox) {
    let on = host::passes_gamepads(&ctx.settings.borrow().extra);
    list.append(&switch_row(
        ctx,
        "game_controllers",
        "sports_esports",
        "Game controllers",
        "A controller on this computer also plays on the phone, while the phone's window is in front. In PC Mode from Android 15 on",
        on,
        |s, v| host::set_passes_gamepads(&mut s.extra, v),
        |_, _| {},
    ));
    list.append(&stream_numbers_row(ctx));
}

pub(crate) fn stream_numbers_row(ctx: &Ctx) -> gtk::ListBoxRow {
    let on = meter::wanted(&ctx.settings.borrow().extra);
    switch_row(
        ctx,
        "stream_meter",
        sym::SPEED,
        "Show stream numbers",
        "Frame rate, delay and bit rate of the phone's screen and PC Mode, over the picture",
        on,
        |s, v| meter::set_wanted(&mut s.extra, v),
        |_, _| {},
    )
}
