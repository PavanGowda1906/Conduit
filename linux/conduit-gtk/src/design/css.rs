//! The Lens stylesheet: a pure function of the palette ([`ThemeRoles`]), the resolved
//! [`GlassTokens`] / [`LensTokens`] and the motion preference, unit-tested without a display.
//!
//! Loaded at `STYLE_PROVIDER_PRIORITY_APPLICATION + 2`, above the theme crate's provider (`+1`).
//! Rules are on `cg-*` classes or scoped under `window.cg-glass-window`, so windows that do not
//! opt in keep the plain PixelOS look. CSS never fakes blur (`backdrop-filter` does not exist in
//! GTK): the glass itself is drawn by [`super::material::GlassSurface`]; CSS supplies type, ink,
//! state layers, tonal fills and the controls that sit on glass.

use super::tokens::{self, lens_type, Face, GlassTokens, LensTokens, Rgba, FONT_STACK, MONO_STACK};
use crate::theme::roles::ThemeRoles;
use std::fmt::Write;

/// Inputs besides colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CssOptions {
    /// `gtk-enable-animations`. When false every `cg-*` transition and animation is removed.
    pub animations: bool,
}

impl Default for CssOptions {
    fn default() -> Self {
        CssOptions { animations: true }
    }
}

/// Builds the stylesheet (Lens tokens derived from `r` and `t.level`).
pub fn stylesheet(r: &ThemeRoles, t: &GlassTokens, opts: CssOptions) -> String {
    let lens = LensTokens::new(r, t.level);
    stylesheet_lens(r, t, &lens, opts)
}

/// Builds the stylesheet from already-resolved Lens tokens.
pub fn stylesheet_lens(r: &ThemeRoles, t: &GlassTokens, l: &LensTokens, opts: CssOptions) -> String {
    let mut css = String::with_capacity(24 * 1024);
    let white = crate::theme::color::Rgb::WHITE;
    let solid = t.level == super::glass::GlassLevel::Solid;
    // Tonal fills used by CSS-only surfaces (cards, tiles, chips).
    let card = if solid { Rgba::new(l.solid, l.solidity.card) } else { Rgba::new(white, if l.is_dark { 0.06 } else { 0.55 }) };
    let card_inner = if solid { Rgba::new(l.inner, l.solidity.inner) } else { l.tile };
    let rim = if solid { Rgba::TRANSPARENT } else { l.rim_light };
    // Under the pointer, and chips, tracks and search fields.
    let raised = if solid { Rgba::new(l.raised, l.solidity.raised) } else { Rgba::new(l.ink, 0.13) };
    let quiet = if solid { Rgba::new(l.quiet, l.solidity.quiet) } else { Rgba::new(l.ink, 0.07) };
    let lift = if l.is_dark { (0.36, 0.20) } else { (0.14, 0.06) };
    let defs: Vec<(&str, String)> = vec![
        // Lens names.
        ("cg_base", l.base.hex()),
        ("cg_scrim", l.scrim.css()),
        ("cg_ink_strong", l.ink_strong.hex()),
        ("cg_ink", l.ink.hex()),
        ("cg_ink_body", l.ink_body.hex()),
        ("cg_ink_muted", l.ink_muted.hex()),
        ("cg_ink_faint", l.ink_faint.hex()),
        ("cg_lens_accent", l.accent.hex()),
        ("cg_on_accent", l.on_accent.hex()),
        ("cg_accent_hover", l.accent_hover.hex()),
        ("cg_accent_pressed", l.accent_pressed.hex()),
        ("cg_accent_ink", r.primary.ensuring_contrast(4.5, if solid { l.inner } else { l.solid }).hex()),
        ("cg_accent_soft", l.accent_soft.css()),
        ("cg_accent_soft_hover", l.accent_soft_hover.css()),
        ("cg_accent_soft_ink", l.accent_soft_ink.hex()),
        ("cg_accent_line", l.accent_line.css()),
        ("cg_state_hover", l.hover.css()),
        ("cg_state_pressed", l.pressed.css()),
        ("cg_state_selected", l.selected.css()),
        ("cg_rim", rim.css()),
        ("cg_rim_soft", Rgba::new(rim.rgb, rim.a * 0.45).css()),
        ("cg_shade", l.shade.css()),
        ("cg_track_off", l.track.css()),
        ("cg_tile", card_inner.css()),
        ("cg_raised", raised.css()),
        ("cg_quiet", quiet.css()),
        ("cg_bevel", Rgba::new(white, if solid { 0.0 } else { 1.0 }).css()),
        ("cg_lift", Rgba::new(crate::theme::color::Rgb::BLACK, lift.0).css()),
        ("cg_lift_edge", Rgba::new(crate::theme::color::Rgb::BLACK, lift.1).css()),
        ("cg_solid", l.solid.hex()),
        ("cg_solid_high", l.solid_high.hex()),
        ("cg_lens_shadow", l.shadow.css()),
        // Legacy names, now Lens values.
        ("cg_window", t.window.css()),
        ("cg_card", card.css()),
        ("cg_card_inner", card_inner.css()),
        ("cg_highlight", rim.css()),
        ("cg_sheen", t.sheen.css()),
        ("cg_sheen_end", Rgba::new(t.sheen.rgb, 0.0).css()),
        ("cg_shadow", l.shadow.css()),
        ("cg_shadow_soft", Rgba::new(l.shadow.rgb, l.shadow.a * 0.5).css()),
        ("cg_hero", l.accent_soft.css()),
        ("cg_hero_fg", l.ink.hex()),
        ("cg_float", if solid { Rgba::opaque(l.solid_high) } else { Rgba::new(l.glass_tint, 0.92) }.css()),
        ("cg_hover", l.hover.css()),
        ("cg_pressed", l.pressed.css()),
        ("cg_text", l.ink.hex()),
        ("cg_text_variant", l.ink_muted.hex()),
        ("cg_accent_bg", l.accent.hex()),
        ("cg_accent_fg", l.on_accent.hex()),
        ("cg_accent", l.accent.hex()),
        ("cg_track", l.track.css()),
        ("cg_outline", t.outline.hex()),
        ("cg_outline_variant", r.outline_variant.hex()),
        ("cg_secondary_bg", l.accent_soft.css()),
        ("cg_secondary_fg", l.accent_soft_ink.hex()),
        ("cg_error", r.error.hex()),
        ("cg_error_bg", r.error_container.hex()),
        ("cg_error_fg", r.on_error_container.hex()),
    ];
    let _ = writeln!(
        css,
        "/* Conduit Lens: level {:?}, {} */",
        t.level,
        if t.is_dark { "dark" } else { "light" }
    );
    for (name, value) in &defs {
        let _ = writeln!(css, "@define-color {name} {value};");
    }

    let _ = writeln!(
        css,
        "window.cg-glass-window, window.cg-glass-window.background {{ background-color: @cg_window; color: @cg_ink; font-family: {FONT_STACK}; }}"
    );
    // The theme gives popovers its own face again.
    let _ = writeln!(css, "window.cg-glass-window popover > contents {{ font-family: {FONT_STACK}; }}");
    css.push_str("window.cg-glass-window.cg-has-ambient, window.cg-glass-window.cg-has-ambient.background { background-color: transparent; }\n");
    css.push_str(WINDOW_CHROME);

    // Typography.
    let _ = writeln!(css, ".cg-font {{ font-family: {FONT_STACK}; }}");
    let _ = writeln!(css, ".cg-code {{ font-family: {MONO_STACK}; font-feature-settings: \"tnum\"; }}");
    // Readouts keep the interface face, with figures that do not jump about.
    css.push_str(".cg-numeric { font-feature-settings: \"tnum\"; }\n");
    for role in lens_type::ALL {
        let family = match role.face {
            Face::Sans => FONT_STACK,
            Face::Code => MONO_STACK,
        };
        let mut extra = String::new();
        if role.face == Face::Code {
            extra.push_str(" font-feature-settings: \"tnum\";");
        }
        if role.size >= 60.0 && role.face == Face::Sans {
            let _ = write!(extra, " font-variation-settings: \"opsz\" {};", role.size.min(144.0));
        }
        let _ = writeln!(
            css,
            ".{} {{ font-family: {family}; font-size: {}px; line-height: {:.3}; font-weight: {}; letter-spacing: {}px;{extra} }}",
            role.class,
            fmt_num(role.size),
            role.line / role.size,
            role.weight,
            fmt_num(role.tracking)
        );
    }

    let _ = write!(
        css,
        "{}",
        SHAPES
            .replace("{CARD}", &tokens::RADIUS_CARD.to_string())
            .replace("{HERO}", &tokens::RADIUS_HERO.to_string())
            .replace("{TILE_ON}", &tokens::RADIUS_TILE_ACTIVE.to_string())
            .replace("{FAB}", &tokens::RADIUS_FAB.to_string())
            .replace("{ART}", &tokens::RADIUS_ARTWORK.to_string())
            .replace("{OUTER}", &tokens::LIST_OUTER.to_string())
            .replace("{INNER}", &tokens::LIST_INNER.to_string())
            .replace("{GAP}", &tokens::LIST_GAP.to_string())
            .replace("{TARGET}", &tokens::TARGET.to_string())
            .replace("{ICON}", &tokens::ICON.to_string())
    );
    css.push_str(LENS);
    css.push_str(&PIXEL.replace("{TILE_ON}", &tokens::RADIUS_TILE_ACTIVE.to_string()));

    if opts.animations {
        // Colours only, short and without overshoot: a transition on padding, margin, radius or
        // size relayouts (or reshapes) the control every frame and reads as a glitch. Shape
        // changes between states are instant; the glass indicators glide instead.
        let hover = format!("{}ms {}", super::motion::HOVER_MS, tokens::EASE);
        let state = format!("{}ms {}", super::motion::STATE_MS, tokens::EASE);
        let _ = writeln!(
            css,
            "button.cg-tile, button.cg-action, button.cg-action-tile, button.cg-chip, button.cg-segment, button.cg-seg, button.cg-nav-item, button.cg-tab, button.cg-ibtn, button.cg-fab, button.cg-link, button.cg-status-pill, .cg-cmd-trigger, list.cg-list > row, list.cg-nav-sidebar > row, .cg-arow, row.cg-cmd-row {{ transition: background-color {hover}, color {hover}, box-shadow {hover}; }}"
        );
        let _ = writeln!(css, "switch.cg-switch, switch.cg-switch > slider {{ transition: background-color {state}, box-shadow {state}; }}");
        let _ = writeln!(css, "progressbar.cg-progress > trough > progress {{ transition: background-color {state}; }}");
        // Only a link that is still connecting pulses, and only for its first seconds: an
        // endless animation keeps the frame clock running for as long as the phone is away.
        css.push_str(
            "@keyframes cg-pulse { 0% { opacity: 1; } 50% { opacity: 0.35; } 100% { opacity: 1; } }\n\
             .cg-dot.cg-connecting, .cg-live-dot.cg-connecting { animation: cg-pulse 1200ms ease-in-out 8; }\n",
        );
    } else {
        css.push_str(
            "button.cg-tile, button.cg-chip, button.cg-segment, button.cg-seg, button.cg-nav-item, button.cg-tab,\n\
             button.cg-ibtn, button.cg-fab, button.cg-action, button.cg-action-tile, button.cg-link,\n\
             list.cg-list > row, list.cg-nav-sidebar > row, .cg-arow, row.cg-cmd-row, switch.cg-switch,\n\
             switch.cg-switch > slider, progressbar.cg-progress > trough > progress, .cg-dot, .cg-live-dot\n\
             { transition: none; animation: none; }\n",
        );
    }
    css
}

/// `14.5` -> `14.5`, `72.0` -> `72`.
fn fmt_num(v: f32) -> String {
    if (v - v.round()).abs() < 1e-4 {
        format!("{}", v.round() as i32)
    } else {
        format!("{v:.2}").trim_end_matches('0').to_owned()
    }
}

const WINDOW_CHROME: &str = r#"
window.cg-glass-window headerbar,
window.cg-glass-window .top-bar,
window.cg-glass-window .bottom-bar,
window.cg-glass-window toolbarview,
window.cg-glass-window .sidebar-pane,
window.cg-glass-window .content-pane,
window.cg-glass-window navigation-view,
window.cg-glass-window stack,
window.cg-glass-window scrolledwindow,
window.cg-glass-window viewport,
window.cg-glass-window list.navigation-sidebar,
window.cg-glass-window listview.navigation-sidebar,
window.cg-glass-window listview,
window.cg-glass-window gridview,
window.cg-glass-window columnview {
  background-color: transparent;
  background-image: none;
  box-shadow: none;
}
window.cg-glass-window headerbar { color: @cg_ink; }
window.cg-glass-window .sidebar-pane { border-right: none; box-shadow: inset -1px 0 @cg_rim_soft; }
window.cg-glass-window overlay-split-view > .sidebar-pane { background-color: @cg_float; }
window.cg-glass-window list.boxed-list,
window.cg-glass-window .card:not(.cg-card) {
  background-color: @cg_card;
  border: none;
  border-radius: 24px;
  box-shadow: inset 0 1px @cg_rim_soft;
  color: @cg_ink;
}
window.cg-glass-window .dim-label,
window.cg-glass-window .subtitle,
.cg-variant { color: @cg_ink_muted; opacity: 1; }
window.cg-glass-window :focus-visible { outline-color: @cg_lens_accent; }
window.cg-glass-window entry, window.cg-glass-window spinbutton {
  background-color: @cg_tile;
  border-radius: 14px;
  min-height: 40px;
  box-shadow: inset 0 1px 2px @cg_shade;
  color: @cg_ink;
}
window.cg-glass-window dialog.alert entry { border-radius: 999px; padding: 0 14px; }
"#;

const SHAPES: &str = r#"
.cg-title-label { font-weight: 600; }
.cg-glass { color: @cg_ink; }

/* Ink ramp. */
.cg-ink-strong { color: @cg_ink_strong; }
.cg-ink { color: @cg_ink; }
.cg-ink-body { color: @cg_ink_body; }
.cg-ink-muted { color: @cg_ink_muted; }
.cg-ink-faint { color: @cg_ink_faint; }
.cg-accent-ink { color: @cg_lens_accent; }
.cg-accent-soft-ink { color: @cg_accent_soft_ink; }

/* CSS-only tonal cards (macOS PixelCard: 24px radius, subtle top bevel, calm stratification). */
.cg-card {
  border-radius: 24px;
  padding: 20px;
  background-color: @cg_card;
  background-image: none;
  border: none;
  box-shadow: inset 0 1px alpha(@cg_bevel, 0.08), 0 0 0 1px alpha(@cg_bevel, 0.05);
  color: @cg_ink;
}
.cg-card .cg-card, .cg-card-inner {
  border-radius: 16px;
  padding: 14px;
  background-color: @cg_card_inner;
  background-image: none;
  box-shadow: inset 0 1px alpha(@cg_bevel, 0.06);
}
.cg-hero {
  border-radius: 32px;
  padding: 24px;
  background-color: @cg_accent_soft;
  background-image: none;
  border: none;
  box-shadow: inset 0 1px @cg_rim, inset 0 -1px @cg_shade, 0 18px 44px -14px @cg_shadow;
  color: @cg_ink;
}
.cg-hero .cg-variant { color: @cg_ink_body; }

/* Status pill and route dot. */
.cg-status-pill {
  border-radius: 999px;
  min-height: 36px;
  padding: 0 14px 0 12px;
  background-color: @cg_tile;
  border: none;
  box-shadow: inset 0 1px @cg_rim_soft;
  color: @cg_ink;
}
.cg-dot, .cg-live-dot { min-width: 8px; min-height: 8px; border-radius: 999px; background-color: @cg_ink_faint; }
.cg-dot.cg-route-usb, .cg-dot.cg-route-wifi, .cg-live-dot { background-color: @cg_lens_accent; box-shadow: 0 0 0 3px @cg_accent_soft; }
.cg-dot.cg-connecting { background-color: @cg_ink_muted; box-shadow: none; }
.cg-dot.cg-offline { background-color: @cg_ink_faint; box-shadow: none; }
.cg-battery-ring { color: @cg_lens_accent; }
.cg-battery-ring.cg-low { color: @cg_error; }

/* Quick tile: stadium at rest, squircle in the accent when active. */
button.cg-tile {
  min-height: 68px;
  min-width: 156px;
  padding: 10px 14px 10px 12px;
  border-radius: 999px;
  background-color: @cg_tile;
  background-image: none;
  border: none;
  box-shadow: inset 0 1px @cg_rim_soft;
  color: @cg_ink;
}
button.cg-tile:hover { background-color: alpha(@cg_ink, 0.11); }
button.cg-tile:active { background-color: alpha(@cg_ink, 0.15); }
button.cg-tile:checked {
  border-radius: {TILE_ON}px;
  background-color: @cg_lens_accent;
  box-shadow: inset 0 1px alpha(@cg_bevel, 0.5);
  color: @cg_on_accent;
}
button.cg-tile:checked:hover { background-color: @cg_accent_hover; }
button.cg-tile .cg-tile-icon {
  min-width: 40px;
  min-height: 40px;
  padding: 0;
  border-radius: 999px;
  background-color: @cg_tile;
}
button.cg-tile:checked .cg-tile-icon { background-color: alpha(@cg_on_accent, 0.12); }
button.cg-tile .cg-tile-title { font-size: 14.5px; font-weight: 600; }
button.cg-tile .cg-tile-subtitle { font-size: 12.5px; font-weight: 400; color: @cg_ink_muted; }
button.cg-tile:checked .cg-tile-subtitle { color: alpha(@cg_on_accent, 0.8); }

/* Switch (Lens): 48x24 track, 16 px thumb. */
switch.cg-switch, window.cg-glass-window switch {
  min-height: 24px;
  padding: 0;
  border-radius: 999px;
  border: none;
  background-color: @cg_track_off;
  background-image: none;
  box-shadow: inset 0 1px 2px alpha(black, 0.35);
}
switch.cg-switch > image, window.cg-glass-window switch > image { color: transparent; }
switch.cg-switch > slider, window.cg-glass-window switch > slider {
  min-width: 16px;
  min-height: 16px;
  margin: 4px;
  border-radius: 999px;
  background-color: @cg_ink_faint;
  box-shadow: none;
  border: none;
}
switch.cg-switch:hover, window.cg-glass-window switch:hover { box-shadow: inset 0 1px 2px alpha(black, 0.35), 0 0 0 4px alpha(@cg_lens_accent, 0.12); }
switch.cg-switch:checked, window.cg-glass-window switch:checked { background-color: @cg_lens_accent; box-shadow: none; }
switch.cg-switch:checked > slider, window.cg-glass-window switch:checked > slider { background-color: @cg_on_accent; }
switch.cg-switch:disabled, window.cg-glass-window switch:disabled { opacity: 0.38; }

/* Legacy segmented buttons (prefer SegmentedControl). */
.cg-segmented {
  border-radius: 999px;
  background-color: @cg_tile;
  box-shadow: inset 0 1px 2px @cg_shade;
  padding: 4px;
}
button.cg-segment {
  min-height: 36px;
  padding: 0 16px;
  border-radius: 999px;
  background-color: transparent;
  background-image: none;
  box-shadow: none;
  color: @cg_ink_muted;
  font-weight: 500;
}
button.cg-segment:hover { background-color: @cg_state_hover; color: @cg_ink; }
button.cg-segment:checked { background-color: @cg_state_selected; color: @cg_ink_strong; box-shadow: inset 0 1px @cg_rim, 0 6px 16px -4px @cg_shadow; }

/* Chips: crisp 36 px stadium (matches macOS PixelFilterChip / alert actions). */
button.cg-chip {
  min-height: 36px;
  padding: 0 15px;
  border-radius: 999px;
  background-color: alpha(@cg_ink, 0.08);
  background-image: none;
  border: none;
  box-shadow: inset 0 1px alpha(@cg_bevel, 0.08), 0 0 0 1px alpha(@cg_bevel, 0.05);
  color: @cg_ink;
  font-weight: 600;
  font-size: 13px;
}
button.cg-chip:hover { background-color: alpha(@cg_ink, 0.14); }
button.cg-chip:active { background-color: alpha(@cg_ink, 0.18); }
button.cg-chip.cg-chip-accent, button.cg-chip:checked { background-color: @cg_accent_soft; color: @cg_accent_soft_ink; padding-left: 12px; box-shadow: inset 0 0 0 1px @cg_accent_line; }
button.cg-chip.cg-chip-accent { padding-left: 15px; }
button.cg-chip.cg-chip-accent:hover, button.cg-chip:checked:hover { background-color: @cg_accent_soft_hover; }

/* FAB: 16 px squircle in the accent. */
button.cg-fab {
  min-height: 56px;
  min-width: 56px;
  padding: 0 20px 0 16px;
  border-radius: {FAB}px;
  background-color: @cg_lens_accent;
  background-image: none;
  color: @cg_on_accent;
  font-weight: 600;
  box-shadow: inset 0 1px alpha(@cg_bevel, 0.55), 0 6px 18px alpha(@cg_lens_accent, 0.28);
}
button.cg-fab.cg-fab-icon { padding: 0; }
button.cg-fab:hover { background-color: @cg_accent_hover; }
button.cg-fab:active { background-color: @cg_accent_pressed; }

/* Pill buttons (legacy). */
button.cg-pill { min-height: 44px; padding: 0 18px; border-radius: 999px; font-weight: 600; color: @cg_ink; }
button.cg-pill.cg-primary { background-color: @cg_lens_accent; color: @cg_on_accent; box-shadow: inset 0 1px alpha(@cg_bevel, 0.55); }
button.cg-pill.cg-primary:hover { background-color: @cg_accent_hover; }
button.cg-pill.flat { color: @cg_lens_accent; }
button.cg-icon { min-width: {TARGET}px; min-height: {TARGET}px; padding: 0; border-radius: 999px; color: @cg_ink_body; }
button.cg-icon:hover { background-color: @cg_state_hover; color: @cg_ink_strong; }

/* Section header and empty state. */
.cg-section-header { margin-top: 8px; min-height: 44px; }
.cg-empty { padding: 32px 24px; }
.cg-empty-icon { -gtk-icon-size: 40px; color: @cg_accent_soft_ink; }

/* Grouped list (legacy): rows on a shared tonal shape. */
list.cg-list { background-color: transparent; background-image: none; border: none; box-shadow: none; }
list.cg-list > row {
  min-height: 60px;
  padding: 6px 16px;
  margin-bottom: {GAP}px;
  border-radius: {INNER}px;
  background-color: @cg_card;
  background-image: none;
  color: @cg_ink;
}
list.cg-list > row:first-child { border-top-left-radius: {OUTER}px; border-top-right-radius: {OUTER}px; }
list.cg-list > row:last-child { border-bottom-left-radius: {OUTER}px; border-bottom-right-radius: {OUTER}px; margin-bottom: 0; }
list.cg-list > row:hover { background-color: alpha(@cg_ink, 0.09); }
list.cg-list > row:active { background-color: alpha(@cg_ink, 0.13); }
list.cg-list > row:selected { background-color: @cg_accent_soft; color: @cg_accent_soft_ink; }

/* Media. */
.cg-artwork { border-radius: 14px; background-color: @cg_tile; box-shadow: inset 0 1px @cg_rim_soft, 0 6px 14px alpha(black, 0.35); }
.cg-artwork-placeholder { -gtk-icon-size: 28px; color: @cg_ink_muted; }

/* Floating alert card. */
.cg-alert {
  border-radius: 24px;
  padding: 14px 16px;
  background-color: @cg_float;
  background-image: none;
  border: none;
  box-shadow: inset 0 1px @cg_rim, 0 16px 36px -8px @cg_shadow, 0 1px 2px @cg_shadow;
  color: @cg_ink;
}
.cg-alert .cg-alert-app { font-size: 12.5px; font-weight: 500; color: @cg_ink_muted; }

/* Progress: 3 px hairline (media) or 16 px pill (.cg-progress-thick). */
progressbar.cg-progress > trough { min-height: 3px; border-radius: 999px; background-color: alpha(@cg_ink, 0.12); }
progressbar.cg-progress > trough > progress { min-height: 3px; border-radius: 999px; background-color: @cg_lens_accent; }
progressbar.cg-progress.cg-progress-thick > trough, progressbar.cg-progress.cg-progress-thick > trough > progress { min-height: 16px; }

/* Floating nav pill (macOS PixelFloatingNavPill). */
.cg-nav-pill {
  padding: 7px 10px;
  border-radius: 999px;
  background-color: @cg_float;
  background-image: none;
  border: none;
  box-shadow: inset 0 1px alpha(@cg_bevel, 0.16), 0 0 0 1px alpha(@cg_bevel, 0.08), 0 18px 42px -10px @cg_shadow;
}
button.cg-nav-pill.cg-status-pill {
  padding: 0 18px 0 16px;
  min-height: 58px;
}
button.cg-nav-pill.cg-status-pill:hover { background-color: mix(@cg_float, @cg_ink, 0.08); }
/* The page's quick actions, a third pill in the dock. */
button.cg-ibtn.cg-active { color: @cg_lens_accent; }

/* The window header: search and window controls. */
.cg-head { padding: 2px 14px 0 16px; }
/* Visiting a video stage: opaque enough to read over anything. */
.cg-over-video .cg-head { background-color: @cg_float; }
.cg-over-video .cg-head .cg-cmd-trigger { box-shadow: none; }
button.cg-nav-item {
  min-width: {TARGET}px;
  min-height: {TARGET}px;
  padding: 0 10px;
  border-radius: 999px;
  background-color: transparent;
  background-image: none;
  box-shadow: none;
  color: @cg_ink_muted;
}
button.cg-nav-item:hover { background-color: @cg_state_hover; color: @cg_ink; }
button.cg-nav-item:checked { background-color: @cg_lens_accent; color: @cg_on_accent; }
.cg-nav-glider { color: @cg_lens_accent; }
.cg-nav-pill.cg-gliding button.cg-nav-item:checked { background-color: transparent; }
button.cg-nav-item image { -gtk-icon-size: {ICON}px; }
.cg-nav-label { font-size: 13px; font-weight: 600; }
.cg-badge {
  min-width: 8px;
  min-height: 18px;
  padding: 0 5px;
  border-radius: 999px;
  background-color: @cg_lens_accent;
  color: @cg_on_accent;
  font-size: 11px;
  font-weight: 600;
  font-feature-settings: "tnum";
}
.cg-nav-pill button.cg-nav-item:checked .cg-badge { background-color: @cg_on_accent; color: @cg_lens_accent; }
list.cg-nav-sidebar { background-color: transparent; }
list.cg-nav-sidebar > row { min-height: {TARGET}px; margin: 2px 8px; padding: 0 12px; border-radius: 999px; color: @cg_ink_muted; }
list.cg-nav-sidebar > row:hover { background-color: @cg_state_hover; color: @cg_ink; }
list.cg-nav-sidebar > row:selected { background-color: @cg_state_selected; color: @cg_ink_strong; box-shadow: inset 0 1px @cg_rim; }
"#;

const LENS: &str = r#"
/* ---- Aero Command Lens components ---- */

/* Top navigation (TopNav). */
.cg-topnav { min-height: 68px; padding: 0 16px 0 22px; }
.cg-nav-rail {
  padding: 4px;
  border-radius: 999px;
  background-color: alpha(@cg_ink, 0.055);
  box-shadow: inset 0 1px 2px @cg_shade, 0 0 0 1px @cg_rim_soft;
}
.cg-brand-mark {
  min-width: 32px;
  min-height: 32px;
  border-radius: 10px;
  background-color: @cg_lens_accent;
  color: @cg_on_accent;
  box-shadow: inset 0 1px alpha(@cg_bevel, 0.65), 0 4px 14px -2px alpha(@cg_lens_accent, 0.42);
}
.cg-brand-name { font-size: 16px; font-weight: 600; letter-spacing: -0.2px; color: @cg_ink_strong; }
/* The large page header (PageHeader): brand row with an outlined chip, hero title, lead. */
.cg-page-brand .cg-brand-name { font-size: 20px; }
.cg-page-chip {
  padding: 3px 10px;
  border-radius: 999px;
  color: @cg_ink_body;
  box-shadow: inset 0 0 0 1px alpha(@cg_ink, 0.28);
}
.cg-cmd-trigger {
  min-height: 36px;
  padding: 0 7px 0 12px;
  border-radius: 10px;
  background-color: alpha(@cg_ink, 0.055);
  background-image: none;
  border: none;
  color: @cg_ink_muted;
  font-size: 13px;
  font-weight: 500;
  box-shadow: inset 0 1px @cg_rim_soft, 0 0 0 1px alpha(@cg_ink, 0.07);
}
.cg-cmd-trigger .cg-cmd-key {
  min-height: 20px;
  padding: 2px 7px;
  border-radius: 6px;
  background-color: alpha(@cg_ink, 0.09);
  color: @cg_ink_muted;
  font-size: 11px;
  font-weight: 500;
}
.cg-cmd-trigger:hover { background-color: alpha(@cg_ink, 0.10); color: @cg_ink_strong; }
.cg-cmd-trigger:active { background-color: alpha(@cg_ink, 0.14); }
.cg-hero-badge {
  padding: 4px 10px;
  border-radius: 999px;
  background-color: @cg_accent_soft;
  color: @cg_accent_soft_ink;
  box-shadow: inset 0 0 0 1px @cg_accent_line;
  font-size: 12px;
  font-weight: 500;
}
button.cg-tab {
  min-height: 38px;
  padding: 0 14px;
  border-radius: 999px;
  background-color: transparent;
  background-image: none;
  border: none;
  box-shadow: none;
  color: @cg_ink_muted;
  font-size: 13.5px;
  font-weight: 500;
}
button.cg-tab:hover { background-color: @cg_state_hover; color: @cg_ink; }
button.cg-tab:active { background-color: @cg_state_pressed; }
button.cg-tab:checked { color: @cg_ink_strong; background-color: transparent; font-weight: 600; }
.cg-topnav.cg-compact button.cg-tab { padding: 0 11px; }
button.cg-ibtn {
  min-width: 44px;
  min-height: 44px;
  padding: 0;
  border-radius: 999px;
  background-color: transparent;
  background-image: none;
  border: none;
  box-shadow: none;
  color: @cg_ink_body;
}
button.cg-ibtn:hover { background-color: alpha(@cg_ink, 0.08); color: @cg_ink_strong; }
button.cg-ibtn:active { background-color: alpha(@cg_ink, 0.13); }
button.cg-ibtn.cg-accent-fill { background-color: @cg_lens_accent; color: @cg_on_accent; box-shadow: inset 0 1px alpha(@cg_bevel, 0.55); }
button.cg-ibtn.cg-accent-fill:hover { background-color: @cg_accent_hover; }

/* Section title row ("Recent alerts  3 today" ... "All alerts"). */
.cg-section-meta { font-size: 13px; font-weight: 400; color: @cg_ink_faint; }
button.cg-link {
  min-height: 44px;
  padding: 0 4px;
  border-radius: 12px;
  background-color: transparent;
  background-image: none;
  border: none;
  box-shadow: none;
  color: @cg_lens_accent;
  font-size: 14px;
  font-weight: 600;
}
button.cg-link:hover { background-color: @cg_state_hover; }

/* ActionPill: crisp stadium (macOS PixelPillButton) with tactile press morph. */
button.cg-action {
  min-height: 40px;
  padding: 0 18px;
  border-radius: 999px;
  background-color: @cg_lens_accent;
  background-image: none;
  border: none;
  color: @cg_on_accent;
  font-size: 13.5px;
  font-weight: 600;
  box-shadow: inset 0 1px alpha(@cg_bevel, 0.52), 0 6px 16px -4px alpha(@cg_lens_accent, 0.30);
}
button.cg-action:hover { background-color: @cg_accent_hover; }
button.cg-action:active { background-color: @cg_accent_pressed; }
button.cg-action.cg-tonal, button.cg-action:checked {
  background-color: @cg_accent_soft;
  color: @cg_accent_soft_ink;
  box-shadow: inset 0 0 0 1px @cg_accent_line, inset 0 1px alpha(@cg_bevel, 0.16);
}
button.cg-action:checked { border-radius: 999px; }
button.cg-action.cg-tonal:hover, button.cg-action:checked:hover { background-color: @cg_accent_soft_hover; }
button.cg-action.cg-glassy {
  background-color: alpha(@cg_ink, 0.08);
  color: @cg_ink;
  box-shadow: inset 0 1px alpha(@cg_bevel, 0.08), 0 0 0 1px alpha(@cg_bevel, 0.06);
}
button.cg-action.cg-glassy:hover { background-color: alpha(@cg_ink, 0.13); }
button.cg-action.cg-small { min-height: 36px; padding: 0 15px; border-radius: 999px; font-size: 13px; }
button.cg-action:disabled { opacity: 0.38; box-shadow: none; }

/* ActionTile: 60 px precision icon-over-label tile (Mirror / PC Mode / Camera / Ring). */
button.cg-action-tile {
  min-height: 58px;
  min-width: 56px;
  padding: 6px 4px;
  border-radius: 12px;
  background-color: @cg_tile;
  background-image: none;
  border: none;
  box-shadow: inset 0 1px @cg_rim_soft, 0 0 0 1px alpha(@cg_ink, 0.06);
  color: @cg_ink;
  font-size: 12px;
  font-weight: 500;
}
button.cg-action-tile:hover { background-color: alpha(@cg_ink, 0.11); }
button.cg-action-tile:active { background-color: alpha(@cg_ink, 0.15); }
button.cg-action-tile:checked { background-color: @cg_lens_accent; color: @cg_on_accent; border-radius: 16px; box-shadow: inset 0 1px alpha(@cg_bevel, 0.52); }

/* List rows on glass (ListGlass). */
.cg-arow { min-height: 68px; padding: 0 10px; border-radius: 12px; }
.cg-arow:hover, row:hover > .cg-arow { background-color: alpha(@cg_ink, 0.05); }
list.cg-glass-list { background-color: transparent; border: none; box-shadow: none; }
list.cg-glass-list > row { padding: 0; margin: 0; border-radius: 12px; background-color: transparent; }
list.cg-glass-list > row:hover { background-color: alpha(@cg_ink, 0.05); }
list.cg-glass-list > row:active { background-color: alpha(@cg_ink, 0.09); }
list.cg-glass-list > row:selected { background-color: @cg_accent_soft; }
.cg-icon-tile {
  min-width: 38px;
  min-height: 38px;
  border-radius: 10px;
  background-color: @cg_tile;
  color: @cg_ink_body;
  box-shadow: inset 0 1px alpha(@cg_bevel, 0.14), 0 0 0 1px alpha(@cg_ink, 0.06);
}
.cg-icon-tile.cg-accent { background-color: alpha(@cg_lens_accent, 0.13); color: @cg_accent_soft_ink; }
.cg-arow .cg-row-meta { font-size: 12.5px; line-height: 1.28; color: @cg_ink_faint; }
.cg-arow .cg-row-title { color: @cg_ink_strong; }
.cg-arow .cg-row-code { color: @cg_accent_soft_ink; }

/* SegmentedControl: tonal track, a liquid glass thumb glides between segments. */
.cg-segctl {
  padding: 4px;
  border-radius: 999px;
  background-color: alpha(@cg_ink, 0.06);
  box-shadow: inset 0 1px 2px @cg_shade;
}
button.cg-seg {
  min-height: 36px;
  padding: 0 16px;
  border-radius: 999px;
  background-color: transparent;
  background-image: none;
  border: none;
  box-shadow: none;
  color: @cg_ink_muted;
  font-size: 14px;
  font-weight: 500;
}
button.cg-seg:hover { color: @cg_ink; }
button.cg-seg:checked { color: @cg_ink_strong; background-color: transparent; }

/* StatTile. */
.cg-stat-label { font-size: 12.5px; color: @cg_ink_muted; }
.cg-stat-caption { font-size: 12.5px; color: @cg_ink_faint; }
.cg-stat-value { color: @cg_ink_strong; }
.cg-stat-unit { color: @cg_ink_body; }
.cg-spark { color: @cg_lens_accent; }

/* Empty state (Lens). */
.cg-empty-title { color: @cg_ink_strong; }
.cg-empty-body { color: @cg_ink_body; }

/* Hero phone screen content. */
.cg-phone-screen { color: #E6ECF7; }
.cg-phone-status { font-size: 11px; font-weight: 500; color: #DDE4F0; }
.cg-phone-date { font-size: 13px; font-weight: 500; color: #CBD4E3; }
.cg-phone-clock { font-size: 88px; font-weight: 500; letter-spacing: -4.4px; color: #EAF0FB; font-variation-settings: "opsz" 88; }
.cg-phone-card {
  padding: 12px 14px 13px 14px;
  border-radius: 22px;
  background-color: rgba(18, 25, 38, 0.84);
  box-shadow: inset 0 1px alpha(@cg_bevel, 0.13), 0 8px 20px alpha(black, 0.3);
}
.cg-phone-card .cg-phone-app { font-size: 11px; font-weight: 500; color: #B5BECD; }
.cg-phone-card .cg-phone-title { font-size: 13px; font-weight: 600; color: #F1F4FA; }
.cg-phone-card .cg-phone-body { font-size: 12px; color: #CAD1DD; }
.cg-phone-pill {
  min-height: 28px;
  padding: 0 12px;
  border-radius: 14px;
  background-color: @cg_lens_accent;
  color: @cg_on_accent;
  font-size: 11.5px;
  font-weight: 600;
}
.cg-phone-more {
  min-height: 28px;
  padding: 0 12px;
  border-radius: 14px;
  background-color: rgba(18, 25, 38, 0.78);
  color: #CAD1DD;
  font-size: 11px;
  font-weight: 500;
  box-shadow: inset 0 1px alpha(@cg_bevel, 0.10);
}
.cg-phone-badge { min-width: 18px; min-height: 18px; border-radius: 999px; background-color: @cg_lens_accent; color: @cg_on_accent; }
.cg-phone-homebar { min-height: 4px; border-radius: 2px; background-color: rgba(230, 236, 247, 0.7); }
.cg-phone-pill-dot { min-width: 6px; min-height: 6px; border-radius: 3px; background-color: @cg_on_accent; }
.cg-phone-key {
  min-width: 44px;
  min-height: 44px;
  border-radius: 999px;
  background-color: rgba(10, 16, 28, 0.6);
  color: #DDE4F0;
}
.cg-phone-offline-title { font-size: 17px; font-weight: 600; color: #E6ECF7; }
.cg-phone-offline-body { font-size: 12.5px; color: #AEB8C8; }

/* CommandBar (Ctrl+K). */
.cg-cmd-scrim { background-color: alpha(black, 0.38); }
.cg-cmd-entry, .cg-cmd-entry > text {
  min-height: 52px;
  background: none;
  border: none;
  box-shadow: none;
  outline: none;
  font-size: 18px;
  color: @cg_ink_strong;
}
.cg-cmd-entry > image { color: @cg_ink_muted; }
list.cg-cmd-list { background: transparent; }
list.cg-cmd-list > row.cg-cmd-row { min-height: 56px; padding: 0 10px; border-radius: 14px; background-color: transparent; color: @cg_ink; }
list.cg-cmd-list > row.cg-cmd-row:hover { background-color: alpha(@cg_ink, 0.05); }
list.cg-cmd-list > row.cg-cmd-row:selected { background-color: @cg_accent_soft; }
/* Under a pointer that rests, another row is lit too. */
list.cg-people > row.cg-cmd-row:selected { background-color: alpha(@cg_accent, 0.28); }
.cg-cmd-key { padding: 2px 6px; border-radius: 6px; background-color: alpha(@cg_ink, 0.08); color: @cg_ink_muted; font-size: 11px; }

/* Focus: 2 px accent ring, offset 2 px, on every control. */
button.cg-tile:focus-visible, button.cg-tile-end:focus-visible, button.cg-chip:focus-visible, button.cg-segment:focus-visible,
button.cg-seg:focus-visible, button.cg-fab:focus-visible, button.cg-nav-item:focus-visible,
button.cg-pill:focus-visible, button.cg-icon:focus-visible, button.cg-tab:focus-visible,
button.cg-ibtn:focus-visible, button.cg-action:focus-visible, button.cg-action-tile:focus-visible,
button.cg-link:focus-visible, switch.cg-switch:focus-visible, list.cg-list > row:focus-visible,
list.cg-glass-list > row:focus-visible, list.cg-nav-sidebar > row:focus-visible,
row.cg-cmd-row:focus-visible, window.cg-glass-window switch:focus-visible,
button.cg-status-pill:focus-visible, .cg-cmd-trigger:focus-visible {
  outline: 2px solid @cg_lens_accent;
  outline-offset: 2px;
}
button.cg-nav-item:focus-visible { outline-offset: -2px; }

/* High contrast (`cg-hc` on the window): full-strength ink, real outlines, a heavier focus ring. */
window.cg-hc .cg-ink-muted, window.cg-hc .cg-ink-faint, window.cg-hc .cg-ink-body,
window.cg-hc .dim-label, window.cg-hc .subtitle, window.cg-hc .cg-row-meta,
window.cg-hc button.cg-nav-item, window.cg-hc button.cg-seg, window.cg-hc button.cg-tab,
window.cg-hc .cg-cmd-trigger { color: @cg_ink_strong; }
window.cg-hc button.cg-nav-item:checked { color: @cg_on_accent; }
window.cg-hc .cg-card, window.cg-hc .cg-nav-pill,
window.cg-hc button.cg-status-pill, window.cg-hc .cg-cmd-trigger, window.cg-hc .cg-segctl,
window.cg-hc button.cg-chip, window.cg-hc button.cg-tile, window.cg-hc button.cg-action,
window.cg-hc button.cg-action-tile, window.cg-hc entry { box-shadow: inset 0 0 0 1px @cg_ink_muted; }
/* On the controls only: containers of the focused widget are :focus-visible too. */
window.cg-hc button:focus-visible, window.cg-hc switch:focus-visible, window.cg-hc entry:focus-visible,
window.cg-hc row:focus-visible, window.cg-hc scale:focus-visible, window.cg-hc checkbutton:focus-visible {
  outline: 3px solid @cg_ink_strong; outline-offset: 1px;
}
"#;

/// The Mac app's components (`PixelComponents.swift`, `PixelFloatingNavPill.swift`): sizes, shapes
/// and which colour goes where. Both looks share all of it; only what the names stand for differs.
const PIXEL: &str = r#"
/* Cards, and circles and buttons on them. */
.cg-card, .px-card { border-radius: 24px; background-color: @cg_card; background-image: none; border: none; box-shadow: inset 0 1px @cg_rim_soft; color: @cg_ink; }
.cg-card { padding: 20px; }
.px-card { padding: 12px 14px; }
.px-circle { min-width: 40px; min-height: 40px; border-radius: 999px; background-color: @cg_tile; color: @cg_ink_muted; }
.px-circle.px-small { min-width: 36px; min-height: 36px; }
.px-circle.px-tiny { min-width: 28px; min-height: 28px; }
.px-circle.px-lit { color: @cg_accent_ink; }
.px-circle.px-soft { background-color: @cg_accent_soft; color: @cg_accent_soft_ink; }

.cg-on-glass, .px-card.cg-on-glass { background-color: transparent; box-shadow: none; }
.px-circle.px-big { background-color: @cg_card; }
.px-warn { color: @cg_error; }
/* Adwaita wants 150 px, which pushed Home out of a window shared with the phone. */
progressbar.px-bar > trough { min-width: 0; min-height: 6px; border-radius: 999px; border: none; background-color: @cg_tile; }
progressbar.px-bar > trough > progress { min-height: 6px; border-radius: 999px; border: none; background-image: none; background-color: @cg_lens_accent; }
progressbar.px-bar.px-full > trough > progress { background-color: @cg_error; }
.px-count { padding: 4px 10px; border-radius: 999px; background-color: @cg_card; color: @cg_accent_ink; font-size: 12px; font-weight: 600; }
.px-route { padding: 4px 10px; border-radius: 999px; background-color: @cg_lens_accent; color: @cg_on_accent; font-size: 12px; font-weight: 600; }
.px-drop { border-radius: 28px; border: 2px dashed @cg_lens_accent; background-color: alpha(@cg_lens_accent, 0.12); font-size: 16px; font-weight: 600; color: @cg_ink; }

.px-ink-accent { color: @cg_accent_ink; }
.px-alert { padding: 16px; }
button.px-icon.px-bare { min-width: 22px; min-height: 22px; background-color: transparent; color: @cg_ink_muted; }
button.px-icon.px-bare:hover { background-color: @cg_raised; }

/* Grouped rows: 24 px outer corners, 6 px inner ones, 2 px apart. */
.px-row { padding: 14px 16px; border-radius: 6px; background-color: @cg_card; box-shadow: inset 0 1px @cg_rim_soft; color: @cg_ink; }
.px-row.px-first { border-top-left-radius: 24px; border-top-right-radius: 24px; }
.px-row.px-last { border-bottom-left-radius: 24px; border-bottom-right-radius: 24px; }
button.px-row, .px-row.px-hover { background-image: none; border: none; font-weight: 400; }
button.px-row:hover, .px-row.px-hover:hover { background-color: @cg_raised; }

/* Banner under a page's title. */
.px-banner { padding: 12px 16px; border-radius: 18px; background-color: @cg_error_bg; color: @cg_error_fg; }
.px-banner.px-note { background-color: @cg_card; color: @cg_ink; }

/* Pill buttons. */
button.cg-action, button.cg-pill, button.px-btn {
  min-height: 36px; padding: 0 16px; border-radius: 999px; border: none; background-image: none; box-shadow: none;
  font-size: 14px; font-weight: 600; background-color: @cg_lens_accent; color: @cg_on_accent;
}
button.cg-action:hover, button.cg-pill.cg-primary:hover, button.px-btn:hover { background-color: @cg_accent_hover; box-shadow: none; }
button.cg-action.cg-small { min-height: 32px; padding: 0 14px; font-size: 14px; }
button.cg-action.cg-tonal, button.cg-action.cg-glassy, button.cg-action:checked, button.cg-pill:not(.cg-primary), button.px-btn.px-tonal {
  background-color: @cg_card; color: @cg_ink; box-shadow: inset 0 1px @cg_rim_soft;
}
button.cg-action.cg-tonal:hover, button.cg-action.cg-glassy:hover, button.cg-action:checked:hover, button.cg-pill:not(.cg-primary):hover, button.px-btn.px-tonal:hover { background-color: @cg_raised; }
.cg-card button.cg-action.cg-tonal, .cg-card button.cg-action.cg-glassy, .px-card button.cg-action.cg-tonal, .px-row button.cg-action.cg-tonal,
.px-row button.cg-action.cg-glassy, .px-banner button.cg-action.cg-tonal, button.px-btn.px-surface { background-color: @cg_tile; color: @cg_ink; box-shadow: none; }
.cg-card button.cg-action.cg-tonal:hover, .cg-card button.cg-action.cg-glassy:hover, .px-card button.cg-action.cg-tonal:hover,
.px-row button.cg-action.cg-tonal:hover, .px-row button.cg-action.cg-glassy:hover, .px-banner button.cg-action.cg-tonal:hover, button.px-btn.px-surface:hover { background-color: @cg_raised; }
button.px-btn.px-danger { background-color: @cg_error_bg; color: @cg_error_fg; }
button.cg-action:disabled, button.px-btn:disabled, button.cg-pill:disabled { opacity: 0.45; }

/* Round buttons: 34 px on a card, 36 px beside a page's title. */
button.px-icon { min-width: 34px; min-height: 34px; padding: 0; border-radius: 999px; border: none; background-image: none; box-shadow: none; background-color: @cg_tile; color: @cg_ink; }
button.px-icon.px-head { min-width: 36px; min-height: 36px; background-color: @cg_card; box-shadow: inset 0 1px @cg_rim_soft; }
button.px-icon:hover { background-color: @cg_raised; }
button.px-icon:disabled { opacity: 0.4; }

/* A word that acts ("See all"). */
button.px-link { min-height: 0; min-width: 0; padding: 2px 4px; border-radius: 4px; border: none; background: none; box-shadow: none; font-size: 11px; font-weight: 500; color: @cg_accent_ink; }
button.px-link.px-muted { color: @cg_ink_muted; }
button.px-link:hover { background: none; text-decoration: underline; }
button.px-link:disabled { color: @cg_outline; opacity: 1; }

.px-tiles, .px-tiles > flowboxchild { padding: 0; margin: 0; background: none; }

/* A choice of a few, beside pills. */
dropdown.px-choice > button { min-height: 34px; padding: 0 12px 0 14px; border-radius: 999px; border: none; background-image: none; box-shadow: none; background-color: @cg_tile; color: @cg_ink; font-size: 13px; font-weight: 500; }
dropdown.px-choice > button:hover { background-color: @cg_raised; }
dropdown.px-choice > button:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: 2px; }

/* Activity: one line each, open ones as cards. */
.px-entry { padding: 9px 14px; border-radius: 14px; background-color: @cg_tile; color: @cg_ink; }
.px-entry.px-open { padding: 14px; border-radius: 20px; background-color: @cg_card; box-shadow: inset 0 1px @cg_rim_soft; }
.px-entry .px-circle { background-color: @cg_card; }
.px-entry.px-open .px-circle { background-color: @cg_tile; }
.px-circle.px-failed { color: @cg_error; }
button.px-fold { min-height: 0; padding: 0; border: none; border-radius: 10px; background: none; box-shadow: none; font-weight: 400; color: inherit; }
button.px-chip { min-height: 26px; padding: 0 12px; border-radius: 999px; border: none; background-image: none; box-shadow: none; font-size: 12px; font-weight: 500; background-color: @cg_raised; color: @cg_ink; }
button.px-chip.px-primary { background-color: @cg_lens_accent; color: @cg_on_accent; }
button.px-chip.px-primary:hover { background-color: @cg_accent_hover; }
.px-quote { padding: 12px; border-radius: 12px; background-color: @cg_tile; }
.px-shot { border-radius: 12px; }

/* Quick tile: 28 px corners, 20 px and the accent while on. */
button.cg-tile { min-height: 40px; min-width: 120px; padding: 14px; border-radius: 28px; background-color: @cg_card; box-shadow: inset 0 1px @cg_rim_soft; }
button.cg-tile:hover, button.cg-tile:active { background-color: @cg_raised; }
button.cg-tile:checked { border-radius: {TILE_ON}px; box-shadow: none; }
button.cg-tile.px-on { border-radius: {TILE_ON}px; box-shadow: none; background-color: @cg_lens_accent; color: @cg_on_accent; }
button.cg-tile.px-on:hover { background-color: @cg_accent_hover; }
button.cg-tile.px-on .cg-tile-icon { background-color: alpha(@cg_on_accent, 0.14); color: @cg_on_accent; }
button.cg-tile.px-on .cg-tile-subtitle { color: alpha(@cg_on_accent, 0.82); }
button.cg-tile .cg-tile-icon { background-color: @cg_tile; color: @cg_ink_muted; }
button.cg-tile:checked .cg-tile-icon { background-color: alpha(@cg_on_accent, 0.14); color: @cg_on_accent; }
button.cg-tile .cg-tile-title { font-size: 14px; }
button.cg-tile .cg-tile-subtitle { font-size: 11px; font-weight: 500; }
button.cg-tile:checked .cg-tile-subtitle { color: alpha(@cg_on_accent, 0.82); }
button.cg-tile:disabled { opacity: 0.45; }
/* Waits for something: its words stay readable. */
button.cg-tile.px-wait .cg-tile-icon { opacity: 0.5; }
/* The other camera, over the end of the camera's tile while that runs. */
button.cg-tile.px-end { padding-right: 58px; }
button.cg-tile-end { min-width: 36px; min-height: 36px; padding: 0; border: none; border-radius: 999px; background-image: none; box-shadow: none; background-color: alpha(@cg_on_accent, 0.14); color: @cg_on_accent; }
button.cg-tile-end:hover { background-color: alpha(@cg_on_accent, 0.24); }
/* The phone's name on Home opens its panel. */
menubutton.px-name > button { min-height: 0; padding: 2px 10px; margin-left: -10px; border: none; border-radius: 14px; background: none; box-shadow: none; }
menubutton.px-name > button:hover, menubutton.px-name > button:checked { background-color: alpha(@cg_ink, 0.06); }
menubutton.px-name:disabled, menubutton.px-name *:disabled { opacity: 1; filter: none; color: @cg_ink; }

/* Filter chips. */
button.cg-chip { min-height: 36px; padding: 0 14px; font-size: 12px; font-weight: 500; background-color: @cg_quiet; box-shadow: none; }
button.cg-chip:hover { background-color: @cg_card; }
button.cg-chip:active { background-color: @cg_raised; }
button.cg-chip.cg-chip-accent, button.cg-chip:checked { padding: 0 14px; background-color: @cg_lens_accent; color: @cg_on_accent; box-shadow: none; }
button.cg-chip.cg-chip-accent:hover, button.cg-chip:checked:hover { background-color: @cg_accent_hover; }

/* One choice of a few. */
.cg-segctl, .cg-segmented { padding: 4px; background-color: @cg_quiet; box-shadow: none; }
.cg-card .cg-segctl, .px-row .cg-segctl { background-color: @cg_tile; }
button.cg-seg, button.cg-segment { min-height: 36px; padding: 0 14px; font-size: 12px; font-weight: 500; }
button.cg-seg:checked { background-color: @cg_lens_accent; color: @cg_on_accent; }
button.cg-segment:checked { background-color: @cg_lens_accent; color: @cg_on_accent; box-shadow: none; }

/* Switch: 52 x 32, the thumb grows from 20 to 24 px. */
switch.cg-switch, window.cg-glass-window switch { min-width: 52px; min-height: 32px; background-color: @cg_raised; box-shadow: none; }
switch.cg-switch:hover, window.cg-glass-window switch:hover { box-shadow: none; }
switch.cg-switch > slider, window.cg-glass-window switch > slider { min-width: 20px; min-height: 20px; margin: 6px; background-color: @cg_outline; }
switch.cg-switch:checked > slider, window.cg-glass-window switch:checked > slider { min-width: 24px; min-height: 24px; margin: 4px; }
switch.cg-switch:disabled, window.cg-glass-window switch:disabled { opacity: 0.45; }

/* The squircle button over a list. */
button.cg-fab { padding: 0 20px; box-shadow: none; font-size: 14px; }
button.cg-fab.cg-tonal { background-color: @cg_card; color: @cg_ink; }
button.cg-fab.cg-tonal:hover { background-color: @cg_raised; }

/* The floating pills. */
.cg-nav-pill {
  padding: 6px; background-color: @cg_float;
  box-shadow: inset 0 0 0 1px alpha(@cg_outline_variant, 0.28), 0 6px 16px @cg_lift, 0 1px 2px @cg_lift_edge;
}
button.cg-nav-pill.cg-status-pill { min-height: 56px; padding: 0 16px 0 14px; font-size: 14px; font-weight: 600; }
/* The same size chosen or not: nothing in the bar moves. */
button.cg-nav-item { min-width: 36px; padding: 0 14px 0 6px; }
.cg-nav-pill.cg-tight button.cg-nav-item { min-width: 30px; padding: 0 3px; }
button.cg-nav-pill.cg-status-pill.cg-tight { padding: 0 10px; }
.cg-nav-label { font-size: 14px; }
.cg-badge { min-height: 18px; font-size: 10px; font-weight: 700; box-shadow: 0 0 0 1.5px @cg_float; }

/* Search fields and lists on the page. */
.cg-cmd-trigger { min-height: 28px; padding: 0 10px; border-radius: 999px; background-color: transparent; box-shadow: none; font-size: 12px; }
.cg-cmd-trigger:hover { background-color: @cg_card; }
list.cg-list > row { min-height: 40px; padding: 10px 16px; }
list.cg-list > row:hover { background-color: @cg_raised; }
.cg-icon-tile { border-radius: 999px; background-color: @cg_tile; box-shadow: none; }
.cg-icon-tile.cg-accent { background-color: @cg_tile; color: @cg_accent_ink; }
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::glass::GlassLevel;
    use crate::theme::roles::MonetPreset;

    fn sheet(dark: bool, level: GlassLevel, animations: bool) -> String {
        let r = MonetPreset::PixelBlue.roles(dark);
        let t = GlassTokens::new(&r, level);
        stylesheet(&r, &t, CssOptions { animations })
    }

    #[test]
    fn balanced_and_without_fake_blur() {
        for dark in [true, false] {
            for level in [GlassLevel::Glass, GlassLevel::Solid] {
                for anim in [true, false] {
                    let css = sheet(dark, level, anim);
                    assert_eq!(css.matches('{').count(), css.matches('}').count());
                    assert!(!css.contains("backdrop-filter"));
                    assert!(!css.contains("filter: blur"));
                    assert!(!css.contains("{CARD}") && !css.contains("{OUTER}") && !css.contains("{TILE_ON}"));
                    assert!(!css.contains("NaN"));
                }
            }
        }
    }

    #[test]
    fn window_layer_is_translucent_only_when_glassy() {
        let glass = sheet(true, GlassLevel::Glass, true);
        assert!(glass.contains("@define-color cg_window rgba(17, 19, 24, 0."));
        assert!(glass.contains("cg-has-ambient"));
        let solid = sheet(true, GlassLevel::Solid, true);
        assert!(solid.contains("@define-color cg_window #111318;"));
        assert!(solid.contains("@define-color cg_card #23262c;"));
        assert!(solid.contains("@define-color cg_tile #191c20;"));
    }

    #[test]
    fn lens_tokens_and_components_present() {
        let css = sheet(true, GlassLevel::Glass, true);
        for needle in [
            "@define-color cg_lens_accent #a8c7fa;",
            "@define-color cg_on_accent #062e6f;",
            ".cg-hero-title { font-family: \"Plus Jakarta Sans\"",
            "font-size: 34px; line-height: 1.235; font-weight: 600; letter-spacing: 0px;",
            ".cg-stat { font-family: \"Google Sans Code\"",
            ".cg-row-title { font-family: \"Plus Jakarta Sans\", \"Inter Variable\"",
            ".px-row.px-first {",
            ".cg-display {",
            ".cg-title {",
            ".cg-body {",
            ".cg-label {",
            "button.cg-tab {",
            "button.cg-action {",
            "button.cg-action-tile {",
            ".cg-arow {",
            ".cg-icon-tile {",
            ".cg-segctl {",
            "switch.cg-switch",
            ".cg-cmd-entry",
            ".cg-phone-clock",
            ".cg-card {",
            "button.cg-tile:checked { border-radius: 20px;",
            "list.cg-list > row:first-child { border-top-left-radius: 24px;",
            "outline: 2px solid @cg_lens_accent;",
            "button.cg-status-pill:focus-visible",
            "window.cg-hc button:focus-visible",
            // State transitions are colour-only and use the shared ease (no overshoot).
            "cubic-bezier(0.2, 0, 0, 1)",
        ] {
            assert!(css.contains(needle), "missing {needle}");
        }
    }

    #[test]
    fn transitions_never_touch_layout() {
        let css = sheet(true, GlassLevel::Glass, true);
        for line in css.lines().filter(|l| l.contains("transition:")) {
            for bad in ["padding", "margin", "border-radius", "min-width", "min-height", "transform"] {
                assert!(!line.contains(bad), "{line}");
            }
        }
        assert!(!css.contains("cg-pulse-ring"));
        // Nothing animates for ever: an idle window draws no frames.
        assert!(!css.contains("infinite"));
    }

    #[test]
    fn reduce_motion_strips_transitions_and_animations() {
        let css = sheet(true, GlassLevel::Glass, false);
        assert!(!css.contains("cubic-bezier"));
        assert!(!css.contains("@keyframes"));
        assert!(css.contains("transition: none; animation: none;"));
    }

    #[test]
    fn terminal_palettes_generate_too() {
        let r = crate::theme::roles::roles_from_seed(crate::theme::color::Rgb::from_u32(0xff5555), false);
        let t = GlassTokens::new(&r, GlassLevel::Glass);
        let css = stylesheet(&r, &t, CssOptions::default());
        assert!(css.contains("@define-color cg_accent_bg"));
        assert!(css.contains("@define-color cg_lens_accent"));
    }

    #[test]
    fn numbers_format_cleanly() {
        assert_eq!(fmt_num(72.0), "72");
        assert_eq!(fmt_num(14.5), "14.5");
        assert_eq!(fmt_num(-3.2), "-3.2");
        assert_eq!(fmt_num(12.25), "12.25");
    }
}
