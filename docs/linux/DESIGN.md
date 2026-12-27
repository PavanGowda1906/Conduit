# Conduit for Linux: the Lens design system

Lens is the visual language of the GTK4/libadwaita client (`linux/conduit-gtk/src/design/`). It is a
Linux-native take on a liquid-glass material: glass that bends the backdrop at its rim, catches light
from the pointer, adapts its tint to what is behind it, and moves on springs. It borrows the
*physics* of Apple's Liquid Glass, never its assets: no SF fonts, SF Symbols, Apple chrome, icons
or branding. Type is Google Sans Flex / Google Sans Code; symbols are Material Symbols Rounded.

Since 2026-12-25 Lens is the **Liquid Glass** choice of the Look setting. The default is **Pixel**: the same pages with
the Mac app's solid surfaces, sizes and type (Plus Jakarta Sans). Layout, text and behaviour are the same in both; the
building blocks are in `design/widgets/pixel.rs`, their classes (`px-*`) in the `PIXEL` part of `design/css.rs`. A
slider (`GlassTokens::tinted`) goes from Clear to Tinted; the contrast solver still has the last word.

Look at everything at once:

```sh
cargo run --manifest-path linux/Cargo.toml -p conduit-gtk -- --design-gallery
bash linux/scripts/design-shots.sh --gallery-only          # PNGs at 1280x820 and 760x700
bash linux/scripts/design-shots.sh --wallpaper ~/Pictures/wall.jpg --schemes dark
```

The gallery shows the connected Home dashboard (sample data, labelled), the same page with no phone
(the default on a fresh machine), the glass variants, every control, lists, stats, empty states, type
and symbols, and the Ctrl+K command bar.

## 1. Material

| Property | How Lens does it | Where |
|---|---|---|
| Lensing | The centre of a slab shows the backdrop 1:1; a 14 px rim band shows 8 progressively magnified, clipped copies (up to 12 px displacement), so edges bend the scene the way thick glass does. | `material.rs` `REFRACT_BAND`, `RINGS`, `ring_displacement`, `ring_scale` |
| Backdrop | The refracted texture is the clearer `soft` copy of the wallpaper (half size, light blur), saturated 1.5x. The window plane under it is the heavy `frost` copy plus a solved scrim. | `backdrop.rs` |
| Specular rim | A 1 px masked rim ring lit by a radial highlight at the light direction, plus a weaker counter-highlight opposite; an inner top glow and a bottom inner shade. | `GlassSurface` snapshot |
| Pointer light | The window-wide light direction eases toward the pointer on the `LIGHT` spring; slabs under the pointer get a soft glow. One tick callback for the whole window, stopped when settled. | `ambient.rs`, `material::step_light` |
| Adaptive tint | Each slab reads mean, spread and peak luminance of the backdrop under it (summed-area table) and raises its tint alpha until faint ink holds 4.5:1 over the worst case. | `tokens.rs` `glass_alpha`, `solve_alpha`, `PlaneLimit` |
| Variants | `Clear` (alpha .30-.38, default), `Tinted` (.62-.70, for paragraphs and long lists), `Accent` (accent at 15 percent, selected states). | `GlassVariant` |
| Shape | Corners morph on the `LIQUID` spring (response 0.35 s, damping 0.8). Nested radii are concentric: `inner = outer - padding`. | `GlassSurface::set_radius`, `tokens::concentric` |
| Press | Interactive slabs squish (scale ~0.97) on the `PRESS` spring and rebound. | `set_interactive`, `press`, `release` |
| Depth | Light, not lines: a wide soft outer shadow per elevation (0-3), the bottom inner shade and the top glow. No hard borders. | `tokens::ELEVATION` |
| Merging | Glide indicators stretch toward their target while moving (liquid "reach"), which reads as merging. True metaball merging of separate slabs is not implemented. | `widgets/glide.rs` |

The look (from Settings, or `CONDUIT_GLASS_MODE=on|off` and `CONDUIT_GLASS_TINT=0..1`) and the desktop decide what is
drawn:

| Level | Window plane (`PlaneMode`) | Slabs |
|---|---|---|
| Glass, compositor blurs | `Compositor`: scrim only; the compositor blurs the real desktop | refraction from the wallpaper copy (an approximation of what is really behind) |
| Glass, no compositor blur | `Painted`: frost + scrim from the wallpaper or the procedural scene | full lensing |
| Reduced | `Reduced`: painted plane, no motion | tonal glass, no refraction, no pointer light |
| Off / high contrast | `Solid` | solid tonal surfaces |

`gtk-enable-animations = false` and Reduced both stop springs, tick callbacks and CSS transitions.

## 2. Ambient layer and backdrop

`AmbientLayer` is the window's root: it paints the plane, owns the light, and gives every
`GlassSurface` below it the backdrop and the cover rectangle. Discovery runs on a worker thread
(`gio::spawn_blocking`), read-only, argv-only, 1.5 s timeout per tool, in this order:
`CONDUIT_WALLPAPER` (a path, or `none`), Caelestia's state file, `swww query`, `hyprpaper.conf`,
GNOME `gsettings` (GNOME-like desktops only), KDE `plasma-org.kde.plasma.desktop-appletsrc` (KDE
only). Only the origin kind is logged, never the path. Images over 96 MB or of other types are
ignored. Without a wallpaper Lens paints a procedural scene in the accent hue: a sky light field,
a faint light source, four ridgelines with atmospheric perspective and film grain (not blobs).
Products are cached per (hue bucket, dark) and rebuilt only when those change.

## 3. Tokens (`tokens.rs`)

`LensTokens::new(&roles, level)` derives every colour from the Monet roles, so Monet seeds and the
presets keep working. The Pixel Blue dark default matches the mockup: near-black blue-grey base,
accent `#A8C7FA`, ink `#E6ECF7`.

| Group | Tokens |
|---|---|
| Ink | `ink_strong`, `ink`, `ink_body`, `ink_muted`, `ink_faint` (all hold 4.5:1 on the worst glass) |
| Accent | `accent`, `on_accent`, `accent_hover`, `accent_pressed`, `accent_soft`, `accent_soft_hover`, `accent_soft_ink`, `accent_line` |
| Glass | `glass_tint`, `glass_clear`, `glass_tinted`, `film`, `rim_light`, `glow`, `shade`, `shadow` |
| States | `hover`, `pressed`, `selected`, `track`, `tile`, `solid`, `solid_high`, `error` |
| Space (`space::`) | `XXS 4, XS 8, S 12, M 16, L 24, XL 32, XXL 40, PAGE 56, PAGE_COMPACT 20`; `PAGE_BOTTOM 108` (clears the floating dock) |
| Shape (`shape::`) | `XS 4, S 8, M 12, L 16, L_INCREASED 20, XL 28, XL_INCREASED 32, XXL 48, FULL 9999, WINDOW 28, ICON_TILE 13, ROW 18, PHONE 46` |
| Type (`lens_type::`) | `HERO 72/72`, `DISPLAY 44`, `HEADLINE 28`, `TITLE 20`, `SECTION 17`, `BODY_LARGE 16/25`, `BODY 15/22`, `ROW_TITLE 14.5`, `LABEL 13`, `CAPTION 12.5`, `STAT 30` (Code), `MONO 14` (Code), `CLOCK 88` |
| Motion (`motion::`) | `LIQUID`, `PRESS`, `LIGHT`, `GLIDE` springs; `Spring::from_response(response, damping)`. CSS state transitions are colour-only (`HOVER_MS 120`, `STATE_MS 200`): never padding, margin, radius or size. Page entry is an opacity fade. |

CSS classes for type: `cg-hero-title cg-display cg-headline cg-title cg-section-title
cg-body-large cg-body cg-row-title cg-label cg-caption cg-stat cg-stat-unit cg-mono`. Ink:
`cg-ink-strong cg-ink cg-ink-body cg-ink-muted cg-ink-faint`. Old class and token names still work.

Fonts (`fonts.rs`): **Inter** (bundled `InterVariable.ttf`, family "Inter Variable", OFL) is the
default interface face, for an SF-like neutral look without Apple assets (no SF font is bundled,
downloaded or named anywhere). Google Sans Code stays the face for numbers, codes and paths
(`Face::Code`), Material Symbols Rounded the icon font. Loaded per process from
`$CONDUIT_FONT_DIR` (colon list), `/usr/share/conduit/fonts`, then the repo in debug builds.

Interface font setting: Settings > Interface font picks Inter, Google Sans Flex, Plus Jakarta Sans
or any family fontconfig lists (searchable, each previewed in itself). Stored as
`Settings.extra["ui_font"]` = `inter` | `google-sans-flex` | `plus-jakarta-sans` |
`system:<family>`; `$CONDUIT_UI_FONT` overrides it for a run. `fonts::set_ui_font` applies it live:
it regenerates a small override stylesheet (`fonts::stylesheet`) at the design store's priority,
right after the store's provider, that puts the chosen stack (`UiFont::stack`: the face, then
`FONT_FALLBACK` = Inter, Cantarell, `sans-serif`) on the Lens window, `.cg-font` and every
`Face::Sans` role. `tokens::FONT_STACK` is the Inter default the main stylesheet starts from.
Page stylesheets that set their own `font-family` should use `fonts::ui_stack()`.

Inter metrics: the `lens_type` tracking values are tuned for Google Sans Flex, so with Inter the
override replaces them with `fonts::inter_tracking_em` (slightly open at 12 px, 0 at 14, then
tighter: -0.012em at 20, -0.018em at 28, -0.024em at 44, -0.032em at 72 for the hero headline,
-0.038em at 88 for the clock) and sets Inter's optical size to the role size (`opsz` 14-32, so
headings 28 px and up use the Display cut). Weights are the role weights (hero/display 600).

## 4. Components

All live under `crate::design`. Numbers in parentheses are the defaults.

### Window wiring

```rust
let win = adw::ApplicationWindow::new(app);
crate::design::style_window(&win);
let overlay = gtk::Overlay::new();                  // page column goes here
overlay.set_child(Some(&column));                   // TopNav + content
let bar = CommandBar::new();                         // Ctrl+K
bar.attach(&overlay);
bar.install_shortcut(&win);
win.set_content(Some(&AmbientLayer::wrap(&overlay)));
```

Everything that draws glass must be a descendant of the `AmbientLayer`.

### GlassSurface (`material.rs`)

```rust
let g = GlassSurface::with_child(&content);
g.set_radius(shape::XL);              // morphs on LIQUID if changed later
g.set_padding_all(22);                // or set_padding(t, r, b, l)
g.set_variant(GlassVariant::Tinted);  // Clear | Tinted | Accent
g.set_elevation(2);                   // 0..3
g.set_interactive(true);              // press squish + pointer glow
let (panel, column) = glass_panel(gtk::Orientation::Vertical, 12, 20, shape::XL);
```

### HeroPhone, LockScreen, offline screen (`phone.rs`)

```rust
let phone = HeroPhone::new();
let ls = LockScreen::new();
ls.set_time("21", "47"); ls.set_date("Friday 18 December"); ls.set_battery(Some(78));
ls.set_alert(Some(("Bank · now", "Sign-in code", "…")));   // privacy: only what the user allowed
phone.set_screen(Some(&ls.root));
phone.set_power(PhonePower::On);
phone.set_description("Phone lock screen, 21:47");
phone.set_ringing(true);                                    // ring waves
// No phone:
phone.set_screen(Some(&offline_screen("Not connected", "Waiting for a phone over USB or Wi-Fi")));
phone.set_power(PhonePower::Off);
```

### Callouts (`widgets/callout.rs`)

```rust
let overlay = gtk::Overlay::new();
overlay.set_child(Some(&grid));
let callouts = CalloutLayer::new(&phone);
callouts.add_target(&battery_orb);
overlay.add_overlay(&callouts);
```

### DashboardGrid and StatTile (`widgets/dashboard.rs`)

Named-area grid with breakpoints `Compact < 760 <= Medium < 1100 <= Large < 1400 <= Wide`; a tier
without a layout uses the nearest smaller one.

```rust
let grid = DashboardGrid::new();
grid.set_gaps(40, 28);
grid.set_layout(Tier::Compact, &[Track::Fr(1.0)], &["intro", "phone", "side"]);
grid.set_layout(Tier::Large, &[Track::Fr(1.0), Track::Px(300), Track::Px(256)], &["intro phone side"]);
grid.attach("intro", &intro);
let t = StatTile::new("Round trip");
t.set_value(Some("4"), Some("ms"));   // None shows an en dash, never a fake number
t.set_caption(Some("USB, last minute"));
t.set_series(&samples);
```

### Pills, tiles, chips, segmented control (`widgets/lens.rs`)

```rust
action_pill(Some(sym::SCREEN), "Mirror screen", PillKind::Primary);  // Primary | Tonal | Glass
toggle_pill(Some(sym::SCREEN), "Mirror screen", "Stop mirroring");   // :checked opens to a stadium
action_tile(sym::CAMERA, "Camera"); toggle_tile(sym::RING, "Ring", "Stop");
icon_btn(sym::NEXT, "Next track", false); link_button("All alerts"); chip("Copy code", true);
let (head, action) = section_title("Recent alerts", Some("3 today"), Some("All alerts"));
let seg = SegmentedControl::new(&["USB", "Wi-Fi", "Automatic"], 2);  // keep the Rc alive
seg.connect_changed(|i| { /* … */ });
```

Switches: `widgets::controls::pixel_switch()` (48x24 track, 16 px thumb, accent when on).

### List rows (`widgets/lens.rs`)

```rust
let list = glass_list_lens();
let r = ListRow::new(sym::BANK, "Bank · now", "Sign-in code");
r.set_accent(true); r.set_code(Some("482 913")); r.set_trailing(Some(&chip("Copy code", true)));
list.append(&r.root);
```

### EmptyState (`widgets/surface.rs`)

```rust
let e = EmptyState::new(sym::ALERTS_OFF, "Notification access is off",
    "On the phone: Settings, Apps, Conduit, Allow restricted settings, then Notification access.",
    Some("Show me how"));
```

A glass orb with the symbol, a headline, guidance and one primary pill. Say what is missing and how
to fix it; never pretend.

### TopNav (`widgets/nav.rs`)

```rust
let nav = TopNav::new();
nav.set_unread(3);
nav.connect_selected(|section| { /* navigate */ });
win.add_breakpoint(nav.breakpoint());   // icons only below 1080 sp
```

The active-tab indicator is a clear glass stadium that glides between tabs on the `GLIDE` spring and
stretches while moving. The older `Navigation` / `NavPill` / `NavSidebar` still work.

### CommandBar (`widgets/command.rs`)

```rust
bar.add_command(sym::SCREEN, "Mirror screen", "Start scrcpy", "mirror scrcpy cast", move || { … });
bar.open(); bar.close(); bar.is_open();
```

Up/Down move, Enter runs, Escape or a click on the scrim closes. Matching is case-insensitive word
prefix over title, subtitle and keywords.

## 5. Page rules

- One hero per page (a phone, a big number or a headline at 72 px), then asymmetric support.
- Sentence case. No uppercase labels, emoji, gradient blobs, left-border accent cards or filler stats.
- Real states only: offline, empty, no permission and loading each get honest copy and one action.
- Numbers, codes and paths in Google Sans Code; everything else in Google Sans Flex.
- Spacing from `space::`; radii from `shape::`, nested radii concentric.
- Keyboard: everything focusable shows the 2 px accent ring; Ctrl+K opens commands.
- Privacy: notification text, codes and clipboard content may be shown, never logged.

## 6. Limits

- Lensing is a sampled approximation (layered magnified copies), not a per-pixel displacement
  shader; `GskGLShader` is deprecated in GTK 4.16 and absent on Cairo/Vulkan renderers.
- In compositor-blur mode the glass refracts the wallpaper copy, not the windows actually behind.
- Metaball merging between separate slabs and specular response to window motion are not
  implemented.
- The Broadway screenshot harness forces `CONDUIT_GLASS_MODE=on` (it has no compositor) and caps
  windows via size requests, as its virtual monitor is 1024x768.
