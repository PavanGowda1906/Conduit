//! The "Mirror" part of Settings: controllers and stream numbers (`MirrorPreferencesSection` on the Mac).

use super::*;
use crate::embed::host;

pub(super) fn group(ctx: &Ctx) -> gtk::Widget {
    let (root, _) = section("Mirror");
    let list = switch_list();
    let on = host::passes_gamepads(&ctx.settings.borrow().extra);
    list.append(&switch_row(
        ctx,
        "game_controllers",
        "sports_esports",
        "Game Controllers",
        "A controller connected to this computer also works on the phone while Conduit's window with the phone is in front. PC Mode and Flex Display need Android 15. A scrcpy window, also of an app, takes none",
        on,
        |s, v| host::set_passes_gamepads(&mut s.extra, v),
        |_, _| {},
    ));
    list.append(&stream_numbers_row(ctx));
    root.append(&list);
    root.upcast()
}

pub(crate) fn stream_numbers_row(ctx: &Ctx) -> gtk::ListBoxRow {
    let on = meter::wanted(&ctx.settings.borrow().extra);
    switch_row(
        ctx,
        "stream_meter",
        sym::SPEED,
        "Show Stream Numbers",
        "Frame rate, delay, bit rate and route of a running Mirror or PC Mode, on Mirror & Camera and over the picture",
        on,
        |s, v| meter::set_wanted(&mut s.extra, v),
        |_, _| {},
    )
}
