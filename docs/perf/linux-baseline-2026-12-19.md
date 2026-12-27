# Conduit for Linux: performance baseline, 2026-12-19

First Release-build measurements of the GTK4 + libadwaita app (`conduit`, `linux/conduit-gtk`) with **no phone
involved** (unpaired throwaway profile, `CONDUIT_PHONE_SERIAL` pinned to a serial that is never attached). The
raw probe output appended by the script is in `docs/perf/linux-2026-12-19.md`.

## Setup

| Item | Value |
|---|---|
| Source | branch `linux/arch-port`, uncommitted working tree on top of `b2182b3`, with the UI rewrite (`src/design`, `src/ui`, ...) mid-flight. Numbers are a snapshot of that tree, not of a release. |
| Build | `CARGO_TARGET_DIR=linux/target-perf cargo build --release -p conduit-gtk` (workspace profile: `lto = true`, `codegen-units = 1`, `strip = "debuginfo"`), rustc 1.100.1. Build time 2 min 31 s (clean target dir, 12 threads). |
| CPU | 12th Gen Intel Core i5-12450H (4P + 4E, 12 threads), governor `powersave` |
| GPU | Hybrid: Intel Alder Lake-P UHD (iGPU) + NVIDIA GeForce RTX 3050 Mobile (dGPU, runtime PM `active` throughout) |
| Memory | 16 GB, zram swap 15.3 GB (11.5 GB in use), `vm.swappiness = 150` |
| OS | CachyOS, kernel 6.18.67-1-cachyos-lts |
| Session | Wayland, Hyprland 0.57.2 (no tray host, as in `docs/linux/PLAN.md`) |
| Stack | gtk4 4.24.2, libadwaita 1.10.0, mesa 26.3.2, nvidia-utils 620.85.02, vulkan-icd-loader 1.4.363 |

## Method

- `linux/scripts/probes/perf-linux.sh sizes|startup|idle` with `CONDUIT_BIN=linux/target-perf/release/conduit`.
- **Startup**: the app has no `CONDUIT_TRACE_STARTUP` hook yet, so the script (fixed today, see below) falls
  back to polling `hyprctl clients -j` every ~15-20 ms until a toplevel owned by the app's pid is mapped. This
  measures exec to "compositor knows the window", which includes compositor latency and poll granularity
  (one `hyprctl` call costs ~13 ms). Warm page cache. The script keeps one profile across its runs, so run 1
  has a cold GPU shader cache (`XDG_CACHE_HOME`) and later runs are warm.
- **Renderer comparisons** used the same `hyprctl` method from a scratch harness, with either a fresh
  `XDG_CACHE_HOME` per run ("cold") or a shared one after one warm-up ("warm").
- **Timeline**: no `perf`, `strace`, `ltrace`, `sysprof` or `valgrind` is installed, and
  `perf_event_paranoid = 2`. The phase breakdown therefore comes from `gdb` (the app as its child, so no root)
  with non-stopping Python breakpoints on GTK/libadwaita entry points and the Rust symbols kept by
  `strip = "debuginfo"`. gdb inflates absolute times; read them as proportions.
- **Idle**: settle 10 s after the first window, then utime+stime over 30 s from `/proc/<pid>/stat`, plus
  context switches summed over `/proc/<pid>/task/*/status`.
- Privacy: no adb command was run; captured stderr was deleted unread except for `^conduit-trace:` lines.

## Results

### Sizes

| Metric | Value |
|---|---|
| `conduit` (release, symbols kept) | 13,910,640 B (13.27 MiB) |
| stripped (`strip`) | 10,954,120 B (10.45 MiB) |
| `.text` | 8.1 MiB |
| `.eh_frame` + `.gcc_except_table` + `.eh_frame_hdr` | 1.37 MiB (unwinding must stay: no `panic = "abort"`) |
| Linked shared libraries (`ldd`) | 114 |
| Libraries mapped at runtime (default renderer) | 142 |
| Largest code owners (approx., `nm --size-sort`) | `conduit` (app) 1.6 MB, `core` 1.2 MB, `tokio` 1.16 MB, `zbus` 0.69 MB, `glib` 0.37 MB, `ksni` 0.31 MB, `conduit_transport` 0.31 MB, `mdns_sd` 0.29 MB, `zvariant` 0.28 MB |

### Startup (exec to mapped window)

| Scenario | Median | Range | Runs | RSS at map |
|---|---|---|---|---|
| `perf-linux.sh startup`, default renderer, warm shader cache (runs 2-9) | **228 ms** | 214-240 ms | 9 | n/a |
| same, run 1 (cold shader cache) | 605 ms | | 1 | |
| Default renderer, **cold** shader cache every run | 362 ms | 341-396 ms | 9 | 169 MB |
| Default renderer, warm | 226 ms | 217-263 ms | 5 | ~170 MB |
| Vulkan restricted to the Intel ICD (`VK_DRIVER_FILES=.../intel_icd.json`), warm | **147 ms** | 135-169 ms | 5 | 110 MB |
| Same, cold | 290 ms | 282-297 ms | 5 | 110 MB |
| `GSK_RENDERER=gl`, warm | 188 ms | 176-278 ms | 5 | 248 MB |
| `GSK_RENDERER=cairo` (software), warm | 130 ms | 120-163 ms | 6 | 63 MB |
| Reference: `gnome-calculator`, default renderer, cold cache | 477 ms | 473-498 ms | 3 | 177 MB |
| Reference: `gnome-calculator`, cairo | 182 ms | 157-218 ms | 3 | 70 MB |

At map time the main thread had used ~340 ms of CPU out of ~360 ms wall (cold case), and every other
thread ~0: startup is single-threaded main-loop work, not I/O waiting. The dynamic loader takes ~3.2 M cycles
(~1 ms, 35,701 relocations, `LD_DEBUG=statistics`): negligible.

### Startup timeline (gdb, ms since `main`, cold cache)

| Event | Default renderer | cairo |
|---|---|---|
| `g_application_run` | 0.8 | 0.8 |
| `gtk_init` | 3.3 | 2.3 |
| `adw_init` (after GTK display init) | 32.9 | 32.8 |
| `conduit::app::startup` (after libadwaita init: style manager, theme CSS) | 65.3 | 65.2 |
| `features::start`, `theme::install`, `design::install` (fonts, CSS) | 66.6-69.5 | 66.1-70.7 |
| first `ui::window::build_section` (only the visible section is built) | 73.1 | 76.3 |
| `gtk_window_present` | 74.0 | 78.2 |
| `gsk_renderer_realize_for_display` returns control | 233.6 | n/a |
| `session::load_and_connect` (async, main-loop callback) | 253.5 | 87.2 |
| first `gsk_renderer_render` | 276.7 | 115.5 |

Conduit's own startup code (`startup` to `present`) is about **9-13 ms**. The rest is GTK/libadwaita
initialisation (~65 ms under gdb) and, by far the largest, GPU renderer bring-up (~160 ms cold between
`present` and renderer realisation).

### Idle (no phone, window open, unfocused)

| Metric | Value |
|---|---|
| CPU over 30 s | **0.00 %** (1-3 clock ticks in 30 s) |
| Context switches | < 1 /s summed over all threads (e.g. main 846, gdbus 79, fontconfig 63 over ~40 s of life including startup) |
| Threads | 12-13 (main, gmain, gdbus, pool, dconf, pango fontconfig, 2 tokio workers named `conduit-gtk`, 4 Mesa/NVIDIA `disk$N`/`traceq` threads) |
| VmHWM | 142-167 MB |
| RssAnon / RssFile / VmSwap (probe run) | 29.6 MB / 112.9 MB / 0 |
| VmRSS in the other two runs | 112 MB and 9 MB, with 54 MB in `VmSwap` |

## Caveats

- **VmRSS is not a stable idle metric on this machine**: with zram and `swappiness = 150`, an idle window's
  anonymous pages are swapped out within seconds (one run fell to 9 MB RSS). Compare `RssAnon + VmSwap` and
  `VmHWM`; `perf-linux.sh idle` now records all three.
- RSS is dominated by **file-backed** pages (~110 MB), mostly GPU driver libraries (`libnvidia-glcore`,
  `libnvidia-gpucomp`, `libvulkan_intel`, ...), which are shared with other GPU clients. App-private anonymous
  memory is ~30-57 MB.
- `hyprctl` polling adds up to ~20 ms; the absolute startup numbers are upper bounds. The app-side hook below
  would give exact numbers.
- Hybrid-GPU result: on a single-GPU machine the NVIDIA ICD cost (below) does not exist.
- The working tree is mid-rewrite (UI workflow running concurrently); re-run after it lands.
- No phone, so no transport, files, mirror or alerts paths were exercised. Phone-side numbers stay in the macOS
  baseline (`docs/perf/baseline-2026-12-05.md`).

## Missing hook

(Built since: `linux/conduit-gtk/src/app.rs`.) `CONDUIT_TRACE_STARTUP` is not implemented. The one line the probe needs, in `Controller::window()` in
`linux/conduit-gtk/src/app.rs` right after `let w = ui::window::build(&self.ctx);` (or at the end of
`ui::window::build`):

```rust
if std::env::var_os("CONDUIT_TRACE_STARTUP").is_some() { w.connect_map(|_| eprintln!("conduit-trace: first-window")); }
```

The script then uses its own launch timestamp (`ms=` is optional). Repeated maps print again, which is harmless
because the probe reads only the first line.

## Top 5 optimisation opportunities (with evidence)

1. **Keep GTK off the NVIDIA Vulkan driver on hybrid laptops.** Restricting Vulkan to the Intel ICD cuts warm
   startup 226 -> 147 ms (-35 %), cold 362 -> 290 ms, and RSS at map 170 -> 110 MB, and stops a background app
   from holding a context on the dGPU (battery). The loaded maps show `libGLX_nvidia`, `libnvidia-glcore`,
   `libnvidia-gpucomp`, `libnvidia-glvkspirv`. Options: document `VK_DRIVER_FILES` / Mesa `device_select`
   (`MESA_VK_DEVICE_SELECT`) in the README and the autostart `.desktop` `Exec=` line rather than hard-coding
   paths in the binary, since ICD paths differ per distro.
2. **Consider `GSK_RENDERER=cairo` (or `gl`) for the background/tray path.** Conduit's UI is mostly static
   lists and cards. cairo maps in ~130 ms with 63 MB RSS versus 226 ms / 170 MB; Mesa/NVIDIA spawn 4-5 extra
   threads for the GPU path. Check visually first (blur/glass and animations in the new design system will
   cost CPU on cairo); a measured setting (`Settings > Performance`, or `--hidden` starts only) is the safe
   form. Do not set it globally without an A/B on scrolling and mirroring overlays.
3. **The cold shader cache costs ~140-380 ms on first launch** (run 1: 605 ms vs 228 ms warm; cold-per-run
   median 362 ms). Nothing to fix in code, but packaging must not point `XDG_CACHE_HOME` or the GPU caches at a
   tmpfs, and the autostart entry should not clear `~/.cache`. Worth one line in `docs/linux` troubleshooting.
4. **libadwaita/GTK init is ~65 ms (gdb) before `startup` runs, and Conduit adds CSS on top** (`install_css`,
   `theme::install`, `design::install` with app fonts). The app part is small today (~6 ms from
   `features::start` to the first section), so keep it that way: build sections lazily (already done: only one
   `build_section` call at startup), keep CSS in one provider rather than many (8 lines in `src/` match
   `load_from_string` / `load_from_data` / `add_provider_for_display`), and move `design::fonts::load` (fontconfig file scan)
   behind the first paint with `glib::idle_add_local_once` if the design rewrite adds more fonts.
5. **Binary and dependency weight**: 10.45 MiB stripped, 114 linked libraries. `zbus` + `zvariant` (~0.97 MB)
   and `ksni` (0.31 MB) are pulled in even on desktops with no tray host (this Hyprland session), and `mdns_sd`
   (0.29 MB) is linked even when Wireless Mode is off. Their runtime cost at idle is zero (0.00 % CPU, <1
   wakeup/s), so this is about size and attack surface, not speed: a cargo feature for the tray and a single
   shared `zbus` connection (`gdbus` already runs via GIO) would trim it. Lower priority than 1-3.

Not an opportunity: idle CPU is already 0.00 % with < 1 context switch/s; the tokio runtime runs only 2
workers at idle and the hub does not poll.
