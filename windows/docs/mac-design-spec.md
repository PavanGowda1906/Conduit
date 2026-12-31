# Conduit macOS UI: design spec for the Flutter/Windows port

The spec below comes from reading the Swift source; nothing was run. Where a doc comment and the code disagree, I give what the code does. A few examples:
- The `HomeView` comment says "2×3 grid", but there are 7 tiles.
- The `AppsView` comment says "96×96 icons", but the frame is 52×52.
- **No letter spacing, line height, pressed colours or drop shadows are set anywhere** except where listed below. Use the font's defaults; don't fill in Material 3 values.

All paths are relative to `../macos/Conduit/`.

**Corner styles.** SwiftUI `RoundedRectangle(style: .continuous)` is a squircle; Flutter's `RoundedRectangleBorder` is not. Where I write "(cont.)", use a continuous/superellipse shape, for example `ContinuousRectangleBorder` with a tuned radius, or a squircle package. These are always circular arcs:
- `Capsule`
- `PixelUnevenRoundedRectangle` (group rows)
- the play/pause button (`style: .circular`)

---

## 1. Theme and palette

### How colours are produced
There are three code paths, all ending in the same 19-role `PixelPalette` (`UI/PixelTheme/PixelPalette.swift:80-111`). The roles are:
- `surface`
- `surfaceContainerLowest`, `surfaceContainerLow`, `surfaceContainer`, `surfaceContainerHigh`, `surfaceContainerHighest`
- `primary`, `onPrimary`, `primaryContainer`, `onPrimaryContainer`
- `secondaryContainer`, `onSecondaryContainer`
- `onSurface`, `onSurfaceVariant`, `outline`, `outlineVariant`
- `error`, `errorContainer`, `onErrorContainer`
- plus `seedHex` and `isDark`

There is **no HCT or Material Color Utilities**. Everything is plain HSB maths, linear sRGB mixing and WCAG contrast.

1. **Monet presets** (`PixelPalette.swift:6-61`). Five presets: `pixel_blue`, `sage`, `terracotta`, `lavender`, `monochrome`.
   - Seed hue/saturation pairs (`:36-44`):

     | Preset | Hue | Saturation |
     |---|---|---|
     | pixelBlue | 217° | 0.33 |
     | sage | 117° | 0.28 |
     | terracotta | 23° | 0.43 |
     | lavender | 262° | 0.24 |
     | monochrome | 220° | 0.02 |

   - Pixel Blue **dark** is a hard-coded table (`:115-138`).
   - Every other preset/mode goes through `derive(hue:saturation:isDark:)` (`:145-211`).
2. **"819 themes"**: bundled Ghostty terminal themes in `Resources/Themes/terminal-themes.json`.
   - Format: `{version, source, themes:[{n, bg, fg, c?, sb?, p:[16 ANSI hex]}]}`. There are exactly 819 entries.
   - Mapped by `ThemeRoleMapper.roles(for:accent:)` (`Helpers/ThemeRoles.swift:~70-105`). User theme files (`~/.config/conduit/themes`, pywal, etc.) use the same mapper.
3. **Dynamic sources**: Off / Wallpaper / Phone / Now Playing (`PixelThemeStore.swift:8-33`).
   - Wallpaper and album art produce a seed through `MonetSeedExtractor` (16×16 downsample, circular mean hue, saturation = clamp(meanSat×0.58, 0.24, 0.44)), then `derive()`.
   - Phone uses Android's 5×13 tonal palettes, mapped by `roles(for:isDark:)` (`ThemeRoles.swift:~150-215`).

### Default theme: Pixel Blue
Seed `#A8C7FA`. Appearance defaults to Dark (`PixelThemeStore.swift:131`). The SwiftUI environment default is `.pixelBlueDark` (`PixelPalette.swift:258-260`).

Light values are computed by me with standard HSV→RGB; the app goes through `NSColor(hue:…)` → sRGB, so expect ±1 per channel.

| Role | Dark (hard-coded) | Light (derived) |
|---|---|---|
| surface | #111318 | #F1F4F9 |
| surfaceContainerLowest | #0C0E13 | #FFFFFF |
| surfaceContainerLow | #191C20 | #E8EBF1 |
| surfaceContainer | #1E2025 | #E1E5EB |
| surfaceContainerHigh | #23262C | #D9DDE4 |
| surfaceContainerHighest | #2D3037 | #D1D5DD |
| primary | #D3E2FF | #4F6A94 |
| onPrimary | #0A315B | #FFFFFF |
| primaryContainer | #A8C7FA | #D1DFF5 |
| onPrimaryContainer | #062E6F | #1D2A3D |
| secondaryContainer | #464951 | #C9CED6 |
| onSecondaryContainer | #D8DAE3 | #2D2F30 |
| onSurface | #E2E2E9 | #1F2021 |
| onSurfaceVariant | #C3C6D0 | #4D4F52 |
| outline | #8D9199 | #787A7D |
| outlineVariant | #43474F | #BFC2C7 |
| error | #FFB4AB | #BA1A1A |
| errorContainer | #93000A | #FFDAD6 |
| onErrorContainer | #FFDAD6 | #410002 |

The accent role in this app is **primaryContainer**: selected pills, nav highlight, switch track and so on. `primary` is used for hover-on-accent and for accent text.

### `derive()` formula (`PixelPalette.swift:145-211`)
Inputs:
- `h` = hue in 0…1
- `s` = clamp(sat, 0, 0.55)
- `n` (neutral saturation) = min(s×0.28, 0.14)

Each colour below is `HSB(h, saturation, brightness)`.

**Dark mode**

| Role | Saturation | Brightness |
|---|---|---|
| surface | n×1.1 | 0.095 |
| surfaceContainerLowest | n×1.2 | 0.072 |
| surfaceContainerLow | n | 0.125 |
| surfaceContainer | n×0.95 | 0.145 |
| surfaceContainerHigh | n×0.9 | 0.172 |
| surfaceContainerHighest | n×0.85 | 0.215 |
| primary | max(s×0.55, 0.02) | 0.99 |
| onPrimary | min(s×1.8, 0.88) | 0.28 |
| primaryContainer | s | 0.96 |
| onPrimaryContainer | min(s×1.9, 0.92) | 0.32 |
| secondaryContainer | n×0.8 | 0.30 |
| onSecondaryContainer | n×0.4 | 0.86 |
| onSurface | n×0.35 | 0.91 |
| onSurfaceVariant | n×0.45 | 0.78 |
| outline | n×0.4 | 0.58 |
| outlineVariant | n×0.6 | 0.31 |

Error roles are fixed in dark mode: `#FFB4AB` / `#93000A` / `#FFDAD6`.

**Light mode**, with `ls` = min(s×0.85, 0.48)

| Role | Saturation | Brightness |
|---|---|---|
| surface | n×0.35 | 0.975 |
| surfaceContainerLowest | — | white |
| surfaceContainerLow | n×0.42 | 0.945 |
| surfaceContainer | n×0.48 | 0.922 |
| surfaceContainerHigh | n×0.54 | 0.896 |
| surfaceContainerHighest | n×0.58 | 0.865 |
| primary | min(ls×1.65, 0.78) | 0.58 |
| onPrimary | — | white |
| primaryContainer | max(ls×0.52, 0.02) | 0.96 |
| onPrimaryContainer | min(ls×1.85, 0.90) | 0.24 |
| secondaryContainer | n×0.65 | 0.84 |
| onSecondaryContainer | n×0.7 | 0.19 |
| onSurface | n×0.6 | 0.13 |
| onSurfaceVariant | n×0.55 | 0.32 |
| outline | n×0.4 | 0.49 |
| outlineVariant | n×0.45 | 0.78 |

Error roles are fixed in light mode: `#BA1A1A` / `#FFDAD6` / `#410002`.

**Computed hexes for the other presets.** Columns: surface / sCLow / sC / sCHigh / sCHighest / primary / onPrimary / primaryContainer / onPrimaryContainer / onSurface / onSurfaceVariant / outline / outlineVariant.

| Preset | Mode | Values |
|---|---|---|
| Sage | dark | #161816 #1E201D #222522 #292C29 #333733 #D8FCD6 #254723 #B4F5B0 #285226 #E2E8E2 #C0C7C0 #8F948F #4C4F4B |
| Sage | light | #F2F9F2 #E9F1E9 #E3EBE2 #DBE4DB #D3DDD3 #5D945A #FFFFFF #D8F5D7 #243D22 #202120 #4E524E #797D79 #C0C7C0 |
| Terracotta | dark | #181615 #201E1C #252221 #2C2927 #373331 #FCD8C1 #472510 #F5B48C #52280F #E8E2DE #C7C0BC #94908D #4F4C49 |
| Terracotta | light | #F9F2EE #F1E9E5 #EBE3DE #E4DBD6 #DDD3CD #945D3B #FFFFFF #F5D8C6 #3D2414 #21201F #524E4C #7D7977 #C7C0BC |
| Lavender | dark | #171618 #1F1E20 #232325 #2A292C #353437 #E7DBFC #342947 #D0BAF5 #3A2C52 #E5E3E8 #C3C1C7 #919094 #4D4C4F |
| Lavender | light | #F5F3F9 #EDEAF1 #E6E4EB #DFDCE4 #D7D4DD #746294 #FFFFFF #E4DBF5 #2F263D #202021 #504F52 #7B7A7D #C3C1C7 |
| Monochrome | dark | #181818 #202020 #252525 #2C2C2C #373737 #F7F9FC #454647 #F0F2F5 #4E5052 #E8E8E8 #C6C7C7 #949494 #4F4F4F |
| Monochrome | light | #F8F8F9 #F0F1F1 #EAEBEB #E4E4E4 #DCDCDD #909194 #FFFFFF #F0F2F5 #3B3C3D #212121 #515152 #7D7D7D #C6C7C7 |

**Swatch colours** in the theme picker (4 quadrants, `PixelPalette.swift:47-60`):

| Preset | Quadrants |
|---|---|
| pixelBlue | A8C7FA D3E2FF 274773 0A315B |
| sage | 9CD699 C2ECC0 244F27 123815 |
| terracotta | E5A982 FFDCC6 6B3B1E 46220B |
| lavender | D1BCF5 ECE0FD 49346D 331F54 |
| monochrome | C7C6CB E4E2E7 44464C 2D3036 |

### Terminal-theme mapping (`ThemeRoles.swift`, `ThemeColor.swift`)
Helpers:
- `mix(a, b, t)` is linear in sRGB.
- `isDark` means luminance < 0.18 (WCAG relative luminance).
- `ensuringContrast(r, bg)` binary-searches 16 steps mixing toward white (dark bg) or black (light bg) until contrast ≥ r.

Accent: `ThemeAccent` Auto/Red/Green/Yellow/Blue/Magenta/Cyan = ANSI 1…6. Normal vs bright: whichever contrasts more with bg. Auto picks blue if its saturation ≥ 0.18 and contrast ≥ 2.2; otherwise the most saturated readable hue among [4,5,6,2,3,1].

Roles (bg = theme background, fg = theme foreground):

| Role | Value |
|---|---|
| surface | bg |
| surfaceContainerLowest | dark: mix(bg, black, 0.3); light: mix(bg, white, 0.6) |
| surfaceContainerLow | mix(bg, fg, 0.035) |
| surfaceContainer | mix(bg, fg, 0.06) |
| surfaceContainerHigh | mix(bg, fg, 0.09) |
| surfaceContainerHighest | mix(bg, fg, 0.13) |
| primaryContainer | accent |
| primary | (dark: mix(accent, white, 0.3); light: mix(accent, black, 0.25)), ensured 3.0 vs bg |
| onPrimary | best contrast of [bg, black, white] |
| onPrimaryContainer | first of [bg, mix(bg, black, .5), fg] reaching 4.5, else best |
| secondaryContainer | mix(bg, accent, 0.22) |
| onSecondaryContainer | fg ensured 4.5 against secondaryContainer |
| onSurface | fg ensured 4.5 |
| onSurfaceVariant | mix(fg, bg, 0.25) ensured 3.5 |
| outline | mix(fg, bg, 0.5) |
| outlineVariant | mix(fg, bg, 0.78) |
| error | red (ANSI 1 or 9, higher contrast), ensured 3.0 |
| errorContainer | mix(bg, red, dark 0.32 / light 0.22) |
| onErrorContainer | (dark: mix(red, white, .55); light: mix(red, black, .55)), ensured 4.5 |

A terminal theme forces dark/light from its own bg.

### Phone (Android system palette) mapping
Tones are indexed 0, 10, 50, 100 … 900, 1000. Palettes: a1/a2 = accent1/2, n1/n2 = neutral1/2.

| Role | Dark | Light |
|---|---|---|
| surface | mix(n1.900, n1.1000, .35) | mix(n1.10, n1.50, .5) |
| surfaceContainerLowest | mix(n1.900, n1.1000, .55) | n1.0 |
| surfaceContainerLow | n1.900 | n1.50 |
| surfaceContainer | mix(n1.900, n1.800, .25) | mix(n1.50, n1.100, .5) |
| surfaceContainerHigh | mix(n1.900, n1.800, .5) | n1.100 |
| surfaceContainerHighest | n1.800 | mix(n1.100, n1.200, .4) |
| primary | a1.100 | a1.600 |
| onPrimary | a1.800 | n1.0 |
| primaryContainer | a1.200 | a1.100 |
| onPrimaryContainer | a1.800 ensured 4.5 | a1.900 |
| secondaryContainer | a2.700 | a2.100 |
| onSecondaryContainer | a2.100 | a2.900 |
| onSurface | n1.100 | n1.900 |
| onSurfaceVariant | n2.200 | n2.700 |
| outline | n2.400 | n2.500 |
| outlineVariant | n2.700 | n2.200 |
| error / errorContainer / onErrorContainer | fixed M3 values (as above) | fixed M3 values (as above) |

### Storage and selection (`PixelThemeStore.swift:77-85`, `:129-155`, `:239-283`)
UserDefaults keys:

| Key | Contents |
|---|---|
| `pixelAppearancePreference` | light / dark / system; default dark |
| `pixelThemeStatic` | `monet:pixel_blue` / `terminal:<name>` / `custom:<abs path>`; default monet:pixel_blue |
| `pixelThemeDynamicSource` | off / wallpaper / phone / now_playing; default off |
| `pixelThemeAccent` | auto / red / green / yellow / blue / magenta / cyan |
| `pixelThemeLastPhoneTones` | 65 ints |

Legacy keys: `pixelMonetPreset`, `pixelDynamicFromNowPlaying`.

Resolution order:
1. The dynamic source, if it currently has colours.
2. Otherwise the static theme.
3. A terminal/custom theme ignores the appearance setting and uses its bg darkness.

Palette changes cross-fade the whole tree with `defaultEffects` (`WorkspaceView.swift:72`). The window background is set to `surface`.

---

## 2. Typography (`UI/PixelTheme/PixelTypography.swift`)

**Fonts** (`Resources/Fonts/`):
- `PlusJakartaSans.ttf`: variable font, `wght` axis 200–800, default 400. Named PostScript instances: `PlusJakartaSans-Regular`, `…-Regular_Medium` (500), `…_SemiBold` (600), `…_Bold` (700), `…_Light` (300). Fallback: SF Rounded.
- `MaterialSymbolsRounded.ttf` (15 MB): axes `FILL` 0–1, `GRAD` -50…200 (never set, so 0), `opsz` 20–48, `wght` 100–700.

**Type scale** (`:154-166`). All styles are Plus Jakarta Sans. Letter spacing and line height are **not set**.

| Token | Size | Weight |
|---|---|---|
| displaySmall | 34 | semibold (600) |
| headlineMedium | 24 | 600 |
| titleLarge | 20 | 600 |
| titleMedium | 16 | 600 |
| labelLarge | 14 | 600 |
| bodyMedium | 14 | regular (400) |
| labelMedium | 12 | medium (500) |
| labelSmall | 11 | 500 |

**Numeric helper.** `PixelTypography.numeric(size, weight = .medium)` resolves to `.system(size, weight, design: .rounded).monospacedDigit()` (`:92-94`). That is SF Pro Rounded with tabular digits, and it is **not bundled**. On Windows, substitute (for example Plus Jakarta Sans or Nunito) with `FontFeature.tabularFigures()`.
- Sizes used: 9, 10, 11, 12, 13, 15.
- Numbers animate with `.contentTransition(.numericText())` on `defaultSpatial` (rolling digits).

Toast panels (AppKit) use Plus Jakarta directly: 12/600 app label, 14/600 title, 13/400 body, 11/500 status, 12/600 buttons.

---

## 3. Icons (`UI/PixelTheme/PixelIcon.swift`)

**Rendering** (`:19-30`, `:115-144`):
- The glyph is drawn as a single character in a `size×size` frame.
- Axes: `FILL` = 1 if `isFilled`, else 0. `opsz` = clamp(size, 20, 48). `wght` mapping: regular → 400, medium → 450, semibold → 500, bold/heavy → 600, light → 300.
- `nsImage` (menus/panels) always uses weight medium (450).
- Unknown names fall back to SF Symbols. Two names referenced in code are **not mapped** and so draw the fallback circle: `download_done` (HandoffController.swift:167) and `wireless` (TelemetryStore.swift:144).

Flutter: `Icon(IconData(cp, fontFamily: 'MaterialSymbolsRounded'), size:, fill:, weight:, opticalSize:)`. The codepoints are specific to this font version (for example `search` = ef7a, `home` = e9b2), so **ship this exact TTF**; the `material_symbols_icons` package's codepoints may differ.

**Codepoint map** (`:55-221`, 161 names). The PC Mode, Quick Settings and window-control entries near the end are used mostly by PC Mode (not specified here).

| Name | CP | Name | CP | Name | CP |
|---|---|---|---|---|---|
| hub | e9f4 | home | e9b2 | folder | e2c7 |
| folder_open | e2c8 | folder_shared | e2c9 | create_new_folder | e2cc |
| apps | e5c3 | notifications | e7f5 | notifications_active | e7f7 |
| notifications_off | e7f6 | photo_camera | e412 | cameraswitch | efeb |
| settings | e8b8 | tune | e429 | battery_full | e1a5 |
| battery_charging_full | e1a3 | battery_std | e1a5 | battery_alert | e19c |
| content_paste | e14f | content_copy | e14d | screen_share | e0e2 |
| desktop_windows | e30c | ring_volume | f0dd | volume_up | e050 |
| volume_off | e04f | storage | e1db | hard_drive | f80e |
| eject | e8fb | upload_file | e9fc | download | f090 |
| cloud_upload | e2c3 | music_note | e405 | skip_previous | e045 |
| skip_next | e044 | play_arrow | e037 | pause | e034 |
| call | f0d4 | call_end | f0bc | phone_in_talk | e61d |
| sms | e625 | chat | e0c9 | security | e32a |
| key | e73c | check | e668 | check_circle | f0be |
| close | e5cd | error | f8b6 | warning | f083 |
| info | e88e | shield | e9e0 | lock | e899 |
| visibility | e8f4 | visibility_off | e8f5 | search | ef7a |
| refresh | e5d5 | swap_vert | e8d5 | arrow_upward | e5d8 |
| arrow_downward | e5db | arrow_back | e5c4 | chevron_left | e5cb |
| chevron_right | e5cc | expand_more | e5cf | expand_less | e5ce |
| more_horiz | e5d3 | more_vert | e5d4 | delete | e92e |
| edit | f097 | open_in_new | e89e | smartphone | e7ba |
| screenshot | f056 | screenshot_monitor | ec08 | photo | e693 |
| movie | e404 | audiotrack | e405 | description | e873 |
| picture_as_pdf | e415 | folder_zip | eb2c | schedule | efd6 |
| history | e8b3 | clear_all | e0b8 | done_all | e877 |
| send | e163 | reply | e15e | flashlight_on | f00b |
| flashlight_off | f00a | palette | e40a | wallpaper | e1bc |
| dark_mode | e51c | light_mode | e518 | contrast | eb37 |
| usb | e1e0 | cable | efe6 | link | e250 |
| link_off | e16f | terminal | eb8e | build | f8cd |
| auto_awesome | e65f | dock_to_left | f7e5 | side_navigation | e9e2 |
| left_panel_open | f716 | left_panel_close | f717 | speed | e9e4 |
| videocam | e04b | zoom_in | e8ff | aspect_ratio | e85b |
| screen_rotation | f2d5 | stay_current_portrait | e7ba | layers | e53b |
| flip_to_front | e883 | crop_free | e3c2 | save | e161 |
| file_download | f090 | sync_alt | ea18 | bolt | ea0b |
| thermostat | f076 | wifi | e63e | lan | eb2f |
| qr_code_2 | e00a | laptop_mac | e320 | mic | e31d |
| graphic_eq | e1b8 | wifi_tethering | e1e2 | timer | e425 |
| power_settings_new | e8ac | battery_0_bar | ebdc | battery_1_bar | ebd9 |
| battery_2_bar | ebe0 | battery_3_bar | ebdd | battery_4_bar | ebe2 |
| battery_5_bar | ebd4 | battery_6_bar | ebd2 | mobile_off | e201 |
| auto_awesome_mosaic | e660 | add | e145 | remove | e15b |
| wifi_off | e648 | signal_cellular_alt | e202 | mobiledata_off | f034 |
| bluetooth | e1a7 | bluetooth_disabled | e1a9 | airplanemode_active | e195 |
| airplanemode_inactive | e194 | vibration | e62d | do_not_disturb_on | e644 |
| location_on | e0c8 | location_off | e0c7 | qr_code_scanner | f206 |
| minimize | e931 | crop_square | e3c6 | filter_none | e3e0 |
| open_in_full | f1ce | close_fullscreen | f1cf | vertical_split | e949 |
| mouse | e323 | keyboard | e312 | stop_circle | ef71 |
| circle | ef4a | restart_alt | f053 | volume_down | e04d |
| fiber_manual_record | e061 | mic_off | e02b | | |

**`PixelMorphIcon`** (`PixelComponents.swift:115-138`) stacks the outlined and filled glyphs and cross-fades them on `fastEffects`; the filled glyph scales 0.86 → 1.

---

## 4. Components (`UI/PixelTheme/PixelComponents.swift`, unless noted)

### Shared interaction
- **Press** (`PixelTactileButtonStyle`, `:71-110`): scale to `pressedScale` (default 0.97); press animates on fastEffects, release on fastSpatial; no scale under Reduce Motion. There is **no pressed colour** anywhere. `haptic` is a Force Touch tap and can be a no-op on Windows.
- **Hover**: a colour swap animated on fastEffects.
- **Disabled**: opacity 0.45, no other change.
- **Focus ring** (`PixelFocus.swift:104-117`): `onSurface` @ 0.92, 2 px stroke, inset −5 px (3 px gap + 2 px stroke). Shape is capsule, circle or rounded(r + 5). Shown only after Tab/arrow-key navigation, not after clicks; fades on fastEffects. Space/Return activates.

### PixelPillButton (`:148-230`)
- Layout: Capsule; height default 38 (used: 26, 30, 32, 34, 36, 38, 44); horizontal padding 16; icon–label gap 7; optional `fillWidth`.
- Icon 16, weight medium, filled only for role primary. When the icon changes: scale 0.5 + opacity transition.
- Label `labelLarge`, 1 line.

| Role | Resting bg | Hover bg | Foreground |
|---|---|---|---|
| primary | primaryContainer | primary | onPrimaryContainer |
| tonal | surfaceContainerHigh | surfaceContainerHighest | onSurface |
| surface | surfaceContainerLow | surfaceContainerHigh | onSurface |
| destructive | errorContainer | errorContainer @0.9 | onErrorContainer |

### PixelQuickTile (Quick Settings tile, `:236-314`)
- Size: height 68, full width, horizontal padding 14, HStack gap 12.
- Icon circle 40: active fill onPrimaryContainer @0.14, inactive surfaceContainerLow. Inside, a `PixelMorphIcon` 20 (medium), filled when active; colour onPrimaryContainer active / onSurfaceVariant inactive.
- Title `labelLarge` (onPrimaryContainer / onSurface); subtitle `labelSmall` (onPrimaryContainer @0.82 / onSurfaceVariant); gap 2; 1 line each.
- Background: active primaryContainer (hover primary); inactive surfaceContainerHigh (hover surfaceContainerHighest).
- Corner (cont.): **28 when off, 20 when on**, morphing on fastSpatial; fill animates on defaultEffects.
- Press 0.96 + haptic.

### Segmented groups (Android 16 grouped list, `:318-393`)
- `PixelSegmentPosition`: single / first / middle / last, from index and count.
- `PixelSegmentedGroup` is a VStack with **2 px gap**.
- `PixelGroupRow` uses circular arcs (`PixelUnevenRoundedRectangle`, `:7-64`):
  - Outer corners 24, inner corners 6: first = 24 top / 6 bottom; middle = 6/6; last = 6 top / 24 bottom; single = 24 all round.
  - Default padding: top 14, left 16, bottom 14, right 16.
  - Fill: `baseColor` or surfaceContainerHigh.
  - Hover: only when `useHighestOnHover` is true, the fill becomes surfaceContainerHighest (fastEffects). Otherwise there is no hover state; the 0.92-opacity branch in the code is never used.

### PixelSwitch (`:397-443`)
- Track: capsule 52×32; on = primaryContainer, off = surfaceContainerHighest. **No outline** on the off track.
- Thumb: off 20×20 in `outline` colour; on 24×24 in onPrimaryContainer. While pressed the width stretches to 28 (height unchanged).
- Thumb icon: `check` (on) / `close` (off), 14, bold, coloured the same as the track.
- Thumb inset from the track ends: 4 when on, 6 when off.
- All changes animate on fastSpatial; haptic on toggle.

### PixelSlider (`:447-530`)
- Frame height 30.
- Track: capsule 16 high, surfaceContainerHighest.
- Active fill: primaryContainer capsule, width max(thumbX + 2, 16), where thumbX = 8 + fraction × (width − 16).
- Stop dots: 4×4. Dots at or below the value are onPrimaryContainer @0.45; the rest are outline @0.55.
- Handle: a 12×28 capsule in surfaceContainer (the "gap collar"), with a 6×28 primaryContainer capsule on top.
- Value changes are not animated. Left/Right arrows step by `step` (or 1/20 of the range).

### PixelSquigglyProgress (`:539-660`)
- Height 18; stroke 3.5, round caps; sampled every 2 px.
- Wave: y = mid + sin(x/26·2π − phase)·amp. Amplitude 3.2 while playing; phase = time × 3.4 rad/s.
- Colours: wave primaryContainer while playing, otherwise outline. Unplayed track outlineVariant @0.6, drawn only when progress < 1. Thumb dot 10, primaryContainer, drawn only when `progress` is given.
- Amplitude moves critically damped: x(t) = to + (from − to)(1 + ωt)e^(−ωt), with ω = √800 (slowEffects).
- Freezes under Reduce Motion or when the window is hidden.

### PixelSegmentedButtons (connected segmented control, `:712-783`)
- Track: capsule in `trackColor` (default surfaceContainer); padding 4; gap between segments 4.
- Segment: height default 36 (used: 32, 34); horizontal padding 8 if `fillWidth`, else 14 at natural width; `labelMedium`.
- Active segment: primaryContainer capsule that **glides** between segments (shared-element / `AnimatedAlign` on fastSpatial). Text onPrimaryContainer, plus a `check` icon (14, bold, gap 5) that springs in with scale 0.3 (anchor trailing) + opacity.
- Inactive text: onSurfaceVariant.
- No hover state. Press 0.97; haptic on change.

### PixelFilterChip (`:787-888`)
- Size: capsule height 36, horizontal padding 14, gap 6.
- Resting fill surfaceContainer (hover surfaceContainerHigh).
- Selected: an extra capsule in primaryContainer (hover primary).
  - Inside a `PixelGlideScope(id)` (`:682-695`), that one selected capsule glides between chips (matchedGeometry); otherwise it fades in.
  - Leading `check` icon (15, bold, onPrimaryContainer) when `showCheckmarkWhenSelected` (default true), entering with scale 0.3 (anchor leading) + opacity.
  - Otherwise the optional icon is a `PixelMorphIcon` 16 (medium), filled when selected.
- Title `labelMedium`: onPrimaryContainer when selected, onSurface otherwise.
- Optional badge: numeric 11 semibold, padding 6 horizontal / 2 vertical, capsule. Background onPrimaryContainer @0.14 when selected, surfaceContainerHighest otherwise; text onPrimaryContainer / onSurfaceVariant.
- Animation: fastSpatial.

### PixelFAB (`:890-936`)
- Size: min 56×56; corner 16 (cont.); horizontal padding 20 when it has a title; gap 10.
- Icon 22 (medium), filled unless tonal; label `labelLarge`.
- Primary: primaryContainer (hover primary), foreground onPrimaryContainer.
- Tonal: surfaceContainerHigh (hover Highest), foreground onSurface.
- **No shadow.** Press 0.96 + haptic.

### PixelCard (`:940-968`)
Corner 24 (cont.), padding 20, fill surfaceContainerHigh by default, full width, leading-aligned. Values used in screens: 24/18, 24/20, 28/22.

### PixelEmptyState (`:970-1003`)
- VStack, gap 12, centred, fills the available space, padding 32.
- Circle 64 in surfaceContainerHigh with an outlined icon 28 in **primaryContainer**.
- Title `titleMedium` onSurface; message `bodyMedium` onSurfaceVariant, centred, max width 340.

### Other pieces
- **PixelPulseDot** (`PixelMotion.swift:344-379`): canvas `size×2`. Halo radius = size/2 + wave·size·0.45 at opacity 0.35·(1 − wave); wave is a 1.4 s sine; the solid dot is drawn on top.
- **Badges.** Status chips are text in a capsule; recurring combinations:
  - labelSmall, padding 12/6, primaryContainer/onPrimaryContainer (positive); errorContainer/onErrorContainer (error); surfaceContainerLow/onSurfaceVariant (neutral).
  - "Live": labelSmall, padding 10/5, primaryContainer.
- **Search pills.** There is no shared component; each is a capsule with a leading `search` icon, a plain text field (bodyMedium, onSurface) and a `close` 15–16 clear button.
  - Files: 220×36, surfaceContainerLow, padding 14, icon 17.
  - Apps: full width × 44, surfaceContainerLow, padding 16, icon 19, plus a `⌘K` keycap.
  - Settings shortcuts: × 44, surfaceContainerHigh, padding 16.
  - Theme list: × 38, surfaceContainerLow, padding 14.
- **Progress indicators** are native `ProgressView` (spinner, small).
- **Shadows** exist only on the floating capsules (§5) and the system shadow of the toast panel.

---

## 5. Window and layout

**Workspace window** (`WorkspaceWindowController.swift:15-29`):
- Default 1120×740, **min 960×640**, centred, frame autosaved as "ConduitWorkspaceFrame".
- Transparent title bar, hidden title, full-size content (traffic lights overlay the content).
- Background = palette.surface. Opening it shows a Dock icon; closing returns to menu-bar-only mode.

**Shell** (`UI/WorkspaceView.swift`): a ZStack with surface fill, section content (full size) and the nav pill at bottom centre with **18 px bottom padding**.

**Every screen:**
- horizontal padding **28**, top padding **20**;
- bottom padding `PixelLayout.floatingNavClearance` = **88** (`PixelFloatingNavPill.swift:5-9`).

**Section titles:**
- Screen title: `headlineMedium` onSurface, with a `bodyMedium` onSurfaceVariant subtitle (gap 4).
- Group labels: ALL-CAPS `labelSmall` (onSurfaceVariant in Settings, `outline` inside Mirror cards).

### Floating nav pill (`PixelFloatingNavPill.swift`)
The pill row is an HStack, gap 10: [nav capsule][status pill].

Floating capsule surface (`:212-225`):
- fill surfaceContainerHigh;
- shadow 1: black @0.36 (dark) / 0.14 (light), blur radius 16, y +6;
- shadow 2: black @0.20 / 0.06, radius 2, y +1;
- 1 px inner stroke outlineVariant @0.28.

**Nav capsule** (`:23-45`): inner gap 4, padding 6, so the capsule is **56 px tall**. Six destinations (`WorkspaceView.swift:10-29`):

| Label | Icon | Default shortcut |
|---|---|---|
| Home | home | ⌘1 |
| Files | folder | ⌘2 |
| Apps | apps | ⌘3 |
| Alerts | notifications | ⌘4 |
| Mirror & Camera | photo_camera | ⌘5 |
| Settings | settings | ⌘6 |

Destination (`:61-110`):
- Height 44, min width 44.
- Unselected: icon only (`PixelMorphIcon` 20, medium, outlined), onSurfaceVariant; hover shows a circle of onSurface @0.08.
- Selected: primaryContainer capsule that **glides** between destinations (defaultSpatial); horizontal padding 16; filled icon plus label `labelLarge` (gap 8), onPrimaryContainer. The label enters with scale 0.6 (anchor leading) + opacity.
- Press 0.94 + haptic. Tooltip: "Home (⌘1)".

Alerts badge:
- Text: numeric 10 bold, onPrimary on a `primary` capsule, min 18×18, horizontal padding 5.
- 1.5 px border in surfaceContainerHigh.
- Pinned top-trailing, offset x +4 (selected) / +2, y −2.
- Shows "99+" above 99. Enters with scale 0.2 + opacity on fastSpatial.

**Companion status pill** (`:117-208`):
- Height 56, padding leading 10 / trailing 16, gap 8, same floating capsule; hover overlay onSurface @0.06; press 0.94.
- Contents, left to right:
  1. `PixelPulseDot` (size 8, laid out at 12×12). Colour primary when connected; primaryContainer and pulsing while connecting; outline when offline.
  2. Route icon 16, filled when active: `usb` / `wifi` / `lan` / `link_off`. Colour primary when active, onSurfaceVariant otherwise.
  3. Label `labelLarge` onSurface: "USB", "Wi-Fi", "USB tether", "Ethernet", "LAN", "Connecting" or "Offline".
  4. When connected with battery: "·" (labelLarge, outline) then "88%" (numeric 13 semibold, onSurface).
- Click: pair via QR (unpaired) / connect / disconnect.

---

## 6. Screens

### Home (`UI/HomeView.swift`)
Scrollable VStack, gap **22**.

**1. Top bar** (HStack, gap 12):
- "Conduit" `titleMedium` onSurface.
- Status capsule (surfaceContainerHigh, padding 10/5, gap 6): dot 7 (primaryContainer when active, else outline) and `labelSmall` onSurfaceVariant text, e.g. "Connected · USB · 2 ms" or a state label such as "Disconnected", "Setting up ADB…", "Starting service…", "Connecting…", "Authenticating…", "Reconnecting…".
- Spacer.
- When not active: pill "Pair via QR" / "Pairing…", icon `qr_code_2`, role primary (tonal if already paired), h36.
- Pill "Connect" / "Disconnect", icon `link` / `link_off`, role primary when disconnected and paired, otherwise tonal, h36.

**2. Hero** (VStack, gap 6):
- Device model or "No Device Connected" in `displaySmall` onSurface, 1 line.
- Status row (HStack, gap 10):
  - Dot 8.
  - Peer description or status line (`bodyMedium` onSurfaceVariant), e.g. "Pair via QR to connect over encrypted Wi-Fi or USB".
  - Route badge capsule: primaryContainer, padding 10/4, gap 5; icon 14 filled + "USB · 2 ms" numeric 12 semibold; onPrimaryContainer.
  - "·" in outline.
  - Battery (gap 4): `battery_full` / `battery_charging_full` 15 filled in primary; "88%" numeric 13 medium onSurface; "(AC)" `labelSmall`; "· 31.2 °C" numeric 12 regular onSurfaceVariant.

**3. Error banner**: errorContainer, corner 18 (cont.), padding 16/12, gap 10; `warning` 18 filled + `bodyMedium`, both onErrorContainer; optional pill "Open Settings" (`open_in_new`, surface, h32).

**4. Call card** (when a call is active): PixelCard 24/18 in surfaceContainerHigh; HStack gap 14.
- Circle 44 in primaryContainer with `phone_in_talk` / `call` 22 filled, onPrimaryContainer.
- Title `titleMedium`: "Incoming Call" / "Outgoing Call" / "Active Call".
- Subtitle `bodyMedium`: "Call controls ready on Mac" / "Read-only call awareness".
- Buttons (h36): "Answer" (`call`, primary) and "End" (`call_end`, destructive).

**5. Columns**:
- Width ≥ **820**: HStack gap 22. Left column is flexible; right column width = clamp(width × 0.40, 320, 420).
- Narrower: stacked, gap 22.

**Left column** (gap 20):

*Quick Controls* (gap 12):
- Header: "Quick Controls" `titleMedium` + "N active" or "6 controls" (numeric 12 medium, onSurfaceVariant).
- Grid: **2 flexible columns, gap 12**, with **7** QuickTiles in this order:

| # | Title | Icon | Subtitles |
|---|---|---|---|
| 1 | "Mount in Finder" / "Mounted in Finder" | folder_shared | "Ready to mount", "Connect phone", "Mounting…", etc. |
| 2 | "Auto-Sync Clipboard" | content_paste | "Duplex sync active" / "Paused" |
| 3 | "Mirror Screen" | screen_share | route, e.g. "USB scrcpy · live" |
| 4 | "PC Mode" | desktop_windows | "USB · desktop window", etc. |
| 5 | "Phone Camera" | photo_camera | — |
| 6 | "Ring Phone" / "Ringing Phone" | ring_volume | "Play alarm tone" / "Tap to silence" |
| 7 | "Send to Phone" | upload_file | "Link or file, or drop one here" |

*Screenshot and clipboard group* (two GroupRows):
- First row: circle 38 in surfaceContainerLow with `screenshot` 19 (filled and primary when on). "Screenshot Handoff" `labelLarge`; subtitle `labelSmall`, e.g. "Show phone screenshots immediately on Mac". PixelSwitch on the right.
- Last row (gap 10): `sync_alt` 18; "Clipboard Transfer" `labelMedium`; "· status" `labelSmall`; spacer; pills "Push" (`arrow_upward`) and "Pull" (`arrow_downward`), surface, h32.

*Storage card* (PixelCard 24/20, surfaceContainerHigh; VStack gap 16):
- Row: circle 40 in surfaceContainerLow with `storage` 20 filled in primaryContainer; "X of Y used" numeric 15 semibold; "Z free" numeric 12 medium onSurfaceVariant; optional chip "All Files Access off" (`labelSmall`, errorContainer, padding 10/4).
- Progress bar: capsule 12 high, track surfaceContainerLow, fill primaryContainer (error when > 90 %), min width 12, animated on defaultSpatial.
- Without storage data: "Phone Storage" `titleMedium` + "Loading storage summary…" / "Connect your phone to inspect storage".
- Buttons (gap 10, surface, h36): "Mount in Finder" (`folder_shared`) or "Open in Finder" (`folder_open`), and "Browse Files" (`folder`).

**Right column** (gap 20):

*Media card*: clipped corner 28 (cont.), base surfaceContainerHigh.
- With artwork: blurred art (radius 34, opacity 0.26 dark / 0.20 light) under a vertical gradient from surfaceContainerHigh @0.65 to @0.92. Without: a decorative circle 180 in primaryContainer @0.08, offset (+90, −70), blur 28.
- Content padding 22, gap 18:
  - Header: source capsule (`music_note` 15 filled primaryContainer + `labelSmall`, bg surfaceContainerLow @0.88, padding 10/5) and a "Playing" / "Paused" capsule (primary / onSurfaceVariant).
  - Art 56 with corner 14 (cont.); title `titleLarge` (2 lines); "artist — album" `bodyMedium`.
  - Squiggly progress.
  - Controls, centred, gap 14: prev and next are circles 42 in surfaceContainerLow with icons 20 filled onSurface (opacity 0.4 when disabled). Play is **56×56 with corner 28 (a circle) when paused, morphing to corner 16 when playing** (circular style), primaryContainer, `play_arrow` / `pause` 28 onPrimaryContainer, press 0.94, fastSpatial.
- Empty state: "Now Playing" capsule (outlined icon); "Nothing playing" `titleLarge`; message `bodyMedium`; flat squiggle.

*Recent Alerts* (gap 10):
- Header: "Recent Alerts" `titleMedium`; text buttons "See all" (`labelSmall`, primary) · "Clear all" (`labelSmall`, onSurfaceVariant, or outline when disabled).
- Up to 3 GroupRows. Each row (HStack top-aligned, gap 12):
  - Circle 36 in surfaceContainerLow with icon 18 filled: `lock`, `sms` or `notifications_active`; primaryContainer when it carries an OTP.
  - App name `labelLarge` + time (numeric 11) + `close` 15 button.
  - Title `labelMedium`; text `bodyMedium` (2 lines).
  - OTP button: capsule primaryContainer, padding 12/6; `content_copy` / `check` 14 + "Copy 123456" / "Copied" (numeric 12 semibold); reverts after 1.6 s.
- Empty: a single row with `notifications_off` and "No recent alerts".
- When not live: opacity 0.55.

**Drop overlay**: corner 28, dashed primary stroke (2 px, dash [8, 6]), fill primaryContainer @0.12, inset 8; text "Drop to send to your phone" `titleMedium`.

**Send to Phone sheet** (480 wide, padding 24, surfaceContainerHigh):
- Header: circle 40 in primaryContainer with `upload_file`; "Send to Phone" `titleMedium`.
- Link field: capsule h38 in surfaceContainerLow.
- Pills (h38): "Send Link" (primary, `link`), "Choose File…" (tonal), "Close" (surface).

### Files (`UI/FilesView.swift`)
VStack, gap 16.

**Header** (HStack, gap 12):
- "Files" `headlineMedium` + "X free of Y" (numeric 13 medium).
- Spacer.
- Optional "Transferring…" capsule (spinner + `labelSmall` primary, surfaceContainerHigh).
- FilterChip "Privacy Blur" (icon `visibility` / `visibility_off`, no check).
- Pill "Transfer History" (`history`, tonal, h36).
- Pill "Mount" (`folder_shared`, tonal) or "Eject" (`eject`, primary), plus "Finder" (`folder_open`, tonal) when mounted.

**Chip row**: horizontal scroll, glide scope, gap 8. Chips: Browse (`folder_open`), Recent (`schedule`), Images (`photo`), Videos (`movie`), Audio (`graphic_eq`), Documents (`description`), WhatsApp (`chat`), Downloads (`download`).

**All Files banner**: errorContainer corner 18, `shield`, "Refresh" pill (surface, h32).

**Browse utility bar** (gap 10):
- Breadcrumbs (max width 460): back circle 32 in surfaceContainerHigh with `chevron_left` 18; crumbs are capsules h30, padding 12, `labelMedium`. The last crumb is primaryContainer / onPrimaryContainer, the others surfaceContainer / onSurface; separators are `chevron_right` 14 in outline.
- Search pill ("Search files…").
- Sort menu: capsule h36, surfaceContainer, `swap_vert` 17 + key name.
- Refresh circle 36 in surfaceContainer.

**Browse list**: GroupRows with hover, padding 12/16/12/14. Each row (gap 14):
- Tile 40, corner 12 (cont.). Folder: primaryContainer @0.20 with `folder` filled in primaryContainer. File: surfaceContainerLow with a mime icon in onSurfaceVariant (`photo`, `movie`, `audiotrack`, `description`, `picture_as_pdf`, `folder_zip`).
- Name `labelLarge`; "Folder" or size · date (numeric 12).
- "Open" / "Download" pill (surface, h30) + circle 30 `more_vert` menu.
- Double-click opens or downloads; context menu: Open / Download…, Rename…, Delete….
- Bottom padding 88 + 72.

**FABs** (bottom-right, padding 28 right / 92 bottom, gap 12): tonal "New Folder" (`create_new_folder`) and primary "Upload" (`upload_file`). They enter with scale 0.8 (anchor bottom-right) + opacity.

**Media grid**: adaptive columns **min 152, max 200, gap 14**.
- Card: padding 10, surfaceContainer, corner 24.
- Thumbnail h120, corner 20 (placeholder surfaceContainerLow + icon 28).
- Name `labelMedium`; size numeric 11.
- Privacy Blur: blur 12 on thumbnails and 6 on text.

**Empty states**: "Phone Not Connected" (`link_off`), "Empty Folder" / "No Matching Files" (`folder`), "No Media Found" (`photo`).

**Sheets:**
- New Folder: 340 wide, padding 24; field is a capsule h40 in surfaceContainerHigh; Cancel (tonal) / Create (primary).
- Transfer History: 540×420.

### Apps (`UI/AppsView.swift`)
VStack, gap 18.

**Header**:
- "Apps" `headlineMedium`; "N installed · M running" (numeric 13; the running count is primary when > 0).
- Pill "Refresh" (`refresh`, tonal, h38).

**Search row** (gap 10):
- Search field: h44 capsule, surfaceContainerLow; placeholder "Search installed apps or packages…"; `⌘K` keycap (numeric 11 semibold, surfaceContainerHigh, corner 8, padding 8/4).
- Pill "Install APK" / "Installing…" (`upload_file`, primary, h44).

**Chips** (glide scope, gap 8): All / User Apps / System Apps / Running, each with a count badge.

**Grid**: adaptive columns **min 250, max 320, gap 14**. Card = PixelCard 24/18 in **surfaceContainer**, gap 16:
- Top row: icon 52 with corner 14 (placeholder surfaceContainerLowest + `apps` 24); "Running" pill (dot 7 + `labelSmall` primary, surfaceContainerLowest); "System" pill (surfaceContainerHighest); `more_vert` circle 30 in surfaceContainerHigh.
- Label `titleMedium`; "v1.2 · com.pkg" `labelSmall`.
- Buttons (h34): "Open in Window" (`desktop_windows`, primary, fill width), "Opening…" (disabled) or "Stop" (`close`, destructive); plus "Phone" (`smartphone`, surface).

**Banners**: error (errorContainer) or notice (surfaceContainerHigh with `info` in primary), each with a "Dismiss" pill (surface, h30).

### Alerts (`UI/AlertsView.swift`)
VStack, gap 16.

**Header**:
- "Alerts" `headlineMedium` + "N Active" capsule (numeric 12 semibold primary, surfaceContainerHigh, padding 10/4).
- Status line `bodyMedium`.

**Chips** (gap 8, independent toggles, no glide): "Floating Alerts" (`flip_to_front`), "Hide Sensitive" (`visibility_off`), "Test Alert" (`notifications_active`, never selected).

**Banners**:
- Stale: `link_off` in error, surfaceContainerHigh, corner 18.
- Info: with a "Dismiss" pill.

**List**: GroupRows with padding 16/18. Each row (HStack top-aligned, gap 14):
- Tile 42, corner 14 (cont.), surfaceContainerLow, with icon 20 filled (`lock` / `security` / `notifications_active`).
- App name `titleMedium`; optional "Ongoing" chip (`labelSmall`, padding 8/3); "·"; time (numeric 11).
- Title `labelLarge`, body `bodyMedium`. Redacted: "Hidden for privacy" + "Content from this app is not shown on the Mac." in outline.
- Reply field: capsule h40 in surfaceContainerLow; send circle 30 in primaryContainer with `arrow_upward` 16 bold.
- Action row (gap 8, all h32): "Copy 123456" (primary); "Reply" / "Cancel Reply" (`reply`); custom actions (surface); spacer; "Open on Phone" (`open_in_new`); "Dismiss" (`close`).

**"Ongoing & silent" section**: collapsible header (`labelLarge` + count capsule + `expand_more` / `expand_less`), collapsed by default.

**Empty state**: `notifications_off`, "No Active Notifications".

**Floating bottom bar** (padding 28 sides, bottom 92):
- Capsule h40 in surfaceContainerHigh with dot 8 + "N active notifications" (numeric 12).
- Pill "Clear all" (`clear_all`, primary, or tonal when empty, h44).

### Mirror & Camera (`UI/MirrorCameraView.swift`)
Scrollable, gap 20.

**Header**:
- "Mirror & Camera" + subtitle "scrcpy display streaming, PC Mode virtual desktop & upright phone webcam".
- Capsule (`speed` 15 + "Renderer: Metal" `labelSmall`, surfaceContainerHigh, padding 12/6).

**Banners**: route banner is primaryContainer, corner 20, `lock` icon, padding 14; warnings are errorContainer.

**Layout**: width ≥ **860** gives 2 equal columns (left: Mirror + PC Mode; right: Camera), gap 20; otherwise stacked.

**Cards**: PixelCard **28/22 in surfaceContainerLow**. Header row:
- 44 tile, corner 14, surfaceContainer, icon 22 in primary;
- title `titleLarge`, subtitle `labelSmall`;
- "Live" badge.

**Screen Mirror card** (gap 18):
- STREAMING PRESET: segmented buttons Balanced / Sharp / Low Latency (track surfaceContainer).
- Bit Rate box (padding 14, surfaceContainer, corner 18): label `labelMedium` + "8 Mbps" (numeric 13 semibold, primary); PixelSlider 4…24, step 4, 6 stops; scale labels 4 / 16 / 24 Mbps (numeric 11).
- MAX SIZE chips: Native, 1920 px, 1280 px, 1024 px, 800 px.
- MAX FPS & CODEC chips: Auto FPS, 30, 60, 90, 120 fps; H.264, H.265.
- ROTATION LOCK chips: Unlocked, Initial, 0°, 90°, 180°, 270°.
- Switch group. Rows use base surfaceContainer, padding 12/14, title `labelLarge`, subtitle `labelSmall`:
  - Audio Passthrough
  - Stay Awake
  - Turn Screen Off
  - Always on Top
  - Borderless Window
  - Flex Display
- Full-width h44 pill: "Start Mirror" (`play_arrow`, primary) / "Stop Mirror" (`close`, destructive).

**PC Mode card** (gap 16):
- DISPLAY RESOLUTION: wrap grid (adaptive min 168, gap 8) with "Match Screen · W × H · dpi" plus presets 1920×1080 at 160/240 dpi, 2560×1440 at 280/200, 1280×720 at 160.
- DENSITY: Compact / Default / Large.
- WINDOW: Full Screen / Windowed.
- SCREEN: shown when there are multiple displays.
- Switch "PC Mode Audio".
- OPEN WINDOWS chips: icon 18 + `labelMedium`, surfaceContainer.
- Pill "Start PC Mode" (`open_in_new`) / "Stop PC Mode" / "Stopping…".

**Phone Camera card** (gap 18):
- Header badge: "Recording" (`fiber_manual_record`, errorContainer) or "Streaming" (`videocam`, primaryContainer).
- CAMERA LENS: segmented Back Camera / Front Camera.
- ORIENTATION chips: Auto, 0°, 90°, 180°, 270°, plus "Physical: 90°" (numeric 11, primary).
- ASPECT RATIO chips: Default, Sensor, 4:3, 16:9.
- Zoom box: slider 1…5, step 0.25, 5 stops; "1.00x"; "Reset" pill (h26).
- QuickTile "Torch (Flashlight)" (`flashlight_on` / `flashlight_off`).
- Recording panel (`CameraRecordingPanel.swift`; padding 14, surfaceContainer, corner 18):
  - "RECORDING" header + summary.
  - Record button: capsule h48, full width; 12 px dot in error colour (blinks at 0.35 opacity on odd seconds); "Record" / "Stop Recording" `labelLarge` + "MM:SS · MB". Background errorContainer while recording, otherwise surfaceContainerHigh (hover Highest).
  - AUDIO segmented (Phone Mic / Muted) and FORMAT segmented (MP4 / MKV), h32, track surfaceContainerHigh.
  - Save-folder capsule (h44, surfaceContainerHigh, `folder` icon in primary, "Change" in primary) + "Open" pill (tonal, h44).
  - Last-recording strip: not covered in detail.
- Full-width pill "Start Camera Preview" (`videocam`) / "Stop Camera Preview".

### Settings (`UI/SettingsView.swift`)
Scrollable, gap **24**.
- Header: "Settings" + subtitle.
- Each section: ALL-CAPS `labelSmall` label, gap 10, then a segmented group.
- Standard row: HStack gap 14 → `circularBadge` (circle 40 in surfaceContainerLow, icon 19; filled and primary when highlighted, otherwise onSurfaceVariant) → title `titleMedium` + subtitle `bodyMedium` → spacer → trailing control.

Sections in order:

1. **DEVICE PAIRING & WIRELESS**
   - Paired-device row (`smartphone`; "Peer" / "Last LAN" detail labels; status chip).
   - "Connection Mode" (`sync_alt`) with compact segmented control Auto / USB Only / Wi-Fi Only (h34, track surfaceContainerLow).
   - Optional error row with base errorContainer.
   - Button row: "Pair via QR" (primary, h38), "Pair via Code" / "Rotate via Code" (`key`, tonal), "Unpair" (`link_off`, destructive).
2. **WIRELESS SCRCPY**
   - Row (`wifi_tethering`) with status chip + switch.
   - Row with "Arm via USB" (`usb`, primary) and "Disarm (adb usb)" (`link_off`, tonal).
   - "Idle Auto-Disarm" (`timer`) segmented: Off / 30 min / 2 h.
   - Footnote `labelSmall`.
3. **ThemeStudioCard** (`UI/ThemeStudioCard.swift`): PixelCard 28/22 in surfaceContainerHigh, gap 22.
   - Header: circle 44 with `palette` icon in primaryContainer; "Wallpaper & Style" `titleLarge`; "Accent #A8C7FA" capsule.
   - DYNAMIC COLOR: segmented Off / Wallpaper / Phone / Now Playing (max width 520) + status line.
   - THEME / FALLBACK THEME: segmented Material You / Terminal Themes / My Themes.
     - Material You: 5 swatch buttons (circle 52 in surfaceContainerLow, 44 px four-quadrant disc, a 22 px check badge in surfaceContainerHighest when selected, name `labelSmall`, gap 14).
     - Terminal Themes: search capsule h38 + All / Dark / Light chips + list (h320, surfaceContainerLow, corner 20, padding 6, row gap 2). Each row: 44×30 "Aa" preview tile (corner 10), name `labelLarge`, six ANSI dots (11 px), check; selected row is secondaryContainer, corner 14.
     - My Themes: Import / Open Folder / Reload pills + list.
   - ACCENT chips (h34, with a colour dot).
   - APPEARANCE: segmented Light / Dark / System (max width 320).
4. **PHONE PERMISSIONS** ("Refresh" tonal pill h32):
   - Notification Access, Notification Listener Bound, Post Notifications, All Files Access, each with a "Granted" / "Not Granted" chip (`check_circle` / `warning` 15).
   - Call Awareness row.
5. **PREFERENCES** (switch rows): Auto-Sync Clipboard, Floating Alerts, Hide Sensitive Apps, Screenshot Handoff, Auto-Copy Screenshots.
6. **PC MODE**: "Move Apps to Phone When PC Mode Closes" (switch); "Right-Click" segmented Context Menu / Back.
7. **KEYBOARD SHORTCUTS** (`KeyboardShortcutsSection.swift`):
   - "Reset to Defaults" pill + search capsule h44.
   - Scope headers (`labelLarge` + `labelSmall`): App Navigation / Actions & Toggles / Mirror Mode / PC Mode.
   - Rows (padding 10/16/10/14): badge, title `titleMedium`, shortcut pill (min width 112, h34, surfaceContainerLow; primaryContainer while recording; text numeric 13 semibold), 30 px icon buttons for reset/clear.
8. **LOCAL TOOLS**: rows "scrcpy" and "adb", each with a path or a warning.
9. **About card** (PixelCard 28/22 in surfaceContainerHigh):
   - Circle 48 in primaryContainer with `smartphone`; "About Conduit" `titleLarge`; "Local Only" capsule.
   - Grid (adaptive min 200, gap 12) of cells (padding 14, surfaceContainerLow, corner 16; `labelSmall` label + `titleMedium` value): APPLICATION, VERSION, TRANSPORT, CONNECTED PEER.

### Menu-bar status menu (`AppDelegate.swift:68-147`, `:430-470`)
Status item title: "Conduit", or "Conduit ●" when connected. Items, top to bottom:
1. Header (disabled): "Pixel 9 · USB · 2 ms · 88%", or the state label ("Disconnected", "Setting up ADB forward…", "Starting phone service…", "Connecting…", "Authenticating…", "Reconnecting…").
2. Hidden hints: "Local Network access denied (check System Settings)"; "Wireless Mode is off on the phone: USB only".
3. "Open Conduit Workspace".
4. "Connect" / "Disconnect".
5. "Connection Mode" ▸ Auto (USB Preferred) / USB Only / Wi-Fi Only (checkmarks).
6. "Pair Phone via QR…".
7. "Pair via Code…" / "Rotate Pairing Key…".
8. "Unpair Device".
9. — separator —
10. "Mount in Finder" / "Eject in Finder".
11. "Mirror Screen" / "Stop Mirror".
12. "PC Mode" / "Stop PC Mode".
13. "Phone Camera" / "Stop Phone Camera".
14. "Record Phone Camera" / "● Stop Camera Recording · 01:23 · 12.4 MB".
15. "Arm Wireless scrcpy (via USB)" and its variants.
16. "Ring Phone" / "Stop Ringing Phone".
17. — separator —
18. Checkable items: Auto-Sync Clipboard, Photo & Screenshot Popups, Auto-Copy Photos & Screenshots, Floating Alerts, Hide Sensitive Apps.
19. — separator —
20. "Quit Conduit" (⌘Q).

The app also has Go and Phone menus built from the shortcut actions.

### Floating toasts (`FloatingToastController.swift`)
**Stacking**:
- Width **368**, 14 from the top-right of the visible screen area, gap 10 between toasts, max 4, newest on top.
- Borderless, non-activating, status-bar level.

**Surface**:
- `.hudWindow` behind-window blur, masked to corner **28**, tinted with surfaceContainerHigh @0.94.
- Content stack padding 16 top/bottom, 18 sides; gap 8.

**Content**:
- Header: 24 px circle in surfaceContainerLow with icon 14 filled (`lock` / `security` / `notifications_active`; primaryContainer when there is an OTP); app name 12/600 onSurfaceVariant; 26×26 "✕" ghost button (surfaceContainerLow @0.75).
- Title 14/600 onSurface, max 2 lines; body 13/400 onSurfaceVariant, max 4 lines.
- Reply row: h36, corner 18, surfaceContainerLow, field 12 px, "Send" primary button.
- Action row: "Copy 123456" (primary), "Reply" (tonal), up to 2 notification actions (title truncated to 18 chars).
- Phone row: "Open on Phone", "Dismiss" (tonal).
- Status text 11/500 (e.g. "Code copied", "Sending…", "Sent").

**Pill buttons**:
- Font 12/600; width = text + 24; height = max(text + 10, 28); corner = height/2.
- Primary: primaryContainer / onPrimaryContainer. Tonal: surfaceContainerLow / onSurface.

**Timing**:
- Auto-dismiss after **6 s**, or **15 s** with an OTP. Hover pauses it; it resumes with 3 s after the pointer leaves. After copying, 2 s. After an error, 5 s.

**Motion**:
- Enter: drops 14 px from above, scale 0.95→1 on a defaultSpatial spring; alpha fades in over 0.173 s ease-out.
- Exit: slides +24 px right, scale →0.96 on a critically damped fastSpatial spring; alpha fades out over 0.172 s ease-in.
- Restack: 0.32 s with cubic-bezier(0.05, 0.7, 0.1, 1.0); 0.12 s under Reduce Motion.

---

## 7. Motion (`Helpers/MotionMath.swift:36-48`, `UI/PixelTheme/PixelMotion.swift:15-47`)

All tokens use mass 1, damping c = 2ζ√k, settle time = ln(1000)/decay, where decay is ζω (ζ < 1) or ω (ζ ≥ 1). Flutter: `SpringDescription(mass: 1, stiffness: k, damping: c)`.

| Token | k | ζ | c | Settle (s) | Used for |
|---|---|---|---|---|---|
| fastSpatial | 800 | 0.6 | 33.94 | 0.407 | press release, chips, switch, segmented glide, tile morph |
| defaultSpatial | 380 | 0.8 | 31.19 | 0.443 | nav glide, alert insert/recoil, FAB appear, numeric text, storage bar |
| slowSpatial | 200 | 0.8 | 22.63 | 0.611 | tab switching |
| fastEffects | 3800 | 1.0 | 123.29 | 0.112 | hover, press-down, icon fill swap, focus ring |
| defaultEffects | 1600 | 1.0 | 80.0 | 0.173 | active tile fill, palette cross-fade, Privacy Blur |
| slowEffects | 800 | 1.0 | 56.57 | 0.244 | media artwork cross-fade, squiggle amplitude |

**Transitions:**
- **Tab change** (`WorkspaceView.swift:112-127`): on slowSpatial; incoming content slides from x = 10·dir (+1 when moving right in the pill, −1 left) with fade; outgoing content scales to 0.985 with fade. Reduce Motion: opacity only.
- **PixelAlertTransition.card** (`AlertsView.swift:397-408`): insertion = move from top edge + opacity; removal = scale 0.92 + opacity; lists animate on defaultSpatial keyed by item IDs. "Copied" state lasts 1.6 s. Reduce Motion: opacity.
- **Small transitions**: icon swaps scale 0.5 + opacity; chip checkmarks scale 0.3 + opacity; nav label scale 0.6 (anchor leading) + opacity; badge scale 0.2 + opacity.

**Reduce Motion** (system setting, `PixelMotion.reduceMotion`):
- Spatial tokens become critically damped (same k, ζ = 1): c = 56.57 / 38.99 / 28.28.
- Press scale is off.
- Tab and alert transitions become opacity only.
- Morph-icon scale is off.
- Squiggle and pulse dot freeze; the recording dot doesn't blink.
- Toast restack takes 0.12 s.

Continuous animations (squiggle, pulse dot) also pause when the window is hidden or occluded.

---

## Not covered
- PC Mode UI (`UI/PcMode/*`). It uses its own fixed dark palette in `PcModeStyle.swift`: surface 0C0C0E, taskbar 141417, container 18181B / 242428, onSurface F4F4F6; radii 8/12/16/24.
- `HandoffToastPanel`, `ScreenshotPreviewPanel` and `PairingQRPanel` (440×640).
- The last-recording strip in `CameraRecordingPanel` (lines 110–185).
- The default shortcuts for the Mirror Mode and PC Mode scopes. Their action titles and icons are in `Helpers/KeyboardShortcuts.swift:229-420`; defaults are at `:493-523`.
