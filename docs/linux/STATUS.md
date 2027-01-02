# Conduit for Linux: feature parity status

Snapshot: 2026-12-26. Derived from reading the code in `linux/` and the
live-check list in [`TESTING.md`](TESTING.md). The macOS column is the feature inventory in `docs/HANDOFF.md`
section 5. Plan: [`PLAN.md`](PLAN.md). Design system: [`DESIGN.md`](DESIGN.md).

Columns:

- **Implemented**: *yes* (code path exists and is wired into the app), *partial* (some of the macOS behaviour is
  missing; see Gap), *no*.
- **Unit-tested**: pure logic covered by `cargo test` in the Linux workspace, without a phone.
- **Live-verified**: the TESTING.md row passed on the real V2437 and is recorded with an `L-` prefix in
  `scripts/probes/results/V2437-OriginOS6.md`. **As of this snapshot no `L-` result is recorded** (the results
  file is not present in this checkout), so every row reads *not yet*. Update this column when a row passes.

## 1. Connection and pairing

| Feature | macOS | Linux implemented | Linux home | Unit-tested | Live-verified (TESTING.md) | Gap |
|---|---|---|---|---|---|---|
| Encrypted tunnel, USB-first, Wi-Fi failover | yes | yes (shared core) | `crates/conduit-transport`, `conduit-gtk/src/{client,session}.rs` | core tests | Galaxy J6 on Fedora, 2026-12-26 | |
| Transport modes Auto / USB Only / Wi-Fi Only | yes | yes | `conduit-platform::settings`, `ui/settings.rs` | yes | not yet (L-2) | |
| QR pairing (desktop listens, phone scans) | yes | yes | `ui/pairing.rs` (`qrcode` -> `gdk::MemoryTexture`) | | not yet (L-1.1) | |
| Code pairing over `adb -s` forward | yes | yes, then the security code to compare | `ui/pairing.rs` | | not yet (L-1.2) | |
| Pairing secret storage | Keychain | yes: Secret Service over D-Bus (`zbus`) or a 0600 file with a warning | `conduit-platform::secrets` (same `CNDT` payload) | yes (payload codec) | not yet (L-1.1, L-12.4) | |
| Phone kill switches (paused / off) | yes | yes (core + state text) | `state.rs` | yes (problem text) | not yet (L-1.4, L-1.5) | |
| LAN discovery (mDNS `_conduit._tcp`, `sys.lan` every 30 s, gateway) | yes | yes | `conduit-platform::lan` (`mdns-sd`), `session.rs` | yes (endpoint ordering, rotating tag) | Fedora 44, Android 11 phone, 2026-12-25: found in 1 s with no address remembered | |
| Pairing by plugging the phone in | yes | yes (switch in Settings); then allows what the phone needs, except silent capture and remote input | `auto_pair.rs`, `ui/settings/phone_setup.rs` | yes (policy) | not yet | |
| "Set up your phone": every permission checked over adb, granted with one click, read back | yes | yes | `conduit-scrcpy::shell::phone_setup`, `ui/settings/phone_setup.rs` | yes (all of the Mac's cases) | not yet | The older permission rows further down show four of them again |
| Finding the phone over Bluetooth, also for a QR code it can't answer | yes | yes, through BlueZ, in short turns | `conduit-platform::bluetooth`, `by_bluetooth.rs` | yes (against a pretend BlueZ) | not yet: needs a computer with Bluetooth | |
| Finding a phone behind the router | yes | yes (switch in Settings, off by default) | `conduit-platform::upstream`, `behind_router.rs` | yes | the sweep only, on a real network | Needs `net.ipv4.ping_group_range` to allow the user (the default on current distributions) |
| Switching phones: asks before it ends PC Mode, a recording, windows or a transfer; the link named after what carries it (Wi-Fi, USB tether, Ethernet) | yes | yes | `ui/phones.rs`, `state.rs`, `conduit-platform::lan` | yes | not yet | |
| Safe phone selection (`adb -s`, one USB phone with the companion) | yes (known `selector == []` gap) | yes; selector returns `None`, never an empty argv | `conduit-adb` | yes | resolver self-test passes (21/21, no device) | |

## 2. Everyday features

| Feature | macOS | Linux implemented | Linux home | Unit-tested | Live-verified | Gap |
|---|---|---|---|---|---|---|
| Live phone alerts | NSPanel toasts | yes: freedesktop notifications with Copy code, Reply (a small window where the server has no reply field), up to two of the app's actions, Open on Phone and Dismiss; in-app `adw::Toast` without a daemon | `toasts.rs`, `conduit-platform::notify` | yes (notify model) | not yet (L-3.1-3.5) | Wayland gives no free positioning, so the notification server is the surface (by design). GNOME draws three buttons at most |
| Alerts list, reply, actions, dismiss, Copy code, search, muting an app, earlier alerts | yes | yes | `ui/alerts.rs`, `features/notifications.rs` | yes | Galaxy J6 on Fedora, 2026-12-26: arrives, dismiss (rest of L-3 open) | |
| Hide Sensitive Apps, also for the alerts already listed | yes | yes (redaction in the core) | `features/notifications/shelf.rs`, `ui/settings.rs` | yes | not yet (L-3.6) | |
| Notification access missing: honest guidance | yes | yes (Restricted Settings text) | `ui/settings.rs`, `ui/alerts.rs` | | not yet (L-3.7) | |
| Clipboard Auto-Sync both ways, echo guard | yes | yes: `wl-paste --watch` / `wl-copy` on Wayland, `xclip` poll on X11 | `features/clipboard.rs`, `conduit-platform::clipboard` | yes (echo guard, backend choice) | Galaxy J6 on Fedora, 2026-12-26: both ways, Push, Pull | |
| Password-manager items skipped | concealed pasteboard types | yes (`x-kde-passwordManagerHint`) | `features/clipboard.rs` | | not yet (L-4.6) | Only managers that set that hint are detected |
| Screenshot handoff (popup, auto-copy) | yes | yes: a card in the window while that is in front, else a notification, both with Copy and Save to Desktop | `features/handoff.rs`, `ui/screenshot_card.rs` | yes (times, places, words) | not yet | Not in TESTING.md yet |
| Photos taken on the phone arrive like screenshots, are named as photos and paste as PNG | yes | yes | `features/hand_over.rs` (`for_pasting`), `features/policy.rs` | yes (turned photo, names) | the phone's side on simulated Android 9 to 17, 2026-12-29 | |
| Save new photos and screenshots by itself into Pictures/Conduit (off by default) | yes | yes | `features/handoff.rs` (`keep_picture`), `features/policy.rs` | yes (names, twice the same) | with a pretend phone on Fedora, 2026-12-29 | |
| Copy text from a new picture | yes (macOS reads it) | no | | | | No reader without a new dependency (`tesseract`) |
| Turn on Mirror when app opens (off by default) | yes | yes | `mirror/at_open.rs` | yes (the rule) | not yet | |
| Share handoff (phone -> desktop, desktop -> phone) | yes | yes (`~/Downloads/Conduit`, `/Download/Conduit`) | `features/handoff.rs`, `ui/send_sheet.rs`, `ui/alerts.rs` | yes (`features/policy.rs`) | not yet | Not in TESTING.md yet |
| Files and pictures into the open app: Ctrl+V and drops on Mirror and PC Mode | yes, also on App Windows | yes; App Windows are scrcpy's own window, where dropped files are only saved | `conduit-scrcpy::shell::hand_over`, `features/hand_over.rs`, `embed/input.rs` | yes (command, answers, words, picture sizes; the script is compared with the Mac's) | not yet | HANDOFF 10.7r |
| Recent Clips: what went over the clipboard in the last hour, in memory only | yes | yes (Home, command bar) | `features/clips.rs`, `ui/recent_clips.rs` | yes | not yet | |
| Transfers: floating panel with rate, time left and Cancel, live entries in Activity, copy received files | yes | yes | `features/transfers/`, `ui/transfers/`, `ui/activity.rs` | yes (rates, placement, words) | not yet | The panel lives inside Conduit's window, because Wayland has no floating window that never takes the focus; while the window is not in front a notification shows the progress |
| Files: browse, categories, tiles, thumbnails, search, several at once, folders both ways, Quick Look, Transfer History | yes | yes | `ui/files.rs`, `ui/files/`, `ui/phonefs/` | yes | Galaxy J6 on Fedora, 2026-12-26: browse only | Quick Look shows pictures up to 16 MB and text up to 1 MB; for the rest it shows the facts and Open |
| Files in the file manager | WebDAV + NetFS in Finder | yes: FUSE at `$XDG_RUNTIME_DIR/conduit/<device>` | `conduit-fuse`, `features/mount.rs` | yes (inode map, staging) | Galaxy J6 on Fedora, 2026-12-26: 25 MB both ways | |
| No FUSE: loopback WebDAV fallback | n/a | **no** | | | n/a (L-5.7) | The packages depend on fuse3; without it the app says how to install it |
| All Files Access missing: honest guidance | yes | yes | `ui/settings.rs` (phone permissions) | | not yet (L-5.8) | |
| Apps catalog with cached icons, search | yes | yes (`$XDG_CACHE_HOME/conduit/AppIcons/<device>/`) | `ui/apps.rs` | yes (cache naming) | Galaxy J6 on Fedora, 2026-12-26: list, menu, details, Force Stop | |
| Open on phone (`monkey -p`, validated package) | yes | yes | `features/app_windows.rs` | yes (package grammar) | Galaxy J6 on Fedora, 2026-12-26 | |
| App details, pins, Force Stop, Clear Cache (Android 14 and later), Uninstall, Install APK | yes | yes | `ui/apps.rs`, `ui/apps/catalog.rs`, `conduit-scrcpy::shell::apps` | yes (commands) | not yet | |
| Battery, Now Playing with media controls | yes | yes | `ui/home.rs`, `state.rs` | yes (telemetry reducer) | not yet | Not in TESTING.md yet |
| Phone's sound on this computer without a mirror, output picker beside the player | yes | yes | `features/phone_sound/`, `ui/now_playing/output.rs`, `conduit-platform::sound_output` | yes (all of the Mac's cases, and the service against a pretend phone) | not yet | |
| Flashlight without the camera | yes | yes | `features/flashlight.rs` | yes | not yet | |
| Ring phone | yes | yes | `ui/home.rs`, `session.rs` | | not yet | Not in TESTING.md yet |
| Calls (ringing / off-hook, answer / end, who calls; mute, hold, keypad, speaker) | yes (opt-in on the phone) | yes (opt-in on the phone; a switch here turns the alerts off) | `features/calls.rs`, `features/calls/buttons.rs`, `toasts.rs`, `tray.rs` | yes (call model, name, buttons) | with a pretend phone on Fedora, 2026-12-30 | |

## 3. scrcpy features

| Feature | macOS | Linux implemented | Linux home | Unit-tested | Live-verified | Gap |
|---|---|---|---|---|---|---|
| Mirror with presets, bit rate, FPS, Stay Awake, Turn Screen Off | yes | yes | `conduit-scrcpy::{config,command,session}`, `ui/mirror.rs` | yes (argv per preset) | Galaxy J6 on Fedora, 2026-12-26: USB, screenshot, recording, dark screen | |
| Mirror options: largest size, Auto FPS, rotation lock, Flex Display, Always on Top, Borderless | yes | yes; Always on Top on Hyprland and X11 | `scrcpy_ui/mirror_prefs.rs`, `mirror/window_rows.rs` | yes | not yet | Other Wayland desktops let no app stay on top: the row says so |
| The phone's panel dark while mirroring, and lit again at every end (also after a crash or a lost phone) | yes | yes | `conduit-scrcpy::{panel,screen_power}`, `mirror/panel.rs` | yes | not yet | |
| A phone whose video chip fails gets Android's own encoder, remembered for a month | yes | yes, inside the app and in scrcpy's own windows (App Windows, camera, PC Mode) | `conduit-scrcpy::{encoder,session}`, `conduit-mirror::encoder`, `embed/host.rs` | yes (with a stand-in for scrcpy) | not yet | A recording in a scrcpy window does not begin again: open the Mirror once first |
| A page that hides its picture is explained (Android 12 and newer) | yes | yes, in Conduit's own full view | `mirror/double_tap.rs`, `conduit-scrcpy::shell::front` | yes | the script on simulated Android 9 to 17, 2026-12-29 | |
| Double-tap at home darkens only the panel (every brand in the picture; on the glass vivo, others are opened again if they ask for no PIN) | yes | yes, in Conduit's own full view | `mirror/double_tap.rs`, `mirror/front.rs`, `embed/double_click.rs`, `conduit-scrcpy::{double_tap,front}` | yes | not yet | A window of the distribution's scrcpy keeps the phone's own gesture |
| Camera shape (aspect ratio) | yes | yes, also inside the app | `scrcpy_ui/camera_aspect.rs`, `mirror/shaped_camera.rs` | yes | not yet | With a shape chosen, scrcpy's server sends the picture instead of the phone app |
| Runtime rotation | patched bundled scrcpy | yes: Conduit's own mirror follows the phone's new size | `conduit-mirror::{queue,media}`, `embed/` | the input side | Galaxy J6 on Fedora, 2026-12-26 | Windows opened with the distribution's scrcpy only turn as that version does |
| Stop: SIGINT -> TERM -> KILL, no orphans | yes | yes | `conduit-scrcpy::session` | yes | Galaxy J6 on Fedora, 2026-12-26 | |
| App Windows (`--new-display`, `Conduit · <App>`) | yes | yes | `features/app_windows.rs`, `scrcpy_ui` | yes (argv) | not yet (L-8): Fedora has no scrcpy | |
| Camera preview, back / front | yes | yes | `scrcpy_ui/camera.rs`, `mirror/{page,physical}.rs` | yes | not yet (L-9.1): the J6's driver gives no picture (HANDOFF 10.7m) | The picture inside the app turns with the phone; a window of the distribution's scrcpy does not |
| Phone as webcam (`--v4l2-sink`, v4l2loopback) | n/a | yes (Linux only) | `conduit-scrcpy::camera`, `scrcpy_ui/camera.rs` | yes (device discovery) | not yet (L-9.2) | |
| Camera recording MP4 / MKV, mic or muted, file check | yes | yes (`$XDG_VIDEOS_DIR/Conduit`) | `scrcpy_ui/{camera,recording}.rs`, `mirror/shaped_camera.rs` | yes (file naming, box check, the two clocks of camera and microphone) | not yet (L-9.3, 9.4) | The microphone needs adb (USB or Wireless scrcpy) and Android 12: the camera then runs through scrcpy's server for the recording. Without that the card says "Muted" and why |
| Recording status "Stop Camera Recording · MM:SS · MB"; the screen recording from the tray, a shortcut and the search | menu bar | yes, in the tray menu and on the camera page | `tray.rs`, `scrcpy_ui/camera.rs`, `mirror/controller.rs` | yes | not yet (L-9.5) | |
| Screen over Wi-Fi: wireless scrcpy over the ADB bridge (arms itself on the cable and after a phone restart, verify `ro.serialno`, disarm, idle auto-disarm) | yes | yes (port 5555, shared with Shizuku) | `conduit-scrcpy::wireless`, `scrcpy_ui/wireless.rs` | yes (rules, port plan) | not yet (L-10) | |
| Wireless H.264 fallback viewer | VideoToolbox | yes (`wireless-video` feature, on by default; needs a GStreamer H.264 decoder) | `conduit-gtk/src/wireless_video/` | yes (Annex B, geometry, policy) | not yet | Not in TESTING.md yet |
| PC Mode: freeform guard journal, crash recovery, Restore Now | yes | yes | `conduit-scrcpy::{guard,pcmode}`, `scrcpy_ui/pcmode.rs` | yes (journal, planner) | Galaxy J6 on Fedora, 2026-12-26: settings back after leaving (rest of L-11 open) | |
| PC Mode tiling (50/50, 60/40, Master+Stack, 2x2, Monocle, Auto-Tile) | yes | yes | `conduit-scrcpy::tile`, `scrcpy_ui/pcmode.rs` | yes (tile math) | Galaxy J6 on Fedora, 2026-12-26: Master+Stack, 2x2 | |
| PC Mode taskbar, window controls, Quick Settings (toggles, now playing, Clipboard Sync, Mount, Auto-Tile, QR Scanner, Alerts) | docked 48 pt taskbar | yes, in Conduit's own PC Mode window; beside a scrcpy window as a separate small window `Conduit · PC Mode Taskbar` | `pcmode/`, `scrcpy_ui/taskbar.rs`, `conduit-scrcpy::{quick,system}` | yes (toggle parser) | not yet (L-11.3, 11.4) | Wayland has no client positioning: pin it with a compositor rule |
| Keep Phone Screen Off (`cmd display power-off 0` / `power-reset 0`) | yes | yes | `conduit-scrcpy::quick`, `ui/pcmode.rs` | yes | not yet (L-11.5) | |
| Cross-mode coexistence | yes (CP4-5) | yes (one session per `SessionKey`) | `conduit-scrcpy::session` | | not yet (L-11.8) | |
| Phone quick actions outside PC Mode (Back / Home / Recents, volume) | yes | yes | `conduit-scrcpy::quick`, `shortcuts/handlers.rs`, the mirror's buttons | yes | not yet | |

## 4. Desktop integration and polish

| Feature | macOS | Linux implemented | Linux home | Unit-tested | Live-verified | Gap |
|---|---|---|---|---|---|---|
| Menu bar / tray with the Mac's entries | `NSStatusItem` | yes: StatusNotifierItem (`ksni`) only when a tray host exists | `tray.rs`, `features/choices.rs` | yes | not yet (L-12.1, 12.2) | Plain Hyprland has no tray host: the app stays a window that quits on close |
| Background start, single instance | yes | yes (`--hidden` only with a tray; second launch raises the window) | `app.rs` | | not yet (L-12.3) | |
| Start at login, switched on once by the first start of an installed copy | Login Items | yes (XDG autostart) | `features/open_at_login.rs` | yes | not yet (L-12.3) | |
| Keyboard shortcuts: in-app navigation and actions, all of them editable | yes | yes | `shortcuts/`, `ui/page_keys.rs` | yes (model, checker, store) | not yet | |
| Search Everything (Ctrl+K, ⌘K on the Mac): every command, every part of Settings, the other phones | yes | yes | `ui/commands.rs`, `ui/commands/search.rs` | yes (ranking, reachability) | not yet | |
| Control the computer: the phone as touchpad, keyboard and screen of this computer | yes (off by default, per phone) | yes: Wayland virtual input, `/dev/uinput` or ydotool, else the desktop's own remote control on GNOME and KDE | `features/remote_pc/`, `conduit-platform::remote_input` | yes (against a pretend portal) | not yet | Seeing the screen on GNOME and KDE needs GStreamer's PipeWire plugin; the AppImage doesn't have it |
| Global hot keys (Mirror Mode / PC Mode scopes) | Carbon | yes, where the desktop has the GlobalShortcuts portal (on Hyprland the user binds the keys in `hyprland.conf`) | `shortcuts/{portal,coordinator,handlers}.rs` | yes | not yet | Elsewhere the keys work while a Conduit window is in front |
| Theme: Monet presets, terminal themes, the user's own theme files, Light / Dark / System | yes | yes | `theme/` | yes (tonal math, contrast) | not yet | |
| Follow the phone's Material You palette, push palette to the phone ("Match Mac") | yes | yes (`set_mac_theme`) | `theme/store.rs` | yes | not yet | |
| Dynamic theme from wallpaper or Now Playing | yes | yes | | | n/a | `theme/{wallpaper,seed}.rs`, `design/picture.rs`, `ui/now_playing/store.rs` |
| Look: Pixel (default) or Liquid Glass with a Clear-to-Tinted slider | yes | yes (desktop blur on Hyprland, a painted backdrop elsewhere) | `design/glass.rs`, `design/css.rs`, `design/widgets/pixel.rs` | yes (contrast solver) | design screenshots only (`design-shots.sh`) | The pages follow the Mac app since 2026-12-25 |
| Honest capability report (tray, daemon, FUSE, clipboard tool, v4l2loopback, Secret Service, scrcpy, adb) | n/a | yes | `conduit-platform::caps`, `ui/settings.rs` | yes | not yet (VM step 5) | |

## 5. Tooling, packaging and performance

| Item | Status | Gap |
|---|---|---|
| Linux workspace tests (`cargo test --manifest-path linux/Cargo.toml --workspace`) | 2026-12-29 on Fedora 44 (ARM): 1703 pass | 39 need a display or a phone and are ignored |
| Phone-free end-to-end harness (`linux/crates/conduit-e2e`, mock v3 companion) | 3 pass | |
| The release app against that companion (`linux/scripts/pretend-phone/run.sh`) | 2026-12-29 on Fedora 44 (ARM), debug build: all 54 checks | Alerts with reply, a call, music, ringing, clipboard, downloads and uploads, new folder, rename, delete, a download cut off half way, reconnecting, a phone that forgot the pairing, unpairing. Not the mirror, PC Mode, camera, a mount or anything over adb |
| The guide for a new user, with a pretend adb (`linux/scripts/pretend-phone/guide.py`) | 2026-12-29 on Fedora 44 (ARM): all 25 checks | Cable, missing udev rules, USB debugging question, two phones, install, a refusal, pairing that gets no answer, both looks. Not a real phone, and not a pairing that succeeds |
| The card after a pairing, with a pretend adb (`linux/scripts/pretend-phone/ready.py`) | 2026-12-29 on Fedora 44 (ARM): all 26 checks | No cable, plugged in, a refusal, the yes, restarts, closed for good. The phone answers like a POCO M3 with MIUI 14 |
| Packaging lint (`test-linux.sh --lint-only`) | passes (desktop files, AppStream, icons, `bash -n`; shellcheck skipped when not installed) | |
| `phone-serial.sh --self-test` | 21/21 pass, no device | |
| Arch `PKGBUILD` (`conduit-git`, builds `main`) | first-class | |
| Fedora spec, Debian packaging, AppImage | built, installed and started by `release.yml` (x86-64) | No COPR / PPA; not signed |
| Flatpak | not started | PLAN.md: likely unsuitable (adb needs `--device=all`) |
| CI (`.github/workflows/linux.yml`) | Ubuntu 24.04 + Arch container: `test-linux.sh --locked`, `makepkg --printsrcinfo` | Tests only; the packages come from `release.yml` |
| Release perf baselines (`perf-linux.sh`) | sizes, idle and startup measurable | Fedora VM: `docs/perf/linux-2026-12-26.md`. On a real graphics chip only the numbers from before the redesign (`linux-baseline-2026-12-19.md`) |
