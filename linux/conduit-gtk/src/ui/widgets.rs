//! Small building blocks shared by the sections: Material 3 style cards, headings, pills, and
//! the app's CSS (PixelOS look: tonal cards with large radii, the Pixel Blue seed accent).


/// The app stylesheet. Tonal surfaces only: no card shadows, no strokes (macos/DESIGN.md).
pub const CSS: &str = r#"
@define-color accent_bg_color #a8c7fa;
@define-color accent_fg_color #062e6f;
@define-color accent_color #2b5ea7;

.conduit-card {
  border-radius: 24px;
  padding: 18px;
  background-color: alpha(currentColor, 0.05);
  box-shadow: none;
}
.conduit-hero {
  border-radius: 28px;
  padding: 24px;
  background-color: alpha(@accent_bg_color, 0.16);
}
.conduit-pill {
  border-radius: 999px;
  padding-left: 18px;
  padding-right: 18px;
}
.conduit-tile {
  border-radius: 20px;
  padding: 14px;
  min-width: 120px;
  min-height: 64px;
}
.conduit-tile:checked {
  background-color: @accent_bg_color;
  color: @accent_fg_color;
}
.conduit-artwork {
  border-radius: 16px;
}
.conduit-qr {
  background-color: #ffffff;
  border-radius: 20px;
  padding: 12px;
}
.conduit-sas {
  font-size: 32px;
  font-weight: 700;
  letter-spacing: 6px;
  font-feature-settings: "tnum";
}
.conduit-numeric {
  font-feature-settings: "tnum";
}
.conduit-problem {
  color: @warning_color;
}
"#;

/// Installs [`CSS`] for the default display.
pub fn install_css() {
    let Some(display) = gtk::gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
}
