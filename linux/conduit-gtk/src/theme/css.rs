//! GTK CSS for a palette: libadwaita named colors (accent, window, view, cards, sidebar,
//! popovers, destructive/error) plus the PixelOS Expressive shapes on the shell's
//! `conduit-*` classes. Tonal stratification only: no card shadows, no strokes
//! (`macos/DESIGN.md` 1.3). Pure, so it is unit-tested without a display.

use super::roles::ThemeRoles;
use std::fmt::Write;

/// The preferred UI font (OFL). Used only when installed; otherwise the system font stays.
pub const PREFERRED_FONT: &str = "Plus Jakarta Sans";

/// Builds the stylesheet. `font` is a family name already known to be installed.
pub fn stylesheet(p: &ThemeRoles, font: Option<&str>) -> String {
    let mut css = String::with_capacity(4096);
    let defs = [
        ("accent_bg_color", p.primary_container.hex()),
        ("accent_fg_color", p.on_primary_container.hex()),
        ("accent_color", p.primary.hex()),
        ("window_bg_color", p.surface.hex()),
        ("window_fg_color", p.on_surface.hex()),
        ("view_bg_color", p.surface_container_low.hex()),
        ("view_fg_color", p.on_surface.hex()),
        ("headerbar_bg_color", p.surface.hex()),
        ("headerbar_fg_color", p.on_surface.hex()),
        ("headerbar_backdrop_color", p.surface.hex()),
        ("headerbar_border_color", p.on_surface.hex()),
        ("headerbar_shade_color", "transparent".to_owned()),
        ("sidebar_bg_color", p.surface_container_low.hex()),
        ("sidebar_fg_color", p.on_surface.hex()),
        ("sidebar_backdrop_color", p.surface_container_low.hex()),
        ("sidebar_shade_color", "transparent".to_owned()),
        ("secondary_sidebar_bg_color", p.surface_container.hex()),
        ("secondary_sidebar_fg_color", p.on_surface.hex()),
        ("card_bg_color", p.surface_container.hex()),
        ("card_fg_color", p.on_surface.hex()),
        ("card_shade_color", "transparent".to_owned()),
        ("thumbnail_bg_color", p.surface_container_high.hex()),
        ("thumbnail_fg_color", p.on_surface.hex()),
        ("popover_bg_color", p.surface_container_high.hex()),
        ("popover_fg_color", p.on_surface.hex()),
        ("dialog_bg_color", p.surface_container_high.hex()),
        ("dialog_fg_color", p.on_surface.hex()),
        ("destructive_bg_color", p.error_container.hex()),
        ("destructive_fg_color", p.on_error_container.hex()),
        ("destructive_color", p.error.hex()),
        ("error_bg_color", p.error_container.hex()),
        ("error_fg_color", p.on_error_container.hex()),
        ("error_color", p.error.hex()),
        ("conduit_secondary_container", p.secondary_container.hex()),
        (
            "conduit_on_secondary_container",
            p.on_secondary_container.hex(),
        ),
        ("conduit_outline", p.outline.hex()),
        ("conduit_outline_variant", p.outline_variant.hex()),
    ];
    for (name, value) in &defs {
        let _ = writeln!(css, "@define-color {name} {value};");
    }
    let _ = writeln!(
        css,
        "@define-color conduit_surface_lowest {};",
        p.surface_container_lowest.hex()
    );
    let _ = writeln!(
        css,
        "@define-color conduit_surface_high {};",
        p.surface_container_high.hex()
    );
    let _ = writeln!(
        css,
        "@define-color conduit_surface_highest {};",
        p.surface_container_highest.hex()
    );
    let _ = writeln!(
        css,
        "@define-color conduit_on_surface_variant {};",
        p.on_surface_variant.hex()
    );

    if let Some(f) = font.filter(|f| is_safe_family(f)) {
        let _ = writeln!(
            css,
            "window, popover, dialog, .conduit-font {{ font-family: \"{f}\", sans-serif; }}"
        );
    }
    css.push_str(SHAPES);
    css
}

/// Font family names go inside a CSS string: allow only plain names.
fn is_safe_family(f: &str) -> bool {
    !f.is_empty()
        && f.len() <= 64
        && f.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-')
}

const SHAPES: &str = r#"
.conduit-card {
  border-radius: 24px;
  padding: 18px;
  background-color: @card_bg_color;
  color: @card_fg_color;
  box-shadow: none;
  border: none;
}
.conduit-hero {
  border-radius: 28px;
  padding: 24px;
  background-color: @conduit_secondary_container;
  color: @conduit_on_secondary_container;
}
.conduit-pill { border-radius: 999px; padding-left: 18px; padding-right: 18px; }
.conduit-tile {
  border-radius: 28px;
  padding: 14px;
  min-width: 120px;
  min-height: 64px;
  background-color: @conduit_surface_high;
  transition: background-color 160ms ease-out;
}
.conduit-tile:hover { background-color: @conduit_surface_highest; }
.conduit-tile:checked { border-radius: 20px; background-color: @accent_bg_color; color: @accent_fg_color; }
.conduit-artwork { border-radius: 16px; }
.dim-label, .conduit-variant { color: @conduit_on_surface_variant; opacity: 1; }
list.boxed-list, .boxed-list { border-radius: 24px; box-shadow: none; border: none; }
button.suggested-action, button.destructive-action, button.pill { border-radius: 999px; }
dialog.alert .response-area button { border-radius: 999px; }
dialog.alert entry { border-radius: 999px; min-height: 40px; padding: 0 14px; }
switch { border-radius: 999px; }
switch:checked { background-color: @accent_bg_color; }
switch:checked > slider { background-color: @accent_fg_color; }
scale trough { border-radius: 999px; min-height: 8px; }
scale highlight { background-color: @accent_bg_color; border-radius: 999px; }
progressbar > trough > progress { background-color: @accent_bg_color; border-radius: 999px; }
.conduit-swatch { border-radius: 999px; padding: 4px; min-width: 0; min-height: 0; }
.conduit-swatch.conduit-selected { background-color: @conduit_surface_highest; box-shadow: inset 0 0 0 2px @accent_color; }
.conduit-theme-list { background-color: transparent; }
.conduit-theme-list > row { border-radius: 16px; margin: 2px 6px; }
.conduit-theme-list > row.conduit-selected { background-color: @conduit_secondary_container; color: @conduit_on_secondary_container; }
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::roles::MonetPreset;

    #[test]
    fn defines_accent_and_surfaces() {
        let p = MonetPreset::PixelBlue.roles(true);
        let css = stylesheet(&p, None);
        assert!(css.contains("@define-color accent_bg_color #a8c7fa;"));
        assert!(css.contains("@define-color window_bg_color #111318;"));
        assert!(css.contains("@define-color card_bg_color #1e2025;"));
        assert!(!css.contains("font-family"));
        assert_eq!(css.matches('{').count(), css.matches('}').count());
    }

    #[test]
    fn font_only_when_safe() {
        let p = MonetPreset::Sage.roles(false);
        assert!(stylesheet(&p, Some(PREFERRED_FONT)).contains("font-family: \"Plus Jakarta Sans\""));
        assert!(!stylesheet(&p, Some("x\"; } * { color: red")).contains("font-family"));
    }
}
