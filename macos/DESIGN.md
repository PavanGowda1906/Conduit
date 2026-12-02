# Conduit — PixelOS Material 3 Expressive Design System

Extracted from Stitch project **PixelOS Desktop Companion Conduit** (`projects/1412883400001144777`) and adapted strictly to Conduit v2's honest live telemetry, local loopback architecture, and native SwiftUI + AppKit implementation rules.

---

## 1. Core Principles

1. **100% Native SwiftUI + AppKit:** Zero HTML/CSS, zero `WKWebView`.
2. **Single-Seed Monet Discipline:** All surfaces, navigation pills, active Quick Controls tiles, switches, progress indicators, and primary pill buttons derive mathematically from a single Monet seed hue (default: **Pixel Blue** `#A8C7FA`). Never mix competing accent hues (no teal/coral splits).
3. **Tonal Stratification (Zero Card Drop Shadows & Zero Strokes):** Depth comes purely from calibrated surface luminosity steps (`surface` -> `surfaceContainerLow` -> `surfaceContainer` -> `surfaceContainerHigh` -> `surfaceContainerHighest`). Max 2 levels of card nesting.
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
| `headlineMedium` | `24pt` | Semibold (600) | `0` | Section page headers (`Files`, `Apps`, `Alerts`, `Settings`, `Mirror & Camera`) |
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
- **Navigation Rail:**
  - Compact width: `84pt` (`surfaceContainerLow`), top inset clear of macOS traffic lights, app mark at top, 6 stacked destinations (`56 × 32pt` capsule pill with `matchedGeometryEffect` + filled icon when active), live battery/connection pill pinned at bottom, collapse/expand toggle (`84pt <-> 216pt`).
- **Quick Controls Tile (`PixelQuickTile`):**
  - Height `68pt` (comfortable click target), horizontal icon circle (`40pt`) + title + live subtitle.
  - Inactive: `surfaceContainerHigh`, `28pt` stadium radius, outlined icon.
  - Active: `primaryContainer`, `onPrimaryContainer` text/icon, morphed `20pt` squircle radius, filled icon.
  - Tactile press: `0.97` scale.
- **Segmented Group (`PixelSegmentedGroup` / `PixelGroupRow`):**
  - `24pt` outer corners (top of first row, bottom of last row), `6pt` inner corners, `2pt` gap between rows, `surfaceContainerHigh` (or `surfaceContainer`) fill.
- **Switches (`PixelSwitch`):**
  - `52 × 32pt` pill track (`primaryContainer` on / `surfaceContainerHighest` off), inner `check` (`✓`) or `close` (`×`) glyph inside thumb, spring thumb stretch on press/toggle.
- **Sliders (`PixelSlider`):**
  - `16pt` thick pill track (`primaryContainer` active fill / `surfaceContainerHighest` remaining track), subtle stop dots, vertical pill handle (`6 × 28pt` with gap notch).
- **Squiggly Media Progress (`PixelSquigglyProgress`):**
  - `TimelineView(.animation)` driven only when `isPlaying == true` (zero frames/CPU when paused); sine wave morphs smoothly to a straight horizontal line on pause.
- **Chips & FAB (`PixelFilterChip`, `PixelFAB`):**
  - Stadium filter chips (`36pt` height, checkmark icon on selection, `primaryContainer` when selected, `surfaceContainer` / `surfaceContainerHigh` when resting).
  - `PixelFAB`: `16pt` squircle `primaryContainer` floating button with `onPrimaryContainer` icon & bold label.
- **Floating Overlays (`FloatingToastController`, `ScreenshotPreviewPanel`):**
  - Non-activating `NSPanel` (`28pt` rounded tonal card, single window-level `NSVisualEffectView` under active `PixelPalette` tint, pill action buttons, `ConcealedType` OTP copy).

---

## 6. Motion (`PixelMotion`)

- `spatial`: `Animation.spring(response: 0.36, dampingFraction: 0.78)` (rail pill, tile corner morph, panel resize)
- `effects`: `Animation.spring(response: 0.24, dampingFraction: 0.96)` (color shifts, opacity, switch check fade)
- `bouncy`: `Animation.spring(response: 0.42, dampingFraction: 0.68)` (play/pause morph, FAB press)
- Respects `NSWorkspace.shared.accessibilityDisplayShouldReduceMotion` by substituting fast non-bouncy fades (`easeOut(duration: 0.14)`).
