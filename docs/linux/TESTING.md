# Conduit for Linux: testing

This is the manual live-check list for the Linux app (`conduit`, `linux/conduit-gtk`) against the real vivo
V2437 (Android 16 / OriginOS 6). It mirrors the macOS Checkpoint 4 list in `docs/HANDOFF.md` (sections 5.2,
8 and 11) so a Linux result can be compared item for item with a Mac result. Automated gates come first; live
checks follow; distro VMs are last.

Every hard rule in `CLAUDE.md` applies while testing. The ones that matter most here:

- **One phone, always `-s`.** Resolve the serial with `linux/scripts/probes/phone-serial.sh` (or set
  `CONDUIT_PHONE_SERIAL`). Never run bare `adb <cmd>`. The Arduino that is also attached must never be
  addressed; the resolver skips it because it has no `model:` field.
- **Port 5555 is shared with Shizuku.** Wireless scrcpy arms it, or reuses it when it is open, and never closes it.
- **Privacy in notes.** Record outcomes, timings, counts and lengths. Never paste notification text, OTPs,
  clipboard contents, file contents or keys into notes, issues or `scripts/probes/results/`.
- **Hotspot.** Never toggle the phone's Wi-Fi or Airplane Mode while this machine is on the phone's hotspot.
- Ask before anything hard to reverse: unpairing, `adb tcpip`, phone settings changes, an install that wipes data.

Record OEM findings in `scripts/probes/results/V2437-OriginOS6.md` (git-ignored) with an `L-` prefix
(`L-CP4-3`, and so on) so they sit next to the macOS `CP4-x` entries.

## 1. Automated gates (no phone)

```sh
bash linux/scripts/test-linux.sh                       # linux workspace + the core workspace
cargo test --workspace                                 # core, at the repo root, must stay green
bash linux/scripts/probes/phone-serial.sh --self-test  # serial resolver against canned device lists
bash -n linux/scripts/probes/*.sh                      # and `shellcheck linux/scripts/probes/*.sh` if installed
```

The whole app, connected, without a phone (about a minute; on a system with KWin). It runs in networks of its own,
so it can't reach a phone, and leaves pictures of every page in `linux/target/pretend-phone`:

```sh
cargo build --release --manifest-path linux/Cargo.toml -p conduit-gtk
cargo build --manifest-path linux/Cargo.toml -p conduit-e2e --example pretend_phone
linux/scripts/pretend-phone/run.sh
linux/scripts/pretend-phone/run.sh linux/scripts/pretend-phone/guide.py   # a new user's first start, with a pretend adb
```

Performance (Release build, no phone; see section 5):

```sh
bash linux/scripts/probes/perf-linux.sh --build all            # prints only
bash linux/scripts/probes/perf-linux.sh all --record baseline  # appends to docs/perf/linux-<date>.md
```

## 2. Setup for live checks

```sh
adb devices -l                                          # host query only; touches no device
export CONDUIT_PHONE_SERIAL="$(bash linux/scripts/probes/phone-serial.sh)" || echo "no phone"
adb -s "$CONDUIT_PHONE_SERIAL" install -r android/app/build/outputs/apk/optimized/app-optimized.apk
bash linux/scripts/run-linux.sh --release
```

Exit codes of `phone-serial.sh`: 0 one phone (serial on stdout), 1 none, 2 several, 3 adb missing. Zero or
several phones means "no phone": fix the cable or set `CONDUIT_PHONE_SERIAL`, never pick the first device.

Before starting, note the phone's current state so it can be restored: Shizuku running (and on which port it
listens), `enable_freeform_support`, `force_desktop_mode_on_external_displays`, Wireless Mode in the companion,
and whether this machine is on the phone's hotspot or a shared Wi-Fi.

Linux prerequisites per feature (the app must report each missing one honestly, not pretend):

| Feature | Needs |
|---|---|
| Alerts | a notification daemon (`swaync`, `mako`, GNOME Shell, Plasma); in-app toasts otherwise |
| Clipboard | `wl-clipboard` on Wayland, `xclip` on X11 |
| Files mount | `fuse3` and `/dev/fuse` |
| Mirror, App Windows, Camera, PC Mode | `scrcpy` (Arch 5.x) |
| Phone as webcam | `v4l2loopback` module loaded (`sudo modprobe v4l2loopback exclusive_caps=1 card_label="Conduit Camera"`) |
| Tray | a StatusNotifierItem host (KDE, waybar `tray`, GNOME + AppIndicator); the app stays a window otherwise |
| Secrets | Secret Service (gnome-keyring, KWallet, KeePassXC); a 0600 file with a warning otherwise |

## 3. Live checks on the V2437

Each row: what to do, what must happen. Mark pass / fail / n/a with the date, route (USB or Wi-Fi) and the
desktop session (`$XDG_SESSION_TYPE` / `$XDG_CURRENT_DESKTOP`).

### L-1 Pairing

| # | Check | Expected |
|---|---|---|
| 1.1 | Settings > Pair with QR; scan it in the companion | Paired; peer id stored in Secret Service (or the 0600 file with its warning). The QR window closes. |
| 1.2 | Unpair (ask first), then pair with the 6-digit code over the cable (`adb -s` forward) | Paired; the code is never printed to stderr or logs. |
| 1.3 | Quit and relaunch | Reconnects with no prompt; Home shows the device, battery and route. |
| 1.4 | Disconnect on the phone (kill switch) | App shows "Paused on phone", does not hammer reconnects; Resume on the phone reconnects. |
| 1.5 | Turn Conduit off on the phone | Stays off across replug; the app's adb hook does not restart it. |

### L-2 Connection: USB <-> Wi-Fi failover

| # | Check | Expected |
|---|---|---|
| 2.1 | Cable in, Wireless Mode off on the phone | Route USB; status says "Wireless Mode is off on the phone: USB only". |
| 2.2 | Wireless Mode on, unplug | Fails over to Wi-Fi (Bonjour `_conduit._tcp` with `v=3`, or `sys.lan`, or the gateway on a hotspot) within the macOS baseline window; route shows Wi-Fi. |
| 2.3 | Replug | Returns to USB; no duplicate sessions on the phone. |
| 2.4 | 5 unplug/replug cycles | Every cycle recovers; note any stuck "Connecting…". |
| 2.5 | Machine on the phone's hotspot (`ap0`) | Wi-Fi route works via the gateway candidate. Do **not** toggle phone Wi-Fi/Airplane. |
| 2.6 | Unplug with Wireless Mode off | "No connection" state, honest; reconnects on replug. |

### L-3 Notifications

| # | Check | Expected |
|---|---|---|
| 3.1 | Send a test message to the phone | A freedesktop notification (or in-app toast without a daemon) appears within ~1 s. |
| 3.2 | Inline reply from the notification (daemon with `inline-reply`, e.g. swaync) or the Alerts section | Reply lands on the phone; the reply text is not logged. |
| 3.3 | Notification action button (e.g. Mark as read) | Action runs on the phone. |
| 3.4 | OTP message, "Copy code" | Code copied to the clipboard; not logged; no content in stderr. |
| 3.5 | Dismiss on Linux / on the phone | Dismissed on the other side too. |
| 3.6 | "Hide Sensitive Apps" on | Body hidden for sensitive apps. |
| 3.7 | Notification access revoked on the phone | App reports it honestly, with the Android 15/16 Restricted Settings guidance. |

### L-4 Clipboard (both ways)

| # | Check | Expected |
|---|---|---|
| 4.1 | Copy text on Linux | Arrives on the phone (auto-sync on). |
| 4.2 | Copy text on the phone | Arrives on Linux via the UID 2000 clipboard agent; no echo loop (5 s guard). |
| 4.3 | Copy an image on Linux / phone | Arrives as an image both ways. |
| 4.4 | Repeat 4.1-4.2 off the cable (bridge armed) | Works over the bridge serial. |
| 4.5 | Wayland and X11 sessions | `wl-copy`/`wl-paste --watch` on Wayland, `xclip` on X11; missing tool reported. |
| 4.6 | Password manager copy (concealed hint where supported) | Skipped, not synced. |

### L-5 Files

| # | Check | Expected |
|---|---|---|
| 5.1 | Files section: browse, media categories, thumbnails | Lists match the phone; paths stay under `/sdcard`. |
| 5.2 | Download a large file (>= 1 GiB) | Completes, size matches; throughput noted (MB/s), not content. |
| 5.3 | Upload a file | Lands in the chosen folder. |
| 5.4 | Mount (FUSE) and open in Nautilus/Dolphin; read a file, write a new file, rename, delete it | All work; mount at `$XDG_RUNTIME_DIR/conduit/<device>`. |
| 5.5 | Try to delete/rename `/sdcard` or `/storage` through the mount | Refused (hard block). |
| 5.6 | Unplug with no Wi-Fi | Mount goes away cleanly within a few seconds; no hung file manager. |
| 5.7 | No `/dev/fuse` | The app says what is missing and how to install it. |
| 5.8 | All Files Access revoked | Reported honestly with Restricted Settings guidance. |

### L-6 Apps

| # | Check | Expected |
|---|---|---|
| 6.1 | Apps section loads the catalog with icons | Icons cached under `$XDG_CACHE_HOME/conduit`; second open is instant. |
| 6.2 | Launch an app | It opens on the phone (`adb -s <serial> shell monkey -p <pkg> ...`, package name validated). |
| 6.3 | Search | Filters by name/package. |

### L-7 Mirror

| # | Check | Expected |
|---|---|---|
| 7.1 | Start Mirror (Balanced) | scrcpy window opens, gets focus, input works. |
| 7.2 | Presets Sharp / Low Latency; bit rate and FPS changes | Applied on restart; argv matches the preset. |
| 7.3 | Stay Awake, Turn Screen Off | Phone screen stays awake / goes off; restored when the mirror closes. |
| 7.4 | Rotate the phone | Distro scrcpy without the patch: the session restarts upright (no stuck rotation). |
| 7.5 | Stop from the app and by closing the window | Process exits (SIGINT -> TERM -> KILL); no orphan `scrcpy`. |

### L-8 App Windows

| # | Check | Expected |
|---|---|---|
| 8.1 | Apps > Open in Window | Window titled `Conduit · <App Name>` on a phone-sized virtual display; fullscreen windowing mode read back. |
| 8.2 | Two app windows at once | Independent; closing one leaves the other. |
| 8.3 | Double-click Open | Ignored as a Stop; close finishes before reopen. |
| 8.4 | Keyboard (uhid), mouse (sdk), right-click binding | Typing works with the local IME policy; right-click = context menu (`++++:bhsn`). |

### L-9 Camera, webcam and recording

| # | Check | Expected |
|---|---|---|
| 9.1 | Camera (back, then front) | Preview opens upright; Auto orientation follows the phone. |
| 9.2 | Phone as webcam: load v4l2loopback, enable "Use as webcam", open a browser test page (local `about:` / camera settings page, or a local WebRTC sample) | The browser lists "Conduit Camera" and shows the phone camera. Without the module: honest message, no failure. |
| 9.3 | Record MP4 (AAC) and MKV (Opus), Phone Mic and muted | Files under `$XDG_VIDEOS_DIR/Conduit/Conduit-Camera-<timestamp>.<ext>`, playable (`ffprobe` duration > 0). |
| 9.4 | Stop recording, and quit while recording | SIGINT, up to 3 s, then TERM/KILL; file finalized and playable; quit waits for it. |
| 9.5 | Tray/status shows "Stop Camera Recording · MM:SS · MB" | Updates live. |

### L-10 Wireless scrcpy (encrypted ADB bridge)

Ask before arming: unless adb already listens on 5555 it runs `adb -s <serial> tcpip 5555`, which restarts adbd.

| # | Check | Expected |
|---|---|---|
| 10.1 | Arm on the cable | Port 5555; no adbd restart when Shizuku has it open; bridge switch on in the companion. |
| 10.2 | Unplug; start Mirror, App Window, Camera | Run through `127.0.0.1:<port>` only after `ro.serialno` matches; Wi-Fi preset/bridge tuning applied. |
| 10.3 | Clipboard off the cable | Works through the bridge serial. |
| 10.4 | Disarm (USB and through the bridge) | Bridge serial disconnected; 5555 still open. |
| 10.5 | Idle Auto-Disarm (30 min) | Disarms on time. |
| 10.6 | Phone reboot while armed | App notices, offers re-arm; falls back honestly. |
| 10.7 | **Shizuku** | It still runs after arm, use and disarm. |

### L-11 PC Mode

Note `enable_freeform_support` and `force_desktop_mode_on_external_displays` before starting
(`adb -s "$CONDUIT_PHONE_SERIAL" shell settings get global <key>`).

| # | Check | Expected |
|---|---|---|
| 11.1 | Start PC Mode | Settings journaled, set for the session; desktop display with the Conduit desktop as home; taskbar window present. |
| 11.2 | Open apps, tile 50/50, 60/40, Master+Stack, 2x2, Monocle; Auto-Tile; drag > 8 px floats | Layouts apply in one batched resize. |
| 11.3 | Window controls (Minimize, Maximize, Snap, Close) | Work independent of OriginOS captions. |
| 11.4 | Quick Settings toggles | Read back within ~100 ms; Wi-Fi/Airplane refused on a hotspot link, ask first on Wi-Fi. |
| 11.5 | Keep Phone Screen Off | `cmd display power-off 0`, restored with `power-reset 0` on stop. |
| 11.6 | Close PC Mode | Both settings restored to the noted values; screen power restored. |
| 11.7 | Kill the app (`kill -9`) during PC Mode, relaunch | Crash recovery restores the journaled settings on next launch. |
| 11.8 | Cross-mode: App Window + Mirror + Camera + PC Mode together | All run; each closes independently (macOS CP4-5). |

### L-12 Session, tray, autostart

| # | Check | Expected |
|---|---|---|
| 12.1 | Tray host present (KDE / waybar / GNOME+AppIndicator) | Tray icon with status; Quit works. |
| 12.2 | No tray host (plain Hyprland) | App stays a normal window; closing it does not lose the app silently. |
| 12.3 | Autostart on, log out/in | Starts `--hidden`; single instance (second launch raises the window). |
| 12.4 | Secret Service absent | 0600 file fallback with an honest warning. |

### End of session

- Restore Shizuku (`CLAUDE.local.md`) if wireless scrcpy was armed.
- Confirm PC Mode settings and screen power are back to the values noted in section 2.
- Write findings (outcomes and numbers only) to `scripts/probes/results/V2437-OriginOS6.md`.

## 4. Fedora and Ubuntu VMs

The VM checks cover build, packaging, startup and the honest-degradation paths. USB passthrough of the phone
is optional; if used, pass through **only the phone's USB device** (by vendor:product), never the Arduino.

| | Fedora (40+) | Ubuntu (24.04+, libadwaita 1.5) |
|---|---|---|
| Build deps | `sudo dnf install rust cargo gtk4-devel libadwaita-devel pkgconf-pkg-config fuse3-devel` | `sudo apt install rustc cargo libgtk-4-dev libadwaita-1-dev pkg-config libfuse3-dev` |
| Runtime | `android-tools wl-clipboard fuse3`, scrcpy from COPR | `adb scrcpy wl-clipboard fuse3` |
| Package | `linux/packaging/fedora/conduit.spec` (`rpmbuild -ba`) | `linux/packaging/debian/` (`dpkg-buildpackage -us -uc`) |

Steps in each VM (GNOME on Wayland, then an X11 session):

1. Install the build deps; `bash linux/scripts/test-linux.sh` passes.
2. Build and install the package; `conduit` appears in the app grid with its icon; `--hidden` autostart works.
3. `bash linux/scripts/probes/phone-serial.sh --self-test` passes; `phone-serial.sh` with no phone exits 1.
4. Launch with no phone: Home shows "no phone"; no adb command other than `adb devices -l` is run (check with
   `CONDUIT_ADB` pointed at a logging wrapper that records argv only).
5. Honest-degradation paths: no notification daemon (stop it), no `wl-clipboard`/`xclip`, no `/dev/fuse`, no
   v4l2loopback, no Secret Service, no tray host (stock GNOME): each is reported, nothing crashes.
6. `bash linux/scripts/probes/perf-linux.sh all` (Release); compare with the Arch numbers but do not record
   VM numbers as baselines unless labelled (`--record fedora-vm`).
7. With USB passthrough of the phone only: run L-1, L-2 (USB part), L-3, L-4, L-5, L-7.

## 5. Performance probe notes

`linux/scripts/probes/perf-linux.sh` measures, with no phone and no adb:

- `sizes`: release binary size, stripped size, shared library count.
- `startup`: launch to first window over `--runs` launches (median/min/max), from the
  `conduit-trace: first-window ms=<n>` line the app writes to stderr when `CONDUIT_TRACE_STARTUP=1`. Warm page
  cache only. Reports `n/a` until the app implements the trace line.
- `idle`: VmRSS, VmHWM and thread count from `/proc`, and CPU % over a 30 s idle window.

It uses a throwaway XDG profile (so the app is unpaired and never dials the phone) unless `--real-profile` is
given, pins `CONDUIT_PHONE_SERIAL` to a serial that is never attached, refuses to run while another `conduit`
is running, reads only `conduit-trace:` lines from stderr and deletes the capture. It writes to `docs/perf/` only
with `--record`. Measure Release builds only.
