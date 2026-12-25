# Conduit for Linux: feature parity status

Snapshot: 2026-12-25. Derived from reading the code in `linux/` and the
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
| Encrypted tunnel, USB-first, Wi-Fi failover | yes | yes (shared core) | `crates/conduit-transport`, `conduit-gtk/src/{client,session}.rs` | core tests | not yet (L-2) | |
| Transport modes Auto / USB Only / Wi-Fi Only | yes | yes | `conduit-platform::settings`, `ui/settings.rs` | yes | not yet (L-2) | |
| QR pairing (desktop listens, phone scans) | yes | yes | `ui/pairing.rs` (`qrcode` -> `gdk::MemoryTexture`) | | not yet (L-1.1) | |
| Code pairing over `adb -s` forward | yes | yes | `ui/pairing.rs` | | not yet (L-1.2) | |
| Pairing secret storage | Keychain | yes: Secret Service over D-Bus (`zbus`) or a 0600 file with a warning | `conduit-platform::secrets` (same `CNDT` payload) | yes (payload codec) | not yet (L-1.1, L-12.4) | |
| Phone kill switches (paused / off) | yes | yes (core + state text) | `state.rs` | yes (problem text) | not yet (L-1.4, L-1.5) | |
| LAN discovery (mDNS `_conduit._tcp`, `sys.lan` every 30 s, gateway) | yes | yes | `conduit-platform::lan` (`mdns-sd`), `session.rs` | yes (endpoint ordering, rotating tag) | Fedora 44, Android 11 phone, 2026-12-25: found in 1 s with no address remembered | |
| Pairing by plugging the phone in | yes | yes (switch in Settings) | `auto_pair.rs` | yes (policy) | not yet | |
| Finding the phone over Bluetooth, also for a QR code it can't answer | yes | yes, through BlueZ, in short turns | `conduit-platform::bluetooth`, `by_bluetooth.rs` | yes (against a pretend BlueZ) | not yet: needs a computer with Bluetooth | |
| Finding a phone behind the router | yes | yes (switch in Settings, off by default) | `conduit-platform::upstream`, `behind_router.rs` | yes | the sweep only, on a real network | Needs `net.ipv4.ping_group_range` to allow the user (the default on current distributions) |
| Safe phone selection (`adb -s`, one USB phone with the companion) | yes (known `selector == []` gap) | yes; selector returns `None`, never an empty argv | `conduit-adb` | yes | resolver self-test passes (21/21, no device) | |

## 2. Everyday features

| Feature | macOS | Linux implemented | Linux home | Unit-tested | Live-verified | Gap |
|---|---|---|---|---|---|---|
| Live phone alerts | NSPanel toasts | yes: freedesktop notifications with actions and `inline-reply`, in-app `adw::Toast` without a daemon | `toasts.rs`, `conduit-platform::notify` | yes (notify model) | not yet (L-3.1-3.5) | Wayland gives no free positioning, so the notification server is the surface (by design) |
| Alerts list, reply, actions, dismiss, Copy code | yes | yes | `ui/alerts.rs`, `features/notifications.rs` | | not yet (L-3) | |
| Hide Sensitive Apps | yes | yes (redaction in the core) | `ui/settings.rs` | core tests | not yet (L-3.6) | |
| Notification access missing: honest guidance | yes | yes (Restricted Settings text) | `ui/settings.rs`, `ui/alerts.rs` | | not yet (L-3.7) | |
| Clipboard Auto-Sync both ways, echo guard | yes | yes: `wl-paste --watch` / `wl-copy` on Wayland, `xclip` poll on X11 | `features/clipboard.rs`, `conduit-platform::clipboard` | yes (echo guard, backend choice) | not yet (L-4) | |
| Password-manager items skipped | concealed pasteboard types | yes (`x-kde-passwordManagerHint`) | `features/clipboard.rs` | | not yet (L-4.6) | Only managers that set that hint are detected |
| Screenshot handoff (popup, auto-copy) | yes | yes (notification with Copy / Save, or in-app toast) | `features/handoff.rs` | yes (policy) | not yet | Not in TESTING.md yet |
| Share handoff (phone -> desktop, desktop -> phone) | yes | yes (`~/Downloads/Conduit`, `/Download/Conduit`) | `features/handoff.rs`, `ui/alerts.rs` | yes (`features/policy.rs`) | not yet | Not in TESTING.md yet |
| Files: browse, categories, thumbnails, search, upload, download | yes | yes | `ui/files.rs` | yes (path helpers) | not yet (L-5.1-5.3) | |
| Files in the file manager | WebDAV + NetFS in Finder | yes: FUSE at `$XDG_RUNTIME_DIR/conduit/<device>` | `conduit-fuse`, `features/mount.rs` | yes (inode map, staging) | not yet (L-5.4-5.6) | |
| No FUSE: loopback WebDAV fallback | n/a | **no** | | | n/a (L-5.7) | The packages depend on fuse3; without it the app says how to install it |
| All Files Access missing: honest guidance | yes | yes | `ui/settings.rs` (phone permissions) | | not yet (L-5.8) | |
| Apps catalog with cached icons, search | yes | yes (`$XDG_CACHE_HOME/conduit/AppIcons/<device>/`) | `ui/apps.rs` | yes (cache naming) | not yet (L-6) | |
| Open on phone (`monkey -p`, validated package) | yes | yes | `features/app_windows.rs` | yes (package grammar) | not yet (L-6.2) | |
| App Info, Uninstall, Install APK | yes | yes | `ui/apps.rs`, `ui/apps/catalog.rs` | yes (commands) | not yet | |
| Battery, Now Playing with media controls | yes | yes | `ui/home.rs`, `state.rs` | yes (telemetry reducer) | not yet | Not in TESTING.md yet |
| Ring Phone | yes | yes | `ui/home.rs`, `session.rs` | | not yet | Not in TESTING.md yet |
| Call awareness (ringing / off-hook, answer / end) | yes (opt-in) | yes (opt-in) | `features/calls.rs`, `toasts.rs`, `tray.rs` | yes (call model) | not yet | |

## 3. scrcpy features

| Feature | macOS | Linux implemented | Linux home | Unit-tested | Live-verified | Gap |
|---|---|---|---|---|---|---|
| Mirror with presets, bit rate, FPS, Stay Awake, Turn Screen Off | yes | yes | `conduit-scrcpy::{config,command,session}`, `ui/mirror.rs` | yes (argv per preset) | not yet (L-7) | |
| Runtime rotation | patched bundled scrcpy | yes: Conduit's own mirror follows the phone's new size | `conduit-mirror::{queue,media}`, `embed/` | the input side | not yet (L-7.4) | Windows opened with the distribution's scrcpy only turn as that version does |
| Stop: SIGINT -> TERM -> KILL, no orphans | yes | yes | `conduit-scrcpy::session` | yes | not yet (L-7.5) | |
| App Windows (`--new-display`, `Conduit · <App>`) | yes | yes | `features/app_windows.rs`, `scrcpy_ui` | yes (argv) | not yet (L-8) | |
| Camera preview, back / front | yes | yes | `scrcpy_ui/camera.rs`, `ui/mirror.rs` | yes (argv) | not yet (L-9.1) | Auto orientation (SIGUSR rotation) is not ported: `capture_orientation` is fixed at 0 |
| Phone as webcam (`--v4l2-sink`, v4l2loopback) | n/a | yes (Linux only) | `conduit-scrcpy::camera`, `scrcpy_ui/camera.rs` | yes (device discovery) | not yet (L-9.2) | |
| Camera recording MP4 / MKV, mic or muted, file check | yes | yes (`$XDG_VIDEOS_DIR/Conduit`) | `scrcpy_ui/{camera,recording}.rs` | yes (file naming, box check) | not yet (L-9.3, 9.4) | |
| Recording status "Stop Camera Recording · MM:SS · MB" | menu bar | yes, in the tray menu and on the camera page | `tray.rs`, `scrcpy_ui/camera.rs` | yes | not yet (L-9.5) | |
| Wireless scrcpy over the ADB bridge (arms itself on the cable and after a phone restart, verify `ro.serialno`, disarm, idle auto-disarm) | yes | yes (port 5555, shared with Shizuku) | `conduit-scrcpy::wireless`, `scrcpy_ui/wireless.rs` | yes (rules, port plan) | not yet (L-10) | |
| Wireless H.264 fallback viewer | VideoToolbox | yes (`wireless-video` feature, on by default; needs a GStreamer H.264 decoder) | `conduit-gtk/src/wireless_video/` | yes (Annex B, geometry, policy) | not yet | Not in TESTING.md yet |
| PC Mode: freeform guard journal, crash recovery, Restore Now | yes | yes | `conduit-scrcpy::{guard,pcmode}`, `scrcpy_ui/pcmode.rs` | yes (journal, planner) | not yet (L-11.1, 11.6, 11.7) | |
| PC Mode tiling (50/50, 60/40, Master+Stack, 2x2, Monocle, Auto-Tile) | yes | yes | `conduit-scrcpy::tile`, `scrcpy_ui/pcmode.rs` | yes (tile math) | not yet (L-11.2) | |
| PC Mode taskbar, window controls, Quick Settings | docked 48 pt taskbar | yes, as a separate small window `Conduit · PC Mode Taskbar` | `scrcpy_ui/taskbar.rs`, `conduit-scrcpy::{quick,system}` | yes (toggle parser) | not yet (L-11.3, 11.4) | Wayland has no client positioning: pin it with a compositor rule |
| Keep Phone Screen Off (`cmd display power-off 0` / `power-reset 0`) | yes | yes | `conduit-scrcpy::quick`, `ui/pcmode.rs` | yes | not yet (L-11.5) | |
| Cross-mode coexistence | yes (CP4-5) | yes (one session per `SessionKey`) | `conduit-scrcpy::session` | | not yet (L-11.8) | |
| Phone quick actions outside PC Mode (Back / Home / Recents, volume) | yes | yes | `conduit-scrcpy::quick`, `shortcuts/handlers.rs`, the mirror's buttons | yes | not yet | |

## 4. Desktop integration and polish

| Feature | macOS | Linux implemented | Linux home | Unit-tested | Live-verified | Gap |
|---|---|---|---|---|---|---|
| Menu bar / tray | `NSStatusItem` | yes: StatusNotifierItem (`ksni`) only when a tray host exists | `tray.rs` | | not yet (L-12.1, 12.2) | Plain Hyprland has no tray host: the app stays a window that quits on close |
| Background start, single instance | yes | yes (`--hidden` only with a tray; second launch raises the window) | `app.rs` | | not yet (L-12.3) | |
| Start at login | Login Items | yes (XDG autostart) | `ui/settings.rs` | | not yet (L-12.3) | |
| Keyboard shortcuts: in-app navigation and actions | yes | yes | `shortcuts/` | yes (model, checker, store) | not yet | |
| Global hot keys (Mirror Mode / PC Mode scopes) | Carbon | yes, where the desktop has the GlobalShortcuts portal (on Hyprland the user binds the keys in `hyprland.conf`) | `shortcuts/{portal,coordinator,handlers}.rs` | yes | not yet | Elsewhere the keys work while a Conduit window is in front |
| Theme: Monet presets, terminal themes, Light / Dark / System | yes | yes | `theme/` | yes (tonal math, contrast) | not yet | |
| Follow the phone's Material You palette, push palette to the phone ("Match Mac") | yes | yes (`set_mac_theme`) | `theme/store.rs` | yes | not yet | |
| Dynamic theme from wallpaper or Now Playing | yes | yes | | | n/a | `theme/{wallpaper,seed}.rs`, `design/picture.rs`, `ui/now_playing/store.rs` |
| Look: Pixel (default) or Liquid Glass with a Clear-to-Tinted slider | yes | yes (desktop blur on Hyprland, a painted backdrop elsewhere) | `design/glass.rs`, `design/css.rs`, `design/widgets/pixel.rs` | yes (contrast solver) | design screenshots only (`design-shots.sh`) | The pages follow the Mac app since 2026-12-25 |
| Honest capability report (tray, daemon, FUSE, clipboard tool, v4l2loopback, Secret Service, scrcpy, adb) | n/a | yes | `conduit-platform::caps`, `ui/settings.rs` | yes | not yet (VM step 5) | |

## 5. Tooling, packaging and performance

| Item | Status | Gap |
|---|---|---|
| Linux workspace tests (`cargo test --manifest-path linux/Cargo.toml --workspace`) | 2026-12-19: `conduit-adb` 29, `conduit-fuse` 25, `conduit-platform` 44, `conduit-scrcpy` 58 unit tests pass | `conduit-gtk` did not build during this snapshot because of in-progress edits by other workflows; re-run before quoting counts |
| Phone-free end-to-end harness (`linux/crates/conduit-e2e`, mock v3 companion) | being added (workspace member) | Count its tests once it lands |
| Packaging lint (`test-linux.sh --lint-only`) | passes (desktop files, AppStream, icons, `bash -n`; shellcheck skipped when not installed) | |
| `phone-serial.sh --self-test` | 21/21 pass, no device | |
| Arch `PKGBUILD` (`conduit-git`, builds `main`) | first-class | |
| Fedora spec, Debian packaging | drafts (L5) | Not built in CI; no COPR / PPA |
| Flatpak | not started | PLAN.md: likely unsuitable (adb needs `--device=all`) |
| CI (`.github/workflows/linux.yml`) | Ubuntu 24.04 + Arch container: `test-linux.sh --locked`, `makepkg --printsrcinfo` | Tests only, no release artifacts |
| Release perf baselines (`perf-linux.sh`) | sizes and idle measurable | Startup reports `n/a`: the app does not print the `conduit-trace: first-window` line for `CONDUIT_TRACE_STARTUP=1` yet. No `docs/perf/linux-*.md` recorded |
