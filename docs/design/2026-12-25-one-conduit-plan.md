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

**Look** (Settings > Appearance): `Pixel` (default on the Mac) or `Liquid Glass`. It changes surfaces only: cards,
pill, buttons, panels. Colours, text, order and behaviour stay. One set of pages per app, never two.

| | Pixel | Liquid Glass |
|---|---|---|
| Mac | today's look, unchanged | Apple's own glass (`glassEffect`, macOS 26 and later); macOS 13-15 get a blurred surface |
| Linux | the existing `Solid` level: opaque Material surfaces in the Pixel palette | today's look, unchanged |

- Mac: 135 direct `.background(` calls against 8 `PixelCard`. First route surfaces through one modifier with no
  visible change, then add glass behind it.
- Hard rule 9 (one window-level blur, no nested glass) needs new wording for the glass look: glass on the outer
  surface only, plain content inside. Reduce Transparency always falls back to Pixel surfaces.
- Linux: the unfinished second look (`design::mac`) stays in place, switched off. It has no Home or PC Mode page.

## From the Mac to Linux

| Feature | Core and phone | Linux work |
|---|---|---|
| Now Playing: artwork, both layouts, the app's own buttons | ready | built (`ui/now_playing`, `features/player`); tried with a real mouse against a recorded phone (`click_tests.rs`), a real phone is next |
| Pairing over USB with no click | ready | page and trigger |
| Mirror without adb: touch, scroll, typing | ready | viewer is off by default |
| Phone's sound on the computer without mirroring | n/a | port; own stream, starts 2 s apart |
| Screen off while mirroring, always lit afterwards | n/a | port of the panel rules |
| Finding the phone over Bluetooth and behind a router | ready | native Bluetooth part |
| Wireless adb re-armed with no cable after a phone restart | ready | port; the shared port 5555 itself is done (step 2) |
| Flashlight, camera that turns with the phone | ready | page and trigger |
| Set up everything on the phone with one click, over USB or Wi-Fi | n/a | port (`PhoneSetup`); Linux has one button per permission |
| Flow: pill order, Activity, Settings window, ambient background | n/a | rearrange the existing pages |

## From Linux to the Mac

| Feature | Core and phone | Mac work |
|---|---|---|
| Several paired phones with a switcher | `for_phone`, `UsbPolicy` exist in Rust only | export to Swift, one Keychain item per phone, switcher |
| Remote PC: the phone controls the computer | ready | built 2026-12-25 (Settings › Control this Mac, off by default, per phone); not tried with a phone yet: needs the user's Accessibility and Screen Recording permission |
| PC Mode extras: window previews, calendar panel, shortcut list, level bars, touchpad gestures | n/a | extend the existing PC Mode |
| Game mode (locked pointer) and game controllers | n/a | port |
| Search bar for every command (Ctrl+K; ⌘K on the Mac) | n/a | port |
| Clipboard page (recent clips, in memory only) | ready | page only |
| Photos page (exists only in the switched-off Linux look) | ready | page only, on both |
| Picture quality that follows the link, stream numbers | partly | port |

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
5. **Look setting on the Mac:** Home first, shown to the user before the other pages follow.
6. **Flow and look setting on Linux.**
7. **The two tables**, one feature at a time, test first, on both apps before the next one starts.

After each step: all test suites, the Mac build, the Linux tests online, and a check on a real phone.

## Merge notes (2026-12-25)

- Start after a reboot: both sides had a `BootReceiver`. Kept the Mac side's, which starts for every paired phone that
  was not turned off; the Linux side's started only with Wireless Mode on. Its condition and three test lines went.
- Connecting over Wi-Fi: combined. Any address that breaks off is skipped, one that rejects the key is also left alone
  for a while, "paused" and "off" end the attempt.
- Tests on the merged code: Rust 495, Android 603, Swift 525, Mac build. On this Mac `conduit-adb` (38) and
  `conduit-scrcpy` (136) also pass; `conduit-platform` and `conduit-e2e` compile only on Linux.
