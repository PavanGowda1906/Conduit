# Windows port status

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

## Track B: the UI on the Bridge Contract (Yashas, updated 2026-12-31)

The new app (`lib/core`, `lib/design`, `lib/shell`, `lib/features/*`) runs on `ConduitApi` only. Status values:
`fake-ready` = complete on FakeConduitApi with tests; `live-verified` needs RustConduitApi (A3) and a phone.
Run it: `flutter run -d windows --dart-define=CONDUIT_FAKE=demo`.

| Feature | UI part | Status | Prompt |
|---|---|---|---|
| W-P0-02 | Bridge Contract v1, FakeConduitApi (25 scenarios), factory, boundary test | done (awaiting Manoj's v1 sign-off, PR #1) | B0 |
| W-P1-09/10 | Shell: title bar over the native frame, pill, status pill, Ctrl+1..6 / Ctrl+, / Ctrl+K, shell events, tray/jump list config; Settings frame; Pixel + Liquid Glass | fake-ready | B1 |
| W-P1-01/11/12 | Home: connection hero, telemetry, quick actions, Now Playing, Send to phone, handoff/share cards; General + Connection settings | fake-ready | B2 |
| W-P1-04 | Alerts and calls, in-app overlay presenter (Focus aware), OTP private copy, generic toast setting; Alerts settings | fake-ready | B3 |
| W-P1-02, W-P2-01/02/04/05 | Phones: roster, code/QR pairing, zero-click USB offer, guided setup, BLE, Hello vault row; About & Diagnostics | fake-ready | B4 |
| W-P1-05/06 | Files (browse, search, transfers, safe names) and Apps (launch, stop, details, uninstall, APK); Files settings | fake-ready | B5 |
| W-P1-07/08, W-P2-06..11 | Mirror, Camera, recording, wireless scrcpy, ADB bridge, PC Mode + app windows + levels, Game Mode notes, Remote PC consent; Mirror settings | fake-ready | B6 |
| W-P2-12 | Command palette, shortcut editor, Theme Studio, accessibility check (4.5:1 in every preset and both looks) | fake-ready | B7 |
| W-P3-13, W-P3-01/02/03/10 (UI) | Activity, first-run setup, Explorer files card, Windows integration rows (honestly off until D15 lands) | fake-ready | B8 |
| B9 | Failure matrix (every FailureCode on every page), release notes draft, docs | done except legacy retirement | B9 |
| B9 | Retire the inherited app (`lib/app`, `lib/ui/screens`, …) and empty `boundary_allowlist.txt` | **waits for A3** (the legacy app is the only real-phone path until RustConduitApi exists) | B9 |
