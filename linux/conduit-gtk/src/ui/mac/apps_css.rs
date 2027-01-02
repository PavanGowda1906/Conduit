//! What Apps, Notifications and Clipboard need besides the shared sheet (`design::mac::css`), in its
//! colours. Loaded once, when the first of these pages opens.

use adw::prelude::*;
use std::cell::Cell;

pub(super) const SHEET: &str = r#"
/* ---- Apps ---- */
listview.mac-app-list { background: none; color: @mac_ink; padding: 7px 24px 24px 24px; }
listview.mac-app-list.narrow { padding: 7px 18px 24px 18px; }
listview.mac-app-list > row { padding: 0; margin: 0; background: none; outline: none; border-radius: 0; }
.mac-shelf { padding: 6px; }
button.mac-app-cell { padding: 8px 4px 4px 4px; margin: 0 2px; border: none; border-radius: 12px; background: none; box-shadow: none; color: @mac_ink; font-weight: 400; }
button.mac-app-cell:hover { background-color: @mac_hover; }
button.mac-app-cell:active { background-color: @mac_sel; }
button.mac-app-cell.first { background-color: @mac_sel; }
button.mac-app-cell:focus-visible { outline: 3px solid alpha(@mac_blue, 0.65); outline-offset: -2px; }
button.mac-ib.mac-app-more { min-width: 26px; min-height: 26px; margin: 3px 5px 0 0; opacity: 0; color: @mac_ink; background-color: @mac_ctl; }
overlay:hover > button.mac-ib.mac-app-more { opacity: 1; }
.mac-drop-over { margin: 8px 18px 18px 18px; border: 2px dashed @mac_link; border-radius: 14px; background-color: alpha(@mac_bg, 0.94); color: @mac_ink; }
list.mac-list.compact > row, list.mac-list.compact > row:first-child { min-height: 36px; }
list.mac-list.compact > row > box { padding: 4px 14px; }
.mac-chip { padding: 2px 9px; border-radius: 99px; background-color: @mac_ctl; font-size: 12px; }

/* ---- Notifications ---- */
button.mac-pick { min-height: 34px; padding: 0 10px; border: none; border-radius: 8px; background: none; box-shadow: none; color: @mac_ink; font-size: 13.5px; font-weight: 400; }
button.mac-pick:hover { background-color: @mac_hover; }
button.mac-pick.on { background-color: @mac_sel; font-weight: 600; }
button.mac-pick:focus-visible, button.mac-fold-row:focus-visible, button.mac-more-row:focus-visible { outline: 3px solid alpha(@mac_blue, 0.65); outline-offset: -2px; }
.mac-note { padding: 9px 14px 11px 14px; min-height: 34px; }
.mac-note flowboxchild { padding: 0; }
.mac-note.can:hover .mac-age { opacity: 0; }
.mac-note + .mac-note { border-top: 1px solid @mac_line; }
.mac-quiet .mac-note { border-top: 1px solid @mac_line; }
.mac-note:hover { background-color: alpha(@mac_ink, 0.025); }
button.mac-btn.compact { min-height: 28px; padding: 0 12px; font-size: 12.5px; }
button.mac-ib.mac-x { min-width: 24px; min-height: 24px; margin: -5px -6px; color: @mac_mut; opacity: 0; }
.mac-note:hover button.mac-ib.mac-x, button.mac-ib.mac-x:focus-visible, button.mac-ib.mac-x:disabled { opacity: 1; }
button.mac-more-row, button.mac-fold-row { min-height: 36px; padding: 0 14px; border: none; border-radius: 0; background: none; box-shadow: none; color: @mac_link; font-size: 13px; font-weight: 400; }
button.mac-more-row { border-top: 1px solid @mac_line; }
button.mac-more-row:hover, button.mac-fold-row:hover { background-color: @mac_hover; }
menubutton.mac-which > button { min-height: 32px; padding: 0 14px; border: none; border-radius: 99px; background: none; background-color: @mac_ctl; box-shadow: none; color: @mac_ink; font-size: 13px; font-weight: 550; }
menubutton.mac-which > button:hover { background-image: linear-gradient(@mac_hover, @mac_hover); }
menubutton.mac-which > button:focus-visible { outline: 3px solid alpha(@mac_blue, 0.65); }
button.mac-fold-row { min-height: 44px; color: @mac_ink; font-size: 13.5px; }
.mac-code { font-size: 14px; font-weight: 600; letter-spacing: 1.5px; font-feature-settings: "tnum"; }
.mac-step { min-width: 22px; min-height: 22px; border-radius: 99px; background-color: @mac_ctl; font-size: 12px; font-weight: 600; }

/* ---- Questions (`ui::alerts::confirm`) ---- */
dialog.mac-ask { font-family: "Inter Variable", "Inter", sans-serif; }
dialog.mac-ask sheet, dialog.mac-ask floating-sheet > sheet { background-color: @mac_side; border-radius: 18px; }
dialog.mac-ask .response-area > button, dialog.mac-ask .response-area button { min-height: 32px; padding: 0 14px; border: none; border-radius: 99px; background: none; background-color: @mac_ctl; box-shadow: none; color: @mac_ink; font-size: 13px; font-weight: 550; }
dialog.mac-ask .response-area button.destructive, dialog.mac-ask .response-area button.destructive-action { background-color: #D9342B; color: white; }
dialog.mac-ask .response-area button.suggested, dialog.mac-ask .response-area button.suggested-action { background-color: @mac_blue; color: @mac_on_blue; }

/* ---- Clipboard ---- */
.mac-clip { font-size: 15px; }
.mac-clip.hidden { letter-spacing: 1.5px; }
.mac-clip.none { font-size: 13.5px; color: @mac_mut; }
"#;

/// Gives a question (`adw::AlertDialog`) the new look. Does nothing in the old one.
pub(crate) fn question(d: &adw::AlertDialog) {
    if crate::design::mac::enabled() {
        install();
        d.add_css_class("mac-ask");
    }
}

/// Above the shared sheet, so what is meant for one page wins there.
pub(super) fn install() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    let Some(display) = gtk::gdk::Display::default() else { return };
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let provider = gtk::CssProvider::new();
    provider.load_from_string(SHEET);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 7);
}
