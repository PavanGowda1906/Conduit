# Bridge Contract (v1)

Shared and add-only between Track A (Manoj: platform, `RustConduitApi`) and Track B (Yashas: UI,
`FakeConduitApi`). The normative artifacts are the two Dart files:

- `windows/lib/bridge/models.dart`: every value model and enum.
- `windows/lib/bridge/conduit_api.dart`: `conduitApiVersion` and `abstract interface class ConduitApi`.

Supporting files: `fake_conduit_api.dart` and `fake_scenarios.dart` (Yashas), `conduit_api_factory.dart`
(Yashas, reviewed by Manoj), `rust_conduit_api.dart` and `rust_bridge.dart` (Manoj, prompt A3).
`windows/test/bridge/boundary_test.dart` keeps UI code off generated Rust code.

Change it only with prompt X1: edit both Dart files and the changelog below in one PR titled
`contract: <what>`; the other developer has 24 h to object; each side implements the addition in its own
track. `conduitApiVersion` stays 1 for add-only changes.

## How the fake and the factory behave

- `createConduitApi()` returns `FakeConduitApi` when `--dart-define=CONDUIT_FAKE=<scenario>` is set (`1` or
  `true` mean `demo`) or a scenario is passed in. Without it, it returns `RustConduitApi.create()`. Only that
  call loads the Rust library, so fake runs never do. What the Windows host cannot do yet answers `notSupported`
  (`unwired_conduit_api.dart`), never with made-up data.
- Ordering: subscribe to a stream, then read its snapshot. Streams never replay; each emitted value has a
  larger `sequence` than the snapshot before it. Transfer progress ticks at 10 Hz.
- The fake has its own clock: tests call `advance(Duration)`, and demo mode passes `realTimers: true`.
  `failNext(method, code)` injects one failure. `errorScan` makes every `FailureCode` reachable through
  one representative action (`errorScanFailures` in `fake_scenarios.dart`).
- The fake enforces the rules the real bridge must enforce too, so the UI is built against them: phone paths
  jailed under `/sdcard`, protected folders undeletable, package names validated, only http/https links
  opened or sent, live input only with an active surface, Remote PC only with consent, generic toasts only
  when the setting is on and only as an enum, sensitive alerts stripped while "hide sensitive apps" is on.

## Changelog

| Date | Version | Change | Author | Reason | Rust done | Fake done |
|---|---|---|---|---|---|---|
| 2026-12-28 | v1.0 | Initial contract frozen from Master Plan §9 | Manoj + Yashas | M1 | skeleton | yes |
| 2026-12-31 | v1.0 | D9 `appInfo(String packageName)` is named **`appDetails(String packageName)`**: it collides with D1 `appInfo()` and Dart has no overloading. Pre-freeze fix; agreed by Manoj 2026-12-31. | Yashas | does not compile as written | – | yes |
| 2026-12-31 | v1.0 | `RemotePcRequest.ipPhone?` is spelled **`phoneId`** (the §9.5 note says "always the connected one"). Pre-freeze fix; agreed by Manoj 2026-12-31. | Yashas | typo | – | yes |
| 2026-12-31 | v1.0 | `AlertItem.kind` (`AlertKind`, default `message`) added: §9.5 defines `AlertKind` but no field carries it. Add-only. | Yashas | needed by the Alerts screen | – | yes |
| 2026-12-31 | v1.0 | Types §9.5 names without a shape, chosen in B0: `SessionPhase`, `CallPhase`, `LanSource`, `PhoneNetwork`, `VfsRootKind`, `MirrorMode`, `MirrorKind`, `CameraFacing`, `MirrorRotation`, `MirrorEngine`, `TaskbarPosition`, `WindowBounds`, `SurfaceSize`, `PixelFormat`, `SurfaceKind`, `KeyModifier`, `KeyAction`, `TrayButton`, `TrayMenuItem`, `JumpListTask`, `OverlayKind`, `OverlayVariant`, `OverlayPosition`, `OverlayActionKind`, `ClipboardDirection`, `ClipboardKind`, `ShareKind`, `AppOperationKind`, `AppOperationState`, `WirelessScrcpyState`, `FocusMode`, `CheckStatus`, `ProblemSeverity`, `AppLook`, `FocusBehavior` (deliver / queue / suppress), `AlertRule` (show / quiet / hide, keyed by package name), and the `*Settings` / `*SettingsPatch` sections. | Yashas | §9.5 lists field names only | – | yes |
| 2026-12-31 | v1.0 | Boundary allowlist: the 9 inherited `lib/ui/**` files that already import generated code are frozen by name in `boundary_test.dart` (`_inheritedUi`); every other `lib/ui/**` entry is rejected. §9.2 bans `lib/ui/**` outright, which the imported code cannot meet until B1-B5. | Yashas | inherited code | – | yes |
| 2026-12-31 | v1.0 | X1 add-only: `AppearanceSettings.colorMode` (`ColorMode` system / light / dark, default dark) and `glassTint` (0 Clear .. 1 Tinted, default 0.5) + the same fields on `AppearanceSettingsPatch`. The One Conduit look has a Clear-to-Tinted slider and the app has a light/dark choice; neither had a field. | Yashas | B1 Appearance | – | yes |
| 2026-12-31 | v1.0 | X1 add-only: `wirelessScrcpyStatus()` and `appWindowsSnapshot()`. The `wirelessScrcpy` and `appWindows` streams had no snapshot, so a late subscriber showed "Checking…" or no windows until the next change (found in B6). | Yashas | §9.3 snapshot rule | – | yes |
| 2026-12-31 | v1.0 | X1 add-only: `copyAlertOtp(String alertId)`. The host copies the code it holds with the three Windows exclusion formats and clears it after 45 s (SECURITY-WINDOWS 4.1, 4.2); the UI never sends the code back down. | Yashas | B3 OTP copy had no private clipboard | – | yes |
| 2026-12-31 | v1.0 | X1 add-only: `AppSettings.onboardingDone` (default false) + `SettingsPatch.onboardingDone`, so first-run setup does not come back after a restart (B8). | Yashas | B8 | – | yes |
| 2026-12-31 | v1.0 | Security: `windows/docs/SECURITY-WINDOWS.md` adds rules both sides implement (file names from the phone, Mark-of-the-Web, open allowlist, capture exclusion, clipboard lifecycle). | Yashas | Windows threat model | – | partly |
| 2026-12-31 | v1.0 | Review from the Rust side (A0): both renames and every add-only entry above accepted. Open before A3: `submitPairingCode` takes the phone's `conduit://pair` link, not 6 digits, and `UsbPairOffer.sas` is not known before pairing ends. No member changed; details in `PORTING-STATUS.md`, Contract review. | Manoj | A0 | – | – |
| 2027-01-02 | v1.0 | X1 add-only: `confirmPairing(sessionId)`, `readPairingLink(link)` with `PairingLinkInfo`, `startUsbPairing(offerId)`. Every way of pairing stops at `confirmSas`; only `confirmPairing` saves and connects (SECURITY-WINDOWS 3.5). `submitPairingCode` takes the phone's whole `conduit://pair` link. `UsbPairOffer.sas` is empty. `acceptUsbPair` stays but always throws `notSupported`: it has no place to compare the codes. | Manoj, approved by Yashas | the two blockers of the A0 review | – | yes |
| 2027-01-02 | v1.0 | `createConduitApi()` returns `Future<ConduitApi>` and throws `ConduitFailure` when the platform cannot start; `lib/startup.dart` shows the loading and error screens. | Manoj, approved by Yashas | Rust loads asynchronously | – | yes |
| 2027-01-02 | v1.0 | X1 add-only: `FailureCode.usbRequired` (works only while the phone is on the cable: open, stop, install, uninstall an app) and `FailureCode.storageFull` (phone or PC). Copy in `core/failure_copy.dart`. Both were shown as "phone offline" or "something went wrong". | Manoj | A3 | yes | yes |
| 2027-01-02 | v1.0 | X1 add-only: `HostCapabilities.smtcAvailable` and `ShellSettings.mediaControls` (with its patch field; off by default): what the phone plays in the Windows media controls. New tray menu id `quit`. | Manoj | A4 | yes | yes |
| 2027-01-02 | v1.0 | X1 add-only: `HostCapabilities.remotePcAudioAvailable` (default false): the phone's app can't take this PC's sound, so the page hides that switch. `startRemotePc` with `audio` throws `notSupported`. | Manoj | A7 | yes | yes |
| 2027-01-02 | v1.0 | X1 add-only: `shellIntegrations()` (every `ShellIntegrationKind`; `shellIntegrationStatus()` answers for `sendToPhone` only), `ShellSettings.jumpList` and `taskbarBadge` (with patch fields; both on by default). D15 works for the Hello lock, Send to, jump list and badge. `updateSettings` refuses a change of `vaultLockEnabled` (`permissionDenied`): only `setVaultLockEnabled` changes it, after Windows Hello. | Manoj | A9 | yes | yes |
| 2027-01-02 | v1.0 | X1 add-only: `FailureCode.connectionFailed`: the connection fails without a reason (a phone that was unpaired there only hangs up). Copy in `core/failure_copy.dart`. Was shown as "something went wrong". | Manoj | A3 | yes | yes |
| 2027-01-02 | v1.0 | X1 add-only: `CallState.shared` (false while "Calls" is off on the phone) and `CallState.canControl`, both true by default: the cards say what to turn on instead of showing buttons that cannot work. | Manoj | A4 | yes | yes |

---

## Master Plan §9 (baseline, copied verbatim)

### **9. Bridge Contract specification** 

Version: **<mark>`conduitApiVersion = 1`</mark>** (frozen at M1, 2026-12-28 baseline). Normative companion file: <mark>`windows/docs/BRIDGE-CONTRACT.md`</mark> (same content, maintained with its changelog). Dart sources: <mark>`windows/lib/bridge/conduit_api.dart`</mark> and <mark>`windows/lib/bridge/models.dart` .</mark> 

#### **9.1 Purpose and status** 

The Bridge Contract is the complete, typed boundary between the Flutter app (Track B) and the platform (Track A). It exists so that: 

- the UI can be built, tested and demoed with <mark>`FakeConduitApi`</mark> without Rust or a phone; 

- the platform can be built and tested with <mark>`conduit_host`</mark> tests, <mark>`conduit-cli`</mark> and <mark>`RustConduitApi`</mark> without Flutter screens; 

- the two halves join with zero reinterpretation: the same method names, types, semantics, error codes and events on both implementations. 

**Frozen** means: after M1, members may be **added** , never renamed, removed or changed in meaning. Any addition is logged in the contract changelog ( `X1` ) and implemented by both sides in the same milestone. 

#### **9.2 Files and dependency rule** 

|**File**|**Author**|**Rule**|
|---|---|---|
|`windows/lib/bridge/conduit_api.dart`|shared<br>(authored in B0,<br>reviewed in<br>A0/A3)|Imports only`dart:async`,`dart:typed_data`, and<br>`models.dart`.No Flutter imports. Declares<br>`conduitApiVersion`,`ConduitApi`, `ConduitFailure`,<br>`FailureCode`.|
|`windows/lib/bridge/models.dart`|shared (same)|Plain immutable Dart classes/enums with`const`constructors<br>where possible, value equality,`copyWith`where useful. No<br>codegen dependency (no`build_runner`). No Flutter imports.|
|`windows/lib/bridge/fake_conduit_api.dart`,<br>`fake_scenarios.dart`|**Yashas**|`FakeConduitApi implements ConduitApi`;deterministic,<br>controllable clocks/timers for tests; scenario selectable by<br>constructor or`--dart-define=CONDUIT_FAKE=<scenario>`;<br>throws`UnimplementedError`only for members that a scenario<br>explicitly marks unsupported (never in a shipped flow).|
|`windows/lib/bridge/rust_conduit_api.dart`|**Manoj**|`RustConduitApi implements ConduitApi`;the only<br>production code that calls generated FRB functions; converts<br>every error to`ConduitFailure`; owns throttling/coalescing;<br>never exposes generated types in public signatures.|
|`windows/lib/bridge/rust_bridge.dart` (or<br>`rust_bridge_init.dart`)|**Manoj**|FRB initialisation; generated API wiring.|
|`windows/lib/src/rust/**`|**generated**|Never hand-edited. Imported only by the two files above.|
|Factory|**shared**|`ConduitApi createConduitApi({String? fakeScenario})`<br>in`conduit_api_factory.dart` (Yashas, with Manoj's review):<br>returns`FakeConduitApi`when`const`<br>`String.fromEnvironment('CONDUIT_FAKE')` is non-empty or<br>an explicit fake is requested, else`RustConduitApi.create()`.<br>The factory is the**only**file in`lib/` that references both<br>implementations.|

**Boundary rule (enforced by test,** **<mark>`windows/test/bridge/boundary_test.dart` ,</mark> owned by Yashas):** no file under <mark>`windows/lib/`</mark> other than <mark>`bridge/rust_bridge.dart`</mark> , <mark>`bridge/rust_conduit_api.dart`</mark> and <mark>`lib/src/rust/**`</mark> may import <mark>`lib/src/rust/**` ,</mark> <mark>`package:rust_lib_conduit_windows/**` ,</mark> or <mark>`dart:ffi` .</mark> Files inherited from <mark>`origin/windows`</mark> that still import generated code while their screens are being migrated are listed in 

Page **35** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

<mark>`windows/test/bridge/boundary_allowlist.txt`</mark> ; the test fails on any violation not on the list **and** on any stale list entry. The list may only shrink, must be empty by `B9` (M6), and may never contain files under <mark>`lib/ui/**` ,</mark> <mark>`lib/design/**`</mark> or <mark>`lib/bridge/fake_*.dart`</mark> . The test runs in <mark>`flutter test`</mark> and therefore in CI. 

#### **9.3 Conventions** 

- **Naming:** Dart lowerCamelCase methods, UpperCamelCase types, enums with lowerCamelCase values. IDs are <mark>`String`</mark> (opaque). Remote phone paths are POSIX-style strings beginning with <mark>`/sdcard`</mark> (the shared core owns the jail). 

- **Async:** all operations return <mark>`Future<T>` ;</mark> long-lived state is a broadcast <mark>`Stream<T>` ;</mark> every live domain also has a snapshot getter ( <mark>`Future<T> xxxSnapshot()`</mark> or <mark>`get xxx` )</mark> for late subscribers. Subscribe to the stream, then call the snapshot, then reconcile by timestamp/sequence — document the order per domain. 

- **Errors:** every fallible call throws <mark>`ConduitFailure { FailureCode code; String message; String? detail; }` .</mark> <mark>`message`</mark> is short, safe user-facing English (the UI may replace it by localized copy per <mark>`code`</mark> ); <mark>`detail`</mark> is sanitized technical context without secrets/content (e.g. "adb exit 1"). <mark>`FailureCode`</mark> values: <mark>`notPaired` ,</mark> <mark>`phoneOffline` ,</mark> <mark>`phoneBusy` ,</mark> <mark>`pairingFailed`</mark> , <mark>`pairingTimeout` ,</mark> <mark>`adbNotFound`</mark> , <mark>`adbUnauthorized` ,</mark> <mark>`permissionDenied` ,</mark> <mark>`notFound`</mark> , <mark>`invalidArgument` ,</mark> <mark>`conflict` ,</mark> <mark>`timeout` ,</mark> <mark>`cancelled`</mark> , <mark>`unsupported`</mark> , <mark>`hostUnavailable` ,</mark> <mark>`notSupported`</mark> , <mark>`internal` .</mark> No raw panics/strings cross the bridge. 

- **No content in errors/logs:** error detail never contains notification text, clipboard data, file contents, pairing secrets or full user paths (use basenames where a filename is needed for the user). 

- **Privacy defaults:** methods that return content (notification body, clipboard, file bytes) return it only to the UI process; the contract has no logging hooks and <mark>`RustConduitApi`</mark> must not <mark>`print` /</mark> <mark>`log`</mark> such data. 

- **Timestamps:** <mark>`DateTime`</mark> in UTC for wall-clock values from the phone; <mark>`Duration`</mark> for monotonic/timeouts. 

- **Binary:** <mark>`Uint8List`</mark> (images, icons, thumbnails, QR PNG if not rendered in Dart). 

- **Capabilities over exceptions:** check <mark>`HostCapabilities`</mark> before offering a gated feature; if a call is made anyway and unsupported, throw <mark>`ConduitFailure(code: notSupported)` .</mark> 

- **Sequencing:** models that participate in order-sensitive streams carry <mark>`int sequence`</mark> (monotonic per stream, assigned by the implementation). Fakes and Rust both honour it. 

- **Coalescing:** telemetry, transfer progress and session snapshots are coalesced to at most 10 Hz in the bridge; notifications, call state and pairing state are never dropped. 

#### **9.4 Lifecycle** 

```
const int conduitApiVersion = 1;
abstract interface class ConduitApi {
  /// Creates/initialises the platform (single-instance check, prefs, creds, native hosts).
  /// For FakeConduitApi this is a no-op. Called once before any other member.
  Future<HostCapabilities> initialize();
  /// Clean shutdown: stops native hosts, unsubscribes, releases resources. Idempotent.
  Future<void> dispose();
```

```
  /// App, build and platform version info (no secrets).
  Future<AppInfo> appInfo();
}
```

<mark>`initialize()`</mark> on <mark>`RustConduitApi`</mark> must be fast (< 250 ms typical) and must not connect the tunnel. The UI shows cached state from <mark>`AppSettings`</mark> /prefs first, then live streams. 

Page **36** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

#### **9.5 Shared value models (** **`models.dart` )** 

Fields marked `?` are nullable; all others are required. "secret" fields never appear in logs. This table is normative for names and meaning; exact constructor style is the author's choice. 

|**Model**|**Key fields**|**Notes**|
|---|---|---|
|`HostCapabilities`|`platform`, `windowsMajor`,`windowsBuild`,`isWindows11`,<br>`windowsHelloAvailable`, `cloudFilesAvailable`,<br>`virtualCameraSupported`, `mediaFoundationAvailable`,<br>`nativeMirrorAvailable`, `bleAvailable`,`bleAdapterName?`,<br>`systemToastAvailable`, `msixPackaged`,`supportLevel` (`primary`,<br>`bestEffort`)|Drives honest UI; fake sets per<br>scenario|
|`AppInfo`|`appVersion`, `buildNumber`,`conduitApiVersion`,`coreVersion?`,<br>`scrcpyVersion?`|No paths unless requested in<br>diagnostics|
|`FailureCode` /<br>`ConduitFailure`|as §9.3|`ConduitFailure.toString()`must<br>not dump content|
|`PhoneId`|type alias`String`|Opaque; never a secret|
|`PairedPhone`|`id`, `label`, `model?`,`androidVersion?`,`lastSeen?`,`isActive`,<br>`wirelessEnabled?`|Label renameable|
|`PhoneRoster`|`phones`,`activePhoneId?`, `sequence`|Stream `phones`emits on any change|
|`TransportMode`|enum: `auto`, `usbOnly`,`wifiOnly`|Matches core|
|`ConnectionRoute`|enum: `disconnected`, `searching`,`usb`,`wifiDirect`,`wifiLan`,<br>`wifiUpstream`, `wifiBle`, `error`|Map from core route; never guess|
|`SessionSnapshot`|`sequence`, `epoch`,`phoneId?`,`route`,`phase` (`idle`,`connecting`,<br>`connected`, `backoff`,`hold`), `since`,`lastError?` (`FailureCode?`),<br>`usbPresent`, `wirelessMode`,`lanLocalAddress?`|Core<br>`SessionSnapshot`/`session_epoch`<br>mapped 1:1|
|`UsbPresence`|`attached`, `serial?` (only for paired phone),`companionPresent`,<br>`changedAt`|**No serial display**; usable for UI hints<br>only|
|`LanEndpoint`|`host`,`port`, `source` (`mdns`,`sysLan`,`gateway`, `ble`,`manual`)|Passed to core`set_lan_endpoints`|
|`NetworkAdapter`|`index`,`name`, `description`,`isWired`,`isUp`,`addresses` (no public<br>IPs? include LAN addresses), `gateway?`|For cable picker and diagnostics|
|`PairingMethod`|enum: `code`,`qr`, `usbZeroClick`||
|`PairingStage`|enum: `starting`, `awaitingPhone`,`awaitingCode`,`confirmSas`,<br>`paired`,`failed`, `cancelled`,`expired`||
|`PairingSession`|`id`, `method`, `stage`,`sas?` (6 digits, shown in UI, transient),`code?`<br>(user-entered, not persisted),`qrPayload?`,`qrPng?` (`Uint8List?`),<br>`expiresAt?`, `phoneLabel?`,`failure?`|No secret persisted in models|
|`UsbPairOffer`|`offerId`, `deviceLabel?`,`sas`,`expiresAt`|Only for valid paired-phone-rule<br>devices|
|`BleStatus`|`available`, `finding`,`adapterName?`,`lastResult?`||
|`AlertKind`|enum: `message`, `call`,`system`,`silent`,`unknown`||
|`AlertItem`|`id`(key),`phoneId`, `packageName?`,`appLabel?`,`title?`,`body?`,`when`,<br>`isOngoing`, `isSilent`,`isSensitive`,`isStale`,`otp?`(transient, UI-<br>only),`category?`|Content lives only in memory;**never**<br>**logged**; omitted for hidden/sensitive<br>apps per settings|
|`AlertSnapshot`|`items`,`quietCount`, `sequence`,`listenerHealthy`|`listenerHealthy`= Android<br>notification listener bound; drives<br>honest warning|
|`CallState`|`phase`(`idle`, `ringing`,`active`?— phone only reports ringing),<br>`since`,`sequence`|No caller identity by design|
|`ClipboardStatus`|`enabled`, `lastDirection?` (`toPhone`,`fromPhone`), `lastKind?`<br>(`text`,`image`), `lastAt?`,`pausedReason?`|Metadata only, never the content|

Page **37** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**Model**|**Key fields**|**Notes**|
|---|---|---|
|`Telemetry`|`batteryPercent?`, `charging?`,`network?`,`signal?`,<br>`wifiSsidKnown?`(bool only),`storageFreeBytes?`,<br>`storageTotalBytes?`, `updatedAt`,`sequence`|Coalesced|
|`MediaMetadata`|`title?`,`artist?`, `album?`, `artwork?`(`Uint8List?`), `duration?`,<br>`position?`, `isPlaying?`,`canSeek?`,`canNext?`,`canPrev?`|Only what the phone shares|
|`NowPlaying`|`metadata?`, `updatedAt`,`sequence`|`metadata == null`means nothing<br>playing|
|`PlayerAction`|enum: `play`, `pause`,`next`,`previous`, `seek`|`seek` takes optional`position`|
|`VfsEntry`|`path`,`name`, `isDirectory`, `size?`,`modified?`,`mime?`,`isMedia?`,<br>`hasThumbnail?`, `childCount?`|Names are user data: never logged|
|`VfsRoot`|`id`, `label`, `path`,`kind` (`internal`,`sdcard`, `media`,`downloads`,`dcim`)||
|`VfsStat`|`path`,`isDirectory`, `size?`,`modified?`,`mime?`||
|`TransferDirection`|enum: `download`, `upload`||
|`TransferState`|enum: `queued`, `running`,`paused`,`done`,`failed`,`cancelled`||
|`TransferInfo`|`id`, `direction`, `remotePath?`(basename shown),`localName?`,<br>`bytesTotal?`, `bytesDone`,`state`,`error?` (`FailureCode?`),<br>`startedAt`, `finishedAt?`,`sequence`|History in memory + non-secret prefs<br>if persisted (basenames only)|
|`AppEntry`|`packageName`, `label`,`versionName?`,`isSystem?`,`isRunning?`,<br>`hasIcon`||
|`AppDetails`|`packageName`, `label`,`versionName?`,`versionCode?`,`installer?`,<br>`firstInstall?`, `lastUpdate?`,`storageBytes?`,<br>`permissionsSummary?`||
|`AppOperation`|`id`, `packageName?`, `kind`(`install`,`uninstall`,`stop`, `launch`),<br>`state`(`running`, `done`,`failed`), `failure?`||
|`HandoffKind`|enum: `url`, `file`,`text`,`share`||
|`HandoffRequest`|`id`, `phoneId`, `kind`,`title?`,`url?`,`localPath?`,`mime?`, `receivedAt`|File paths only valid within the<br>session cache|
|`IncomingShare`|`id`, `kind` (`text`,`url`,`image`,`file`),`preview?` (text preview in<br>memory only),`mime?`,`size?`,`receivedAt`|Confirm before saving|
|`MirrorOptions`|`maxSize?`, `bitrate?`,`maxFps?`, `rotation?` (`natural`,`rot90`,<br>`rot180`,`rot270`), `screenOff?`,`stayAwake?`,`showTouches?`,`engine`<br>(`scrcpy`,`native`)|Engine only offered when capability<br>true|
|`MirrorRequest`|`phoneId`, `mode` (`mirror`,`camera`?),`options`,`record`(`bool`),<br>`cameraFacing?`, `cameraId?`|Validate camera IDs against available|
|`MirrorPhase`|enum: `idle`, `starting`,`running`,`stopping`,`error`||
|`MirrorState`|`sessionId?`, `kind` (`mirror`,`camera`,`pcMode`, `appWindow`),`phase`,<br>`since`,`recording`, `recordElapsed?`,`lastError?`,`windowTitle?`<br>(for user display),`options?`|One stream per kind (`mirror`,<br>`camera`)or a unified stream<br>`streams`?—**decision: separate**<br>**`mirror` and****`camera` state streams**|
|`ScrcpyStatus`|`available`, `version?`,`pathValid` (bool; no full path in UI),<br>`bundledHashOk`||
|`WirelessScrcpyStatus`|`state`(`unavailable`, `probing`,`needsCable`, `ready`,`failed`),<br>`detailCode?`, `ssid?` (bool only)|Explains what is missing|
|`PcModeRequest`|`phoneId`, `monitorIndex?`,`matchMonitorResolution`,<br>`customWidth?`, `customHeight?`,`dpi?`,`keepAwake`,<br>`taskbarPosition?`||
|`PcModeState`|`active`,`sessionId?`, `virtualDisplayId?`,`monitorIndex?`,`phase`,<br>`lastError?`, `windowCount`||

Page **38** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**Model**|**Key fields**|**Notes**|
|---|---|---|
|`AppWindowInfo`|`windowId`, `packageName`,`title`,`displayId?`,`bounds?`(`Rect`-like<br>`x,y,w,h`), `isFocused`||
|`DeviceLevels`|`mediaVolume` (`0..100?`), `mediaVolumeMax?`,`brightness` (`0..100?`),<br>`levelsAvailable`, `volumeAvailable`,`brightnessAvailable`|Honest availability|
|`RemotePcRequest`|`ipPhone?`(always the connected one),`monitorIndex?`,`maxFps?`,<br>`maxBitrate?`, `audio`(`off` default),`requireConsent` (true)||
|`RemotePcState`|`active`,`phase`, `consentedAt?`, `monitorCount`,`selectedMonitor?`,<br>`lastError?`, `capturingInput`||
|`TouchPhaseKind`|enum: `down`, `move`, `up`, `cancel`||
|`TouchInput`|`surfaceId`, `phase`, `x`(0..1),`y`(0..1),`pointerId?`,`pressure?`|Coordinates normalized|
|`ScrollInput`|`surfaceId`,`x`,`y`,`dx`,`dy`||
|`KeyInput`|`surfaceId`, `keyCode`,`modifiers`,`action` (`down`, `up`)||
|`SurfaceFrame`|`surfaceId`, `phoneId`,`size`,`pixelFormat`,`frame` (`Uint8List`),<br>`sequence`, `timestamp`|Present only while a surface is active;<br>never stored|
|`SurfaceInfo`|`surfaceId`, `kind`,`phoneId`,`width?`,`height?`,`active`||
|`AlertPresentation`|`overlayId`, `kind`(`alert`,`call`), `variant` (`toast`,`banner`,<br>`callPanel`),`appLabel?`, `title?`,`body?`, `otp?`,`actions` (list of<br>`OverlayActionSpec`), `timeout`,`key`|Content is transient; overlay host<br>never persists it|
|`OverlayActionSpec`|`id`, `label`, `kind` (`primary`,`secondary`, `dismiss`)||
|`OverlayAction`|`overlayId`, `actionId`,`timestamp`|Emitted by host when user clicks; UI<br>maps to<br>dismiss/answer/decline/copy OTP|
|`OverlaySpec`|`overlayId`, `kind`,`variant`,`title?`,`body?`,`appLabel?`,`actions`,<br>`autoDismissAfter?`, `position`(`topRight`,`bottomRight`,<br>`topCenter`),`tokenSet?`(theme token reference)|Host renders natively from tokens;<br>Flutter fake records it|
|`ShellEvent`|sealed union:`HotkeyEvent(actionId)`,<br>`TrayCommandEvent(commandId)`, `JumpListEvent(taskId)`,<br>`SecondInstanceEvent(args)`, `DeepLinkEvent(uri)`,<br>`TrayClickedEvent(button)`|Stream `shellEvents`|
|`HotkeyBinding`|`actionId`, `chord` (normalized`"Ctrl+Alt+M"`),`enabled`||
|`ShellConfig`|`hotkeys`, `trayMenu` (ids + labels), `startMinimized`,`startOnLogin`,<br>`closeToTray`, `jumpListTasks`,`overlayIconState`(`none`,<br>`connected`, `searching`,`problem`),`systrayTooltip`?|Sent via`configureShell`|
|`PowerState`|`suspended`, `onBattery`,`batteryPercent?`,`keepAwakeHeld`,<br>`changedAt`||
|`FocusState`|`mode` (`normal`, `quietHours`,`presentation`,`fullScreenApp`,<br>`locked`,`unknown`)|Maps<br>`SHQueryUserNotificationState`|
|`FileDialogRequest`|`title?`,`extensions?`, `initialDirectory?`, `suggestedName?`,<br>`multiSelect?`|Returns`List<String>`for open,<br>`String?`for save/folder|

Page **39** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**Model**|**Key fields**|**Notes**|
|---|---|---|
|`AppSettings`|`schemaVersion`, `activePhoneId?`, `connection`(`transportMode`,<br>`useNetworkCable`, `cableInterfaceIndex?`,<br>`wirelessScrcpyEnabled?`, `hideSensitiveApps`,<br>`notificationRules`), `alerts`(`overlayEnabled`,<br>`overlayPosition`, `overlayTimeout`,`focusModeBehavior`,<br>`callOverlayEnabled`, `genericSystemToast`,`otpActions`),<br>`clipboard`(`syncEnabled`), `files` (`incomingFolder`,<br>`confirmDelete`), `mirror` (`options` defaults,`keepAwake`,`engine`),<br>`shell`(`startMinimized`, `startOnLogin`,`closeToTray`,`hotkeys`),<br>`appearance`(`look` is `pixel` or`liquidGlass`, `themeId?`,<br>`reduceMotion`, `compact`), `advanced` (`vaultLockEnabled`,<br>`bleProximityLock`, `proximityGraceSeconds`)|Persisted non-secret by<br>`conduit_host`; every field has a<br>default|
|`SettingsPatch`|same shape as`AppSettings` with nullable fields meaning<br>"unchanged"|`updateSettings`returns full new<br>`AppSettings`|
|`DiagnosticCheck`|`id`, `label`, `status` (`ok`, `warn`,`fail`,`skipped`),`safeDetail?`,<br>`fixHint?`|No serials/content/paths with<br>usernames where avoidable|
|`DiagnosticsReport`|`generatedAt`, `checks`,`appInfo`,`capabilities`||
|`Problem`|`id`, `severity` (`info`,`warn`,`error`),`message`,`since`,`count`|From core`problems` surface|
|`VaultStatus`|`helloAvailable`, `lockEnabled`,`locked`, `lastVerifiedAt?`||
|`ProximityLockState`|`enabled`, `available`,`engaged`, `lastRssi?` (no location),<br>`pausedReason?`||
|`GenericToastKind`|enum: `phoneAlert`, `call`,`transferDone`|**Only enum allowed in system toast**<br>**builder; no free strings**|
|`JsonValue`|alias for JSON-safe maps/lists/primitives|Diagnostics/status`--json` bridge|

#### **9.6 Contract surface by domain (normative member list)** 

Signatures below are the agreed names and shapes for **v1** . They live in <mark>`conduit_api.dart` ;</mark> all types live in <mark>`models.dart` .</mark> Where a signature mentions a type not in the §9.5 table, it is listed under "Model addenda" below. Parameter names are guidance; positional vs named with the shown braces is normative. 

**D1 — Lifecycle & capabilities** — <mark>`initialize()` ,</mark> <mark>`dispose()`</mark> , <mark>`appInfo()` ,</mark> <mark>`capabilities()`</mark> (also returned by <mark>`initialize()` ,</mark> so the UI can call <mark>`api.capabilities()`</mark> any time after). 

##### **D2 — Session & transport** 

```
Future<SessionSnapshot> sessionSnapshot();
Stream<SessionSnapshot> get session;
Stream<UsbPresence> get usbPresence;
Future<void> connect();
Future<void> disconnect();
Future<void> probeNow();
Future<void> setRouteHold(bool hold);
Future<void> setTransportMode(TransportMode mode);
Future<void> setLanEndpoints(List<LanEndpoint> endpoints);
Future<void> setCableInterface(int? interfaceIndex);
Future<void> redialWhenIdle();
Future<String?> lanLocalAddress();
Future<Duration?> ping();
Future<void> setHideSensitiveApps(bool hide);
Future<List<NetworkAdapter>> networkAdapters();
Stream<List<LanEndpoint>> get lanEndpoints; // discovered, newest list wins
```

##### **D3 — Phones, pairing & BLE** 

```
Future<PhoneRoster> phoneRoster();
```

Page **40** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

```
Stream<PhoneRoster> get phones;
Future<void> setActivePhone(String phoneId);
Future<void> renamePhone(String phoneId, String label);
Future<void> forgetPhone(String phoneId);
Stream<PairingSession> get pairing;
Future<PairingSession> startCodePairing();
Future<PairingSession> submitPairingCode(String sessionId, String code);
Future<PairingSession> startQrPairing();
Future<void> cancelPairing(String sessionId);
Stream<UsbPairOffer> get usbPairOffers;
Future<void> acceptUsbPair(String offerId);
Future<void> declineUsbPair(String offerId);
Future<BleStatus> bleStatus();
Stream<BleStatus> get ble;
Future<void> startBleFind();
Future<void> stopBleFind();
```

##### **D4 — Alerts & calls** 

```
Future<AlertSnapshot> alertSnapshot();
Stream<AlertSnapshot> get alerts;
Future<void> dismissAlert(String id);
Future<void> dismissAllAlerts();
Future<void> sendTestAlert();
Future<CallState> callSnapshot();
Stream<CallState> get call;
Future<void> answerCall();
Future<void> declineCall();
```

##### **D5 — Overlay host** (native overlay alerts / call panel; fake records presentations) 

```
Future<void> showOverlay(OverlaySpec spec);
Future<void> updateOverlay(OverlaySpec spec);
Future<void> dismissOverlay(String overlayId);
Future<void> dismissAllOverlays();
Stream<OverlayAction> get overlayActions;
```

##### **D6 — Clipboard & Send-to-phone text** 

```
Future<ClipboardStatus> clipboardStatus();
Stream<ClipboardStatus> get clipboard;
Future<void> setClipboardSync(bool enabled);
Future<void> copyClipboardToPhone();
Future<void> sendTextToPhone(String text);
```

##### **D7 — Telemetry & media** 

```
Future<Telemetry> telemetrySnapshot();
Stream<Telemetry> get telemetry;
Future<NowPlaying> nowPlayingSnapshot();
Stream<NowPlaying> get nowPlaying;
Future<void> playerAction(PlayerAction action, {Duration? position});
```

##### **D8 — Files & transfers** 

```
Future<List<VfsRoot>> vfsRoots();
Future<List<VfsEntry>> listDirectory(String path);
Future<List<VfsEntry>> searchFiles(String query, {String? underPath, int? limit});
Future<VfsStat> statFile(String path);
Future<Uint8List?> thumbnail(String path, {int maxEdge = 256});
Future<String> enqueueDownload(String remotePath, String localPath);
Future<String> enqueueUpload(String localPath, String remotePath);
Future<List<TransferInfo>> transferHistory();
```

Page **41** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

```
Stream<List<TransferInfo>> get transfers;
Future<void> cancelTransfer(String transferId);
Future<void> clearTransferHistory();
Future<void> createDirectory(String path);
Future<void> renamePath(String from, String to);
Future<void> deletePath(String path, {bool recursive = false});
```

##### **D9 — Apps** 

```
Future<List<AppEntry>> listApps({bool refresh = false});
Stream<List<AppEntry>> get apps;
Future<Uint8List?> appIcon(String packageName);
Future<AppDetails> appInfo(String packageName);
Future<void> launchApp(String packageName);
Future<void> stopApp(String packageName);
Future<void> uninstallApp(String packageName);
Future<void> installApk(String localPath);
Stream<AppOperation> get appOperations;
```

##### **D10 — Handoff & share** 

```
Stream<HandoffRequest> get incomingHandoff;
Future<void> respondToHandoff(String id, HandoffDecision decision);
Stream<IncomingShare> get incomingShares;
Future<void> respondToShare(String id, ShareDecision decision);
Future<void> sendUriToPhone(Uri uri);
```

##### **D11 — Mirror, camera, scrcpy & wireless** 

```
Future<ScrcpyStatus> scrcpyStatus();
Future<MirrorState> mirrorSnapshot();
Stream<MirrorState> get mirror;
Future<MirrorState> startMirror(MirrorRequest request);
Future<void> stopMirror();
Future<MirrorState> cameraSnapshot();
Stream<MirrorState> get camera;
Future<MirrorState> startCamera(MirrorRequest request);
Future<void> stopCamera();
Future<List<CameraOption>> cameraOptions(String phoneId);
```

```
Future<String?> stopRecording(String sessionId); // finalises the recording started with MirrorRequest.record
Future<AdbBridgeInfo> adbBridgeInfo();
Future<void> setAdbBridgeEnabled(bool enabled);
Stream<WirelessScrcpyStatus> get wirelessScrcpy;
Future<void> armWirelessAdb();
```

Recording is requested when the session starts ( <mark>`MirrorRequest.record == true` )</mark> because scrcpy records from launch. <mark>`stopRecording(sessionId)`</mark> finalises the file gracefully (scrcpy is closed via <mark>`WM_CLOSE`</mark> so the MP4 is playable) and for camera recording ends the session; it returns the saved local path, or <mark>`null`</mark> when there was nothing to finalise. 

**D12 — PC Mode, app windows, levels, Remote PC** 

```
Future<PcModeState> pcModeSnapshot();
Stream<PcModeState> get pcMode;
Future<PcModeState> startPcMode(PcModeRequest request);
Future<void> stopPcMode();
Stream<List<AppWindowInfo>> get appWindows;
Future<void> openAppWindow(String packageName);
Future<void> closeAppWindow(String windowId);
Future<void> focusAppWindow(String windowId);
```

Page **42** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

```
Future<DeviceLevels> deviceLevelsSnapshot();
Stream<DeviceLevels> get deviceLevels;
Future<void> setMediaVolume(int level);
Future<void> setBrightness(int level);
Future<RemotePcState> remotePcSnapshot();
Stream<RemotePcState> get remotePc;
Future<void> startRemotePc(RemotePcRequest request);
Future<void> stopRemotePc();
```

**D13 — Surfaces & live input** (used by surface-based views and, where applicable, mirror overlays) 

```
Future<List<SurfaceInfo>> listSurfaces();
Stream<List<SurfaceInfo>> get surfaces;
Stream<SurfaceFrame> get surfaceFrames;
Future<void> sendTouch(TouchInput input);
Future<void> sendScroll(ScrollInput input);
Future<void> sendKey(KeyInput input);
Future<void> sendText(String surfaceId, String text);
Future<void> sendEdit(EditInput input);
```

**D14 — Host shell, dialogs, power, focus, settings, diagnostics** 

```
Future<HostCapabilities> capabilities();
Stream<ShellEvent> get shellEvents;
Future<void> configureShell(ShellConfig config);
Future<ShellInfo> shellInfo();
Future<String?> pickFile(FileDialogRequest request);
Future<List<String>> pickFiles(FileDialogRequest request);
Future<String?> pickFolder(FileDialogRequest request);
Future<String?> pickSaveFile(FileDialogRequest request);
Future<PowerState> powerSnapshot();
Stream<PowerState> get power;
Future<FocusState> focusSnapshot();
Stream<FocusState> get focus;
Future<AppSettings> getSettings();
Stream<AppSettings> get settingsStream;
Future<AppSettings> updateSettings(SettingsPatch patch);
Future<void> resetSettings();
```

```
Stream<Problem> get problems;
Future<DiagnosticsReport> runDiagnostics();
Future<String> diagnosticsText();
Future<void> openExternalUri(Uri uri); // only from an explicit user action; opens the default browser
```

**D15 — Windows-exclusive (P3) reserved additions** — names reserved so the contract shape is known in advance; each is **activated** by an `X1` add-only entry when its feature starts. Not implemented at M1: Fake returns <mark>`notSupported` /</mark> capability false until then; Rust throws <mark>`notSupported`</mark> until implemented. 

```
// W-P3-04 Hello vault
Future<VaultStatus> vaultStatus();
Future<bool> verifyHello(String reason);
Future<void> setVaultLockEnabled(bool enabled);
// W-P3-18 BLE proximity lock
Future<ProximityLockState> proximityLockState();
Future<void> setProximityLockEnabled(bool enabled);
// W-P3-01/02/10 Shell integration (Send to phone, Share target, jump lists)
Future<ShellIntegrationStatus> shellIntegrationStatus();
Future<void> setShellIntegrationEnabled(ShellIntegrationKind kind, bool enabled);
Stream<IncomingShellFiles> get incomingShellFiles;
Future<void> respondToIncomingShellFiles(String id, bool accept);
// W-P3-03 Cloud Files phone drive
Future<CloudFilesStatus> cloudFilesStatus();
Future<void> setCloudFilesMountEnabled(bool enabled);
// W-P3-06 Virtual webcam
```

Page **43** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

```
Future<void> setVirtualCameraActive(bool active);
// W-P3-14 Generic system toasts — enum only, never content
Future<void> requestGenericSystemToast(GenericToastKind kind);
```

**Model addenda referenced above (also in** **<mark>`models.dart` )</mark> :** <mark>`HandoffDecision { accept, dismiss }` ,</mark> <mark>`ShareDecision { accept, dismiss }` ,</mark> <mark>`EditAction { selectAll, cut, copy, paste, undo, redo }`</mark> , <mark>`EditInput { surfaceId, action }` ,</mark> <mark>`CameraOption { id, facing, label }` ,</mark> <mark>`ShellInfo { trayAvailable, registeredChords, failedHotkeys, startupEnabled, singleInstance, overlayHostAvailable }` ,</mark> <mark>`ShellIntegrationKind { sendToPhone, shareTarget, jumpList, overlayIcon }` ,</mark> <mark>`ShellIntegrationStatus { kind, enabled, available, detail? }` ,</mark> <mark>`IncomingShellFiles { id, paths, receivedAt }` ,</mark> <mark>`CloudFilesStatus { available, mounted, phoneId?, detail? }` ,</mark> <mark>`AdbBridgeInfo { supported, running, localPort? }` .</mark> 

Any further P3 member (for example W-P3-11 screen capture/recording or W-P3-07 controller state) is added through `X1` when its prompt starts; the prompt proposes exact names and models. 

#### **9.7 Versioning, add-only rule and changelog** 

- **v1 is frozen at M1.** <mark>`BRIDGE-CONTRACT.md`</mark> and the two Dart files are the normative artifacts; this plan §9 is the baseline from which they are created. 

- **Allowed without a breaking change (add-only):** a new method on <mark>`ConduitApi`</mark> ; a new stream/snapshot for a domain; a new optional named parameter with a default; a new field on a model with a default or nullable type; a new enum value where consumers must tolerate unknown values (every <mark>`switch`</mark> on contract enums has a default branch or the compiler warns — new enum values are announced in the changelog); a new model; a new <mark>`FailureCode`</mark> value (UI shows its fallback copy for unknown codes). 

- **Breaking (requires v2 + both developers' agreement + migration):** renaming/removing a member; changing a type, nullability, unit, coordinate system or meaning; changing a default; making an optional parameter required. No breaking change is planned for the 1.0 series. 

- **Process (** **`X1` ):** the requester edits <mark>`conduit_api.dart` /</mark> <mark>`models.dart`</mark> + <mark>`BRIDGE-CONTRACT.md`</mark> §changelog in one PR titled <mark>`contract: <what>`</mark> ; the other developer has 24 h to object; both update their implementation in their own track. <mark>`conduitApiVersion`</mark> stays `1` for add-only changes; the changelog records them. 

- **Unknown values:** <mark>`FakeConduitApi`</mark> and <mark>`RustConduitApi`</mark> must never emit a raw value outside the documented enum; UI treats unknown/future enum values as the neutral fallback. 

**Changelog (** **<mark>`windows/docs/BRIDGE-CONTRACT.md`</mark> ):** 

|**Date**|**Version**|**Change**|**Author**|**Reason**|**Rust done**|**Fake done**|
|---|---|---|---|---|---|---|
|2026-12-28|v1.0|Initial contract frozen from<br>Master Plan §9|Manoj + Yashas|M1|skeleton|skeleton|

#### **9.8 Fake scenarios (minimum set, owned by Yashas)** 

<mark>`FakeConduitApi`</mark> must support at least these named scenarios (selectable via constructor and <mark>`--dartdefine=CONDUIT_FAKE=<name>` )</mark> , each producing deterministic streams and a controllable clock ( <mark>`advance(Duration)`</mark> in tests; real timers in demo mode): 

|**Scenario**|**What it demonstrates**|
|---|---|
|`disconnected`|No paired phones, empty states, onboarding affordance|
|`pairedOffline`|Paired phone, tunnel down, honest retry UI|
|`connectedUsb`|Healthy USB session, telemetry, alerts, files|
|`connectedWifi`|Wi-Fi route, LAN details, wireless scrcpy ready|

Page **44** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**Scenario**|**What it demonstrates**|
|---|---|
|`pairingCode` / `pairingQr` / `zeroClickOffer`|Each pairing flow and its failure/timeout branches|
|`multiPhone`|Roster with 3 phones, switching, one removed mid-session|
|`ringingCall`|Call overlay spec + answer/decline round-trip|
|`alertsBurst` / `alertsQuietHours` /<br>`focusAssistQueue`|Alert list, live→stale, queueing, sensitive hiding, OTP affordance|
|`clipboardActive`|Clipboard metadata events, enabled/disabled, concealed skip|
|`filesSmall` / `filesEmpty` /<br>`filesPermissionDenied`|VFS browsing, transfers with progress/cancel/failure|
|`transfersRunning`|Multiple uploads/downloads, success and failure|
|`mirrorRunning` / `cameraRunning`/<br>`wirelessNeedsCable`|Mirror/camera UI states, recording timeline, wireless status|
|`pcModeRunning` / `remotePcConsent`|PC Mode host state, Remote PC consent + active indicator|
|`demo`|Friendly populated state used by`scripts/run-windows.ps1 -Fake`for demos|
|`windows10Fallbacks`|Capabilities false for Win11-only features; honest disabled copy|
|`errorScan`|Each `FailureCode` surfaced through a representative action|

Each scenario also sets <mark>`HostCapabilities`</mark> consistently. Fakes simulate failures on demand (e.g. <mark>`fake.failNext('sendTextToPhone', FailureCode.phoneOffline)` )</mark> for tests. 

#### **9.9 Contract authoring & review checklist** 

##### **Author (B0):** 

- ☐ <mark>`conduit_api.dart`</mark> and <mark>`models.dart`</mark> contain every type and member in §9.4–§9.6 with matching names. 

- ☐ No Flutter imports in either file; <mark>`flutter analyze`</mark> clean. 

- ☐ <mark>`FakeConduitApi`</mark> implements every member (no <mark>`noSuchMethod`</mark> trickery); at least the <mark>`demo` ,</mark> <mark>`disconnected` ,</mark> <mark>`connectedUsb`</mark> and <mark>`errorScan`</mark> scenarios run end to end. 

- ☐ <mark>`windows/docs/BRIDGE-CONTRACT.md`</mark> mirrors §9 and has the changelog row. 

- ☐ <mark>`windows/test/bridge/boundary_test.dart`</mark> passes. 

- ☐ <mark>`conduit_api_factory.dart`</mark> picks Fake vs Rust via <mark>`CONDUIT_FAKE`</mark> without importing generated code from UI files. 

##### **Reviewer (A0 / A3):** 

- ☐ Every member is implementable with <mark>`conduit-ffi`</mark> + <mark>`conduit_host`</mark> without inventing protocol behaviour (flag anything that needs a core change before v1 freezes). 

- ☐ No model exposes a Rust/FRB generated type. 

- ☐ Privacy: no method requires returning content that should not cross, and no <mark>`toString()`</mark> on a model dumps content or secrets. 

- ☐ Add-only rule and changelog respected. 

Page **45** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2**
