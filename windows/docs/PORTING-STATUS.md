# Windows and Linux port status

Target: the same UI and features as the macOS app (`../macos`), per
`docs/mac-design-spec.md`. Platform naming adapts (Finder → Explorer, ⌘ → Ctrl, Keychain →
Credential Manager, menu bar → system tray).

## Done (verified on the dev Mac against the V2503 unless noted)

| Area | State |
|---|---|
| Rust bridge | All core client APIs wrapped (`rust/src/api/*`): client/state/route/ping, pairing (code over USB, QR), notifications, telemetry, clipboard, media/call/ring, files/media/thumbnails, apps/icons, permissions, LAN status, problems, handoff, adb app actions, prefs |
| Host services (`rust/host`) | Credential store (Credential Manager / Keychain, `CNDW` v1), adb locate + paired-phone-only serial rules, PC clipboard with Windows cloud/history exclusions, LAN interfaces for QR pairing, prefs JSON. Cross-checked for `x86_64-pc-windows-msvc` |
| Shared crates | adb spawns use `CREATE_NO_WINDOW` on Windows (`conduit-transport/src/hooks.rs::adb_command`) |
| Design system | Palette (exact Pixel Blue dark table + `derive()`; matches Mac hexes ±1), type scale (Plus Jakarta Sans), 161 Material Symbols codepoints, six spring tokens, tactile/press/hover/focus, pill buttons, FAB, quick tiles, segmented groups, switch, slider, segmented buttons, filter chips, cards, empty states, banners, chips, pulse dot, squiggly progress |
| Shell | 1120×740 window (min 960×640), hidden title bar, floating nav capsule + status pill, tab transitions, Ctrl/⌘+1..6 |
| Pairing | Code over USB: live-verified (V2503 "Connected · USB", 2 ms). QR dialog written (not yet live-tested) |
| Home | Top bar, hero, problem banner, call card, Quick Controls, screenshot/clipboard group, storage card, Now Playing, Recent Alerts, Send to Phone |
| Alerts | Full port incl. stale banner, quiet section, reply, actions, OTP copy, Open on Phone |
| Settings | Pairing (QR/code/unpair, connection mode), Wallpaper & Style (Material You presets, appearance, phone dynamic colour), permissions, preferences, PC Mode options, local tools, About |
| Stores | Settings, tunnel, notifications (live/stale + sections), telemetry (artwork rules), clipboard (auto-sync), files, app catalog (icon cache), handoff send |

## Since the first checkpoint

| Area | State |
|---|---|
| Files | Full port (agent): browse, media tabs, privacy blur, upload/download, new folder/rename/delete, transfer history. Mount pill disabled (see Mount). |
| Apps | Full port (agent): search (Ctrl+K), Install APK, filters, cards, App Info / Uninstall menu. Open in Window waits for App Windows. |
| Tray | Mac status menu as a tray icon + menu (generated Pixel Blue `hub` icons); close-to-tray; left click opens the workspace on Windows. |
| Floating toasts | Separate `--toast-host` process (frameless, always on top, non-activating via `WS_EX_NOACTIVATE`, top-right, max 4, Mac timings); actions relayed over in-memory pipes. Verified on macOS. |
| Wi-Fi discovery | mDNS `_conduit._tcp` (TXT v=3 + paired id), phone-reported addresses, last host; on-subnet first; remembers the Wi-Fi host. |
| Handoff in | Screenshot previews (Copy full-res / Save to Desktop / Dismiss, auto-copy) and shares (links, text, clipboard, files to Downloads\Conduit, risky types reveal-only) as toast-host panels (`env.incoming`). |
| Clipboard images | Both directions, PNG via the engine, Windows history/cloud exclusions. |
| Theme studio | Full ThemeStudioCard port (`lib/ui/screens/settings/theme_studio.dart`, `env.theme`): dynamic Off / Wallpaper (Windows `SPI_GETDESKWALLPAPER`, polled 20 s, Re-read) / Phone / Now Playing (album art seed); Material You, 819 terminal themes, My Themes (Ghostty, kitty, Alacritty, pywal, base16/24, Xresources, iTerm2, Windows Terminal; live folder watch; import); accent; forced appearance. Terminal roles, seed extraction and parser verified against the Mac's Swift (tests). "Match PC" theme sent to the phone (debounced, deduped). |
| Keyboard shortcuts | Full port (`lib/shortcuts/*`, Settings section): scopes, all action ids, Windows defaults (⌘→Ctrl, ⌃⌥→Ctrl+Alt; Stop Mirroring Ctrl+Alt+F4), conflicts, Windows reserved keys, recording UI; Mirror/PC Mode scopes as `RegisterHotKey` hotkeys live only while their windows are in front. Known: Ctrl+Alt+digit/letter defaults can shadow AltGr characters on some European layouts (rebindable). |
| Mirror & Camera | Full scrcpy port (`lib/scrcpy/*`): session manager, command builder, camera + rotation, camera recording (MP4 duration reader), Wireless scrcpy (bridge, idle auto-disarm), Mirror Mode hotkeys, tray items, Home tiles; `scripts/fetch-scrcpy-windows.ps1` (pinned SHA-256) + CMake install rule. Live-smoked mirror on the V2503 (macOS dev). Graceful stop on Windows via `taskkill` (untested on Windows). |
| Win32 windows | Rust: monitors (work area, DPI), other processes' windows (list, move/resize, focus, minimize, close, topmost) for PC Mode tiling. |
| Windows runner | Single instance (second launch focuses the first), window titles, no full-size flash before Dart positions windows, product metadata. |
| Packaging | `scripts/build-windows.ps1` (tests, release build, scrcpy bundle, installer) and `windows/installer/conduit.iss` (per-user Inno Setup, optional start at sign-in). |
| Shared crates | `conduit-ffi` re-exports `media` and `share` types (additive). |
| PC Mode | Full port (`lib/pcmode/*`, `env.pc`): session controller with the freeform-settings journal (written before the first `settings put`, restored on stop, failure, quit and next launch), phone task polling, tiling and layouts, the taskbar + Overview / App Drawer / notifications / Quick Settings popovers in a `--pcmode-host` tool window, PC Mode hotkeys, App Windows, Quick Settings phone controls. Wi-Fi / Airplane toggles refuse unless this PC's Wi-Fi gateway (`GetAdaptersAddresses`) is known not to be the phone (`ip -4 -o addr` over adb). Unit-tested with fakes only: **never run on Windows or against a phone yet**. |

## Remaining, in order

1. Live test PC Mode on Windows with the phone (window placement, focus and the taskbar strip use
   Win32-only calls that the macOS dev build cannot exercise).
2. Mount in Explorer: needs a decision. Windows' WebDAV client (WebClient) refuses Basic auth over plain HTTP unless a machine-wide registry setting is changed, and Microsoft has deprecated it. Options: (a) a Cloud Files API sync root (native, like OneDrive; most work), (b) WebDAV with the per-session token in the URL path (changes the shared webdav crate's auth), (c) leave Mount out on Windows.
3. Encrypted Wi-Fi H.264 mirroring without adb (Mac decodes with VideoToolbox; Windows needs a Media Foundation decoder). Wireless scrcpy covers Wi-Fi mirroring meanwhile.
4. First run of the CI-built installer on a real Windows PC.
5. Ctrl+F (focus search on Apps / Files) and Ctrl+R (refresh the current tab) shortcuts; Apps has
   its own Ctrl+K meanwhile.

## Dev notes

- macOS dev builds: `scripts/run-macos-dev.sh` signs with "Conduit Local Dev". Answer the Keychain
  prompt with **Always Allow** once; the designated requirement is stable so rebuilds don't prompt.
- Accessibility automation that sets focus on a Flutter macOS text field crashes the engine
  (`-[AXPlatformNodeCocoa startEditing]`): test tooling must click instead.
- Integration tests force 1120×740 and disable semantics (accessibility clients on the dev Mac).

- Console windows: dart:io adds `CREATE_NO_WINDOW` for `ProcessStartMode.normal` (see CLAUDE.md); never spawn console tools detached or through a shell.

## Linux

The Linux app is the same Flutter app and bridge with a GTK runner (`linux/`) and Linux host services
in `rust/host` (`linux_x11.rs`, `linux_desktop.rs`). Developed and checked on Fedora 44, KDE Plasma
(Wayland, XWayland), aarch64.

| Area | State |
|---|---|
| Shared crates | 27 test binaries, 329 tests pass on Linux (aarch64) unchanged |
| Host services | Secret Service credentials, XDG settings, host name, KDE/GNOME wallpaper (incl. the global theme's default), Wi-Fi gateways, adb locations (`~/Android/Sdk`, `$ANDROID_HOME`), clipboard (Wayland data-control / X11, history-excluded writes, password-manager hint respected, background change watcher). Unit-tested; read-only smoke test (`cargo run -p conduit_host --example linux_smoke`) verified on the live Plasma session: monitors + work area, key grab, clipboard formats, keyring reachable, wallpaper found |
| Window management | EWMH over X11 / XWayland: monitors (RandR + `_NET_WORKAREA`, `Xft.dpi` scale), other processes' windows with frame extents, move/resize, focus, minimize, close, keep-above, foreground process. scrcpy is started as an X11 client for this |
| Hotkeys | X11 root key grabs (all four Caps/Num Lock variants), detectable auto-repeat so a held key fires once, VK-to-keysym table for every key the editor accepts |
| Runner | Single-instance workspace (D-Bus), helper roles `--toast-host` (transparent, non-activating, keep-above, skip taskbar) and `--pcmode-host` on X11; no first-frame auto-show (Dart positions, then shows) |
| Dart | `HostOs` (file manager name, open / reveal via `FileManager1`, XDG user dirs); OpenGL renderer; XDG Videos for camera recordings; hotkeys enabled with an X display; window caption buttons |
| Packaging | `scripts/build-linux.sh` (tests, release build, tarball), `linux/packaging` (desktop entry, per-user `install.sh`), CI and release jobs on Ubuntu 24.04 |
| Verified live (Fedora 44, Plasma 6 Wayland, aarch64, no phone) | Workspace launches (Impeller on OpenGL ES), tray icon registered with the StatusNotifierWatcher, second launch raises the first and exits; integration tests `simple_test` and `mirror_test` pass with `-d linux`; the toast host maps an XWayland `NOTIFICATION` window top-right that never takes focus, is above, skips taskbar and pager, and unmaps on dismiss; the PC Mode host starts hidden |
| Linux fixes found live | tray_manager has no tooltip / pop-up menu on Linux (skipped; the menu's header shows status); window_manager has no `setHasShadow` (skipped; helpers are undecorated); an unmapped GTK window gets no frames, so the helpers lay out with a warm-up frame while hidden (`lib/app/frames.dart`); libayatana-appindicator 0.6 deprecations are warnings, not errors; in a VMware Fusion VM (`vmwgfx`, unaccelerated SVGA3D) the native Wayland window stayed blank and Impeller painted one frame then blank ones (measured by sampling window pixels), so virtual GPUs get XWayland + Skia, which paints steadily |

Remaining, in order:

1. Live test against a phone: pairing, alerts, clipboard both ways, files, Mirror / Camera, PC Mode
   tiling under XWayland. Pairing the Linux app replaces the phone's pairing with any other computer.
2. Mount in Files: the loopback WebDAV server works with GVfs (`gio mount`) and KIO; the mount flow
   (credentials over stdin, never argv) is not wired up yet.
3. Pure Wayland without XWayland: helper windows fall back to the compositor's placement; a
   layer-shell path for toasts would make them exact.
4. Bundling scrcpy (currently the distribution's), Flatpak / AppImage packaging, aarch64 release builds.
5. Encrypted Wi-Fi H.264 mirroring without adb (as on Windows; Wireless scrcpy covers it meanwhile).
