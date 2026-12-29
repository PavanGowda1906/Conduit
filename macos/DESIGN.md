# Conduit — PixelOS Material 3 Expressive Design System

Extracted from Stitch project **PixelOS Desktop Companion Conduit** (`projects/1412883400001144777`) and adapted strictly to Conduit v2's honest live telemetry, local loopback architecture, and native SwiftUI + AppKit implementation rules.

---

## 1. Core Principles

1. **100% Native SwiftUI + AppKit:** Zero HTML/CSS, zero `WKWebView`.
2. **Single-Seed Monet Discipline:** All surfaces, navigation pills, active Quick Controls tiles, switches, progress indicators, and primary pill buttons derive mathematically from a single Monet seed hue (default: **Pixel Blue** `#A8C7FA`). Never mix competing accent hues (no teal/coral splits). The Now Playing picture and the ambient background made from it are content, not accents.
3. **Tonal Stratification (Zero Card Drop Shadows & Zero Strokes):** Depth comes purely from calibrated surface luminosity steps (`surface` -> `surfaceContainerLow` -> `surfaceContainer` -> `surfaceContainerHigh` -> `surfaceContainerHighest`). Max 2 levels of card nesting. One exception: while the theme follows Now Playing, the window canvas is the ambient picture and the containers are see-through tints of the same steps.
4. **Honest Live Data Only:** Title is `"Conduit"`. Every metric, state badge, notification, file listing, storage summary, media artwork, and permission indicator binds strictly to live Slice 1–7.3 Rust FFI / Swift stores. No fabricated timestamps, storage splits, output routes, or mock alerts.
5. **Motion Accessibility:** Spring physics obey `NSWorkspace.shared.accessibilityDisplayShouldReduceMotion` and pause frame loops completely when media is paused or idle.

---

## 2. Monet Color Tokens

### 2.1 Default Seed: Pixel Blue (`#A8C7FA`)

#### Dark Mode (Default)
| Token | Hex | Role |
|---|---|---|
| `surface` / `surfaceDim` | `#111318` | Base window canvas |
| `surfaceContainerLowest` | `#0C0E13` | Deep inset wells / icon boxes |
| `surfaceContainerLow` | `#1A1B21` (Stitch rail `#191C20` / `#1A1B21`) | Navigation rail, outer grouped shells |
| `surfaceContainer` | `#1E2025` | Standard list cards, secondary containers |
| `surfaceContainerHigh` | `#282A2F` (and `#23262C` tile/card step) | Resting Quick Controls tiles, segmented rows, storage card |
| `surfaceContainerHighest` | `#33353A` | Hover fills, switch inactive tracks |
| `surfaceBright` | `#37393F` | Elevated button hover surface |
| `primary` | `#D3E2FF` | High-emphasis tinted icons & highlights |
| `onPrimary` | `#0A315B` | Ink on `primary` |
| `primaryContainer` | `#A8C7FA` | Active rail pill, active Quick Controls tiles, active switches, primary CTA pills, squiggly track |
| `onPrimaryContainer` | `#062E6F` / `#33537F` | Deep cobalt ink on `primaryContainer` (high-contrast `#062E6F` for legibility on `#A8C7FA`) |
| `secondaryContainer` | `#464951` | Tonal active badges |
| `onSecondaryContainer` | `#B6B8C2` | Ink on `secondaryContainer` |
| `onSurface` | `#E2E2E9` | Primary titles and body text |
| `onSurfaceVariant` | `#C3C6D0` | Secondary labels, subtitles, inactive icons |
| `outline` | `#8D9199` | Muted metadata, inactive switch thumb |
| `outlineVariant` | `#43474F` | Subtle structural ticks/separators when needed |
| `error` | `#FFB4AB` | Destructive/error foreground |
| `errorContainer` | `#93000A` | Destructive action background |
| `onErrorContainer` | `#FFDAD6` | Text/icon on `errorContainer` |

#### Light Mode (Derived Single-Seed Tonal Scale)
Tonal equivalents computed from the same Monet seed HSB/HSL hue:
- `surface`: `#F8F9FE` (subtle cool seed tint)
- `surfaceContainerLowest`: `#FFFFFF`
- `surfaceContainerLow`: `#F1F3F9`
- `surfaceContainer`: `#EBEEF5`
- `surfaceContainerHigh`: `#E4E8F0`
- `surfaceContainerHighest`: `#DCE0E9`
- `primary`: `#2B5EA7` (deep accessible primary)
- `onPrimary`: `#FFFFFF`
- `primaryContainer`: `#D3E3FD` (soft Monet active tile/pill fill)
- `onPrimaryContainer`: `#041E49`
- `strong` (the main button, whatever is on or chosen): dark theme `primaryContainer` / `onPrimaryContainer`, light theme `primary` / `onPrimary`, darkened until the text has 4.5:1 (`ReadableFill`)
- `onSurface`: `#1A1C20`
- `onSurfaceVariant`: `#44474F`
- `outline`: `#74777F`
- `outlineVariant`: `#C4C6D0`
- `errorContainer`: `#FFDAD6` (onErrorContainer `#410002`)

### 2.2 Monet Seed Presets (5 Presets + Dynamic Artwork)
1. **Pixel Blue** (`#A8C7FA`, hue ~217°) — Default
2. **Sage** (`#9CD699`, hue ~117°) — Mineral Green
3. **Terracotta** (`#E8B999` / `#DF9B74`, hue ~22°) — Warm Terracotta
4. **Lavender** (`#D1BCF5`, hue ~262°) — Violet / Lavender
5. **Monochrome** (`#C7C6CB`, neutral low-chroma slate) — Carbon / Monochrome
- **Dynamic from Now Playing:** Optional persisted toggle that extracts a muted, balanced seed hue from live `MediaInfo.artworkJpeg` using `CIContext`/downsampled pixel chroma averaging when playing, smoothly animating palette transitions back to the selected preset when paused or cleared.

---

## 3. Typography (`Plus Jakarta Sans`)

Bundled font: `macos/Conduit/Resources/Fonts/PlusJakartaSans.ttf` (OFL, variable `wght` 200..800), registered at launch via `CTFontManagerRegisterFontsForURL`, with `.system(..., design: .rounded)` fallback.

| Role | Size | Weight | Tracking | Usage |
|---|---|---|---|---|
| `displaySmall` | `36pt` | Semibold (600) | `-0.015em` | Hero device model name (`V2437`), page hero titles |
| `headlineMedium` | `24pt` | Semibold (600) | `0` | Section page headers (`Files`, `Apps`, `Alerts`, `Settings`, `Mirror`) |
| `titleMedium` | `16pt` | Semibold (600) | `+0.01em` | Card titles, notification headers, group titles |
| `labelLarge` | `14pt` | Semibold (600) | `+0.01em` | Tile titles, pill CTA labels, filter chips |
| `bodyMedium` | `14pt` | Regular (400) | `+0.015em` | Body copy, alert descriptions, subtitles |
| `labelSmall` | `11pt` | Medium (500) | `+0.03em` | Rail captions, badges, timestamps, tile subtitles |

- **Numeric Readouts:** Ping (`ms`), battery (`%`), temperature (`°C`), storage sizes (`GB` / `free`), zoom (`x`), and counts use `.monospacedDigit()` (backed by system rounded tabular numerals where tabular figures prevent layout jitter).

---

## 4. Iconography (`Material Symbols Rounded`)

Bundled font: `macos/Conduit/Resources/Fonts/MaterialSymbolsRounded.ttf` (Apache 2.0 variable font with `FILL`, `GRAD`, `opsz`, `wght` axes), registered at launch via `CTFontManagerRegisterFontsForURL`.
- **Active vs Resting Morphing:** `isFilled: false` sets `'FILL' = 0.0`; `isFilled: true` sets `'FILL' = 1.0` via `CTFontDescriptorCreateCopyWithVariation`.
- **Automatic Fallback:** If font registration fails or a glyph is missing, `PixelIcon` automatically falls back to a mapped SF Symbol (`Image(systemName:)`).

---

## 5. Shape, Spacing & Component Geometry

- **Window:** Min `960 × 640`, default `1120 × 740`, `titlebarAppearsTransparent = true`, `fullSizeContentView`, autosave `"ConduitWorkspaceFrame"`.
- **Floating Navigation Pill (`PixelFloatingNavPill`):**
  - Centered `surfaceContainerHigh` capsule `18pt` above the bottom edge, 1px `outlineVariant @ 0.28` stroke, soft tonal shadow; content scrolls underneath it.
  - 6 destinations (`⌘1`–`⌘6`): Home, Files, Apps, Alerts, Mirror, Activity. Settings is its own window (`⌘,` or the button on Home), not a destination. All show icon and word, so nothing moves when another is chosen; icons alone only where the words don't fit. The active one is a gliding `strong` capsule (`matchedGeometryEffect`, `defaultSpatial`) with a filled icon. Alerts shows a live unread badge (`fastSpatial`).
  - Detached companion status pill (`10pt` gap): `Cable · 88%` / `Wi-Fi · 88%` / `Connecting…` / `Not connected`; a click opens the phone's panel (delay, temperature, Android version, Connect / Disconnect). It never disconnects by itself. Neither bar nor pill while no phone is paired.
  - Screens keep `PixelLayout.floatingNavClearance` (`88pt`) of bottom inset. Nothing else floats: a page's own buttons (Upload, New folder, Clear all) stand in its head.
- **Home (`HomeArrangement`, `PlayerStyle`):**
  - One header row (phone, one line with way and battery, Search, Settings). `HomePage` decides which Home it is: the guide, connected, or away with one card and one button (`AwayCard`). Connected there are two layouts the user picks in Settings: **Horizontal** (default; player `238`–`252pt` tall across the top, by window height, six tiles in 3 × 2) or **Vertical** (tall player at the side, `350`–`430pt` wide). With nothing playing there is no player. Below `820pt` of content width both stack the same way (only a fallback: the window cannot get that narrow).
  - The quick controls and the player's buttons are above the nav pill without scrolling, down to the minimum window.
- **Now Playing (`NowPlayingCard`):**
  - The picture fills the card: sharp at the right (or top), easing into its own soft copy. Text is white over a black fade that lies behind the text block itself, at full strength from the title's first line. Its strength follows the brightest place text may cross (`textLuminance`, `TextScrim`: at least 4.5:1).
  - Previous and next are dimmed in place when the app does not offer them, so play never jumps. Everything else (`PlayerSlots`) shows only when offered: 10 s back / forward, the app's own buttons with the app's own icons in our ink (a heart or thumbs from us only when it has none), speed, volume at the top right.
  - Tall: the app's own two buttons stand around previous / play / next, always as a pair so play stays in the middle; the rest is a second line, and a "more" menu from the seventh on. Wide: one line.
  - An own button without a usable icon shows its label, or its first letter where space is short.
  - Clicks show at once and are taken back if the phone does not follow within `2s`.
  - Sound output (`SoundOutputButton`): a `28pt` circle beside the app's name, filled while the sound plays on this Mac. Its popover lists the phone and this Mac with the Mac's current output; a choice that is not possible is dimmed, with the reason below.
- **Ambient background (`AmbientBackground`):**
  - Only while the theme follows Now Playing and something plays. One prepared soft picture per track, cross-faded (`1.2s`) and drifting slowly in Core Animation (8–20 fps). It fades back to the theme when playback pauses or stops, and does not drift while hidden or under Reduce Motion. The theme colour comes from the same picture (`NowPlayingArtStore`), so both change together. When the player appears or goes, the colours wait `0.4s` for the layout to settle. Nothing is blurred live and it adds no `NSVisualEffectView`.
  - Held to a luminance ceiling (dark `0.045`) or floor (light `0.72`) so theme text stays readable, with a fine static grain against banding.
  - Cards use `PixelPalette.overAmbient` (see-through tints). Anything floating over scrolling content uses `SolidSurfaces`.
- **Quick Controls Tile (`PixelQuickTile`):**
  - Height `68pt` (comfortable click target), horizontal icon circle (`40pt`) + title + live subtitle.
  - Inactive: `surfaceContainerHigh`, `28pt` stadium radius, outlined icon.
  - Active: `strong` fill and text, morphed `20pt` squircle radius, filled icon.
  - Can't be used now: only the icon is dim, the line names the next step (`ScreenNeed`), a click explains it and switches nothing on.
  - Tactile press: `0.96` scale with Force Touch tap; corner morph on `fastSpatial`, fill on `defaultEffects`.
- **Segmented Group (`PixelSegmentedGroup` / `PixelGroupRow`):**
  - `24pt` outer corners (top of first row, bottom of last row), `6pt` inner corners, `2pt` gap between rows, `surfaceContainerHigh` (or `surfaceContainer`) fill.
- **Switches (`PixelSwitch`):**
  - `52 × 32pt` pill track (`strong` on / `surfaceContainerHighest` off), inner `check` (`✓`) or `close` (`×`) glyph inside thumb, spring thumb stretch on press/toggle.
- **Sliders (`PixelSlider`):**
  - `16pt` thick pill track (`strong` active fill / `surfaceContainerHighest` remaining track), subtle stop dots, vertical pill handle (`6 × 28pt` with gap notch).
- **Squiggly Media Progress (`PixelSquigglyProgress`):**
  - `Canvas` inside `TimelineView(.animation)`; phase comes from wall-clock time only. On pause the amplitude decays to a flat line, then the timeline pauses. Also paused while the Workspace window is hidden; oscillation freezes under Reduce Motion.
  - With a known length the wave is the played part, up to the thumb; the rest is a flat line. Under Reduce Motion it still follows the track, once per second. The time text wakes only when its second changes.
  - The bar, the volume and the speed step with Left / Right. Unmute returns to the last level heard before the mute or the drag, never above the current output's maximum.
- **Chips (`PixelFilterChip`):**
  - Stadium filter chips (`36pt` height, checkmark icon on selection, `strong` when selected, `surfaceContainer` / `surfaceContainerHigh` when resting).
- **Floating Overlays (`FloatingToastController`, `ScreenshotPreviewPanel`):**
  - Non-activating `NSPanel` (`28pt` rounded tonal card, single window-level `NSVisualEffectView` under active `PixelPalette` tint, pill action buttons, `ConcealedType` OTP copy).

---

## 6. Motion (`PixelMotion`, `MotionTokens`)

Springs are `interpolatingSpring(mass: 1, stiffness: k, damping: c)` with `c = 2 * zeta * sqrt(k)` (math lives in `Helpers/MotionMath.swift`, unit-tested).

| Token | k | zeta | c | Used for |
|---|---|---|---|---|
| `fastSpatial` | 800 | 0.6 | 33.9 | Tile morph, switch thumb, chips, pill expansion, play/pause morph |
| `defaultSpatial` | 380 | 0.8 | 31.2 | Nav pill glide, alert insertion/recoil, rolling digits |
| `slowSpatial` | 200 | 0.8 | 22.6 | Tab content transitions |
| `fastEffects` | 3800 | 1.0 | 123.3 | Hover overlays, outlined <-> filled icons |
| `defaultEffects` | 1600 | 1.0 | 80.0 | Active fills, Monet palette transitions, Privacy Blur |
| `slowEffects` | 800 | 1.0 | 56.6 | Album-art scrim cross-fades |

- Reduce Motion: spatial tokens become critically damped, continuous animations freeze.
- `DisplayRefreshObserver` tracks the Workspace window's screen `maximumFramesPerSecond`, Reduce Motion, and window visibility. AppKit panels (`FloatingToastController`, `ScreenshotPreviewPanel`, `PairingQRPanel`) enter/exit with `CASpringAnimation` using `CAFrameRateRange(minimum: 60, maximum: maxFPS, preferred: maxFPS)` for their own screen.
- No frame-counted timers: continuous animation is wall-clock driven and pauses when the Workspace closes to the menu bar.

## 7. Themes (`PixelThemeStore`)

- **Dynamic color** (Settings → Wallpaper & Style): Off, Wallpaper (Mac desktop picture), Phone (Material You palette over `theme.get` / `telemetry.theme`, Android 12+), Now Playing (album art). When the source has nothing to offer, the static theme shows.
- **Static / fallback theme:** the 5 Monet seeds, ~800 terminal themes bundled from Ghostty (`Resources/Themes/terminal-themes.json`, regenerate with `scripts/import-ghostty-themes.py`), or user theme files.
- **User themes:** `~/.config/conduit/themes`, `~/.config/ghostty/themes` and pywal's `~/.cache/wal/colors.json`, watched with kernel file events and re-applied live. Parsers (Ghostty, kitty, Alacritty, pywal, base16/base24, Xresources, iTerm2, Windows Terminal) and the role mapping live in `Helpers/` and are unit-tested.
- Terminal themes set their own light/dark mode from the background; the accent comes from one of their ANSI hues (Auto prefers blue).


## 8. Android companion

- Jetpack Compose UI in `android/.../ui/` built from the same tokens: `PixelPalette` (identical roles and Pixel Blue values), Plus Jakarta Sans, Material Symbols Rounded (subset with `scripts/build-android-symbols.py`, FILL/wght/opsz axes kept), and the same spring tokens in `PixelMotion`.
- Floating nav pill (Home · Connect · Access · Settings) with a gliding active capsule, companion status pill, Quick Settings tiles, grouped rows, M3 Expressive switch, segmented buttons and rolling digits.
- Theme: **Match Mac** (the Mac pushes its live palette with `theme.set`, persisted on the phone), **Material You** (mapped exactly like the Mac's "Phone" dynamic color), or **Pixel Blue**.
- Animations are spring/time based on the vsync clock; activities request the display's fastest refresh rate, and "Remove animations" disables overshoot and pulses.
