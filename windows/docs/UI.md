# Conduit for Windows: the UI (Track B)

The Flutter app on the Bridge Contract. It talks to the platform only through `ConduitApi`
(`lib/bridge/conduit_api.dart`): `FakeConduitApi` in demo mode and tests, `RustConduitApi` after A3.

## Run it

```powershell
cd windows
flutter run -d windows --dart-define=CONDUIT_FAKE=demo        # any scenario from lib/bridge/fake_scenarios.dart
flutter test                                                  # never builds or loads Rust
flutter test --update-goldens test/<dir>                      # only after looking at the new images
```

Without `CONDUIT_FAKE` the app still starts the inherited Rust-driven app (`lib/app`, `lib/ui`) until A3 lands;
B9 retires it.

## Layout of `lib/`

| Folder | What lives there | Rule |
|---|---|---|
| `bridge/` | The contract, the fake, the scenarios, the factory | Shared, add-only (X1) |
| `core/` | `ConduitEnv` (one `LiveValue` per live domain), `LiveValue`, failure copy and `Messenger`, session copy and formatters | `ConduitApi` only |
| `design/` | `look.dart`: palette from settings, `Look` / `LookData`, `surfaceDecoration`, `LookBackdrop` | |
| `shell/` | `ConduitShell` (title bar, pill, status pill, message bar, shortcuts, shell events), `ShellNav`, `ShellHooks`, `page.dart` building blocks, `WindowControls` | |
| `features/<area>/` | One folder per screen: `home`, `files`, `apps`, `alerts`, `mirror`, `activity`, `settings` (+ `settings/sections/*`) | One owner per folder |
| `theme/`, `ui/pixel/` | Inherited palette, type, icons, motion and Pixel widgets (Rust-free, reused) | Surfaces are look-aware |
| `app/`, `ui/screens/`, `toasts/`, `scrcpy/`, `pcmode/` … | Inherited legacy app | Retired in B9; never import from new code except Rust-free helpers |

`test/bridge/boundary_test.dart` fails if any new file imports generated Rust code.

## How a screen is built

```dart
import 'package:flutter/widgets.dart' hide ClipboardStatus;   // the contract has its own ClipboardStatus
import '../../bridge/conduit_api.dart';
import '../../core/conduit_env.dart';                           // context.env / context.envRead
import '../../shell/page.dart';                                 // ConduitPage, SectionTitle, Loading/Failure/OfflineState
```

- Read live state from `context.env.<domain>` (`session`, `phones`, `alerts`, `call`, `clipboard`, `telemetry`,
  `nowPlaying`, `transfers`, `apps`, `mirror`, `camera`, `pcMode`, `appWindows`, `deviceLevels`, `remotePc`,
  `surfaces`, `wirelessScrcpy`, `ble`, `power`, `focus`, `settings`) with `ListenableBuilder`. Each `LiveValue`
  already did subscribe → snapshot → keep the newer `sequence`; it exposes `value`, `error`, `loading`, `refresh()`.
- One-shot calls and event streams go straight to `context.envRead.api`.
- Every action: `env.messages.run(() => env.api.x(...), done: 'Sent to phone')`. It shows the plain failure copy
  (`core/failure_copy.dart`) on a `ConduitFailure`. Never show `ConduitFailure.detail`, never print or log content.
- A page that needs a phone shows `OfflineState(what: '…')` while `env.online` is false; errors use
  `FailureState(failure:, onRetry:)`; empty lists use `PixelEmptyState`.
- Settings rows: `SettingsGroup` + `SettingsSwitchRow` / `SettingsChoiceRow` / `SettingsSliderRow` /
  `SettingsInfoRow` (`features/settings/settings_widgets.dart`); save with `patchSettings(context, SettingsPatch(...))`.
  A disabled row passes `disabledReason` (why + fix), never just disappears.
- Navigation: `ShellNav.of(context).go(ShellSection.alerts)` and `.openSettings(SettingsSectionId.phones)`.
- Capabilities: `context.env.capabilities` (`HostCapabilities`). Gate features on it and say why when off.

## The two looks

`Pixel` (default) and `Liquid Glass` with a Clear → Tinted slider (Settings > Wallpaper & Style). A look changes
surfaces only (cards, the pill, buttons, panels); colours, text, order and behaviour stay. `PixelCard`,
`PixelGroupRow` and anything drawn with `surfaceDecoration(context, base: …)` follow the look automatically, so a
screen is written once. The window has one backdrop (`LookBackdrop`); glass surfaces are translucent fills over it
with no blur, so there is never more than one visual-effect surface per window. Windows High Contrast or
"Transparency effects" off (`MediaQuery.highContrast`) always shows Pixel; reduce motion fades instead of sliding.

## Shell

- Title bar: drag area (double-click maximizes), connection status pill, Minimize / Maximize / Close. The runner keeps
  a real resizable frame (`TitleBarStyle.hidden`), so Aero Snap, per-monitor DPI and Narrator still work.
- Pill: Home, Files, Apps, Alerts (unread badge), Mirror & Camera, Activity | Settings. Ctrl+1..6, Ctrl+, Settings,
  Ctrl+K search (B7 sets `ShellHooks.openSearch`). Tab reaches everything; focus rings come from `PixelTactile`.
- Host events: `TrayCommandEvent` / `JumpListEvent` / `HotkeyEvent` ids `open.<section>`, `search`, `sendToPhone`,
  `mirror.start`, `connect`, `disconnect`; `DeepLinkEvent` accepts only `conduit://open/<section>`;
  `SecondInstanceEvent` only `--open=<section>`. The shell sends `ShellConfig` (tray menu, jump list, overlay icon
  state, a tooltip with state words only) whenever the session or settings change.

## Tests

`test/support/harness.dart`: `pumpConduit(tester, scenario: 'demo', size: …)` boots the app on the fake with the
bundled fonts loaded; `settle(tester)` pumps without waiting on endless animations; `harness.api` is the
`FakeConduitApi` (`advance`, `failNext`, `simulate…`). Goldens live next to their tests under `goldens/`; regenerate
them only after looking at the images.

## Screen map

| Section | Files | Mounted pieces |
|---|---|---|
| Home | `features/home/*` (hero, telemetry tiles, quick actions, Now Playing, Send to phone, incoming cards) | |
| Files | `features/files/*` (browser, transfers panel, path and name rules) | |
| Apps | `features/apps/*` | uses `features/files/files_common.dart` dialogs |
| Alerts | `features/alerts/*` (page, call card, overlay presenter, overlay preview) | `AlertOverlayHost` in the shell page area |
| Mirror & Camera | `features/mirror/*` (Mirror, Camera, PC Mode, Remote PC tabs) | Remote PC red bar on every tab |
| Activity | `features/activity/*` (timeline, in-memory action log) | |
| Settings | `features/settings/settings_page.dart` + `sections/*`, `theme_studio.dart` | `WindowsIntegrationSettings` in General |
| Phones (in Settings) | `features/phones/*` (paste box, "Pair with this phone?", QR, security codes) | `UsbOfferListener` over the shell |
| Start | `startup.dart` (loading screen, error screen with Try again) | wraps `ConduitApp` |
| Search | `features/search/*` | `CommandPaletteHost` (Ctrl+K) in the shell |
| First run | `features/onboarding/*` | `OnboardingGate` in `ConduitApp` (until `AppSettings.onboardingDone`) |
| Explorer files | `features/windows_exclusive/*` | `ShellFilesListener` in `ConduitApp` (fills `ShellHooks.sendToPhone`) |

## Test map

| Area | Tests |
|---|---|
| Contract and fake | `test/bridge/*` (boundary rule, fake behaviour, every scenario) |
| Shell and looks | `test/shell/*`, `test/a11y/*` (labels, keyboard, 200% text, 4.5:1 contrast for every preset and both looks) |
| Pages | `test/features/<area>/*` with goldens for Pixel and Liquid Glass |
| All scenarios | `test/scenarios/scenario_smoke_test.dart` boots every scenario |
| Failure matrix | `test/b9/failure_matrix_test.dart`: every FailureCode on every page and settings section |
| Safety | `test/windows_safety_test.dart` (phone file names, open allowlist, system tool paths) |

## Known limitations (UI side)

- Live-verified on nothing yet: every screen runs on the fake. I1 (first real phone) needs RustConduitApi (A3).
- Contract requests still open (see BRIDGE-CONTRACT.md and the agents' notes in yashas-notes.md): host clock for
  countdowns, PC-side SAS confirm, phone setup grant states, UsbPresence snapshot, monitor list, Remote PC
  "waiting for consent" phase, PC Mode settings, Game Mode / XInput / capture members, SMTC capability,
  `configureShell` result, upload `remotePath` meaning, MediaStore queries, folder download.
