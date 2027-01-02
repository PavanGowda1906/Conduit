# One Conduit: the Mac and the Linux app together

Goal: both apps have the same features and the same flow, and the user picks the look (Pixel or Liquid Glass) in
Settings. Nothing is removed from either app.

## How it fits together

One repository, one Rust core (`crates/`), one phone app (`android/`), two native windows: SwiftUI in `macos/`, GTK4
in `linux/`. The windows cannot share code, so they share everything below and beside it:

- **Rules and protocol live in `crates/`.** A feature's logic is written there once when both apps need it. Working
  Swift is not rewritten for this; it moves when the feature is touched anyway.
- **Shared test cases.** Where both apps keep their own logic, the same input/output cases run in both test suites.
- **This table is the contract.** A feature is done when both columns say so, or it is listed under "No counterpart".

## Flow and look are two different things

**Flow** (the same everywhere, no setting): Home, Files, Apps, Alerts, Mirror & Camera, Activity in the floating
pill; Settings in a window of its own; Home with the player across the top or at the side.

**Look** (Settings > Wallpaper & Style): `Pixel` (default on both) or `Liquid Glass` with a slider from Clear to
Tinted. It changes surfaces only: cards, pill, buttons, panels. Colours, text, order and behaviour stay. One set of
pages per app, never two. The Mac app is the model for both the flow and the Pixel look (user decision, 2026-12-25).

| | Pixel | Liquid Glass |
|---|---|---|
| Mac | today's look, unchanged | Apple's own glass (`glassEffect`, macOS 26 and later); macOS 13-15 get a blurred surface |
| Linux | the Mac's sizes, type (Plus Jakarta Sans) and surfaces, opaque | the same layout on the Lens glass that was the only look before |

- Mac: every surface goes through `pixelSurface` (`PixelSurface.swift`); `Helpers/Look.swift` decides how much of the
  theme lies over the glass. Text keeps 4.5:1 on the worst backdrop. Those limits were measured on macOS 27 with the
  system's own blur and glass over pure white and pure black; macOS 13-15 was not measured and stays more solid.
- Glass goes on the outer surface only, plain content inside. Reduce Transparency always shows the Pixel surfaces.
- Linux: `design/glass.rs` (look and slider), `design/widgets/pixel.rs` (the Mac's building blocks), the `px-*` classes
  in `design/css.rs`. `ui/home/layout.rs` has the same rules and test cases as the Mac's `HomeLayout.swift`.
- Linux: the unfinished second look (`design::mac`) stays in place, switched off. It has no Home or PC Mode page.

## From the Mac to Linux

| Feature | Core and phone | Linux work |
|---|---|---|
| Now Playing: artwork, both layouts, the app's own buttons | ready | built (`ui/now_playing`, `features/player`); tried with a real mouse against a recorded phone (`click_tests.rs`), a real phone is next |
| Pairing over USB with no click | ready | built 2026-12-25 (`auto_pair.rs`); then allows what the phone needs, like the Mac; not tried with a phone on the cable yet |
| Mirror without adb: touch, scroll, typing | ready | viewer is off by default |
| Phone's sound on the computer without mirroring | n/a | built 2026-12-25 (`features/phone_sound`, picker in `ui/now_playing/output.rs`) |
| Screen off while mirroring, always lit afterwards | n/a | built 2026-12-25 (`conduit-scrcpy::{panel,screen_power}`, `mirror/panel.rs`), with the double-tap at home (vivo) |
| Finding the phone over Bluetooth and behind a router | ready | built 2026-12-25 (`by_bluetooth.rs`, `behind_router.rs`); Bluetooth needs a computer that has it to be tried |
| Wireless adb re-armed with no cable after a phone restart | ready | built 2026-12-25 (`scrcpy_ui/wireless.rs`) |
| Flashlight, camera that turns with the phone | ready | flashlight and camera shape built 2026-12-25 (`features/flashlight.rs`, `scrcpy_ui/camera_aspect.rs`) |
| Set up everything on the phone with one click, over USB or Wi-Fi | n/a | built 2026-12-25 (`conduit-scrcpy::shell::phone_setup`, `ui/settings/phone_setup.rs`) |
| Files: Quick Look, Cancel on a running copy; alerts: hiding also covers what is listed | n/a | built 2026-12-26 (`ui/files/look.rs`, `features/transfers/copies.rs`, `features/notifications/shelf.rs`); not tried with a phone yet |
| Flow: pill order, Activity, Settings window, page layouts, transfer panel, tray, alert buttons, theme files, the Mac's defaults | n/a | built 2026-12-25 |

## From Linux to the Mac

| Feature | Core and phone | Mac work |
|---|---|---|
| Several paired phones with a switcher | ready | built 2026-12-25 (`Helpers/PhoneSwitching`, `PhoneSwitchController`, one Keychain item per phone); switching tried with two phones |
| Remote PC: the phone controls the computer | ready | built 2026-12-25 (Settings › Control this Mac, off by default, per phone); tried with the V2437 on 2026-12-26: touchpad, keys, media and the screen view work; needs the user's Accessibility and Screen Recording permission |
| PC Mode extras: window switcher and previews, calendar, shortcut list, level bars, touchpad gestures, wallpapers, app groups and recent apps, a notification's own buttons | n/a | built 2026-12-26 (`PcModeExtras`, `PcMode{Switcher,Level}Controller`, `PcModeWindowPictures`, `Helpers/PcModeDesktop`); not tried with a phone yet |
| PC Mode: icons on the desktop | the phone app draws them, below its windows | built 2026-12-26 (`PcModeDesktopIcons`; phone: `DesktopIcon*.kt`, `DesktopLauncher.kt`); tried with the V2437 on 2026-12-26 |
| PC Mode: Game Mode | n/a | built 2026-12-26 with Conduit's own scrcpy, which changes its mouse while it runs (`scripts/scrcpy-game-mode.patch`, `GameModeController`); not tried with a game that takes a mouse yet |
| Files, Apps and Alerts pages: selecting several, folders, drag and drop, app details, search, mute | ready | built 2026-12-25 (`Files/`, `UI/AppDetailsSheet`, `UI/AlertsTools`); not tried with a phone yet |
| Game mode (locked pointer) and game controllers | n/a | built 2026-12-25 with scrcpy's own input (`Scrcpy/ScrcpyInput`, `GameModeController`, `UI/GameModeViews`); on the V2437 (2026-12-26) Android sees the mouse, the keyboard and the controller; Call of Duty: Mobile takes none of them, a game that does is next |
| Call panel, volume and brightness sliders in PC Mode, mirror and camera choices that stay | ready | built 2026-12-26 (`CallToastController`, `PcModeLevelController`, `Scrcpy/SavedChoices`); not tried with a phone yet |
| Search bar for every command (Ctrl+K; ⌘K on the Mac) | n/a | built 2026-12-25 (`Helpers/CommandSearch`, `CommandCenter`, `UI/CommandBarView`) |
| The phone over the computer's network cable while Wi-Fi stays first | not yet (the core can) | built and tried with the V2437 2026-12-26 (`CableChoice`, `conduit-transport/src/dial.rs`; Settings › Use the Network Cable, off by default) |
| Recent clips, in memory only | ready | built 2026-12-25 as a sheet from Home's Clipboard card in both apps (`Helpers/ClipHistory`, `RecentClips`; Linux `ui/recent_clips.rs`) |
| Photos page (exists only in the switched-off Linux look) | ready | both apps show the phone's photos as a grid under Files › Photos; no page of its own |
| Mouse instead of touch (dragging selects text) | the Linux app's helper | built 2026-12-26 (`TrueMouseController`, `scripts/scrcpy-true-mouse.patch`); the client's records are tested against the helper's rules; tried in the Mirror and PC Mode on 2026-12-27 |
| Picture quality that follows the link, stream numbers | n/a | stream numbers built 2026-12-25 (`StreamMeterController`); quality 2026-12-26 for the Mirror over Wi-Fi (`Scrcpy/LinkQuality`, `LinkQualityController`, `scripts/scrcpy-picture-delay.patch`). Off by default, as each step closes and reopens the window. Not tried with a phone yet |

Checked by name in the source, not yet by using both apps side by side. Each row is confirmed when its turn comes.

## No counterpart

- **Phone as a webcam on the Mac:** a macOS camera extension needs Apple's paid developer signing.
- **Hyprland tiling:** Linux only. The Mac has its own tiling.
- **Finder mount / FUSE mount, menu bar / tray:** the same feature, already in both.

## Order

1. **Merge.** Commit it, then run the Linux tests online from a draft pull request (`linux.yml` runs on pull requests;
   a release only happens on a push to `main`). The Linux window cannot be built on a Mac.
2. **Port 5555 on Linux**, so it never stops Shizuku.
3. **Several phones on the Mac.** Built (HANDOFF 10.7l); switching tried between three phones.
4. **Other phones:** double-tap and home-screen detection beyond vivo, Android version checks (scrcpy sound needs 11,
   camera 12), then live tests on the Samsung and the POCO. Built so far, on both apps (HANDOFF 10.7m): a phone whose
   video chip fails uses Android's own encoder, PC Mode sets the developer options it needs by itself, the window list
   of Android 11 is understood. Mirroring, its sound and PC Mode tried on the Samsung from the Mac. Open: the
   POCO, and the Linux app with any of them.
5. **Look setting on the Mac:** built.
6. **Flow and look setting on Linux:** built, every page after the Mac's. Tried with a Galaxy J6 on 2026-12-26 (HANDOFF 15.3).
7. **The two tables**, one feature at a time, test first, on both apps before the next one starts.

After each step: all test suites, the Mac build, the Linux tests online, and a check on a real phone.

## Merge notes (2026-12-25)

- Start after a reboot: both sides had a `BootReceiver`. Kept the Mac side's, which starts for every paired phone that
  was not turned off; the Linux side's started only with Wireless Mode on. Its condition and three test lines went.
- Connecting over Wi-Fi: combined. Any address that breaks off is skipped, one that rejects the key is also left alone
  for a while, "paused" and "off" end the attempt.
- Tests on the merged code: Rust 495, Android 603, Swift 525, Mac build. On this Mac `conduit-adb` (38) and
  `conduit-scrcpy` (136) also pass; `conduit-platform` and `conduit-e2e` compile only on Linux.
