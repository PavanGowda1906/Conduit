//! Controllers and stream numbers in Settings (`MirrorPreferencesSection` on the Mac).

use super::*;
use crate::embed::host;
use crate::mirror::at_open;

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
