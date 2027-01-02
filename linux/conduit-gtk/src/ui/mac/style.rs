//! Styles of what appears over the pages (messages, questions, the switcher, search, pairing) and of
//! the settings page, on top of `design/mac/css.rs`. The widgets are shared with the old look, so the
//! `cg-*` names here give them the new one. Colours are the `@mac_*` ones.

use gtk::gdk;
use std::cell::Cell;

/// Loads the sheet once.
pub fn install() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    let Some(display) = gdk::Display::default() else { return };
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 8);
}

const CSS: &str = r#"
/* ---- Settings ---- */
.ms-note { font-size: 12.5px; color: @mac_mut; }
.ms-bad { font-size: 12.5px; color: @mac_red; }
.cs-warn-text { color: @mac_red; }
.ms-step { min-width: 24px; min-height: 24px; border-radius: 99px; background-color: @mac_ctl; color: @mac_ink; font-size: 12.5px; font-weight: 600; }
menubutton.ms-all > button { min-height: 36px; padding: 0 14px 0 12px; margin: 0; border: none; border-radius: 99px; background: none; box-shadow: none; color: @mac_ink; font-size: 13px; font-weight: 550; }
menubutton.ms-all > button:hover { background-color: @mac_hover; }
menubutton.ms-all > button:checked { background-color: @mac_sel; }
menubutton.ms-all > button:focus-visible { outline: 3px solid alpha(@mac_blue, 0.65); outline-offset: 1px; }
.cs-found { outline: 3px solid alpha(@mac_blue, 0.65); outline-offset: -3px; border-radius: 14px; }
dropdown.ms-choice > button {
  min-height: 32px; padding: 0 10px 0 14px; border: none; border-radius: 99px;
  background: none; background-color: @mac_ctl; box-shadow: none;
  color: @mac_ink; font-size: 13px; font-weight: 550;
}
dropdown.ms-choice > button:hover { background-image: linear-gradient(@mac_hover, @mac_hover); }
dropdown.ms-choice > button:focus-visible { outline: 3px solid alpha(@mac_blue, 0.65); outline-offset: 1px; }
dropdown.ms-choice > button arrow { min-width: 14px; min-height: 14px; color: @mac_mut; }
dropdown.ms-choice:disabled { opacity: 0.55; filter: none; }
dropdown.ms-choice > button:disabled { filter: none; color: @mac_ink; }
dropdown.ms-choice > popover > contents, popover.ms-find > contents, popover.cg-phones > contents {
  padding: 5px; border: none; border-radius: 11px;
  background: none; background-color: @mac_side; color: @mac_ink;
  box-shadow: 0 0 0 1px @mac_line, 0 10px 34px rgba(0,0,0,.30);
}
popover.ms-find > contents { padding: 10px; border-radius: 14px; }
dropdown.ms-choice > popover listview { background: none; padding: 0; color: @mac_ink; }
dropdown.ms-choice > popover listview > row { min-height: 28px; padding: 0 10px; border-radius: 7px; font-size: 13.5px; font-weight: 400; background: none; color: @mac_ink; }
dropdown.ms-choice > popover listview > row:hover, dropdown.ms-choice > popover listview > row:focus-visible { background-color: @mac_blue; color: @mac_on_blue; outline: none; }
button.cs-keycap {
  min-height: 30px; padding: 0 8px; border: none; border-radius: 8px;
  background: none; background-color: @mac_sel; box-shadow: none; color: @mac_ink; font-size: 13px;
}
button.cs-keycap:hover { background-color: @mac_press; }
button.cs-keycap.cs-recording { background-color: alpha(@mac_blue, 0.24); box-shadow: inset 0 0 0 2px @mac_blue; }
button.cs-keycap:focus-visible { outline: 3px solid alpha(@mac_blue, 0.65); outline-offset: 1px; }
button.cs-keycap .keycap {
  min-width: 0; min-height: 0; padding: 0 1px; margin: 0; border: none; border-radius: 0;
  background: none; box-shadow: none; color: @mac_ink;
  font-family: "Inter Variable", "Inter", sans-serif; font-size: 13px; font-weight: 500;
}

/* ---- Lists one searches in: all settings, Ctrl+K ---- */
list.ms-list { background: none; color: @mac_ink; }
list.ms-list > row { min-height: 34px; padding: 0 10px; border-radius: 8px; background: none; color: @mac_ink; outline: none; }
list.ms-list > row:hover { background-color: @mac_hover; }
list.ms-list > row:selected, list.ms-list > row:focus-visible { background-color: @mac_blue; color: @mac_on_blue; }
list.ms-list > row:selected label, list.ms-list > row:selected mac-icon,
list.ms-list > row:focus-visible label, list.ms-list > row:focus-visible mac-icon { color: @mac_on_blue; }
.cg-cmd-scrim { background: none; background-color: rgba(0,0,0,.18); }
.mc-panel {
  padding: 8px; border-radius: 18px;
  background-color: @mac_side; color: @mac_ink;
  box-shadow: 0 0 0 1px @mac_line, 0 24px 70px rgba(0,0,0,.42);
  font-family: "Inter Variable", "Inter", sans-serif;
}
entry.mc-entry {
  min-height: 44px; padding: 0 10px; border: none; border-radius: 0; outline: none;
  background: none; box-shadow: none; color: @mac_ink; font-size: 18px; font-weight: 400;
}
entry.mc-entry:focus-within { box-shadow: none; outline: none; }
entry.mc-entry > image { color: @mac_mut; margin-right: 6px; }
entry.mc-entry > text > placeholder { color: @mac_mut; opacity: 1; }
.mc-panel list.ms-list > row { min-height: 40px; }

/* ---- Phone switcher ---- */
popover.cg-phones > contents { padding: 6px; border-radius: 14px; }
button.cg-ph-main {
  min-height: 50px; padding: 0 10px; border: none; border-radius: 9px;
  background: none; box-shadow: none; color: @mac_ink; font-weight: 400;
}
button.cg-ph-main:hover { background-color: @mac_hover; }
button.cg-ph-main:active { background-color: @mac_sel; }
.cg-ph-name { font-size: 13.5px; font-weight: 600; }
.cg-ph-line, .cg-ph-battery { font-size: 12.5px; color: @mac_mut; }
.cg-ph-battery.cg-stale { opacity: 0.6; }
.cg-ph-dot { min-width: 7px; min-height: 7px; border-radius: 99px; background: none; box-shadow: inset 0 0 0 1.5px @mac_mut; }
.cg-ph-dot.cg-here { background-color: @mac_mut; box-shadow: none; }
.cg-ph-dot.cg-live { background-color: @mac_green; box-shadow: none; }
menubutton.cg-ph-more > button.toggle {
  min-width: 32px; min-height: 32px; padding: 0; border: none; border-radius: 99px;
  background: none; box-shadow: none; color: @mac_mut;
}
menubutton.cg-ph-more > button.toggle:hover, menubutton.cg-ph-more > button.toggle:checked { background-color: @mac_sel; color: @mac_ink; }
button.cg-ph-menu {
  min-height: 32px; padding: 0 10px; border: none; border-radius: 7px;
  background: none; box-shadow: none; color: @mac_ink; font-size: 13.5px; font-weight: 400;
}
button.cg-ph-menu:hover { background-color: @mac_hover; }
button.cg-ph-menu.cg-danger, button.cg-ph-menu.cg-danger mac-icon { color: @mac_red; }
button.cg-ph-main:focus-visible, button.cg-ph-menu:focus-visible, menubutton.cg-ph-more > button.toggle:focus-visible {
  outline: 3px solid alpha(@mac_blue, 0.65); outline-offset: -3px;
}
button.cg-ph-menu label { font-size: 13.5px; font-weight: 400; }
.cg-ph-rule { min-height: 1px; margin: 5px 10px; background-color: @mac_line; }
.cg-ph-note { font-size: 12.5px; color: @mac_mut; }
/* The same list as a card of rows. */
.ms-phones .cg-ph-row { border-bottom: 1px solid @mac_line; padding-right: 8px; }
.ms-phones button.cg-ph-main { min-height: 52px; padding: 0 14px; border-radius: 0; }
.ms-phones button.cg-ph-menu { min-height: 52px; padding: 0 14px; border-radius: 0; }
.ms-phones .cg-ph-rule { min-height: 0; margin: 0; }
.ms-phones { border-radius: 14px; }

/* ---- Messages and alerts ---- */
toastoverlay.cg-toasts > toast {
  margin: 14px; min-height: 40px; padding: 4px 6px 4px 14px;
  border: none; border-radius: 14px;
  background: none; background-color: @mac_side; color: @mac_ink;
  box-shadow: 0 0 0 1px @mac_line, 0 10px 34px rgba(0,0,0,.30);
  font-family: "Inter Variable", "Inter", sans-serif; font-size: 13.5px;
}
toastoverlay.cg-toasts > toast .heading { font-size: 13.5px; font-weight: 500; color: @mac_ink; }
toastoverlay.cg-toasts > toast button {
  min-height: 30px; padding: 0 13px; margin: 0; border: none; border-radius: 99px;
  background: none; background-color: @mac_ctl; box-shadow: none;
  color: @mac_ink; font-size: 13px; font-weight: 550;
}
toastoverlay.cg-toasts > toast button:hover { background-image: linear-gradient(@mac_hover, @mac_hover); }
toastoverlay.cg-toasts > toast button.circular { min-width: 28px; min-height: 28px; padding: 0; background-color: transparent; color: @mac_mut; }
toastoverlay.cg-toasts > toast button.circular:hover { background-color: @mac_hover; color: @mac_ink; }
toastoverlay.cg-toasts > toast button:focus-visible { outline: 3px solid alpha(@mac_blue, 0.65); outline-offset: 1px; }
toastoverlay.cg-toasts > toast button.cg-toast-main { background-color: @mac_blue; color: @mac_on_blue; }
.cg-toast-alert { padding: 9px 0; }
.cg-toast-face { border-radius: 10px; }
.cg-toast-code { padding: 6px 6px 6px 14px; border-radius: 12px; background-color: @mac_ctl; }
.cg-toast-digits { font-size: 22px; font-weight: 600; letter-spacing: 2.5px; font-feature-settings: "tnum"; color: @mac_ink; }
.cg-toast-title { font-size: 14.5px; font-weight: 700; color: @mac_ink; }
.cg-toast-line { font-size: 13px; color: @mac_ink; }
.cg-toast-meta { font-size: 12px; font-weight: 400; color: @mac_mut; }
toastoverlay.cg-toasts > toast .cg-call-actions button.cg-call-answer { background-color: #1F8A3B; color: white; }
toastoverlay.cg-toasts > toast .cg-call-actions button.cg-call-end { background-color: #D9342B; color: white; }
toastoverlay.cg-toasts > toast .cg-call-actions button:disabled { opacity: 0.45; }

/* ---- Questions ---- */
window.mac-window dialog.alert sheet, window.mac-window dialog.alert floating-sheet > sheet {
  background-color: @mac_bg; color: @mac_ink; border-radius: 18px;
  font-family: "Inter Variable", "Inter", sans-serif; font-size: 13.5px;
  box-shadow: 0 0 0 1px @mac_line, 0 24px 70px rgba(0,0,0,.42);
}
window.mac-window dialog.alert .message-area { padding: 24px 24px 12px 24px; border-spacing: 8px; }
window.mac-window dialog.alert .heading-bin label { font-size: 16px; font-weight: 650; letter-spacing: -0.2px; }
window.mac-window dialog.alert .body { font-size: 13.5px; color: @mac_mut; }
window.mac-window dialog.alert .response-area { padding: 12px 20px 20px 20px; border-spacing: 8px; }
window.mac-window dialog.alert .response-area > button {
  min-height: 32px; padding: 0 16px; border: none; border-radius: 99px;
  background: none; background-color: @mac_ctl; box-shadow: none;
  color: @mac_ink; font-size: 13px; font-weight: 550;
}
window.mac-window dialog.alert .response-area > button:hover { background-image: linear-gradient(@mac_hover, @mac_hover); }
window.mac-window dialog.alert .response-area > button.suggested, window.mac-window dialog.alert .response-area > button.suggested-action { background-color: @mac_blue; color: @mac_on_blue; }
window.mac-window dialog.alert .response-area > button.destructive, window.mac-window dialog.alert .response-area > button.destructive-action { background-color: #D9342B; color: white; }
window.mac-window dialog.alert .response-area > button:disabled { opacity: 0.45; }
window.mac-window dialog.alert .response-area > button:focus-visible { outline: 3px solid alpha(@mac_blue, 0.65); outline-offset: 1px; }
window.mac-window dialog.alert entry, window.mac-window dialog.alert textview {
  min-height: 32px; padding: 0 10px; border: none; border-radius: 8px; outline: none;
  background: none; background-color: @mac_sel; box-shadow: none; color: @mac_ink; font-size: 13.5px;
}
window.mac-window dialog.alert entry:focus-within { box-shadow: 0 0 0 3px alpha(@mac_blue, 0.65); }

/* ---- Pairing ---- */
dialog.mac-dialog headerbar, dialog.mac-dialog toolbarview, dialog.mac-dialog scrolledwindow, dialog.mac-dialog viewport {
  background: none; box-shadow: none; color: @mac_ink;
}
dialog.mac-dialog headerbar button.close > image { background: none; background-color: @mac_ctl; color: @mac_ink; box-shadow: none; }
.mp-card { background-color: #FFFFFF; border-radius: 14px; padding: 6px; box-shadow: 0 0 0 1px @mac_line; }
.mp-wait { background-color: @mac_ctl; border-radius: 14px; }
.mp-side { background-color: @mac_card; border-radius: 14px; }
.cg-pair-timer { font-size: 22px; font-weight: 650; letter-spacing: -0.5px; font-feature-settings: "tnum"; color: @mac_ink; }
.cg-pair-digit {
  min-width: 30px; min-height: 44px; border-radius: 8px; background-color: @mac_ctl; color: @mac_ink;
  font-family: "Inter Variable", "Inter", sans-serif; font-feature-settings: "tnum"; font-size: 24px; font-weight: 600; box-shadow: none;
}
.cg-pair-dot { min-width: 22px; min-height: 22px; border-radius: 99px; background-color: @mac_ctl; color: @mac_mut; box-shadow: none; }
.cg-pair-dot-num { font-size: 12px; font-weight: 600; font-feature-settings: "tnum"; }
.cg-pair-dot.cg-current { background-color: @mac_blue; color: @mac_on_blue; box-shadow: none; }
.cg-pair-dot.cg-done { background-color: @mac_green; color: white; box-shadow: none; }
.cg-pair-dot.cg-failed { background-color: @mac_red; color: white; box-shadow: none; }
.cg-pair-dot.cg-done mac-icon { color: white; }
.cg-pair-step { font-size: 13px; font-weight: 450; color: @mac_mut; }
.cg-pair-step.cg-current, .cg-pair-step.cg-failed { color: @mac_ink; font-weight: 600; }
.cg-pair-step.cg-done { color: @mac_ink; }
.cg-pair-line { min-height: 1px; border-radius: 0; background-color: @mac_track; }
.cg-pair-line.cg-done { background-color: @mac_track; }
.cg-pair-bead { border-radius: 99px; background: none; background-color: @mac_green; color: white; box-shadow: none; }
.cg-pair-bead mac-icon { color: white; }
.mp-bad { border-radius: 99px; background-color: @mac_ctl; color: @mac_mut; }
.cg-pair-error { color: @mac_red; }
entry.cg-pair-entry { font-family: "Google Sans Code", monospace; font-size: 13px; }
.cg-pair-field-ring { border-radius: 8px; }
.cg-pair-field-ring.cg-error { box-shadow: 0 0 0 2px @mac_red; }

/* ---- "Controlled by ..." in the toolbar ---- */
.cg-remote-indicator, .cg-call-indicator { padding: 2px 3px 2px 10px; border-radius: 99px; background: none; background-color: alpha(@mac_orange, 0.20); box-shadow: none; }
"#;

#[cfg(test)]
mod tests {
    use super::CSS;
    use crate::design::mac::{css, Palette};

    #[test]
    fn braces_match_and_every_colour_exists() {
        assert_eq!(CSS.matches('{').count(), CSS.matches('}').count());
        let base = css::stylesheet(&Palette::of(true));
        for part in CSS.split("@mac_").skip(1) {
            let name: String = part.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            assert!(base.contains(&format!("@define-color mac_{name} ")), "{name}");
        }
    }

    /// The blue is light in the dark look.
    #[test]
    fn nothing_white_is_written_on_the_blue() {
        for sheet in [CSS, crate::ui::mac::apps_css::SHEET] {
            for rule in sheet.split('}').filter(|r| r.contains("background-color: @mac_blue;")) {
                assert!(!rule.contains("color: white"), "{rule}");
            }
        }
    }
}
