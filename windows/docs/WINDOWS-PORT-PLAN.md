<!-- Converted from Conduit-Windows-Port-Master-Plan.pdf (2026-12-31). Text is unchanged; only the format is Markdown. -->

> **Windows port deviations from this document (agreed 2026-12-31, Yashas + Manoj):**
> 1. **Base branch:** `opt/audit-sweep` (4314d83), not `main @ 0d87306`. It is 20 commits ahead of main
>    (call recording, running-call control, broken-screen phones, ...). Add those to the §3.3 gap list in A0.
> 2. **Source of the old port:** the `origin/windows` branch was deleted; `windows/` was imported from commit
>    `43998236a0304752822f00007589c9d79dc04c3a` (its former tip).
> 3. **Branches:** `win/bootstrap` / `win/platform` / `win/ui` are replaced by `windows` (shared integration
>    branch on the fork `yashasl/Conduit`, source of the single PR to `PavanGowda1906/Conduit`),
>    `windows-platform` (Manoj, Track A) and `windows-ui` (Yashas, Track B), which merge into `windows`.
> 4. **Security:** `windows/docs/SECURITY-WINDOWS.md` adds Windows-specific hardening rules on top of §4.4.
>    Where they are stricter, they win.

**C O N D U I T V 2  ·  W I N D O W S P O R T** 

# Conduit for Windows 

Master Plan, Feature Backlog & Work Division 

|**DOCUMENT**|Doc 1 of 2 — Master Plan, feature backlog, architecture, work division and Bridge Contract|
|---|---|
|**COMPANION**|`Conduit-Windows-Master-Prompts.md`(Doc 2 — copy-paste prompts per milestone and owner)|
|**VERSION**|1.0 — 2026-12-28|
|**OWNERS**|**Manoj**— Track A: Windows Platform & Rust ·**Yashas**— Track B: Flutter App & UX|
|**R EPOSITORY**|Conduit v2,`main` @`0d87306` ("One Conduit: the Mac and the Linux app together")|
|**EXISTING PORT**|Unmerged branch`origin/windows` (Flutter Windows app in`windows/`)|
|**TARGET**|Windows 11 (primary) and Windows 10 22H2 (best-effort, ESU), x64 — the third host next to`macos/`<br>and`linux/`|
|**STATUS**|Approved for execution|

Conduit v2 · Windows Port — Doc 1 of 2 

**Version 1.0 — 2026-12-28** 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

## Contents 

|**0. How to use these documents ......................................................................................................................... 4**|
|---|
|**1. Executive summary ........................................................................................................................................ 5**|
|1.1 What already exists .............................................................................................................................................................. 5|
|1.2 What we will do (Option A) .................................................................................................................................................. 5|
|1.3 Plan at a glance ..................................................................................................................................................................... 6|
|**2. Decision record: revive the existing Flutter port .............................................................................................. 7**|
|ADR-001 — Reuse the Flutter Windows app from`origin/windows`on`main`....................................................................... 7|
|**3. Repository state and gap analysis ................................................................................................................... 8**|
|3.1 The two baselines ................................................................................................................................................................. 8|
|3.2 What the existing Windows port already contains .............................................................................................................. 8|
|3.3 What`main`added after the Windows branch (the real gap) ............................................................................................... 9|
|3.4 What this means for the plan ............................................................................................................................................... 9|
|**4. Goals, scope, non-goals and invariants ......................................................................................................... 10**|
|4.1 Goals ................................................................................................................................................................................... 10|
|4.2 Scope .................................................................................................................................................................................. 10|
|4.3 Supported platform matrix ................................................................................................................................................. 11|
|4.4 Invariants (must hold in every change, every track) .......................................................................................................... 11|
|**5. Architecture ................................................................................................................................................ 14**|
|5.1 Layers ................................................................................................................................................................................. 14|
|5.2 Crate and directory layout .................................................................................................................................................. 14|
|5.3 Data and control flow ......................................................................................................................................................... 15|
|5.4 Threading, error and state model ...................................................................................................................................... 16|
|5.5 Architecture decision records (summary) .......................................................................................................................... 16|
|5.6 Dependency policy (Rust) ................................................................................................................................................... 17|
|**6. Platform mapping: macOS / Linux → Windows ............................................................................................. 19**|
|**7. Feature inventory and backlog ..................................................................................................................... 22**|
|7.1 How to read this section ..................................................................................................................................................... 22|
|7.2 Phase 0 — Foundation ....................................................................................................................................................... 22|
|7.3 Phase 1 — Core daily-driver parity (P1) .............................................................................................................................. 22|
|7.4 Phase 2 — Full parity with`main`(P2) ................................................................................................................................. 24|
|7.4.1 P2 feature notes (non-normative guidance) ................................................................................................................... 25|
|7.5 Phase 3 — Windows-exclusive features and enhancements (P3) ...................................................................................... 25|
|7.6 Feature counts at a glance ................................................................................................................................................. 30|
|**8. Work division and the zero-block guarantee ................................................................................................. 31**|
|8.1 Ownership map .................................................................................................................................................................. 31|
|8.2 The zero-block guarantee ................................................................................................................................................... 32|
|8.3 Coupling points and their neutralisation ............................................................................................................................ 33|
|8.4 Branches and pull requests ................................................................................................................................................ 33|
|8.5 Day-to-day protocol ........................................................................................................................................................... 34|
|8.6 Definitions of done ............................................................................................................................................................. 34|
|**9. Bridge Contract specification ........................................................................................................................ 35**|
|9.1 Purpose and status ............................................................................................................................................................. 35|
|9.2 Files and dependency rule .................................................................................................................................................. 35|
|9.3 Conventions ........................................................................................................................................................................ 36|
|9.4 Lifecycle .............................................................................................................................................................................. 36|
|9.5 Shared value models (`models.dart`) ............................................................................................................................... 37|
|9.6 Contract surface by domain (normative member list) ....................................................................................................... 40|

Page **2** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|9.7 Versioning, add-only rule and changelog ........................................................................................................................... 44|
|---|
|9.8 Fake scenarios (minimum set, owned by Yashas) .............................................................................................................. 44|
|9.9 Contract authoring & review checklist ............................................................................................................................... 45|
|**10. Milestones, schedule and definitions of done ............................................................................................. 46**|
|10.1 Schedule assumptions ...................................................................................................................................................... 46|
|10.2 Milestone exit criteria per track ....................................................................................................................................... 46|
|10.3 Release criteria for 1.0 ..................................................................................................................................................... 48|
|10.4 If time is short (minimum shippable cuts, in order) ......................................................................................................... 48|
|**11. Testing, gates and CI .................................................................................................................................. 49**|
|11.1 Gate commands (run on a Windows development machine) .......................................................................................... 49|
|11.2 CI (`.github/workflows/ci.yml`and`release.yml`) ............................................................................................... 49|
|11.3 Test strategy by layer ....................................................................................................................................................... 50|
|11.4 Live-check protocol (`windows/docs/WINDOWS-LIVE-CHECK.md`) ............................................................................. 51|
|11.5 Performance, accessibility and reliability checks ............................................................................................................. 51|
|**12. Risk register ............................................................................................................................................... 53**|
|**13. Release and distribution ............................................................................................................................ 55**|
|13.1 Versioning and artifacts .................................................................................................................................................... 55|
|13.2 Build pipeline .................................................................................................................................................................... 55|
|13.3 Release checklist (executed by`I2`) .................................................................................................................................. 55|
|**14. Conventions and team protocol.................................................................................................................. 57**|
|14.1 Commits, branches, PRs ................................................................................................................................................... 57|
|14.2 Code style ......................................................................................................................................................................... 57|
|14.3 Privacy rules for development artifacts ........................................................................................................................... 57|
|14.4 Shared`crates/**`changes — sign-off rule ................................................................................................................... 57|
|14.5 Documentation map and update rules ............................................................................................................................ 58|
|14.6 Working with Claude in this project ................................................................................................................................. 58|
|14.7 Decision log and change control for this plan .................................................................................................................. 59|
|**15. Appendices ................................................................................................................................................ 60**|
|Appendix A — Target`windows/`file tree ................................................................................................................................ 60|
|Appendix B — Bridge Contract domain index (quick reference) .............................................................................................. 61|
|Appendix C — Prompt index (see Doc 2 for full prompts) ....................................................................................................... 62|
|Appendix D — References ........................................................................................................................................................ 63|
|Appendix E — Glossary ............................................................................................................................................................. 64|

Page **3** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **0. How to use these documents** 

**1. Read this document once, fully, before writing any code.** It decides _what_ we build, _who_ builds it, _where_ it lives and _how_ it is verified. The companion document decides nothing new: it turns each milestone into a ready-to-paste prompt. 

**2. One prompt per Claude session.** Doc 2 contains the session opener, the shared constitution, the Day-0 bootstrap prompt, ten prompts for Manoj ( `A0` – `A9` ), ten for Yashas ( `B0` – `B9` ), a contract-change template ( `X1` ) and two integration prompts ( `I1` , `I2` ). Start each session in Plan mode with extended thinking on, approve the plan, then let it implement. 

**3. Copy both documents into the repository** after Day 0 (the bootstrap prompt does this): 

   - <mark>`windows/docs/WINDOWS-PORT-PLAN.md`</mark> (this file) 

   - <mark>`windows/docs/WINDOWS-PROMPTS.md`</mark> (Doc 2) 

   - <mark>`windows/docs/BRIDGE-CONTRACT.md`</mark> (created from §9 in M1) Prompts refer to the Downloads copies and accept the in-repo copies as equivalent. 

**4. The Bridge Contract (§9) is the only shared artifact between the two tracks.** Everything else is owned by exactly one person. Changes to the contract are add-only and logged in its changelog using prompt `X1` . 

**5. Precedence when documents disagree:** repository hard rules ( <mark>`AGENTS.md` ,</mark> <mark>`CLAUDE.md`</mark> , <mark>`docs/HANDOFF.md` )</mark> win for invariants and product behaviour; this document wins for the Windows plan; the Bridge Contract wins for the interface between tracks. <mark>`AGENTS.md`</mark> and <mark>`CLAUDE.md`</mark> must never disagree with each other — if one is edited, edit the other in the same change. 

**6. Do not commit, push or create branches unless the developer explicitly asks for it in that session.** Every prompt reminds the model of this. The two developers manage their own branches and PRs. 

Page **4** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **1. Executive summary** 

Conduit is a local-first, zero-account, zero-telemetry continuity suite that connects a computer to an Android phone ( <mark>`com.conduit.companion` )</mark> . It already runs on **macOS** (SwiftUI + AppKit) and **Linux** (GTK4 + libadwaita). Both hosts share one Rust core ( <mark>`crates/` :</mark> protocol, transport, VFS, WebDAV, UniFFI) and one Android app. The Windows port adds the **third host** . 

#### **1.1 What already exists** 

- **<mark>`main`</mark>** ( <mark>`0d87306` )</mark> : the product's complete core and two mature hosts. The Rust core, Android companion and protocol are all current here. This is the source of truth for features. 

- **<mark>`origin/windows`</mark>** (unmerged, 4 commits ahead of its merge-base; <mark>`main`</mark> is 154 commits ahead): a **Flutter-based Windows app** under <mark>`windows/`</mark> — ~112 files in <mark>`windows/lib/` ,</mark> 39 files in <mark>`windows/rust/`</mark> , 33 files in <mark>`windows/test/`</mark> — with a <mark>`flutter_rust_bridge`</mark> 2.13 layer over <mark>`conduit-ffi`</mark> , a Flutter-independent <mark>`conduit_host`</mark> crate, a Windows runner, an Inno Setup installer, a portable zip, a pinned scrcpy bundle script and CI/release jobs. It has never been run on a real Windows machine against a real phone, and it predates all of <mark>`main` '</mark> s December work (multi-phone roster, zero-click USB pairing, BLE, remote PC, surfaces, live input/typing, cable binding, session snapshots, phone setup grants, and more). 

#### **1.2 What we will do (Option A)** 

**1. Revive the existing Flutter port on** **<mark>`main`</mark>** under <mark>`windows/`</mark> as its own workspace next to <mark>`macos/`</mark> and <mark>`linux/` ,</mark> keeping <mark>`crates/`</mark> and <mark>`android/`</mark> shared and unchanged except for small <mark>`#[cfg(windows)]`</mark> pieces. 

**2. Upgrade the bridge** to today's <mark>`conduit-ffi`</mark> and rebuild the missing host services in <mark>`conduit_host`</mark> . 

**3. Reach full feature parity with** **<mark>`main`</mark>** on a Windows 11 desktop (Windows 10 22H2 best-effort) — the same flow and the same two looks (Pixel or Liquid Glass) as the Mac and Linux apps, per <mark>`docs/design/2026-1225-one-conduit-plan.md`</mark> . 

**4. Add Windows-exclusive features** that do not exist on the Mac or Linux apps (P3 backlog): Explorer "Send to phone", a Windows Share target, Cloud Files phone drive, Windows Hello vault, Media Foundation decode path, virtual webcam, XInput controllers, <mark>`conduit-cli` ,</mark> Focus Assist-aware alerts, jump lists and taskbar integration, Windows.Graphics.Capture recording, multi-monitor per-DPI PC Mode, first-run onboarding, optional generic system toasts, power awareness, Remote PC GPU pipeline, SMTC media controls, BLE proximity lock, MSIX/winget packaging. 

**5. Split the work into two independent tracks** with disjoint file ownership and a **frozen Dart interface** ( <mark>`ConduitApi` )</mark> between them. Manoj builds the platform and Rust side ( <mark>`RustConduitApi`</mark> + <mark>`conduit_host` )</mark> . Yashas builds the Flutter app and UX against <mark>`FakeConduitApi` .</mark> Either can stop at any time; the other still has a testable, demonstrable, shippable deliverable. 

Page **5** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

#### **1.3 Plan at a glance** 

||**Track A — Manoj**|**Track B — Yashas**|
|---|---|---|
|**Scope**|Windows platform, Rust host services, FRB bridge, native<br>Win32/WinRT services, packaging/CI, CLI, Windows-exclusive<br>platform features|Flutter design system, all screens, navigation, overlay<br>alert UX spec, fake scenarios, widget/golden tests,<br>demo mode, Windows-exclusive UX|
|**Owns**|`windows/rust/**`, `windows/windows/**`runner & installer,<br>`windows/scripts/**`, `.github/**` Windows jobs,<br>`#[cfg(windows)]`parts of`crates/**`,<br>`windows/lib/bridge/rust_bridge.dart`,<br>`windows/lib/bridge/rust_conduit_api.dart`,<br>`windows/lib/src/rust/**`|Everything else under`windows/lib/**`except<br>`bridge/rust_*` and `src/rust/**`;<br>`windows/test/**`;`windows/assets/**`(UX-<br>owned); UI docs under`windows/docs/`|
|**Shared (add-**<br>**only)**|`windows/docs/BRIDGE-CONTRACT.md`,<br>`windows/lib/bridge/conduit_api.dart`,<br>`windows/lib/bridge/models.dart`|same|
|**Runs without**<br>**the other**|`cargo test` in the Windows Rust workspace,`cargo check -`<br>`-target x86_64-pc-windows-msvc`, `conduit-cli`,FRB<br>codegen, CI zip/installer|`flutter analyze`,`flutter test`, `flutter run -`<br>`d windows --dart-define=CONDUIT_FAKE=1`—<br>every screen, flow and edge case with seeded fake<br>data|
|**Phases**|P0 foundation → P1 core loop → P2 parity → P3 Windows-<br>exclusive|P0 foundation → P1 core loop → P2 parity → P3<br>Windows-exclusive|
|**Prompts**|`A0`–`A9`|`B0`–`B9`|

The **zero-block guarantee** is defined in §8: the only coupling is the frozen <mark>`ConduitApi`</mark> interface, whose implementation on each side is independent. Yashas never imports generated Rust code; Manoj never edits a widget. Both can ship: Track B produces a complete, tested, demo-mode Windows app even without a phone or Rust; Track A produces a tested Rust platform library, a working <mark>`conduit-cli`</mark> , and a verified headless integration harness even without the UI. 

Page **6** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **2. Decision record: revive the existing Flutter port** 

#### **ADR-001 — Reuse the Flutter Windows app from** **`origin/windows` on** **`main`** 

**Status:** Accepted (2026-12-28). 

**Context.** <mark>`origin/windows`</mark> already contains a substantial Flutter Windows port: a Dart UI (~112 files) covering most of the Mac's screens, a <mark>`flutter_rust_bridge`</mark> layer over the shared crates, a Flutter-independent <mark>`conduit_host`</mark> Rust crate, Windows runner, installer and CI. It is unmerged and stale relative to <mark>`main` .</mark> The alternatives are a rewrite in another UI stack or a fresh Flutter start. 

**Decision.** Bootstrap <mark>`windows/`</mark> from <mark>`origin/windows`</mark> onto <mark>`main`</mark> (Day-0 prompt `Z0` ), keep Flutter as the Windows UI framework, keep the Rust core shared, and evolve the existing code to parity and beyond. 

##### **Why not the alternatives.** 

|**Option**|**Why rejected**|
|---|---|
|**WinUI 3 + C#**|Would discard ~112 Dart files, the design system already ported with measured parity against the Mac<br>spec, and the FRB bridge. Requires a new C#/WinRT abstraction over`conduit-ffi`and a second UI<br>implementation language in the repo. WinUI 3 packaging (MSIX identity, unpackaged restrictions) adds<br>friction to a portable zip.|
|**Tauri (Rust + web UI)**|The Rust side is attractive, but the UI would be a web view: all existing Dart UI and tests are lost,<br>Linux/Mac SwiftUI/GTK styling has to be re-created in HTML/CSS, and WebView2 runtime dependency on<br>Windows 10 adds support surface.|
|**Fresh Flutter rewrite**|Strictly worse than reusing the existing Flutter code; the old code is a starting point, not a constraint.|
|**Compose Multiplatform**<br>**(Kotlin)**|The Android app is Kotlin/Compose, but desktop Compose on Windows is still less mature for tray, global<br>hotkeys, layered windows and native integrations; the Rust bridge would need a new JNI/FFI layer; the<br>Android UI and desktop UI have different navigation and layout needs, so little is shared in practice.|
|**Avalonia (.NET)**|Same discard of existing work; .NET desktop stack not present anywhere else in the repo.|
|**Electron**|Heavy runtime and memory footprint for a tray-resident utility; conflicts with the local-first, low-overhead<br>product identity.|

**Consequences.** 

- Positive: immediate coverage of most screens; a measured design spec already encoded in Dart and documented in <mark>`windows/docs/mac-design-spec.md`</mark> ; FRB 2.13 already builds against <mark>`crates/` ;</mark> <mark>`conduit_host`</mark> is cross-checkable for Windows from any OS. 

- Negative: the bridge must be upgraded across 154 commits of core changes; Flutter desktop lacks native multiwindow/tray/hotkey support, so those live in <mark>`conduit_host`</mark> behind the Bridge Contract; Flutter adds ~15–25 MB to the install footprint (acceptable for a desktop app). 

- Follow-up ADRs in §5 cover the bridge pattern (ADR-002), the host-services split (ADR-003), the overlay alert host (ADR-004), the Explorer mount approach (ADR-005), and the Windows-exclusive feature gates (ADR-006). 

Page **7** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **3. Repository state and gap analysis** 

#### **3.1 The two baselines** 

||**`main` @****`0d87306`**|**`origin/windows`**|
|---|---|---|
|Position|190 commits; current product|Unmerged; 4 commits not on`main`; `main` is**154 commits**<br>**ahead**of the merge-base|
|Hosts|`macos/` (SwiftUI/AppKit),`linux/` (GTK4/libadwaita,<br>separate Cargo workspace)|`windows/` (Flutter + FRB +`conduit_host`)|
|Rust core|`crates/`:`conduit-protocol`, `conduit-transport`,<br>`conduit-vfs`,`conduit-webdav`, `conduit-ffi` (UniFFI<br>0.33)|Path-depends on the same`crates/`(its bridge was generated<br>against an older`conduit-ffi`)|
|Android|`com.conduit.companion`(Kotlin + Compose, minSdk<br>29, target 35)|Unchanged (same companion)|
|CI|`ci.yml` (macOS, Android),`linux.yml`|Adds a `windows` job on `windows-latest` (`flutter`<br>`analyze`,`scripts/build-windows.ps1 -Zip`) and release<br>artifacts|
|Docs|`AGENTS.md`/`CLAUDE.md`, `docs/HANDOFF.md`,<br>`docs/linux/*`, `docs/design/*`|`windows/README.md`,`windows/CLAUDE.md`,<br>`windows/docs/PORTING-STATUS.md`, `windows/docs/mac-`<br>`design-spec.md`|

<mark>`origin/windows`</mark> carries only four commits: <mark>`e481ef4`</mark> (add the Windows app, CI and releases), <mark>`09c70c6`</mark> and <mark>`4399823`</mark> (Windows test fixes for temp folders and host platform), and <mark>`93b47da`</mark> ( <mark>`CONTRIBUTING.md`</mark> and Code of Conduct, unrelated to Windows and already superseded by <mark>`main` '</mark> s process). Only <mark>`windows/`</mark> and the Windows parts of <mark>`.github/`</mark> are candidates for revival. 

#### **3.2 What the existing Windows port already contains** 

From <mark>`windows/README.md` ,</mark> <mark>`windows/CLAUDE.md`</mark> , <mark>`windows/docs/PORTING-STATUS.md`</mark> and file listings of <mark>`origin/windows` :</mark> 

|**Area**|**Present in****`origin/windows/windows/`**|
|---|---|
|UI|~112 files under`lib/` — design tokens and palette matched to the Mac spec, workspace shell, Home, Files, Apps,<br>Alerts, Mirror/Camera, Settings (incl. Theme Studio, keyboard shortcuts, wireless scrcpy sections), PC Mode<br>services, scrcpy controllers, controllers/stores for clipboard, notifications, telemetry, handoff, files, themes,<br>settings, tray, app catalog, incoming, env|
|Bridge|`rust/` = `rust_lib_conduit_windows`(FRB 2.13.0) with `src/api/*` over`conduit-ffi`; `lib/src/rust/**`<br>generated; `rust_builder/`cargokit plugin|
|Host services|`rust/host/` = `conduit_host` (no Flutter dependency): Credential Manager via`keyring`3(`CNDW`v1 payloads),<br>adb locate + paired-phone-only serial rules, PC clipboard via`arboard` 3 with Windows history/cloud exclusions,<br>LAN interfaces for QR pairing (`if-addrs`), mDNS(`mdns-sd`), prefs JSON|
|Runner & packaging|Windows runner,`windows/windows/installer/conduit.iss` (Inno Setup), portable zip via`scripts/build-`<br>`windows.ps1`, scrcpy v5.0.1 win64 pinned by SHA-256 via `scripts/fetch-scrcpy-windows.ps1`, tray icons and<br>fonts in`assets/`|
|Rust-side hygiene|`CREATE_NO_WINDOW`on Windows adb spawns (`crates/conduit-transport/src/hooks.rs::adb_command`,<br>already on`main`too)|
|Tests|~33 files under`test/` (unit/widget) plus`integration_test/`;fixtures for the V2437/OriginOS 6 phone|
|Docs|`README.md` (build/run, scrcpy patch notes),`CLAUDE.md` (Windows-specific rules: in-app overlay alerts, clipboard<br>exclusion formats,`CREATE_NO_WINDOW`,Rust singleton, bridge API rules),`PORTING-STATUS.md`, `mac-design-`<br>`spec.md`|

Page **8** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

<mark>`windows/docs/PORTING-STATUS.md`</mark> lists what it considered done (most screens, most core client APIs) and what was still open: **PC Mode live test** , **Explorer mount decision** , **Media Foundation H.264 decoder** , **first CI installer run on a real Windows machine** , and **Ctrl+F / Ctrl+R** . Critically, the branch states it was verified on the developer's Mac against the V2503 phone and **never on a real Windows host** . 

#### **3.3 What** **`main` added after the Windows branch (the real gap)** 

The Windows bridge wraps an older <mark>`conduit-ffi` .</mark> <mark>`main` '</mark> s <mark>`crates/conduit-ffi/src/`</mark> now includes modules and capabilities the Windows bridge has no equivalent for: 

|**`main` capability**|**Where it lives on****`main`**|**Windows status at start**|
|---|---|---|
|Multi-phone roster and switching|`crates/conduit-ffi/src/phones.rs`|Missing from bridge and UI|
|Zero-click USB pairing|`crates/conduit-ffi/src/usb_pair.rs`|Missing|
|BLE finder / rotating tags|`crates/conduit-ffi/src/ble.rs`(+ protocol<br>`ble.rs`)|Missing|
|Surfaces|`crates/conduit-ffi/src/surfaces.rs`|Missing|
|Remote PC|`crates/conduit-ffi/src/remote_pc.rs`|Missing|
|Player RPCs (Now Playing control)|`conduit-ffi` + protocol`player.rs`|Partial / missing|
|Live input and typing|`media.touch`,`media.scroll`,`media.key`,<br>`media.text`,`media.edit`|Not wrapped|
|Media clock|`media.clock`|Not wrapped|
|Cable binding|`set_cable_interface`, `redial_when_idle`,<br>`lan_local_address`|Not wrapped|
|Session snapshot & epoch listeners|`subscribe_session`,`SessionSnapshot`,<br>`session_epoch`|Old listener shape|
|Live/stale notification states|transport notification tracker +`notif`protocol|Old notification model|
|Phone setup grants|pairing/device setup RPCs|Missing|
|VFS search|`vfs_search`|Missing|
|Telegram/Signal-like private visibility,<br>WhatsApp rows, quiet/silent section|notification pipeline on`main`|Old model|

The full current FFI surface is the source of truth. `A0` audits it method by method against the contract in §9 and records the mapping in <mark>`windows/docs/PORTING-STATUS.md`</mark> (rewritten as the living status page). 

#### **3.4 What this means for the plan** 

**1.** The existing code is a **head start, not a finished port** : roughly the shell, design system and basic client APIs are reusable; the bridge, host services and several screens need substantial upgrading. 

**2. Everything is built against** **<mark>`main`</mark>** , never against the stale bridge. The bootstrap copies only <mark>`windows/`</mark> onto <mark>`main` ;</mark> the bridge is upgraded in `A3` . 

**3. No feature is deleted.** As with "One Conduit", both looks (Pixel and Liquid Glass) ship on Windows and the user picks in Settings; Windows naming adapts (Finder → Explorer, ⌘ → Ctrl, Keychain → Credential Manager, menu bar → system tray), but flow and features match the Mac/Linux contract. 

Page **9** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **4. Goals, scope, non-goals and invariants** 

#### **4.1 Goals** 

|**ID**|**Goal**|
|---|---|
|G1|A Windows 11 user can connect a paired Android phone over USB, and over Wi-Fi after pairing, with the same encrypted<br>tunnel and safety rules as the Mac/Linux apps.|
|G2|Daily-driver parity: alerts, calls, clipboard, files, apps, mirror & camera, PC Mode, app windows, Now Playing, handoff/share,<br>multi-phone, zero-click USB pairing, wireless scrcpy and remote PC all work.|
|G3|Same flow and same features as the Mac and Linux apps (`docs/design/2026-12-25-one-conduit-plan.md`), with both<br>looks (Pixel and Liquid Glass) selectable in Settings.|
|G4|Windows-native privacy: no notification/clipboard/file/key material in logs or on disk; Windows toast persistence, clipboard<br>history and cloud clipboard are handled deliberately.|
|G5|Windows-native ergonomics: tray, global hotkeys, single instance, DPI-aware multi-monitor, keyboard-first navigation,<br>installer and portable zip.|
|G6|Windows-exclusive value: the P3 backlog (§7.5), gated so that it never blocks parity.|
|G7|Two developers can work in parallel with**no blocking dependency**: each track has a running, testable artifact from week 1<br>(see §8).|
|G8|Clean, reproducible build: one script builds everything on a clean Windows machine; CI runs the Windows gates on<br>`windows-latest`.|

#### **4.2 Scope** 

##### **In scope** 

- <mark>`windows/`</mark> as a first-class host alongside <mark>`macos/`</mark> and <mark>`linux/` ,</mark> with docs and CI. 

- The Rust host crate <mark>`conduit_host`</mark> (credential store, adb rules, prefs, mDNS/gateway/interfaces, clipboard, window/monitor/hotkey/tray/single-instance/alert-host/power services, scrcpy orchestration, PC Mode/Remote PC host services, Windows-exclusive platform features). 

- The FRB bridge crate and generated bindings, upgraded to current <mark>`conduit-ffi` .</mark> 

- The Flutter app, design system, views, controllers, fakes and tests. 

- Small <mark>`#[cfg(windows)]`</mark> additions to shared crates only where the shared core needs them, with sign-off (see §14.4). 

- Windows CI and release jobs, installer, portable zip, and an optional <mark>`conduit-cli` .</mark> 

- All feature phases P0–P3 in §7. 

Page **10** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

##### **Out of scope (non-goals)** 

|**Non-goal**|**Reason**|
|---|---|
|Windows on ARM64 (native arm64 build)|x64 only for 1.0; WOW64/emulation on ARM is untested and unsupported.<br>Revisit after 1.0.|
|A kernel-mode driver, virtual display driver, or filesystem<br>minifilter|Too heavy and risky for a user-mode app; Cloud Files (P3-03) is the only<br>mount path and is user-mode.|
|Replacing the Android companion or changing the protocol|Shared with Mac/Linux; Windows must conform. Contact changes only via<br>`conduit-protocol` with cross-host compatibility and golden vectors.|
|Auto-update that contacts a server on its own|Violates the zero-network-beyond-the-phone rule. Updates are manual<br>downloads.|
|Store-first distribution as the only channel|Portable zip and Inno Setup installer come first; MSIX is additive (P3-19).|
|Supporting Windows 8.1/7, 32-bit Windows, or Windows<br>Server|End of life / no Flutter support / not a user target.|
|Porting Mac-only shell features that have no Windows<br>equivalent|E.g. menu-bar extras; the Windows equivalents are tray, jump lists and<br>taskbar integration.|
|Rewriting shared product behaviour for Windows only|The "One Conduit" table in`docs/design/2026-12-25-one-conduit-`<br>`plan.md` governs parity.|

#### **4.3 Supported platform matrix** 

||**Windows 11 (23H2, 24H2, 25H2+) x64**|**Windows 10 22H2 x64 (ESU)**|**Windows on ARM64**|
|---|---|---|---|
|Support<br>level|**Primary**— full features, CI and release tested|**Best-effort**— core features; Windows 11-only<br>features degrade honestly via capability flags|Not supported in 1.0|
|Notes|Windows 11 reached general availability<br>2021; 22H2 is the minimum baseline for|Windows 10 general support ended 2025-10-14;<br>users on ESU can still run Conduit. Avoid APIs|Emulation may work but<br>is untested|
||WinRT features such as|missing on 10 unless capability-gated. WinRT APIs||
||Windows.Graphics.Capture and notifications<br>APIs|used must exist on 1809+||

Hardware baseline: x64 CPU with SSE4.2/AVX (Flutter desktop baseline), 8 GB RAM recommended (4 GB minimum), Direct3D 11 GPU for the Media Foundation path, a webcam only if using phone-as-webcam (P3-06), Bluetooth LE adapter for BLE features (P2-04 / P3-18). Display: 100%–200% scaling, 1–3+ monitors. 

#### **4.4 Invariants (must hold in every change, every track)** 

These are carried over verbatim in spirit from <mark>`AGENTS.md`</mark> / <mark>`CLAUDE.md`</mark> and extended with Windows specifics. They are repeated as "Constitution S0" in Doc 2. 

##### **Privacy and security** 

**1. Zero telemetry, zero accounts, zero servers.** No runtime network call except to the paired phone (and the phone's own tunnel endpoints). No analytics, crash-reporting upload, update ping or remote fonts. 

**2. Never log or persist** notification text, OTPs, clipboard contents, file contents, session keys, pairing secrets or credential payloads — not in logs, not in crash dumps, not in temp files, not in prompt fixtures, not in notes. Wipe secret buffers ( <mark>`zeroize`</mark> ). 

**3. In-app overlay alerts are the default, never Windows system toasts with content.** Windows toast text persists in the Action Center database. The only permitted system toast is the opt-in generic variant (P3-14, off by default) that contains no phone content at all. Overlay windows are non-activating ( <mark>`WS_EX_NOACTIVATE` ,</mark> <mark>`WS_EX_TOOLWINDOW`</mark> ) and excluded from Alt-Tab. 

**4. Clipboard exclusions are mandatory on every write:** <mark>`ExcludeClipboardContentFromMonitorProcessing` ,</mark> <mark>`CanIncludeInClipboardHistory`</mark> (0), <mark>`CanUploadToCloudClipboard`</mark> (0), and a delay-render/zero-on-exit 

Page **11** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

   - strategy where applicable. Phone clipboard content must never enter Windows clipboard history or cloud clipboard. 

**5. Secrets at rest** use the Windows Credential Manager or DPAPI (CurrentUser scope) via <mark>`conduit_host`</mark> ( <mark>`keyring windows-native`</mark> backend, <mark>`CNDW`</mark> v1 compatibility for existing paired phones). Optional Windows Hello gate (P3-04) is additive; it never weakens storage. 

**6. Network binding:** every PC-side listener (ADB bridge proxy, any local IPC, WebDAV if ever enabled) binds <mark>`127.0.0.1`</mark> only. The Mac's QR pairing listener pattern (one chosen LAN interface, ≤ 120 s) applies if a Windows LAN listener is ever needed. LAN peers must be RFC 1918 / link-local / ULA. Phone binds <mark>`127.0.0.1:27777` ,</mark> or <mark>`*:27777`</mark> only with Wireless Mode on and pairing present, behind <mark>`LanAccessGuard`</mark> and v3 mutual auth. QR and code pairing turn Wireless Mode on; zero-click USB pairing only if the user never turned it off. 

##### **ADB isolation** 

**7. Every device-level adb command uses** **<mark>`-s <serial>`</mark>** for the paired phone only. A valid serial comes from <mark>`adb devices -l`</mark> in state <mark>`device`</mark> , has <mark>`usb:`</mark> and <mark>`model:` ,</mark> is not <mark>`host:port`</mark> , not a <mark>`127.0.0.1:`</mark> bridge serial, not an mDNS/TLS serial, and passes <mark>`pm path com.conduit.companion` .</mark> <mark>`CONDUIT_PHONE_SERIAL`</mark> / <mark>`ANDROID_SERIAL`</mark> override. Zero or several matches means "no phone". **Never** plain <mark>`adb` ,</mark> never "first device", never an Arduino/SBC/other phone that happens to be attached. 

**8. Shizuku / port 5555:** adbd's TCP 5555 is shared with Shizuku. Wireless scrcpy arms 5555 (or reuses it if already open), never moves adbd to another port, never closes 5555 on disarm, and reaches it only through the encrypted bridge — never <mark>`adb connect <phone-ip>:5555` .</mark> The only direct network adb connection is the paired TLS Wireless debugging port to arm/re-arm 5555 with no cable (serial-matched, verified, disconnected after). USB filters exclude <mark>`host:port`</mark> serials (including <mark>`:5555` )</mark> , <mark>`127.0.0.1:`</mark> bridge serials and <mark>`._adb-tls-connect._tcp`</mark> . 

**9. Every adb spawn on Windows uses** **<mark>`CREATE_NO_WINDOW`</mark>** (and <mark>`STARTF_USESHOWWINDOW`</mark> /hidden creation) so no console flashes. Child processes are tracked and killed with their job object so no adb/scrcpy process outlives the app. 

##### **scrcpy** 

**10. Keep** **<mark>`SDL_MAC_BACKGROUND_APP`</mark> removed** from scrcpy's environment (never `=1` ). Bundle the pinned scrcpy v5.0.1 Windows build with verified SHA-256 and ship its license notices. Apply the Linux/Mac patch behaviour where applicable and document any degradation (see <mark>`windows/README.md` )</mark> . 

##### **Rust** 

**11.** Never <mark>`panic = "abort"` ;</mark> no <mark>`unwrap` /</mark> <mark>`expect`</mark> in library code (tests may use them); <mark>`tokio`</mark> + <mark>`thiserror` ;</mark> FFI types flat and <mark>`Send + Sync`</mark> ; FFI-free <mark>`conduit_host`</mark> where practical so it compiles and tests without Flutter. 

**12.** Root <mark>`cargo test --workspace`</mark> must keep passing. Windows-only crates live in <mark>`windows/rust/Cargo.toml`</mark> (a separate workspace like <mark>`linux/Cargo.toml` )</mark> and never join the root workspace unless they also build on macOS/Linux. 

##### **Shell / files** 

**13.** Argument arrays only ( <mark>`Command::args`</mark> / <mark>`Process.start`</mark> with list), never string-interpolated shell. Validate package names ( <mark>`^[a-zA-Z0-9_]+(\.[a-zA-Z0-9_]+)+$`</mark> style) and serials before use. 

**14.** Remote paths are jailed under <mark>`/sdcard` ;</mark> never delete or rename `/` , <mark>`/sdcard` ,</mark> <mark>`/storage`</mark> , <mark>`/storage/emulated/0` .</mark> 

**15. No unsandboxed** **<mark>`cmd.exe`</mark> / PowerShell.** Windows-specific calls use Win32/WinRT APIs from Rust/Dart, not shell-outs. 

##### **Product and UI** 

**16. Never write "AndroLaunch"** anywhere user-facing (code, UI, docs, comments). 

Page **12** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

**17.** Honest permission reporting: when Notification access, All Files Access, Restricted Settings (Android 15/16), USB debugging or a Windows capability is missing, the app says so plainly and explains the fix. 

**18.** Do not block the UI isolate with I/O; long operations are async, with progress and cancellation. 

**19. Windows UI specifics:** custom-drawn Flutter window chrome is allowed but the native window must still honour minimise/maximise/close, Aero Snap, per-monitor DPI, high contrast and Narrator names. In-app overlay alert windows are native (rendered by <mark>`conduit_host`</mark> per Yashas's visual spec) and never steal focus. At most one visual-effect/backdrop surface per window (Mica/Acrylic only where available and consistent with the Pixel/Liquid Glass looks). 

**20. Android companion** stays a <mark>`connectedDevice`</mark> foreground service; Windows work must not require Android changes unless explicitly planned and approved. 

##### **Process** 

**21. No commit, push or branch operations without explicit user approval in that session.** 

**22.** Shared docs that mirror each other ( <mark>`AGENTS.md`</mark> / <mark>`CLAUDE.md` )</mark> are changed together. 

**23.** <mark>`main` '</mark> s gates (Rust workspace, Android, Swift, Xcode, Linux workspace) must not regress because of Windows changes. Windows changes that touch shared crates must keep all host builds compiling. 

Page **13** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **5. Architecture** 

#### **5.1 Layers** 

```
┌──────────────────────────────────────────────────────────────────────────────────────┐
│  windows/lib/**  — Flutter UI (Yashas)                                               │
│  design system · screens · widgets · controllers · view state                        │
│                                                                                      │
│        depends ONLY on  ──►  windows/lib/bridge/conduit_api.dart + models.dart       │
│                              (frozen Dart interface, §9)                             │
├──────────────────────────────────────────────────────────────────────────────────────┤
│  Bridge implementations (interchangeable, selected at startup)                       │
│                                                                                      │
│   FakeConduitApi (Yashas)                        RustConduitApi (Manoj)               │
│   in-memory scenarios, timers, synthetic         calls generated FRB bindings        │
│   streams; zero Rust, zero phone                 (lib/src/rust/** ← FRB codegen)     │
├──────────────────────────────────────────────────────────────────────────────────────┤
│  windows/rust/ — rust_lib_conduit_windows (Manoj)                                    │
│  flutter_rust_bridge 2.13 API (src/api/*): thin, typed, no business logic            │
│        │                                   │                                         │
│        ▼                                   ▼                                         │
│  crates/conduit-ffi  (shared, UniFFI)   windows/rust/host — conduit_host (Manoj)     │
│  ConduitClient, listeners, handles      Windows-only services, no Flutter:           │
│        │                                creds · prefs · adb · mDNS/LAN · clipboard    │
│        ▼                                scrcpy runner · Win32 shell · alert host     │
│  crates/conduit-transport               PC Mode/Remote PC host · Media Foundation   │
│  crates/conduit-protocol                Cloud Files · CLI backend · power/SMTC       │
│  crates/conduit-vfs / conduit-webdav                                                 │
│        │                                                                             │
│        ▼  TCP 127.0.0.1:27777 (USB via adb forward, or Wi-Fi)                        │
│  Android companion  com.conduit.companion  (shared, unchanged)                       │
└──────────────────────────────────────────────────────────────────────────────────────┘
```

#### **5.2 Crate and directory layout** 

|**Path**|**Kind**|**Owner**|**Purpose**|
|---|---|---|---|
|`windows/rust/Cargo.toml`|separate Cargo<br>workspace|Manoj|Members: the FRB crate<br>(`rust_lib_conduit_windows`) and`host`<br>(`conduit_host`). Path-depends on<br>`../../crates/*`. Never added to root<br>workspace.|
|`windows/rust/src/api/**`|Rust (FRB)|Manoj|The only exposed FRB API. Thin wrappers<br>around `conduit-ffi`and `conduit_host`.<br>Mirrors`RustConduitApi`in §9. No logic<br>that belongs in shared crates.|
|`windows/rust/host/**`|Rust crate<br>`conduit_host`|Manoj|Windows platform services; no Flutter/FRB<br>dependency so it cross-checks and unit-<br>tests anywhere. Submodules:`creds`,<br>`prefs`, `adb`,`clipboard`, `net` (mDNS,<br>interfaces, gateway, hops, cable, BLE),<br>`proc`, `scrcpy`,`shell`(tray, hotkeys, single<br>instance, window ops, monitors/DPI, alert<br>host, jump lists, power, SMTC, Focus<br>Assist),`pcmode`,`remote_pc`,`media`,<br>`cloudfiles`,`cli`.|
|`windows/rust_builder/**`|cargokit plugin|Manoj|Builds the Rust library during`flutter`<br>`build windows`.|
|`windows/lib/bridge/conduit_api.dart`|Dart interface|**shared, add-only**|Frozen contract:`ConduitApi` abstract<br>interface, events, errors, capability flags.|

Page **14** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**Path**|**Kind**|**Owner**|**Purpose**|
|---|---|---|---|
|`windows/lib/bridge/models.dart`|Dart value types|**shared, add-only**|Immutable data classes crossing the<br>contract (equality via explicit fields, no<br>codegen required).|
|`windows/lib/bridge/fake_conduit_api.dart`<br>(+`fake_scenarios.dart`)|Dart|Yashas|`FakeConduitApi`+ scripted scenarios for<br>demos, widget tests and goldens.|
|`windows/lib/bridge/rust_conduit_api.dart`|Dart|Manoj|Maps`ConduitApi`onto generated FRB<br>calls and normalises FRB errors into<br>`ConduitFailure`.|
|`windows/lib/bridge/rust_bridge.dart`|Dart (generated<br>setup)|Manoj|FRB init(`RustLib.init`), library loading.|
|`windows/lib/src/rust/**`|generated Dart|Manoj<br>(regenerated,<br>never hand-<br>edited)|FRB-generated bindings. Only<br>`rust_conduit_api.dart`/<br>`rust_bridge.dart`may import it.|
|`windows/lib/**` (everything else)|Flutter|Yashas|App shell, design system, screens, widgets,<br>controllers.**No direct imports of**<br>**`lib/src/rust/**` or**<br>**`rust_lib_conduit_windows`.**|
|`windows/windows/**`|C++ runner +<br>installer|Manoj|Flutter Windows runner (window class,<br>title, icon, DPI manifest,<br>`flutter_window.cpp`for window<br>messages if needed),<br>`installer/conduit.iss`, runner<br>resources.|
|`windows/scripts/**`|PowerShell|Manoj|`build-windows.ps1`, `fetch-scrcpy-`<br>`windows.ps1`,`check-toolchain.ps1`,<br>`run-windows.ps1`, `test-windows.ps1`.|
|`windows/assets/**`|fonts, icons,<br>themes|Yashas (UX) with<br>Manoj for build<br>wiring|Bundled fonts (`Plus Jakarta Sans`,<br>`MaterialSymbolsRounded`), theme JSON,<br>tray icons, app icon.|
|`windows/test/**`|Dart tests|Yashas|Widget/unit/golden tests against<br>`FakeConduitApi`; contract boundary test.|
|`windows/integration_test/**`|Flutter<br>integration tests|Yashas (UI), Manoj<br>(backend smoke)|End-to-end runs on a built Windows app;<br>live runs use the real phone.|
|`windows/docs/**`|Docs|split|`PORTING-STATUS.md`, `BRIDGE-`<br>`CONTRACT.md` (shared),`WINDOWS-LIVE-`<br>`CHECK.md` (Yashas),`WINDOWS-PORT-`<br>`PLAN.md`,`WINDOWS-PROMPTS.md`,<br>`PLATFORM.md` (Manoj),`UI.md` (Yashas).|
|`.github/workflows/ci.yml`,`release.yml`|CI|Manoj for<br>Windows jobs|Existing`macos`,`android`,`linux`jobs<br>untouched; Windows job added.|

#### **5.3 Data and control flow** 

**1. UI → API → Rust.** A controller (Yashas) calls <mark>`api.connect()`</mark> or subscribes to <mark>`api.session`</mark> on the <mark>`ConduitApi`</mark> handed to it at startup. In production the instance is <mark>`RustConduitApi` ;</mark> in demo/tests it is <mark>`FakeConduitApi` .</mark> 

**2. RustConduitApi → FRB →** **<mark>`conduit-ffi`</mark> /** **<mark>`conduit_host` .</mark>** The FRB crate opens a long-lived <mark>`ConduitClient`</mark> once, bridges its UniFFI listener callbacks into Dart <mark>`Stream` s</mark> , and exposes host operations as async functions. FRB runs Rust on a worker pool; no Rust call blocks the Flutter UI isolate. 

Page **15** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

**3. Core → phone.** <mark>`ConduitClient`</mark> runs the existing transport state machine (USB-first via <mark>`adb -s <serial> forward tcp:27777` ,</mark> Wi-Fi failover, pairing, AEAD session). Nothing about the protocol is re-implemented on Windows. 

**4. Host actions in** **<mark>`conduit_host`</mark> .** Operations that are not about the phone protocol — launching scrcpy, registering hotkeys, showing the native alert window, enumerating monitors, reading clipboard, CFAPI callbacks, Media Foundation — live in <mark>`conduit_host`</mark> and are invoked through the FRB API. Commands and events travel both ways: Dart calls <mark>`configureShell(...)` ,</mark> <mark>`startMirror(...)` ;</mark> Rust emits <mark>`shellEvents` ,</mark> <mark>`mirrorSession` ,</mark> <mark>`alertActions`</mark> streams. 

**5. Startup order (production):** <mark>`RustLib.init()`</mark> → <mark>`RustConduitApi.create()`</mark> (initialises <mark>`conduit_host` ,</mark> single-instance guard, prefs, creds, FRB streams) → <mark>`AppEnv`</mark> builds stores → UI renders first frame from cached prefs, then live state arrives through streams. A second instance forwards its arguments to the first via the single-instance channel and exits. 

**6. Startup order (fake):** <mark>`FakeConduitApi(scenario)`</mark> → same <mark>`AppEnv`</mark> /UI code path. No Rust library is loaded when <mark>`CONDUIT_FAKE=1`</mark> (the factory must not touch <mark>`rust_bridge.dart` )</mark> . 

#### **5.4 Threading, error and state model** 

- **Threading:** Rust async on tokio; <mark>`conduit_host`</mark> blocking Win32 calls run on a dedicated host thread or a blocking pool; FRB marshals results back. Dart streams are broadcast and deliver on the UI isolate. Coalesce high-frequency events (telemetry, transfer progress) inside the bridge (throttle to 4–10 Hz) so the UI isolate is never flooded. 

- **Errors:** every fallible contract call returns <mark>`Future<T>`</mark> that throws <mark>`ConduitFailure`</mark> with a stable <mark>`FailureCode`</mark> enum ( <mark>`notPaired` ,</mark> <mark>`phoneOffline`</mark> , <mark>`adbNotFound` ,</mark> <mark>`permissionDenied` ,</mark> <mark>`timeout` ,</mark> <mark>`cancelled`</mark> , <mark>`hostUnavailable` ,</mark> <mark>`invalidArgument`</mark> , <mark>`notSupported` ,</mark> <mark>`internal` )</mark> and a **safe, human-readable message** . Messages never include phone content, paths with user names where avoidable, or secrets. UI decides copy via the code; logs never include payloads. 

- **State snapshots + events:** for each live domain the contract exposes both an initial <mark>`Future<Snapshot>`</mark> (so late subscribers render instantly) and a <mark>`Stream`</mark> of updates ( <mark>`session` ,</mark> <mark>`phones` ,</mark> <mark>`notifications`</mark> , <mark>`telemetry` ,</mark> <mark>`nowPlaying` ,</mark> <mark>`clipboardStatus`</mark> , <mark>`mirror`</mark> , <mark>`pcMode` ,</mark> <mark>`transfers` ,</mark> <mark>`shellEvents` ,</mark> ...). Events are lossless where correctness depends on them (e.g. notification dismissed, pairing progress) and coalesced where only the latest value matters (signal strength, progress). 

- **Capabilities:** <mark>`HostCapabilities`</mark> ( <mark>`windowsVersion` ,</mark> <mark>`windows11` ,</mark> <mark>`windowsHelloAvailable`</mark> , <mark>`cloudFilesAvailable` ,</mark> <mark>`virtualCameraSupported`</mark> , <mark>`mediaFoundationAvailable` ,</mark> <mark>`bleAvailable`</mark> , <mark>`systemToastAllowed` ,</mark> ...) tells the UI what to hide or explain. Fakes set these per scenario. 

- **Settings:** typed <mark>`AppSettings`</mark> model travels over the contract; <mark>`conduit_host`</mark> persists JSON under <mark>`%APPDATA%\Conduit\settings.json`</mark> (non-secret; per-user). Secrets stay in Credential Manager/DPAPI. The UI reads <mark>`getSettings()`</mark> once and then <mark>`settings`</mark> stream; updates are <mark>`updateSettings(patch)`</mark> . 

#### **5.5 Architecture decision records (summary)** 

|**ADR**|**Decision**|**Rationale**|**Consequences**|
|---|---|---|---|
|**ADR-001**|Revive Flutter port on`main`(§2)|Existing 112-file UI + FRB + host crate|Bridge upgrade needed; Flutter runtime<br>footprint accepted|
|**ADR-002**|**Bridge Contract as a pure-Dart**<br>**interface with two implementations**|Only way to make the two tracks<br>independent: Yashas can build/test every|Contract frozen at M1; changes add-<br>only with changelog (`X1`)|
||(`FakeConduitApi`,|screen without Rust or a phone; Manoj||
||`RustConduitApi`), selected by|can test Rust without the UI. Enforced by||
||factory; UI never sees generated code|a boundary test.||

Page **16** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**ADR**<br>**ADR-003**|**Decision**<br>**All Windows-native and OS-**<br>**integration work lives in**<br>**`conduit_host`** (a Flutter-free Rust<br>crate), not in Dart plugins and not in<br>`conduit-ffi`|**Rationale**<br>Keeps shared crates portable; avoids<br>publishing Flutter plugins; testable with<br>`cargo test` on any OS for pure logic and<br>on Windows for Win32; keeps<br>`RustConduitApi` thin|**Consequences**<br>Some Win32 work via`windows-sys`<br>0.59 / `windows`crate; WinRT via<br>`windows` crate features, gated to<br>modules|
|---|---|---|---|
|**ADR-004**|**In-app overlay alerts are rendered by**<br>**a native non-activating window host**<br>(`WS_EX_NOACTIVATE`,<br>`WS_EX_TOOLWINDOW`,`WS_EX_TOPMOST`,<br>no taskbar button), specified by<br>Yashas, implemented by Manoj;<br>Flutter draws in-window alert views<br>too|Windows system toasts persist content in<br>Action Center (privacy); Flutter multi-<br>window/always-on-top is immature;<br>native window gives reliable no-focus<br>behaviour on Win10/11|Contract carries`AlertPresentation`<br>(content + actions) and`alertActions`<br>events; fake mode renders a Flutter<br>approximation for tests; optional<br>generic system toast (P3-14) is separate<br>and content-free|
|**ADR-005**|**Explorer integration via Cloud Files**<br>**API (cfapi) is the plan for a phone**<br>**drive, not WebDAV or a kernel FUSE-**<br>**like driver**|Windows WebClient disables Basic auth<br>over HTTP by default (WebDAV over<br>http://127.0.0.1 is not dependable for<br>Explorer mounts); a kernel filesystem<br>driver is out of scope; cfapi is in-box user-<br>mode on Win10 1809+/Win11 and<br>designed for placeholder sync roots|P3-03 is marked**Stretch / gated**; until<br>then, files are accessed through the<br>app's Files screen, and Explorer gets<br>"Send to phone" + Share target (P3-<br>01/02). The Linux FUSE crate<br>(`linux/crates/conduit-fuse`) is not<br>reused.|
|**ADR-006**|**Windows 11-first; Windows 10**<br>**features gate on ****`HostCapabilities`**|Win10 EOL was Oct 2025; Win11 adds<br>Media Foundation/virtual camera/WinRT<br>widgets/CFAPI improvements|Every Win11-only feature must have a<br>capability flag and a clean fallback<br>message (honest UI rule)|
|**ADR-007**|**scrcpy remains the primary**<br>**mirror/camera/PC Mode engine on**<br>**Windows for 1.0**; a native Media<br>Foundation path (P3-05) is additive<br>and gated|scrcpy is proven on Mac/Linux and<br>already vendored in`origin/windows`;<br>rewriting mirroring first would delay<br>parity|P3-05 must not destabilise P1/P2;<br>feature flag`mirrorEngine`(`scrcpy` or<br>`native`)|
|**ADR-008**|**No auto-update; manual downloads**<br>**only**|Zero network beyond the phone|Release notes and an "About → Check<br>for updates" that opens the releases<br>page in the user's browser only on<br>explicit click (no in-app network call)|
|**ADR-009**|**Separate Cargo workspace for**<br>**Windows**<br>(`windows/rust/Cargo.toml`), like<br>Linux|Keeps Windows-only deps (`windows-sys`,<br>WinRT) out of root`cargo test --`<br>`workspace` on macOS/Linux CI and out of<br>Swift/Android builds|CI adds explicit Windows steps; shared<br>crates stay portable|
|**ADR-010**|**`conduit-cli` is a thin binary in**<br>**`windows/rust` over ****`conduit_host` +**<br>**core**, not a second implementation|Enables scripted testing, CI integration<br>tests without Flutter, and power-user<br>automation|CLI obeys the same adb/paired-phone<br>and privacy invariants; no content<br>printed unless explicitly requested with<br>`--show`(and never logs)|

#### **5.6 Dependency policy (Rust)** 

- Shared crates stay as they are. Allowed changes: <mark>`#[cfg(windows)]`</mark> branches/functions in existing modules (e.g. <mark>`hooks.rs`</mark> already has <mark>`CREATE_NO_WINDOW` )</mark> , bug fixes discovered on Windows that keep Mac/Linux tests green, and additive cross-platform APIs only when both other hosts keep compiling. Every shared-crate change is called out in the PR description and signed off per §14.4. 

- <mark>`conduit_host`</mark> may use: <mark>`windows-sys`</mark> 0.59 (Win32), <mark>`windows`</mark> (WinRT where needed: <mark>`Windows.Foundation`</mark> , <mark>`Windows.ApplicationModel.DataTransfer`</mark> , <mark>`Windows.Media` ,</mark> <mark>`Windows.Storage` ,</mark> <mark>`Windows.Graphics.Capture`</mark> , <mark>`Windows.UI.Notifications` ,</mark> <mark>`Windows.Security.Credentials.UI`</mark> , <mark>`Windows.Devices.Bluetooth`</mark> , <mark>`Windows.Media.Devices` )</mark> , <mark>`keyring`</mark> 3, <mark>`arboard`</mark> 3, <mark>`mdns-sd`</mark> 0.22, <mark>`if-addrs`</mark> 0.13, <mark>`tokio` ,</mark> <mark>`serde`</mark> / <mark>`serde_json`</mark> , <mark>`thiserror` ,</mark> <mark>`zeroize` ,</mark> <mark>`sha2` ,</mark> <mark>`getrandom` ,</mark> <mark>`image`</mark> (if thumbnails/icons need encoding — reuse the shared crates first). 

Page **17** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

- Every crate version is pinned in <mark>`windows/rust/Cargo.lock`</mark> (committed) and reviewed on upgrade. <mark>`cargo deny`</mark> or a license inventory check is recommended for the bundled scrcpy/platform-tools notices. 

- No new crate without stating why an existing dependency or the standard library cannot do it. 

Page **18** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **6. Platform mapping: macOS / Linux → Windows** 

Every platform-specific behaviour on the Mac or Linux app has a Windows decision below. "Owner" is the track that implements it; UI copy/flow belongs to Track B. This table is the checklist for `A0` (audit) and for <mark>`windows/docs/PLATFORM.md` .</mark> 

|**#**|**Concern**|**macOS (existing)**|**Linux (existing)**|**Windows decision**|**Owner**|
|---|---|---|---|---|---|
|1|Credential<br>storage|Keychain|desktop keyring (as<br>implemented in<br>`linux/`)|**Windows Credential Manager**via `keyring`3 `windows-`<br>`native`;keep `CNDW`v1 payload compatibility so an<br>existing paired phone credential migrates; DPAPI<br>CurrentUser underlies it; zeroize buffers|A (`A1`)|
|2|Preferences|UserDefaults|settings<br>file/GSettings|Typed`AppSettings` → JSON at<br>`%APPDATA%\Conduit\settings.json`(non-secret<br>only); atomic write; schema version|A (`A1`)|
|3|App data / cache|`~/Library/Appli`<br>`cation Support`,<br>Caches|XDG dirs|`%APPDATA%\Conduit` (settings),<br>`%LOCALAPPDATA%\Conduit` (cache, sanitized logs); no<br>user content in cache except optional thumbnails under<br>a clearly named dir, cleared on demand|A (`A1`)|
|4|adb discovery &<br>spawn|PATH / bundled;<br>POSIX spawn|PATH / bundled|`locate_adb`:exe dir,`windows/rust` bundled path,<br>`PATH`,`%ANDROID_HOME%`/`%ANDROID_SDK_ROOT%`<br>platform-tools; every spawn`CREATE_NO_WINDOW`; child<br>in a Job Object so nothing outlives the app|A (`A1`)|
|5|Stop / restart<br>process|POSIX signals|POSIX signals|Graceful window close (`WM_CLOSE`)→ wait →`taskkill`<br>`/PID <pid>` without`/F`→ wait →`/F`only as last resort;<br>never kill by image name; job-object kill on exit|A (`A1`)|
|6|Clipboard|NSPasteboard,<br>concealed types|GTK clipboard|Win32 clipboard (`arboard` 3) with exclusion formats on<br>**every**write:<br>`ExcludeClipboardContentFromMonitorProcessing`,<br>`CanIncludeInClipboardHistory = 0`,<br>`CanUploadToCloudClipboard = 0`;read text +<br>images; change token; never persist|A (`A1`)|
|7|Alerts UI|NSPanel toasts,<br>never<br>UNUserNotification<br>Center|in-app overlay<br>windows|Native non-activating overlay host (`WS_EX_NOACTIVATE`,<br>`WS_EX_TOOLWINDOW`,`WS_EX_TOPMOST`,no taskbar<br>button, click-through where required) + in-window alert<br>views;**never**content-bearing system toasts; optional<br>generic system toast off by default (P3-14)|A (`A4`)<br>+ B<br>(`B3`)|
|8|Calls panel|CallToastController|overlay|Same native overlay host with Call presentation; ringing<br>panel persists until ring ends or closed; never shows<br>caller identity (phone does not share it)|A (`A4`)<br>+ B<br>(`B3`)|
|9|Loopback<br>listeners|127.0.0.1|127.0.0.1|Bind`127.0.0.1` only (ADB bridge proxy, local IPC). No<br>inbound firewall prompt because loopback only — if a<br>prompt ever appears, that is a bug|A (`A5`)|
|10|LAN interfaces|`getifaddrs`|`getifaddrs`|`GetAdaptersAddresses` (via `if-addrs`or `windows-`<br>`sys`): addresses, names, adapter LUIDs; filter RFC 1918 /<br>link-local / ULA; used for QR pairing and diagnostics|A (`A2`)|
|11|mDNS advertise|Bonjour /<br>Network.framewor<br>k|avahi|`mdns-sd` 0.22 pure-Rust responder/browser for<br>`_conduit._tcp` with the same rotating HMAC tag<br>format as core|A (`A2`)|
|12|Gateway,<br>upstream hops|routing table probe|netlink/proc|`GetAdaptersAddresses` + `GetBestRoute2`/<br>`GetIpForwardTable2` to find the default gateway for<br>the current network; TTL 2–4 upstream probing stays<br>shared in core|A (`A2`)|

Page **19** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**#**|**Concern**|**macOS (existing)**|**Linux (existing)**|**Windows decision**|**Owner**|
|---|---|---|---|---|---|
|13|Ethernet cable<br>binding|`IP_BOUND_IF`on<br>the socket|not implemented<br>(Mac only so far)|Bind each Conduit socket to the chosen interface<br>(`IP_UNICAST_IF` / `IPV6_UNICAST_IF` plus source-<br>address bind); verify it actually forces the cable on a<br>dual-homed Windows box — record limits honestly (see<br>risk R-07)|A (`A2`)|
|14|BLE|CoreBluetooth|BlueZ|WinRT`BluetoothLEAdvertisementWatcher`/ GATT<br>client via the`windows` crate, capability-gated on<br>adapter presence; same rotary tag format as core|A (`A2`)|
|15|Tray|NSStatusItem|StatusNotifierItem|`Shell_NotifyIcon` (NOTIFYICON_VERSION_4) on a<br>message-only window; left-click toggles workspace,<br>right-click menu (Open, Mirror, Clipboard sync,<br>Connect/Disconnect, Quit); survives Explorer restart<br>(`TaskbarCreated`); two icon states<br>(connected/disconnected)|A (`A4`)<br>+ B<br>(`B1`)|
|16|Global hotkeys|Carbon<br>`RegisterEventHo`<br>`tKey`|XDG portal /<br>keybinds|`RegisterHotKey` on a dedicated message-loop thread;<br>report conflicts honestly (registration failure surfaces in<br>Settings); default set matches Mac; chords use<br>Ctrl/Alt/Shift/Win|A (`A4`)<br>+ B<br>(`B7`)|
|17|Single instance|app lifecycle /<br>socket|abstract socket|Named mutex(`Local\Conduit…`)+ a second-instance<br>signal (registered window message +`WM_COPYDATA`or<br>named pipe) to forward CLI args/deep links to the<br>running instance|A (`A4`)|
|18|Start on login|Login item /<br>LaunchAgent|XDG autostart|HKCU`…\Run` entry toggled by Settings, removed on<br>uninstall; no elevation|A (`A4`)<br>+ B<br>(`B4`)|
|19|Window<br>operations (PC<br>Mode / app<br>windows)|Accessibility + AX|X11/wlroots/portal|`EnumWindows`,`GetWindowLongPtr`,`SetWindowPos`,<br>`ShowWindow`,`SetForegroundWindow` (with foreground-<br>lock mitigation), DWM cloaking check,<br>`IVirtualDesktopManager::IsWindowOnCurrentVir`<br>`tualDesktop`;never touch windows of elevated<br>processes unless elevated|A (`A6`)|
|20|Monitors / DPI|NSScreen|GDK monitors|`EnumDisplayMonitors` + `GetMonitorInfoW`(work<br>area, not full bounds) + per-monitor DPI awareness v2 in<br>the runner manifest;`WM_DPICHANGED` handled; Flutter<br>logical pixels stay in sync|A (`A4`)<br>+ B<br>(`B1`)|
|21|Native file dialogs|NSOpenPanel /<br>NSSavePanel|GTK FileChooser|`IFileOpenDialog` / `IFileSaveDialog`(COM) from<br>`conduit_host` over the contract(`pickFile`,<br>`pickFolder`,`saveFile`)— no Flutter plugin, no Dart<br>shell-outs|A (`A4`)|
|22|scrcpy launch|fork/exec + env +<br>signals|subprocess|`CreateProcessW` with`CREATE_NO_WINDOW`+ Job<br>Object; env without`SDL_MAC_BACKGROUND_APP`; stderr<br>captured (never phone content); window tracked by<br>PID/title; uses bundled scrcpy v5.0.1|A (`A5`)|
|23|Screen capture|ScreenCaptureKit|PipeWire portal|`Windows.Graphics.Capture`(window/monitor pickers<br>via`GraphicsCapturePicker`needs an HWND) with<br>DXGI Desktop Duplication fallback; cursor toggle; never<br>capture secure/protected surfaces|A (`A7`)|
|24|Video<br>decode/encode|VideoToolbox|VA-API|Media Foundation (`IMFDXGIDeviceManager`+ H.264<br>decoder MFT with D3D11VA, hardware H.264 encoder<br>MFT); software fallback; feature-flag gated (P3-05)|A (`A7`)|
|25|Phone sound / PC<br>audio|CoreAudio|PipeWire/Pulse|WASAPI playback for phone sound; WASAPI loopback<br>capture for Remote PC audio (if enabled); mute/volume<br>tied to device volume|A (`A7`)|

Page **20** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**#**<br>26|**Concern**<br>Input injection<br>(Remote PC)|**macOS (existing)**<br>CGEvent|**Linux (existing)**<br>uinput / portal|**Windows decision**<br>`SendInput` (scancode keys, relative + absolute mouse,<br>Unicode text); honest limits: UIPI blocks input to<br>elevated windows and secure desktop cannot be<br>injected|**Owner**<br>A (`A7`)|
|---|---|---|---|---|---|
|27|DND / Focus state|Focus modes|(none)|`SHQueryUserNotificationState` (quiet hours /<br>presentation / full-screen) to suppress or queue overlay<br>alerts; setting to choose "suppress" vs "queue"|A (`A4`)<br>+ B<br>(`B3`)|
|28|Now Playing /<br>media keys|MPNowPlayingInfo<br>Center|MPRIS|Phone media exposed to**SMTC**<br>(`SystemMediaTransportControls` +<br>`MediaPlaybackItem` metadata only when metadata is<br>already allowed by the phone); hardware media keys<br>routed to phone player; P3-17|A (`A4`)|
|29|Power / suspend|NSWorkspace<br>sleep/wake|logind|`WM_POWERBROADCAST` +<br>`PowerRegisterSuspendResumeNotification`;<br>reconnect on resume, pause polling while asleep;<br>`SetThreadExecutionState(ES_SYSTEM_REQUIRED)`<br>only while actively mirroring (user-visible, optional)|A (`A4`)|
|30|Share / shell<br>integration|Share extension,<br>Services, Finder|xdg desktop entries|MSIX sparse package /`IExplorerCommand`+ registry-<br>free or per-user verbs; Share target via<br>`DataTransferManager`/Share contract; Send To + jump<br>lists; P3-01/02/10|A (`A9`)<br>+ B<br>(`B8`)|
|31|Explorer mount|NetFS /<br>FileProvider|FUSE<br>(`linux/crates/c`<br>`onduit-fuse`)|**No WebDAV mount.**Cloud Files API (cfapi) sync root for<br>`/sdcard` (P3-03, gated). Files remain reachable through<br>the app's Files screen and "Send to phone" in every<br>release|A (`A9`)<br>+ B<br>(`B5`)|
|32|Secure secrets<br>gate|Secure Enclave /<br>Touch ID (where<br>present)|(none)|Optional Windows Hello (`UserConsentVerifier`) +<br>DPAPI-protected vault for sensitive actions (unpair, view<br>paired devices, toggle wireless); never required for the<br>normal flow (P3-04)|A (`A9`)<br>+ B<br>(`B4`)|
|33|Logs|OSLog (sanitized)|journald|Size-rotated sanitized log files under<br>`%LOCALAPPDATA%\Conduit\logs`;no content, no<br>serials, no tokens; "Copy diagnostics" strips per-user<br>paths; delete-on-demand|A (`A1`)|
|34|Build / run|`run-macos.sh`|`run-linux.sh`|`scripts/check-toolchain.ps1`,`scripts/build-`<br>`windows.ps1`,`scripts/run-windows.ps1`,<br>`scripts/test-windows.ps1`; same commands in CI|A (`A0`,<br>`A8`)|
|35|Packaging|DMG|Arch/Fedora/Debia<br>n packages|Inno Setup installer (per-user, no admin by default) +<br>portable zip; MSIX optional later (P3-19); GPL-3.0-or-<br>later notices + scrcpy/font/license files|A (`A8`)|

Page **21** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **7. Feature inventory and backlog** 

#### **7.1 How to read this section** 

- Every feature has an ID ( <mark>`W-Pn-NN`</mark> ), an owner pair ( <mark>`Track` )</mark> , a primary prompt, and a done-when statement. **A feature is done only when both halves are true** where two halves are named: the Rust/platform half ( `A` ) and the UI/fake half ( `B` ), each with its own tests. Until then its status is <mark>`partial`</mark> . 

- **Phases: P0** foundation (must land first) · **P1** core daily-driver loop (connect, see, copy, file, mirror) · **P2** full parity with <mark>`main`</mark> · **P3** Windows-exclusive features (new value, gated). 

- **Gated** items in P3 are time-boxed and must not block parity or a 1.0 release. **Stretch** items are candidate post1.0 work; build only if P0–P2 and the non-stretch P3 items are done. 

- Status lives in <mark>`windows/docs/PORTING-STATUS.md`</mark> and is updated by the owner at the end of every session. Status values: <mark>`todo`</mark> → <mark>`in progress`</mark> → <mark>`fake-ready`</mark> (UI works on <mark>`FakeConduitApi` )</mark> → <mark>`rust-ready`</mark> (backend + contract implemented and unit-tested) → <mark>`live-verified`</mark> (works on a real Windows machine with the real phone, recorded in <mark>`windows/docs/WINDOWS-LIVE-CHECK.md` )</mark> → <mark>`done` .</mark> 

- Every P1/P2 feature follows the **One Conduit** flow contract ( <mark>`docs/design/2026-12-25-one-conduitplan.md` )</mark> unless this document says Windows differs. Windows never removes a feature the Mac has. 

#### **7.2 Phase 0 — Foundation** 

|**ID**|**Feature**|**Done when**|**Track · Prompt**|
|---|---|---|---|
|**W-P0-01**|**Bootstrap ****`windows/`**<br>**on ****`main`**|Branch`win/bootstrap` created from`main`;`windows/` checked out from<br>`origin/windows`(only `windows/`); builds are reproducible; PR merged with all<br>existing gates (Rust, Android, Swift, Xcode, Linux) still green;`win/platform`and<br>`win/ui`branch from the merge.|Either ·`Z0`|
|**W-P0-02**|**Bridge Contract v1**<br>**frozen**|`windows/docs/BRIDGE-CONTRACT.md` mirrors §9;<br>`windows/lib/bridge/conduit_api.dart` + `models.dart` compile under<br>`flutter analyze`; `FakeConduitApi` implements every member (compiles,<br>scenarios run);`RustConduitApi` skeleton compiles;`conduitApiVersion ==`<br>`1`; changelog has entry "v1 frozen (date, both names)".|B leads ·`B0`; A<br>reviews in`A0`/`A3`|
|**W-P0-03**|**Repo integration &**<br>**docs**|`.gitignore`covers `/windows/build/`,`/windows/.dart_tool/`,<br>`/windows/rust/target/`, generated ephemeral files;`windows/README.md`<br>rewritten for Windows-only build (remove "verified on a dev Mac" framing);<br>`windows/CLAUDE.md`updated with contract boundaries and overlay-alert rule;<br>root`README.md`,`AGENTS.md`,`CLAUDE.md`,`docs/HANDOFF.md` mention the<br>Windows host in one consistent paragraph (AGENTS + CLAUDE identical);<br>`PORTING-STATUS.md`reset to the new backlog.|A ·`A0`|
|**W-P0-04**|**Baseline audit +**<br>**Windows CI green**|`windows`job in `ci.yml` runs on`windows-latest`:host`cargo test`, `flutter`<br>`analyze`, `flutter test` (fake), `scripts/build-windows.ps1 -Zip`;a real<br>Windows 11 machine smoke-run recorded in`PORTING-STATUS.md`;every<br>`conduit-ffi`export mapped to "bridge has it / missing / new on main"; first<br>green run linked.|A ·`A0`(+ B for fake<br>tests in`B0`)|
|**W-P0-05**|**Reproducible**<br>**toolchain**|`scripts/check-toolchain.ps1`validates Flutter (pinned), Rust stable MSVC,<br>Visual Studio Build Tools (Desktop C++), CMake/Ninja via VS, optional Inno<br>Setup, scrcpy fetch;`README.md` has a clean-machine quick start;`fetch-`<br>`scrcpy-windows.ps1`verifies SHA-256 and fails closed.|A ·`A0`|

#### **7.3 Phase 1 — Core daily-driver parity (P1)** 

The exit criterion for P1 is the **M3 demo** ( `I1` ): on a clean Windows 11 PC with the installed build and a paired phone, a user can connect (USB, then Wi-Fi), see alerts, copy text both ways, browse and transfer files, open apps, mirror the screen with control, and the app lives in the tray. 

Page **22** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**ID**|**Feature**|**Done when (both halves)**|**Track · Prompt**|
|---|---|---|---|
|**W-P1-01**|**Transport session &**<br>**connection state**|Bridge exposes`ConduitClient` lifecycle: connect/disconnect, USB-first with Wi-Fi<br>failover, route and transport mode, route hold,`probe_now`,ping,`SessionSnapshot`<br>+ `subscribe_session`+ `session_epoch` (coalesced, latest wins). UI shows honest<br>states (searching USB / connecting / online USB / online Wi-Fi / paired-offline / no<br>phone) and Home + tray reflect them. Unit tests cover mapping of every core state;<br>fake scenarios cover each UI state.|A`A3`· B`B1`,`B2`|
|**W-P1-02**|**Pairing &**<br>**credentials (single**<br>**phone)**|Code-over-USB and QR pairing work on Windows (QR rendered in Flutter from<br>payload; code entered in UI; credentials stored via Credential Manager;`CNDW`v1 read<br>compatibility); pairing progress and errors are typed; forget/unpair removes the<br>credential; no secret is ever logged. Tests: cred round-trip, corrupt payload, wrong<br>code, timeout, cancel.|A`A1`,`A3`· B`B4`|
|**W-P1-03**|**Clipboard sync**|Text and image clipboard sync both directions honoring the toggle and the exclusion<br>formats on every write; concealed/secret copy is never uploaded; "copied to phone /<br>copied from phone" feedback is metadata only; Windows change token prevents<br>echo loops. Tests: exclusion formats present, echo suppression, concealed skip,<br>oversized payload.|A`A1`,`A3`· B`B2`|
|**W-P1-04**|**Alerts & calls**|Notifications stream (list + updates + dismiss + dismiss-all + test alert), live/stale<br>states, sensitive-app hiding, OTP extraction surfaced as a tap-to-copy affordance<br>(never logged), quiet/silent section; native overlay host shows toasts and the call<br>panel (Answer/Decline) without stealing focus and with actions wired back; call<br>identity never shown. Fake scenarios + widget tests for list states and overlay<br>presentation model; native host unit tests where pure.|A`A3`,`A4`· B`B3`|
|**W-P1-05**|**Files**|Browse`/sdcard` with the shared path jail, list dirs lazily,<br>breadcrumbs/download/upload with progress and cancel, transfer history,<br>thumbnails for images, media tabs; errors (permission, not found, disconnected) are<br>typed; destructive actions confirm; root-protection rules enforced in host tests. Fake<br>file tree covers empty/large/permission-denied.|A`A3`· B`B5`|
|**W-P1-06**|**Apps**|Installed apps with icons, search/filter, launch, force-stop, app info, uninstall, install<br>APK (file picker via host; package name validation; failure reasons mapped). All app-<br>level adb calls go through paired-serial rules. Fake catalog tests.|A`A3`· B`B5`|
|**W-P1-07**|**Mirror & Camera**<br>**via scrcpy**|Bundled scrcpy v5.0.1 verified; start/stop mirror over USB (and Wi-Fi when available)<br>with no console window, no leftover processes, environment with<br>`SDL_MAC_BACKGROUND_APP`removed; mirror presets (size/bitrate/fps), rotation,<br>screen power, keep-awake; camera start/stop and recording with graceful<br>finalization; user choices persist and sensitive ones (camera light) do not; a mirror<br>session state stream drives UI.|A`A5`· B`B6`|
|**W-P1-08**|**Encrypted ADB**<br>**bridge**|Core ADB bridge exposed over the tunnel with local proxy bound to`127.0.0.1`only;<br>start/stop/status; no 5555 involvement yet (that is`W-P1-07`/`W-P2-09` wireless); UI<br>toggle + status. Host test asserts bind address.|A`A5`· B`B6`|
|**W-P1-09**|**Shell: tray, hotkeys,**<br>**single instance,**<br>**window**|Tray icon with states and menu; close-to-tray and start-minimized preferences;<br>global hotkeys registered with conflict reporting; second launch focuses the existing<br>instance; deep links (`conduit://`)forwarded; main window remembers<br>size/position on the work area; per-monitor DPI correct.|A`A4`· B`B1`|
|**W-P1-10**|**Settings, prefs,**<br>**looks**|All settings sections exist and persist (`AppSettings`): General, Connection, Alerts,<br>Files, Mirror & Camera, Keyboard shortcuts, Appearance (Pixel or Liquid Glass —<br>same flow, user-selected look), About/Diagnostics. Restart restores state; corrupt<br>prefs fall back safely; no secrets in prefs. Widget tests for each section + fake<br>persistence.|A`A1`,`A4`· B`B1`,<br>`B4`,`B7`|
|**W-P1-11**|**Home, telemetry,**<br>**Now Playing**|Home shows connection, battery, quick actions/tiles, storage summary, active call<br>state; telemetry stream (battery, charging, signal, network) mapped safely; Now<br>Playing card with play/pause/next/previous/seek driven by player RPCs where<br>available on`main` (if a player RPC is missing in core, hide the control, do not<br>reimplement). Fake telemetry covers charging/battery/offline.|A`A3`· B`B2`|
|**W-P1-12**|**Handoff & share**<br>**basics**|Phone-to-PC handoff events surfaced (open link/file on PC) and PC-to-phone "send<br>text/link to phone" works; share sheet from phone handled with the same consent<br>model as Mac (`share.rs`); unknown share types ignored safely; no content<br>persisted.|A`A3`· B`B2`,`B5`|

Page **23** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

#### **7.4 Phase 2 — Full parity with** **`main` (P2)** 

P2 closes every remaining gap between the Windows app and the feature set of <mark>`main`</mark> (including the December additions listed in §3.3). At the end of P2 the One Conduit table holds for Mac, Linux **and** Windows: every feature exists on all three, in the same flow, with either look. 

|**ID**|**Feature**|**Done when (both halves)**|**Track · Prompt**|
|---|---|---|---|
|**W-P2-01**|**Multi-phone roster &**<br>**switching**|`phones.rs` surface bridged: list paired phones with label, id, last seen,<br>connection state; switch active phone; rename; forget (DPAPI/credential<br>delete); per-phone connection state keeps updating; UI roster in<br>Home/Settings; switching mid-session is safe (disconnect old, connect new).<br>Tests for empty/one/many, removed-active fallback.|A`A3`· B`B4`|
|**W-P2-02**|**Zero-click USB pairing**<br>**& USB presence**|`usb_pair.rs` and `subscribe_usb_presence` bridged: plugging a phone with<br>the companion + USB debugging + "never turned wireless off" rule triggers the<br>offer, SAS confirmation UI, accept/decline with timeout; serial matched via<br>paired-serial rules only. Fake scenarios for offer/timeout/decline.|A`A3`· B`B4`|
|**W-P2-03**|**Discovery, gateway,**<br>**upstream hops, cable**<br>**binding**|mDNS answer/query and`sys.lan`hosts, gateway detection, TTL 2–4<br>upstream hop probing trigger,`set_cable_interface` / `redial_when_idle`<br>/ `lan_local_address` bridged; Windows adapter picker in Settings › "Use the<br>network cable" (off by default) with honest status; unit tests for adapter<br>selection; live-verify on a dual-homed Windows machine or document the<br>limitation.|A`A2`· B`B4`|
|**W-P2-04**|**BLE finder & tags**|`ble.rs` bridged; WinRT BLE watcher/advertiser as needed; BLE-delivered LAN<br>addresses and finder/tag flows surfaced; capability flag when no Bluetooth LE<br>adapter; degrade honestly.|A`A2`· B`B4`|
|**W-P2-05**|**Guided phone setup &**<br>**grants**|Phone setup RPCs bridged: companion installed/version check, Notification<br>access, All Files Access, Restricted Settings (Android 15/16), USB debugging,<br>battery optimisation hint; a step-by-step checklist that re-checks live and<br>explains each fix; bundled or linked APK install path with clear source. Honest<br>UI when a grant is missing (invariant 17).|A`A3`· B`B4`|
|**W-P2-06**|**Surfaces, live**<br>**input/typing, media**<br>**clock**|`surfaces.rs`,live input (`media.touch`,`media.scroll`, `media.key`,<br>`media.text`,`media.edit`)and`media.clock` bridged where the Mac/Linux<br>apps use them; coordinate mapping for surface frames and input events,<br>tested with synthetic surfaces in fake mode; no input injection into the phone<br>without an active, user-visible session.|A`A3`(core bridge)<br>+`A7`(presentation)<br>· B`B6`|
|**W-P2-07**|**PC Mode (full)**|scrcpy virtual display + native host services: PC Mode window(s), taskbar, start<br>menu/app drawer, tiling/snap, window controls via Win32, quick settings<br>levels (volume/brightness), keep-awake while active, clean teardown, multi-<br>monitor placement (basic in P2; advanced DPI in P3-12). App windows launch<br>separate manageable windows. Live-verified on Windows 11 with the V2437<br>or equivalent.|A`A6`· B`B6`|
|**W-P2-08**|**App windows & Game**<br>**Mode**|Open individual phone apps in their own windows; Game Mode<br>(keyboard/mouse mapping, true-mouse option, fullscreen) uses the existing<br>scrcpy patches/options and the Windows host window loop; exit Game Mode<br>reliably; no stuck pointer capture.|A`A6`· B`B6`|
|**W-P2-09**|**Wireless scrcpy**<br>**hardened**|Arm/re-arm adbd 5555 over the encrypted bridge (or the paired TLS Wireless<br>debugging port when cable-free), reusing 5555 if already open, never closing it<br>on disarm, never`adb connect <ip>:5555`;status UI explains what is<br>missing; serial-matched and verified; integrates with Shizuku rules. Unit tests<br>for command builders; live-verify.|A`A5`· B`B6`|
|**W-P2-10**|**Remote PC (phone**<br>**controls this PC)**|`remote_pc.rs` bridged plus host services: capture the selected<br>monitor/window, encode, stream to the phone; inject mouse/keyboard via<br>`SendInput`;explicit consent per session with a visible "Remote PC active"<br>indicator and one-click stop; UAC/elevated windows limitation explained<br>honestly. Works with phone as controller on the same LAN/USB.|A`A7`· B`B6`|

Page **24** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**ID**|**Feature**|**Done when (both halves)**|**Track · Prompt**|
|---|---|---|---|
|**W-P2-11**|**Level controls (PC**<br>**Mode quick settings)**|Volume and brightness sliders for PC Mode and mirror use the core/device<br>levels; disabled honestly when the phone reports they are unavailable; Wi-<br>Fi/Airplane quick toggles refused while the PC is on the phone's hotspot (same<br>rule as Mac).|A`A6`· B`B6`|
|**W-P2-12**|**Command search,**<br>**theme studio,**<br>**shortcut editor**|Ctrl+K / search-everything palette across screens, settings and actions; Theme<br>Studio with live preview and user theme library asset persistence; keyboard<br>shortcut editor writes`AppSettings`and re-registers hotkeys with conflict<br>feedback; matches`main`'s flow.|A`A4`(hotkeys) · B<br>`B7`|
|**W-P2-13**|**Diagnostics panel**|`runDiagnostics()` from `conduit_host`:adb path/version, scrcpy<br>presence/hash, companion version, tunnel status, permissions, adapters (no<br>IPs unless user copies), Windows version/capabilities; "Copy diagnostics"<br>produces sanitized text; Problems list from core (`problems` surface) surfaced.<br>No network calls.|A`A8`· B`B4`|

#### **7.4.1 P2 feature notes (non-normative guidance)** 

- **Multi-phone is cross-cutting.** Every domain in the contract that is per-phone (session, notifications, clipboard, files, apps, mirror) must carry or default to the active phone id. The contract models this from day 1 ( <mark>`PhoneId`</mark> is a <mark>`String`</mark> on session-scoped calls) so adding multi-phone in P2 is not a contract break. 

- **Zero-click USB pairing security.** The offer only appears for a phone whose USB serial passes the paired-serial rules and whose <mark>`pm path com.conduit.companion`</mark> succeeds; acceptance requires the 6-digit SAS match shown in both UIs; TTL 120 s. Never auto-accept. 

- **PC Mode is the highest-risk P2 item.** Reuse scrcpy's <mark>`--new-display` /</mark> virtual display support exactly as the Linux host does ( <mark>`linux/crates/conduit-mirror`</mark> is the reference); do not invent a new mirror protocol. If PC Mode slips, everything else in P2 still ships and the PC Mode tile says "not available on this build" rather than faking it. 

- **Remote PC is opt-in every session** , with an unmistakable indicator on the PC and phone. Input injection never runs without a live, consented Remote PC session. 

#### **7.5 Phase 3 — Windows-exclusive features and enhancements (P3)** 

These are features that do **not** exist on the Mac or Linux apps. They are the reason a Windows user picks Conduit over a phone-link tool. They are grouped by delivery confidence: 

- **Ship** — planned for the 1.0 release after P2, time-boxed. 

- **Gated** — built only if P0–P2 are done and the item fits the schedule; each has a spike first and may be cut without affecting 1.0. 

- **Stretch** — candidate post-1.0 work; requires a successful spike and must not destabilise core features. 

- **Candidate** — recorded for completeness; not scheduled. 

|**ID**|**Feature**|**Type**|**Track · Prompt**|
|---|---|---|---|
|W-P3-01|Explorer "Send to phone" (context menu, Send To, multi-<br>select)|Ship|A`A9`· B`B8`|
|W-P3-02|Windows Share target|Gated (needs MSIX)|A`A9`· B`B8`|
|W-P3-03|Cloud Files API phone drive (cfapi)|Gated|A`A9`· B`B5`|
|W-P3-04|Windows Hello + DPAPI pairing vault|Ship|A`A9`· B`B4`|
|W-P3-05|Media Foundation / D3D11VA decode path (no-adb mirror,<br>camera)|Gated|A`A7`· B`B6`|
|W-P3-06|Phone camera as Windows virtual webcam|Stretch (Win11)|A`A7`· B`B6`|

Page **25** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**ID**|**Feature**|**Type**|**Track · Prompt**|
|---|---|---|---|
|W-P3-07|XInput controller forwarding + Game Mode profiles|Gated|A`A9`· B`B6`|
|W-P3-08|`conduit-cli` automation tool|Ship|A`A8`|
|W-P3-09|Focus Assist / DND-aware alerts|Ship|A`A4`· B`B3`|
|W-P3-10|Jump lists, taskbar overlay icon, thumbnail toolbar|Ship|A`A9`· B`B8`|
|W-P3-11|Windows.Graphics.Capture recording & screen capture →<br>phone|Gated|A`A7`· B`B6`|
|W-P3-12|Multi-monitor & per-monitor-DPI PC Mode|Gated|A`A6`· B`B6`|
|W-P3-13|First-run onboarding + bundled companion APK|Ship|A`A1`· B`B8`|
|W-P3-14|Optional privacy-safe generic system toasts (off by default)|Ship|A`A4`· B`B3`|
|W-P3-15|Power/suspend awareness + keep-awake during mirroring|Ship|A`A4`· B`B2`|
|W-P3-16|Remote PC GPU pipeline (DXGI Duplication + MF hardware<br>encode)|Gated|A`A7`· B`B6`|
|W-P3-17|SMTC integration (phone Now Playing in Windows media<br>controls + media keys)|Ship|A`A4`· B`B2`|
|W-P3-18|BLE proximity lock|Stretch|A`A9`· B`B4`|
|W-P3-19|MSIX packaging + winget manifest|Gated (enables P3-<br>02)|A`A8`|
|W-P3-20|Windows 11 Widgets board tile (battery, connection,<br>unread count)|Candidate|—|

##### **W-P3-01 — Explorer "Send to phone"** 

- **What:** right-click one or more files/folders in Explorer (and the classic **Send To** menu) → **Send to Conduit** , which uploads them to the active phone's default incoming folder ( <mark>`/sdcard/Download/Conduit`</mark> by default, configurable) with progress visible in the app's transfers/Activity. Dragging files onto the running app window does the same. 

- **Implementation:** a small COM <mark>`IExplorerCommand` /</mark> <mark>`IExecuteCommand`</mark> shim (or Send-To shortcuts in <mark>`%APPDATA%\Microsoft\Windows\SendTo`</mark> for the first cut) that forwards paths to the single running instance / <mark>`conduit-cli` ;</mark> no console window; multi-select supported; per-user registration; removed by the uninstaller. 

- **Done when:** selecting N files uploads all to the active phone with per-file progress and cancellation; a disabled setting hides the verb; no upload without a connected paired phone (honest error); paths with spaces and Unicode work; removing the app removes every registry/shortcut entry; unit tests cover argument parsing and the transfer queue. 

- **Privacy:** file contents go only over the tunnel; Explorer's "Recent" and Windows Search are untouched. 

- **Track:** A `A9` · B `B8` . 

##### **W-P3-02 — Windows Share target** 

- **What:** Conduit appears in the Windows Share sheet (Edge, Photos, Snipping Tool, File Explorer, etc.): shared links/text open the "Send to phone" composer prefilled; shared files are queued for upload after the user confirms in-app. 

- **Implementation:** <mark>`DataTransferManager`</mark> Share contract via MSIX package identity ( <mark>`ShareTarget`</mark> extension) — therefore gated on W-P3-19. If MSIX is cut, this item is cut with it. 

- **Done when:** the Share sheet lists Conduit on Windows 11; text/URI/files arrive in the composer; nothing is uploaded before confirmation; no content is logged; package manifest validates. 

- **Track:** A `A9` · B `B8` . 

Page **26** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

##### **W-P3-03 — Cloud Files API phone drive (cfapi)** 

- **What:** an Explorer-visible sync root per paired phone (e.g. "Conduit — Pixel" under "This PC") backed by <mark>`/sdcard` ,</mark> using the Windows Cloud Files API ( <mark>`cfapi.dll` )</mark> : directory enumeration and metadata as placeholders, hydration on open, write-back upload, delete/rename with the same <mark>`/sdcard`</mark> jail rules, "Free up space" support, offline state clear. 

- **Why not WebDAV:** Windows WebClient disables Basic auth over HTTP by default, so a loopback HTTP WebDAV mount is not dependable; cfapi is in-box user-mode on Windows 10 1809+ / 11 (ADR-005). 

- **Done when:** a spike proves <mark>`CfRegisterSyncRoot`</mark> + placeholder callbacks work unpackaged (or documents the packaging requirement and gates it on MSIX); browsing, opening and saving files round-trip to the phone; disconnect shows a clear offline state; unpair deletes the sync root and cache; unit tests cover callback mapping; cache directory holds hydrated files only and is cleared on unpair. 

- **Risks:** callback threading and error codes; Windows Search/Defender touching placeholders; hydration of huge files → stream with limits and cancellation. Time-box the spike to 3 working days; cut if not green. 

- **Track:** A `A9` · B `B5` (Files UI shows mount status and explains when unavailable). 

##### **W-P3-04 — Windows Hello + DPAPI pairing vault** 

- **What:** an optional lock over sensitive actions (reveal paired phone details, forget/unpair, turn Wireless Mode on/off, export diagnostics) protected by <mark>`UserConsentVerifier`</mark> (Hello PIN/biometric) with a DPAPI-encrypted (CurrentUser) vault record. Off by default; when Hello is unavailable the preference shows honestly disabled. 

- **Done when:** enabling requires a successful Hello verification; cancelling a verification leaves data intact and reports "cancelled"; the vault round-trips under DPAPI (Windows-only test); the lock can be turned off after verification; capability flag drives UI copy; no secret ever leaves the machine or the process. 

- **Track:** A `A9` · B `B4` . 

##### **W-P3-05 — Media Foundation / D3D11VA decode path** 

- **What:** a native mirror engine option that decodes the phone's H.264 stream with Media Foundation hardware MFT (D3D11VA), rendered directly via D3D11 into a window/texture, independent of scrcpy for the no-adb stream surfaces (screen + camera). Selected by <mark>`mirrorEngine = native | scrcpy`</mark> behind a feature flag; scrcpy stays the default for 1.0 (ADR-007). 

- **Done when:** a spike plays a synthetic H.264 elementary stream through hardware and software MFTs with correct colours and aspect ratio; a <mark>`Texture`</mark> registration path into Flutter is proven (runner + engine texture or child HWND); frame latency and CPU are measured against scrcpy on the same machine and recorded; missing MFT or unsupported profile falls back to scrcpy with a clear message; no crash on GPU device loss ( <mark>`DXGI_ERROR_DEVICE_REMOVED`</mark> → recreate/fallback). 

- **Track:** A `A7` · B `B6` (engine picker + diagnostics; controls unchanged). 

##### **W-P3-06 — Phone camera as Windows virtual webcam (Stretch)** 

- **What:** use the phone camera as a webcam in Windows apps (Teams, Meet, etc.), Windows 11 only, using a Media Foundation virtual camera registered by the app; user explicitly starts/stops it; visible indicator on both phone and PC. 

- **Gate:** requires a 2-day spike to confirm the virtual camera can be registered by our packaging (identity requirements). If not, stay Stretch. Never keep the camera open without a visible session. 

- **Track:** A `A7` · B `B6` . 

##### **W-P3-07 — XInput controller forwarding + Game Mode profiles** 

- **What:** when a mirror/Game Mode session is active, a connected Xbox/XInput controller on the PC drives the phone game (through scrcpy's gamepad/UHID support where available on the Android version, otherwise mapped to the existing Game Mode key map); per-app profiles remember mappings; controller 

Page **27** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

   - battery/connection shown in the Game Mode HUD. Windows Game Bar widget is a separate optional followup. 

- **Done when:** controller input reaches the phone in Game Mode with no stuck keys on disconnect (release all); profiles round-trip; capability flag when no controller/XInput unavailable. 

- **Track:** A `A9` · B `B6` . 

##### **W-P3-08 —** **`conduit-cli`** 

- **What:** a console binary built from the Windows Rust workspace over <mark>`conduit_host`</mark> + <mark>`conduit-ffi`</mark> for automation and testing: <mark>`status`</mark> , <mark>`devices`</mark> , <mark>`connect` ,</mark> <mark>`disconnect` ,</mark> <mark>`pair`</mark> (code flow), <mark>`send <paths>`</mark> , `ls` , <mark>`get`</mark> , `rm` (jailed), <mark>`clip get|set` ,</mark> <mark>`mirror [--record]`</mark> , <mark>`doctor` ,</mark> <mark>`diagnostics` ,</mark> with <mark>`--json`</mark> on read commands, documented exit codes, and <mark>`--help`</mark> on every command. 

- **Rules:** same paired-phone-only adb rules, same privacy rules (never print clipboard/notification content unless the user explicitly passes a flag for clipboard, and never log it), no telemetry, no console popups for child processes (CLI itself is a console app). 

- **Done when:** <mark>`conduit-cli doctor`</mark> runs on a clean machine and reports every dependency; integration tests cover argument parsing and error/exit codes; <mark>`status --json`</mark> is machine-parseable; <mark>`send`</mark> uses the same transfer engine as the app; README section documents every command. 

- **Track:** A `A8` . 

##### **W-P3-09 — Focus Assist / DND-aware alerts** 

- **What:** read Windows' notification state ( <mark>`SHQueryUserNotificationState` )</mark> and let the user choose how overlay alerts behave during Focus/quiet hours, presentation mode, full-screen apps, or locked session: **deliver** , **queue** (default: show a subtle count and a "while you were away" section in Alerts), or **suppress** . Calls still surface unless the user turns that off. The phone's own DND/silent flag continues to be honoured by the notification model. 

- **Done when:** every <mark>`QUERY_USER_NOTIFICATION_STATE`</mark> value maps to a documented behaviour with unit tests; fake scenario simulates each state; live-verify by toggling Focus Assist; queued alerts are not lost and the UI explains why nothing popped. 

- **Track:** A `A4` · B `B3` . 

##### **W-P3-10 — Jump lists, taskbar overlay icon, thumbnail toolbar** 

- **What:** taskbar jump list for Conduit with tasks (Open Conduit, Mirror phone, Send file…, Settings) and a "Recent" category only if it contains no phone content; taskbar overlay icon reflecting connection state (connected / searching / problem) with tooltip; thumbnail toolbar buttons on the taskbar preview (e.g. Mirror, Stop mirror) when relevant. Requires an explicit AppUserModelID set in the installer shortcut and runner. 

- **Done when:** tasks work whether the app is running or not (launch → single instance forwards the action); overlay icon appears/disappears with state and is cleared on exit; AUMID is consistent between runner, installer, toast manager and jump list; uninstall removes shortcuts; widget/fake tests cover icon state mapping. 

- **Track:** A `A9` · B `B8` . 

##### **W-P3-11 — Windows.Graphics.Capture recording & screen capture → phone** 

- **What:** two user-initiated flows: (a) **Record** a mirror/PC Mode window, another window, or a monitor to an MP4 (H.264 via Media Foundation Sink Writer, optional WASAPI loopback audio off by default) into <mark>`Videos\Conduit`</mark> with pause/stop and a tray indicator; (b) **Capture screen → phone** , a snapshot of a chosen monitor/window/region sent to the phone as an image after confirmation. Never runs in the background; no secure/protected content capture. 

- **Done when:** a 30 s 1080p recording is playable and correctly timed; cancel/stop always finalises or deletes the partial file; the capture picker is invoked with a valid HWND; no frame data outside the capture session; UI shows capture state; fake mode simulates the timeline. 

Page **28** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

##### **• Track:** A `A7` · B `B6` . 

##### **W-P3-12 — Multi-monitor & per-monitor-DPI PC Mode** 

- **What:** choose which monitor hosts each PC Mode window / virtual display; remember the layout per phone; drag across monitors with different DPI without blur or wrong bounds; virtual display size presets matched to the chosen monitor's pixel size; use work areas (not raw bounds) for tiling and snapping; multi-monitor taskbar behaviour. 

- **Done when:** movement and resize between 100% and 150%/200% monitors produces crisp output and correct hit testing; layouts restore after restart and when monitors disconnect (fallback to primary); live-verified on a two-monitor mixed-DPI machine. 

- **Track:** A `A6` · B `B6` . 

##### **W-P3-13 — First-run onboarding + bundled companion APK** 

- **What:** when no settings exist (or from Settings → "Run setup again"): a friendly, skippable wizard that (1) explains local-only privacy; (2) checks/install the companion APK (bundled at a pinned version and hash, or a user-picked newer APK) with honest unknown-sources guidance; (3) walks through Developer options + USB debugging (with OEM notes, e.g. vivo/OriginOS); (4) connects and pairs (zero-click USB or code/QR); (5) shows the grant checklist from W-P2-05; (6) picks the look (Pixel or Liquid Glass); (7) done. Never blocks the "Use in demo mode" escape. 

- **Done when:** fresh profile opens onboarding; every step is re-checkable live and skippable; works fully in fake mode for design review; bundled APK hash is verified before install; the wizard never claims a grant is done when it is not. 

- **Track:** A `A1` (bundle + version endpoint) · B `B8` . 

##### **W-P3-14 — Optional privacy-safe generic system toasts** 

- **What:** an off-by-default setting "Show a generic Windows notification when a phone alert arrives". The system toast contains **no phone content** — fixed strings only ("Phone alert", "Missed call") and no app/contact names, numbers or message text; clicking opens Alerts in the app. Coalesced by tag; removed when the app exits; a type-level guarantee (the toast builder takes an enum, never an alert object) is enforced by a test. 

- **Done when:** test proves no notification-derived string can reach the toast payload; setting is off by default and warns that Action Center keeps a history (which is now generic); toast action activates the single instance; conditional on Windows toast availability (AUMID). In-app overlays remain the default and are unaffected. 

- **Track:** A `A4` · B `B3` . 

##### **W-P3-15 — Power/suspend awareness + keep-awake during mirroring** 

- **What:** subscribe to <mark>`WM_POWERBROADCAST`</mark> / <mark>`PowerRegisterSuspendResumeNotification` ;</mark> on resume, re-probe and re-dial without user action; pause high-frequency polling while suspended/locked; optional "Keep this PC awake while mirroring" using <mark>`SetThreadExecutionState(ES_SYSTEM_REQUIRED | ES_CONTINUOUS)`</mark> only during active mirror/PC Mode/Remote PC and released immediately on stop; optional battery-saver awareness (lower telemetry frequency on battery). 

- **Done when:** suspend/resume handler unit-tested via simulated messages; <mark>`powercfg /requests`</mark> shows no outstanding request when idle; live verified on a laptop (lid close/open, sleep/resume); UI has the keep-awake toggle (default on while mirroring) and shows when it is held. 

- **Track:** A `A4` · B `B2` . 

##### **W-P3-16 — Remote PC GPU pipeline** 

- **What:** upgrade P2-10's Remote PC from the baseline capture/encode to DXGI Desktop Duplication capture (GPU), Media Foundation hardware H.264 encode, adaptive bitrate driven by tunnel RTT, monitor picker, and optional WASAPI loopback audio (off by default). Same consent and indicator rules as P2-10. 

Page **29** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

- **Done when:** measured latency/CPU improves over the baseline path on a test machine and is recorded; fallback to the baseline on adapter/driver failure; no capture while no consented session is active. 

- **Track:** A `A7` · B `B6` . 

##### **W-P3-17 — SMTC integration (Windows media controls)** 

- **What:** when the phone reports Now Playing metadata through the existing player surface, mirror it into Windows' System Media Transport Controls (the media overlay on volume key press, lock screen, media keys): title/artist/album/artwork only as far as the phone already shares them, with play/pause/next/previous/seek routed to the phone's player RPCs; cleared when playback stops or phone disconnects. No extra metadata is scraped or stored. 

- **Done when:** hardware media keys control the phone while a session is active; SMTC timeline matches reported position within tolerance; disabling via setting removes integration instantly; fake mode simulates the model; live-verified on Windows 11. 

- **Track:** A `A4` · B `B2` . 

##### **W-P3-18 — BLE proximity lock (Stretch)** 

- **What:** optional off-by-default "Lock this PC when my phone goes away": watch the paired phone's BLE beacon; if it stays out of range for a configurable grace period, call <mark>`LockWorkStation()` ;</mark> never lock during explicit disconnect, sleep transitions or when paused. Requires the BLE work from P2-04. 

- **Gate:** only after BLE parity is live-verified; a 1-day spike for reliability (false locks are unacceptable). 

- **Track:** A `A9` · B `B4` . 

##### **W-P3-19 — MSIX packaging + winget manifest (Gated)** 

- **What:** a signed MSIX (possibly a sparse package) alongside the Inno Setup installer and portable zip: package identity enables Share target (P3-02), notifications AUMID, startup task; winget manifest PR for <mark>`Conduit.Conduit`</mark> with installer hash and silent switches. Zip and Inno stay the primary channels. 

- **Done when:** MSIX installs/uninstalls cleanly on Windows 11; shell extensions register/unregister; signing verified; <mark>`winget validate`</mark> /install test passes; uninstall leaves no registry or startup entries behind. 

- **Track:** A `A8` (+ B `B8` for UX entry points). 

##### **W-P3-20 — Windows 11 Widgets board tile (Candidate, not scheduled)** 

- **What:** a small widget showing connection state, battery, and unread alert count from the Widgets board provider (requires MSIX identity). Recorded as a candidate; build only after MSIX and 1.0. 

- **Track:** Unassigned. 

#### **7.6 Feature counts at a glance** 

|**Phase**|**Items**|**Primary owner split**|
|---|---|---|
|P0 Foundation|5|A: 3, B: 1, Either: 1|
|P1 Core daily-driver|12|every item has an A half and a B half|
|P2 Full parity|13|every item has an A half and a B half|
|P3 Windows-exclusive|20|Ship: 9, Gated: 8, Stretch: 2, Candidate: 1|

Page **30** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **8. Work division and the zero-block guarantee** 

#### **8.1 Ownership map** 

**Rule of one writer:** every file has exactly one owner. Never edit a file you do not own; if you need a change in the other track's files, write a Contract Change Request ( `X1` ) or a note in the other track's notes file and continue with something else. The only co-owned files are the three shared contract artifacts, and those are **add-only** . 

|**Path / artifact**|**Owner**|**Rules**|
|---|---|---|
|`windows/rust/**` (workspace, FRB crate,<br>`conduit_host`,tests,`conduit-cli`)|**Manoj**|No Flutter dependency in`conduit_host`;no<br>`unwrap`/`expect` in library code|
|`windows/windows/**` (runner, installer,<br>resources under`windows/windows/`)|**Manoj**|Runner-level native code, manifest (DPI v2), installer<br>`.iss`|
|`windows/scripts/**`|**Manoj**|Build, fetch, check, test, run scripts|
|`windows/rust_builder/**`|**Manoj**|cargokit plugin|
|`.github/workflows/*` Windows jobs|**Manoj**|Other hosts' jobs untouched; if editing shared action<br>versions, call it out|
|`crates/**` (`#[cfg(windows)]` additions/bug<br>fixes)|**Manoj**|Sign-off rule §14.4; must keep all existing host tests<br>green|
|`windows/lib/bridge/rust_bridge.dart`,<br>`rust_conduit_api.dart`,`lib/src/rust/**`|**Manoj**|Generated code regenerated via FRB, never hand-<br>edited|
|`windows/lib/**` (all other files)|**Yashas**|UI, controllers, design system,`FakeConduitApi`,<br>`fake_scenarios.dart`|
|`windows/assets/**` (fonts, themes, icons for UI)|**Yashas**|Runner icons/tray`.ico` built from assets by Manoj's<br>scripts|
|`windows/pubspec.yaml`|**split**: Yashas (assets, Dart deps<br>for UI), Manoj (the<br>`rust_lib_conduit_windows`<br>path dependency)|Keep edits to separate PRs or coordinate; lockfile<br>committed|
|`windows/test/**`|**Yashas**|Widget/unit/golden tests + boundary test; Manoj<br>may add Rust-side tests only under<br>`windows/rust/**`|
|`windows/integration_test/**`|split: UI flows Yashas, backend<br>smoke Manoj|Different files; never edit the other's file|
|`windows/docs/PORTING-STATUS.md`|**Yashas**edits UI status rows;<br>**Manoj**edits platform rows|Same file, different tables — single-writer per table;<br>coordinate via PR order|
|`windows/docs/UI.md`,`WINDOWS-LIVE-`<br>`CHECK.md` (UI rows)|**Yashas**||
|`windows/docs/PLATFORM.md`,`WINDOWS-LIVE-`<br>`CHECK.md` (platform rows)|**Manoj**||
|`windows/docs/mac-design-spec.md`,`BRIDGE-`<br>`CONTRACT.md`,`WINDOWS-PORT-PLAN.md`,<br>`WINDOWS-PROMPTS.md`|**shared, read-only baseline**|Changes to contract: add-only + changelog via`X1`;<br>plan changes require both to agree|
|`windows/lib/bridge/conduit_api.dart`,<br>`models.dart`|**shared, add-only**|Interface and models; any change logged in the<br>contract changelog and in the contract PR|
|Root`AGENTS.md`,`CLAUDE.md`,`README.md`,<br>`docs/HANDOFF.md`|**Manoj**|Single writer to avoid merge conflicts; Yashas<br>requests edits via notes|
|`windows/README.md`,`windows/CLAUDE.md`|**Manoj**|Same|

Page **31** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

#### **8.2 The zero-block guarantee** 

**Statement.** The only dependency between the tracks is the frozen Dart contract ( <mark>`conduit_api.dart`</mark> + <mark>`models.dart` )</mark> , agreed at M1. Each side implements the same interface independently: Yashas via <mark>`FakeConduitApi` ,</mark> Manoj via <mark>`RustConduitApi`</mark> . Neither waits for the other to compile, run, test or demo. **If one developer stops at any point, the other can still finish, test and ship a useful deliverable.** 

|**If only Manoj continues (Yashas stops)**|**If only Yashas continues (Manoj stops)**|
|---|---|
|Ships the tested Rust platform: `conduit_host`+ upgraded FRB|Ships a complete, polished, fully tested Flutter Windows app running|
|bridge +`RustConduitApi` + `conduit-cli`+ headless|on `FakeConduitApi` (demo mode): every screen, flow, state,|
|integration harness (mock companion / real phone) + CI +|accessibility pass, goldens, widget tests,`flutter build windows`|
|installer/zip. Users/developers get a working command-line|output, installer script already in repo. Users get a demonstrable|
|Conduit (`conduit-cli`|interactive preview of the whole product; connecting a real phone is|
|`status/devices/connect/send/ls/clip/mirror/doctor`)|the only missing piece, and`RustConduitApi`can be dropped in later|
|and a verified platform layer ready for any UI.|without touching UI code.|

##### **Per-milestone independence matrix** 

|**After**|**Artifact Manoj produces alone (if B stops)**|**Artifact Yashas produces alone (if A stops)**|**Integration status if both**<br>**work**|
|---|---|---|---|
|**M0**|Bootstrapped`windows/` on `main`; Windows CI job<br>exists and builds the inherited app|(same bootstrap; either can run`Z0`)|Shared starting point|
|**M1**|Baseline audit, toolchain script, host unit tests,<br>`cargo check --target x86_64-pc-windows-`<br>`msvc`,contract reviewed from the Rust side|Frozen contract + models +<br>`FakeConduitApi` + scenarios + boundary<br>test + design tokens/shell running with<br>`CONDUIT_FAKE=1`|Contract compiles; fake app<br>runs; Rust checks pass|
|**M2**|Host foundation (creds, prefs, adb, clipboard, net,<br>proc) + FRB v1 +`RustConduitApi`(P1 subset) +<br>`conduit-cli doctor/status`; all Rust tests<br>green|All P1 screens and flows on fake data with<br>widget/golden tests;`flutter analyze` +<br>`flutter test` green|Fake-driven UI ready;<br>backend ready for first<br>phone|
|**M3**|Real-phone core loop working headlessly through<br>`conduit-cli` + `RustConduitApi`: connect, pair,<br>alerts, clipboard, files, apps, mirror over USB;`I1`<br>checklist run by Manoj|Complete P1 UX (settings, home, alerts<br>overlay spec, onboarding shell,<br>files/apps/mirror) polished on fake; demo<br>build passes|First real-phone demo (needs<br>both; each can run their half<br>alone)|
|**M4**|P2 backend: multi-phone, zero-click USB,<br>net/cable, BLE, surfaces/input, PC Mode host,<br>Remote PC, wireless scrcpy; live-tested via CLI|P2 screens on fake: roster, setup wizard, PC<br>Mode UI spec, Game Mode, remote PC<br>consent UI, search/theme studio|P2 feature-by-feature merge|
|**M5**|P3 platform: CLI, Focus Assist, SMTC, power, Hello<br>vault, shell integration, recording, gated spikes;<br>packaging|P3 UX: onboarding, share/send UX,<br>SMTC/power/focus settings, accessibility,<br>final polish|P3 features light up behind<br>capability flags|
|**M6**|Installer, signing, release workflow, diagnostics,<br>docs|Final QA, goldens refreshed, release notes<br>UI copy|Release candidate (`I2`)|

##### **Why the guarantee holds** 

**1.** The UI has no compile-time dependency on Rust: <mark>`flutter analyze`</mark> and <mark>`flutter test`</mark> need only Dart. The only place generated code is imported is <mark>`rust_conduit_api.dart`</mark> / <mark>`rust_bridge.dart`</mark> (Manoj's files); if Rust changes break them, Yashas's UI still analyzes and tests against <mark>`FakeConduitApi`</mark> . 

**2.** The platform has no dependency on Flutter: <mark>`cargo test`</mark> / <mark>`cargo check`</mark> in <mark>`windows/rust`</mark> and <mark>`conduit-cli`</mark> run without building Dart. <mark>`conduit_host`</mark> has zero Flutter/FRB dependency by design. 

**3.** Both sides code against the same documented interface in §9, so integration is mechanical: switching the factory from <mark>`FakeConduitApi`</mark> to <mark>`RustConduitApi`</mark> is a one-line change (plus bug fixing). 

**4.** Contract additions are add-only with defaults; a new member added by one side never breaks the other's implementation for more than one small PR (the other side adds a stub or a fake that handles it). 

**5.** Each track's automated gates run in CI as separate jobs/steps, so a red step in one never hides the other. 

Page **32** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

#### **8.3 Coupling points and their neutralisation** 

|**Coupling point**|**Risk**|**Neutralisation**|
|---|---|---|
|`conduit_api.dart` /<br>`models.dart`|Shape changes break both sides|Frozen at M1; add-only;`X1`changelog; each addition delivered as its<br>own PR within 1 day|
|Generated FRB code<br>(`lib/src/rust/**`)|A3 regeneration<br>renames/moves things used by<br>old screens|Old screens are migrated by B0–B5 to the contract; only<br>`rust_conduit_api.dart` may import generated code after B0; A3<br>keeps old API files compiling until their replacement exists in<br>`RustConduitApi`|
|Bootstrap PR (`windows/`)|Both starting from different<br>bases|`Z0`runs once (Manoj first; Yashas verifies);`win/platform`and `win/ui`<br>branch from the same merge commit|
|Rust build during Flutter<br>Windows build<br>(`rust_builder`/cargokit)|Flutter build fails if Rust breaks|Yashas's default dev/test path uses`CONDUIT_FAKE=1`, which does not<br>load Rust;`flutter analyze`/`flutter test`never compile Rust. Full<br>build integration is exercised in CI (`A8`) and`I2`|
|Assets (fonts, icons, themes)|Missing asset breaks build|Yashas adds assets in PRs; Flutter`pubspec.yaml`asset declarations<br>are part of B's files? — `pubspec.yaml` is shared:**Yashas owns**<br>**`pubspec.yaml`** entries except dependency changes; Manoj owns the<br>`rust_lib_conduit_windows` dependency block. Split noted in §8.1<br>addendum: only Yashas edits assets section, only Manoj edits rust_lib<br>dependency|
|Shared docs|Merge conflicts|Single writer per file (Manoj for root docs); Yashas sends wording via<br>notes|
|`crates/**` `#[cfg(windows)]`<br>changes|A Manoj change breaks<br>Mac/Linux/Swift gates|Every shared-crate PR must run/keep root gates; scope limited to<br>Windows-gated code; review rule §14.4|
|Native overlay alert host|Depends on Yashas's visual<br>spec, blocks B3|First iteration uses agreed tokens from`mac-design-spec.md`(neutral<br>surface, title, body, actions); spec refinements are additive in<br>`AlertPresentation` styling fields|

#### **8.4 Branches and pull requests** 

|`main ──●──────────────────────────────`<br>`\`<br>`● win/bootstrap (Z0: windows/`<br>|`────────────────`<br> <br>`+ docs + plan)`<br>|`────────────────────────────►`<br> <br>`── merged`<br>|
|---|---|---|
|<br> <br> <br>|<br> <br> <br>|<br>`● win/platform (A: Manoj)`<br>`│   PRs: contract-rust, host, bridge, shell, mirror, ...`<br>`│`|
|<br>|<br>|<br>`● win/ui (B: Yashas)`|
|||`PRs: contract-fake, shell, alerts, files, apps, ...`|

- Branch naming: <mark>`win/bootstrap`</mark> , <mark>`win/platform` ,</mark> <mark>`win/ui`</mark> as the working branches; optional short-lived topic branches from them. PRs are opened from these branches to <mark>`main`</mark> in small, self-contained slices and merged as soon as their own gates pass (do not wait for the other track). 

- **Merge order:** (1) <mark>`win/bootstrap`</mark> ; (2) contract PR (B0 files + BRIDGE-CONTRACT doc; Manoj reviews) — both tracks rebase onto it; (3) whatever each track has ready, in any order, one feature slice per PR. 

- Never mix a shared-crate change and a UI change in one PR. Never include generated <mark>`windows/rust/target`</mark> or <mark>`build`</mark> outputs. Every PR body lists: what changed, gates run (exact commands), contract version unchanged / bumped, screens affected, and whether live-verified. 

- Rebase <mark>`win/platform`</mark> and <mark>`win/ui`</mark> on <mark>`main`</mark> at least once per milestone; resolve conflicts only in your own files. 

- **Do not commit, push or open PRs unless the developer told the assistant to in that session.** 

Page **33** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

#### **8.5 Day-to-day protocol** 

**1. Session start:** paste the Constitution (Doc 2 §2) once per session or keep it in the project instructions; paste the prompt for the next slice. 

**2. Plan first:** the model inspects, then outputs a short plan with files to touch. Approve it. 

**3. Implement + verify** using the prompt's exact commands. 

**4. Write the notes file** (both use <mark>`windows/.agents/notes/`</mark> — git-ignored by the repository's <mark>`.agents/`</mark> ignore rule): <mark>`manoj-notes.md`</mark> and <mark>`yashas-notes.md`</mark> hold: current state, what's tested vs live-verified, contract version, open contract requests, blockers, next three steps. This is the cross-session memory: prompts tell the model to read the notes first and update them last. 

**5. Status update:** move feature IDs in <mark>`windows/docs/PORTING-STATUS.md`</mark> after a session. 

**6. Contract request:** the requester fills the `X1` template in the notes file and tells the other developer out-ofband; if absent, proceed with current contract. 

**7. Escalation for ambiguity:** prefer the rule in this plan; if still ambiguous, choose the option that does not change the contract and is easy to revert; record the decision in notes. 

#### **8.6 Definitions of done** 

**A feature (either track) is** **<mark>`done`</mark> when:** 

- ☐ Behaviour matches its "Done when" in §7 and the One Conduit flow. 

- ☐ Automated tests cover it: Rust unit/integration tests for platform code; Dart unit/widget tests for UI (fake or pure logic); boundary test passes. 

- ☐ <mark>`flutter analyze`</mark> has zero issues; <mark>`flutter test`</mark> passes; <mark>`cargo test`</mark> in <mark>`windows/rust`</mark> passes. 

- ☐ No invariant is violated (§4.4): especially no content in logs/persistence, <mark>`-s <serial>`</mark> adb, clipboard exclusions, <mark>`CREATE_NO_WINDOW`</mark> , no generated-code import from UI code. 

- ☐ Notes, <mark>`PORTING-STATUS.md`</mark> and (if applicable) <mark>`BRIDGE-CONTRACT.md`</mark> changelog updated. 

- ☐ For user-visible features: fake scenario exists and golden/widget test covers normal + error + empty states; live-verified on a real Windows machine is recorded when a phone is required. 

**A milestone is complete when both developers confirm their column in §10 is met.** 

Page **34** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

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

### **10. Milestones, schedule and definitions of done** 

#### **10.1 Schedule assumptions** 

The timeline is a **sequence with indicative durations** , not a committed calendar. It assumes each developer spends roughly 10–15 focused hours per week and runs one to three Claude sessions per week. Slipping a milestone is normal; reordering within a track is fine; skipping the "both halves" gate is not. When only one developer is active, the other track simply pauses — the active track continues unimpeded (§8.2). 

|**Milestone**|**Indicative time**|**Theme**|**Joint gate (both tracks)**|
|---|---|---|---|
|**M0**|Day 0|Bootstrap|`Z0`merged;`windows/`on `main`;app builds in CI|
|**M1**|Week 1|Contract, baseline, toolchain|`B0`contract files + fake compile;`A0`audit/CI/toolchain; contract<br>frozen (changelog row)|
|**M2**|Weeks 2–3|Core loop, backend + fake UI|Rust host foundation + FRB v1; all P1 screens on fake;`flutter`<br>`analyze/test` and `cargo test` green|
|**M3**|Weeks 4–5|**First real phone**(P1 exit)|Integration run`I1`: installed build connects to a real phone over<br>USB, pairs, alerts, clipboard, files, apps, mirror|
|**M4**|Weeks 6–8|Full parity (P2)|All P2 backend halves live-tested via CLI/app; P2 UI on fake with<br>tests; P2 exit checklist|
|**M5**|Weeks 9–11|Windows-exclusive first wave +<br>polish|P3 Ship items (except stretch) implemented and tested;<br>accessibility pass; docs complete|
|**M6**|Weeks 12–13|Hardening & release candidate|`I2`release gate: installer, zip, CI release workflow dry run, live<br>checklist, risk sign-off, 1.0 candidate|
|**M7**|After 1.0|Gated / stretch / post-1.0|P3 Gated items and Stretch spikes as time allows; 1.0.x fixes|

#### **10.2 Milestone exit criteria per track** 

##### **M0 — Bootstrap (** **`Z0` , either runs; Manoj first if both are present)** 

- <mark>`win/bootstrap`</mark> branched from <mark>`main`</mark> ; <mark>`git checkout origin/windows -- windows/`</mark> imported only <mark>`windows/` ;</mark> plan + prompts docs copied to <mark>`windows/docs/` ;</mark> <mark>`.gitignore`</mark> updated; Windows CI job added (existing jobs untouched); PR merged; <mark>`win/platform`</mark> and <mark>`win/ui`</mark> created from the merge commit. **Exit:** CI runs and the imported app builds on <mark>`windows-latest`</mark> ; no existing gate fails. 

##### **M1 — Contract, baseline, toolchain** 

|**Manoj (****`A0`)**|**Yashas (****`B0`)**|**Joint exit gate**|
|---|---|---|
|Audit every`conduit-ffi` export vs. contract; fill|Contract files (`conduit_api.dart`,|`flutter analyze`+ `flutter test`|
|`PORTING-STATUS.md` gap table; `check-`|`models.dart`)from §9;`FakeConduitApi`|pass;`cargo test`(Windows|
|`toolchain.ps1`;host tests green; `cargo check`|+ minimum scenarios (§9.8); boundary|workspace) passes; contract reviewed|
|`--target x86_64-pc-windows-msvc`;real-|test;`conduit_api_factory.dart`;|by both; changelog entry "v1.0 frozen";|
|Windows smoke of inherited app recorded; root<br>docs updated|`BRIDGE-CONTRACT.md`;app shell boots in<br>fake mode (`CONDUIT_FAKE=demo`); notes|no personal/serial/notification content<br>in committed fixtures|
|(AGENTS/CLAUDE/README/HANDOFF pointer); CI<br>`windows` job runs Rust + Flutter + zip; fixture|file started||
|privacy review|||

Page **46** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

##### **M2 — Core loop (P1 backend + fake UI)** 

|**Manoj (****`A1`, ****`A2`, ****`A3`, ****`A4` first slice)**|**Yashas (****`B1`, ****`B2`, ****`B3`, ****`B4`, ****`B5`, ****`B6` first slices)**|**Joint exit gate**|
|---|---|---|
|`conduit_host` foundation: creds, prefs, adb,|Design system + shell (Pixel and Liquid Glass|`flutter analyze`clean, `flutter`|
|clipboard, process hygiene, net basics; FRB v1|tokens, nav pill, workspace, settings frame);|`test` green on fake;`cargo test --`|
|over current`conduit-ffi`;`RustConduitApi`|Home, Alerts, Files, Apps, Mirror/Camera,|`manifest-path`|
|P1 subset (session, pairing, alerts, clipboard,|Pairing, Settings built on`FakeConduitApi`;|`windows/rust/Cargo.toml`green;|
|files, apps, telemetry, player, mirror start/stop);<br>`conduit-cli` skeleton with `doctor`, `status`,<br>`devices`|widget + golden tests for every P1 screen; alert<br>overlay presentation model|`conduit-cli doctor`works on a<br>clean machine;`BRIDGE-CONTRACT`<br>changelog updated for any additions|

##### **M3 — First real phone (P1 exit, gate** **`I1` )** 

|**Manoj**|**Yashas**|**Joint exit gate (****`I1`)**|
|---|---|---|
|Real-phone via `RustConduitApi` + CLI: USB|P1 UI polish + error/empty/loading|On a clean Windows 11 machine with the built zip:|
|connect, code pair, alerts stream, clipboard|states; settings persistence; all P1|install → pair phone over USB → see alerts in|
|text/image, file upload/download, apps|flows work when the factory|overlay → copy text both ways → upload/download|
|list/launch, scrcpy mirror start/stop,|switches to`RustConduitApi`;fixes|a file → launch an app → mirror and control the|
|tray/hotkeys/single instance; native overlay|from integration; alert UX complete|phone; restart app and state returns; Wi-Fi failover|
|alert host v1; P1 bug fixing; live checklist||connects after unplugging USB;**all P1 rows recorded**|
|platform rows||**`live-verified` in ****`WINDOWS-LIVE-CHECK.md`**|

##### **M4 — Full parity (P2)** 

|**Manoj (****`A5`, ****`A6`, ****`A7`, rest of****`A2`/****`A3`)**|**Yashas (rest of****`B4`, ****`B6`, ****`B7`)**|**Joint exit gate**|
|---|---|---|
|Multi-phone, zero-click USB,|Roster UI, setup wizard, PC Mode UI|Every P2 item is at least`fake-ready` + `rust-`|
|discovery/cable/upstream, BLE, setup grants,<br>surfaces/input/media clock, PC Mode host, app<br>windows, Game Mode, wireless scrcpy, Remote|host spec, Game Mode UI, Remote PC<br>consent UI, search/theme<br>studio/shortcut editor, diagnostics|`ready`;items requiring a phone are`live-`<br>`verified` or have a documented<br>environment limitation; P2 exit checklist in|
|PC, diagnostics; each live-tested via CLI/app|panel, all P2 tests|`PORTING-STATUS.md`; P3 spike results<br>written for gated items|

##### **M5 — Windows-exclusive first wave (P3 Ship) + polish** 

|**Manoj**|**Yashas**|**Joint exit gate**|
|---|---|---|
|P3 Ship platform items: CLI complete, Hello vault,|P3 Ship UX: onboarding wizard,|All P3 Ship items implemented and tested|
|Focus Assist, SMTC, power/suspend, jump|send/share/share-sheet UX, SMTC &|(fake + Rust); gated items either|
|lists/taskbar overlay, onboarding backend +|power settings, Focus behavior UI,|implemented or explicitly cut with a note;|
|bundled APK, Send-to-phone shell verb, generic|accessibility sweep, final design QA on|accessibility checklist passes; docs|
|system toasts (enum-only), P3-12/16/05 spikes|both looks, all tests|(`PLATFORM.md`, `UI.md`) written|
|as time allows|||

##### **M6 — Hardening & release candidate (gate** **`I2` )** 

|**Manoj**|**Yashas**|**Joint exit gate (****`I2`)**|
|---|---|---|
|Installer + zip + version stamping; release<br>workflow dry run; signing path|Final golden refresh, release notes<br>copy, empty/error state audit, demo|`I2`checklist passes; clean Windows 11 VM<br>install → pair → P1/P2 happy path → uninstall|
|documented/executed if cert available;|mode, fresh-profile onboarding run,|leaves no files/registry; Windows 10 22H2|
|diagnostics + safe logs verified; performance|final live checklist UI rows|best-effort smoke; release notes ready; both|
|measurements recorded (`PERF.md`); risk register||developers sign off|
|review; uninstall cleanliness test|||

##### **M7 — Post-1.0 (gated/stretch/candidate)** 

Gated items not finished by M6 (in priority order: P3-03 Cloud Files spike → P3-02 Share target with MSIX → P3-19 MSIX → P3-11 capture/record → P3-07 XInput → P3-12 multi-monitor DPI → P3-05 native decode), then Stretch (P3-06 virtual webcam, P3-18 proximity lock), then Candidate (P3-20 widgets). Each requires its own prompt (derived from the feature's "Done when" via `X1` + a short addendum prompt). 

Page **47** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

#### **10.3 Release criteria for 1.0** 

**1.** All P0 features done; all P1 and P2 features at least <mark>`fake-ready`</mark> + <mark>`rust-ready` ,</mark> with every phone-dependent item <mark>`live-verified`</mark> on Windows 11 x64 (or a documented, accepted limitation approved by both developers). 

**2.** All P3 **Ship** items done (P3-01, 04, 08, 09, 10, 13, 14, 15, 17) — or a written cut decision recorded in <mark>`PORTINGSTATUS.md`</mark> with the feature hidden behind a capability flag, never half-working. 

**3.** <mark>`/windows`</mark> gates green in CI; installer and zip built from a tagged commit; privacy checklist passed (overlay alerts, clipboard exclusions, no content in logs/storage); docs updated ( <mark>`windows/README.md`</mark> , <mark>`PORTINGSTATUS.md` ,</mark> <mark>`PLATFORM.md` ,</mark> <mark>`UI.md` ,</mark> root <mark>`README.md`</mark> ). 

**4.** Fresh-profile onboarding → pair → daily loop → uninstall verified on a clean Windows 11 machine. 

#### **10.4 If time is short (minimum shippable cuts, in order)** 

Cut in this order, never touching P0/P1/P2 parity: (1) all Gated and Stretch P3; (2) P3 Ship items that depend on shell packaging (Send to phone can stay as Send-To shortcut; jump lists simple); (3) PC Mode basic only (single monitor, no tiling in 1.0.0); (4) Remote PC can ship after 1.0 (it is in P2, so if it must be deferred, record it as an explicit, honest "coming later" tile and a written exception to §10.3.1 agreed by both developers); (5) diagnostics polish. 

Page **48** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **11. Testing, gates and CI** 

#### **11.1 Gate commands (run on a Windows development machine)** 

All PowerShell commands from the repository root unless noted. These are the exact commands the prompts use. 

|**Gate**|**Command**|**Expected**|
|---|---|---|
|Root Rust (shared core; must<br>never regress)|`cargo test --workspace`|All pass. Latest documented count at time<br>of writing is roughly 495 (counts drift;<br>record the actual number in notes and<br>compare to the previous run)|
|Windows Rust workspace|`cargo test --manifest-path`<br>`windows/rust/Cargo.toml`|All `conduit_host`and FRB-crate<br>unit/integration tests pass|
|Windows host cross-check|`cargo check --manifest-path`<br>`windows/rust/host/Cargo.toml --target`<br>`x86_64-pc-windows-msvc`|Compiles for the Windows MSVC target|
|FRB codegen (only after changing<br>`windows/rust/src/api/**`)|`cd windows; flutter_rust_bridge_codegen`<br>`generate`(FRB 2.13.0, config<br>`windows/flutter_rust_bridge.yaml`)|Regenerates`windows/lib/src/rust/**`;<br>no hand edits|
|Flutter analyze|`cd windows; flutter analyze`|Zero issues|
|Flutter tests (fake, no phone, no<br>Rust required)|`cd windows; flutter test`|All pass|
|Build (zip)|`cd windows; powershell -ExecutionPolicy`<br>`Bypass -File scripts\build-windows.ps1 -Zip`|Produces the release build + portable zip<br>under`windows/build/`|
|Build (installer, needs Inno Setup)|`cd windows; powershell -ExecutionPolicy`<br>`Bypass -File scripts\build-windows.ps1 -`<br>`Installer`|Produces`Conduit-Setup-`<br>`<version>.exe`|
|CLI smoke (no phone)|`windows\rust\target\release\conduit-cli.exe`<br>`doctor`|Exit code 0 (or documented non-zero per<br>check) with a readable table /`--json`|
|Other host gates (only if<br>`crates/**` changed)|Android:`cd android; ./gradlew test` · macOS:<br>see §14.4|Unchanged / pass|

Notes: 

- <mark>`flutter test`</mark> and <mark>`flutter analyze`</mark> never build or load Rust; they are the Track B inner loop and work even if Rust is broken. <mark>`build-windows.ps1`</mark> is the first place both worlds meet (cargokit builds the Rust library inside the Flutter build). 

- Root <mark>`cargo test --workspace`</mark> must keep passing because <mark>`windows/`</mark> is a separate workspace and nothing Windows-only may enter the root workspace (ADR-009). 

- FRB codegen version must match the <mark>`flutter_rust_bridge`</mark> dependency ( <mark>`2.13.0`</mark> in <mark>`windows/rust/Cargo.toml`</mark> and <mark>`flutter_rust_bridge`</mark> in <mark>`pubspec.yaml` )</mark> ; upgrade both together in a dedicated PR with regenerated code. 

- Counts: the repository's gate table in <mark>`AGENTS.md`</mark> (2026-12-08) lists 423 Rust / 431 Android / 403 Swift tests; later snapshots recorded ~495 / ~603 / ~525 and ~1,613 Linux tests. Treat the **command** as the contract and log observed counts in the notes file so regressions are visible. 

#### **11.2 CI (** **`.github/workflows/ci.yml` and** **`release.yml` )** 

- Keep the existing <mark>`macos` ,</mark> <mark>`android`</mark> and Linux jobs unchanged. Add to <mark>`ci.yml`</mark> on <mark>`windows-latest`</mark> ( <mark>`shell: pwsh` ,</mark> <mark>`defaults.run.working-directory`</mark> per step): 

   **1.** **<mark>`windows-rust`</mark> job** (fast): Rust toolchain stable MSVC, cache, <mark>`cargo test --manifest-path windows/rust/Cargo.toml`</mark> , and the host cross-check. No Flutter, no phone, no secrets. 

Page **49** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

   **2.** **<mark>`windows-app`</mark> job** (existing job adapted): Flutter pinned to the version <mark>`windows/README.md`</mark> records (CI used 3.50.x), <mark>`flutter pub get`</mark> , <mark>`flutter analyze` ,</mark> <mark>`flutter test`</mark> (fake), then <mark>`scripts/buildwindows.ps1 -Zip`</mark> in <mark>`windows/`</mark> (this builds Rust via cargokit and the Flutter app). Optionally upload the zip as an artifact with short retention for PRs. 

   **3.** Every action stays pinned by commit SHA (same convention as the existing <mark>`ci.yml`</mark> ), workflow permissions <mark>`contents: read` ,</mark> concurrency group as already configured, timeout ≤ 60 min. 

- <mark>`release.yml` :</mark> keep the existing release jobs. The Windows release job builds zip + installer on a Windows runner for tags/manual dispatch, attaches them to the GitHub release, stamps version from the tag, and uploads checksums. Code signing is a documented manual/secret step (§13): if signing secrets are absent the job still publishes the unsigned artifact and marks it clearly in the release notes. 

- CI never needs a phone or emulator. All live checks happen locally ( <mark>`WINDOWS-LIVE-CHECK.md`</mark> ). 

- A red Windows job blocks merging Windows PRs but cannot break the other jobs; a red macOS/Android job must still block any PR touching shared <mark>`crates/` .</mark> 

#### **11.3 Test strategy by layer** 

|**Layer**|**Owner**|**What is tested**|**Where**|
|---|---|---|---|
|`conduit_host`<br>pure logic (no<br>Win32 needed)|Manoj|paired-serial validation and filtering, adb argument<br>builders, path-jail protection, prefs<br>schema/merge/default migration, contract model<br>mapping, scrcpy argument/env builders, wireless status<br>state machine, shortcut/chord normalization, state<br>reducers, CLI parsing and exit codes, diagnostic report<br>assembly|`#[cfg(test)]`in<br>`windows/rust/host/**`,<br>`windows/rust/**/tests/**`|
|`conduit_host`<br>Windows-only|Manoj|clipboard exclusion format list and set/get round-trip,<br>DPAPI/vault encrypt-decrypt round-trip, named mutex<br>single instance, hotkey registration failure reporting,<br>registry/shortcut install logic where pure-testable,<br>monitor work-area math, Media Foundation capability<br>probing|`#[cfg(windows)]`tests in<br>`windows/rust/**`; run in CI`windows-`<br>`rust` job|
|Bridge<br>(`RustConduitApi`<br>+ FRB)|Manoj|contract mapping from every core state/route/error to<br>`ConduitFailure`/models, stream coalescing, snapshot-<br>then-stream ordering, privacy: no<br>`println!`/`log::info!` of content|Rust tests + small Dart integration test with<br>a live `RustConduitApi`against a**mock**<br>**core**where feasible; otherwise`conduit-`<br>`cli` integration tests|
|Fake contract<br>behaviour|Yashas|every scenario, failure simulation helpers, clock<br>determinism,`HostCapabilities` consistency, stream<br>sequences|`windows/test/bridge/**`|
|UI|Yashas|widget tests for screens/states, controller unit tests,<br>golden tests for look tokens (Pixel and Liquid Glass),<br>accessibility (semantics labels, focus order), boundary<br>test|`windows/test/**`|
|End-to-end UI|Yashas|integration test on built app in fake mode: onboarding<br>→ home → settings → alerts → files → mirror states|`windows/integration_test/**`|
|Live device|both (own<br>rows)|the manual checklist on a real Windows machine with<br>the V2437 or equivalent phone|`windows/docs/WINDOWS-LIVE-CHECK.md`|

**Mock companion for Rust tests:** the Linux workspace has <mark>`linux/crates/conduit-e2e`</mark> (a mock v3 companion) that proves tunnel-dependent host logic without a phone. `A0` investigates whether its approach can be reused for <mark>`windows/rust`</mark> tests (a small test-support module or an independent copy adapted to <mark>`conduit-protocol`</mark> ). Do **not** move Linux crates or add Windows-only crates to the root workspace; if a shared test helper is truly worth promoting into <mark>`crates/` ,</mark> it must build and pass on macOS, Linux and Windows (sign-off rule §14.4). 

**Privacy in tests and fixtures:** never commit real notification text, OTPs, phone numbers, clipboard data, file 

contents, session keys, device serials or personal network details. The inherited <mark>`windows/test`</mark> fixtures from the 

Page **50** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

V2437/OriginOS 6 phone must be reviewed in `A0` / `B0` and sanitized if any personal content slipped in. Synthetic fixtures live in code; live-run results stay local and git-ignored ( <mark>`scripts/probes/results/`</mark> ), with only pass/fail + date + build id in <mark>`WINDOWS-LIVE-CHECK.md`</mark> . 

#### **11.4 Live-check protocol (** **`windows/docs/WINDOWS-LIVE-CHECK.md` )** 

Mirrors <mark>`docs/linux/TESTING.md`</mark> . Structure: 

|**Column**|**Content**|
|---|---|
|`ID`|`W-L-xx`grouped by domain (connection, pairing, alerts, clipboard, files, apps, mirror, PC Mode, shell, P3<br>features)|
|`Check`|One user-observable action (e.g. "Unplug USB while connected over Wi-Fi → route switches within 15 s<br>without losing the session")|
|Result|`pass`, `fail`,`blocked`,`n/a`|
|Build|App version + commit (`0d87306`-based build id)|
|Recorded by / date|`Manoj`or`Yashas` + date|
|Notes|Only numbers, timings, error codes.**Never**serials, message text, OTPs, clipboard contents, file contents,<br>keys or network passwords|

**Mandatory live rows (minimum):** USB connect/pair; Wi-Fi failover and unplug/replug; zero-click USB pair; multiphone switch; clipboard text both ways including exclusion formats verified with <mark>`Win+V`</mark> (history) and a second PC/account if available; alerts overlay appears without stealing focus, dismiss/open actions, call panel while the workspace is closed; notification listener warning when access is missing; files download (with spaces/Unicode names), upload, cancel, delete confirmation, root protection error; install APK, launch, force-stop, uninstall; mirror USB with control, rotation, screen off, recording start/stop; camera start/stop and recording; wireless scrcpy arm/re-arm (Shizuku-safe: port 5555 stays open, never closed on disarm); PC Mode window/taskbar/tiling/teardown; app windows; Remote PC consent, capture, input, stop; tray and hotkeys (including conflict); single instance and deep link; suspend/resume; installer fresh install, upgrade, and uninstall cleanliness; Windows 10 22H2 smoke (core loop only). 

**Live-testing safety rules (same as** **<mark>`docs/linux/TESTING.md` )</mark> :** 

- Resolve the phone serial with the paired-serial rules (a <mark>`windows/scripts/phone-serial.ps1`</mark> helper is provided by A0); every adb command uses <mark>`-s <serial>` .</mark> Never run bare <mark>`adb` .</mark> Never touch a non-phone USB device. 

- **Never toggle phone Wi-Fi/data/tethering/Airplane Mode or reboot the phone while the PC's internet runs through the phone** (phone hotspot, or a router the phone is Ethernet-tethering). Ask the user or record <mark>`blocked` .</mark> 

- Port 5555 is shared with Shizuku: never close it, never move adbd to another port, never <mark>`adb connect`</mark> to the phone's IP:5555 directly. 

- Overlay/alert checks must not leave phone content anywhere on disk (Action Center must not receive content toasts). 

#### **11.5 Performance, accessibility and reliability checks** 

- **Performance (Manoj records in** **<mark>`windows/docs/PERF.md` ,</mark> methodology copied from** **<mark>`docs/perf/`</mark> ):** cold start to interactive workspace; idle working set + private bytes with 0 and 1 phone connected; CPU when idle (should be near zero when no stream is active); mirror start latency and steady CPU with scrcpy vs native (P305); installer size and installed size; zip size. Budgets are set after the M3 measurement and must not regress by more than 15% between milestones without a recorded reason. 

Page **51** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

- **Reliability:** kill the app while mirroring → no orphan adb/scrcpy processes (job object); kill adb → reconnect/backoff and honest error; unplug phone mid-transfer → failed transfer with retry; lock/unlock and sleep/resume; Explorer restart ( <mark>`TaskbarCreated` )</mark> → tray icon returns; second instance while first is starting; corrupt settings file → defaults. 

- **Accessibility / UX checks (Yashas):** full keyboard traversal of workspace and settings; visible focus rings; Narrator names on interactive controls; contrast against both looks; 100%/150%/200% scaling; reduced motion honored; no truncated critical text on narrow windows; every disabled feature has an honest reason and fix hint. 

Page **52** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **12. Risk register** 

Likelihood/Impact: H = high, M = medium, L = low. Review at every milestone gate; update <mark>`status`</mark> and add new rows as discovered. Owner is the person who watches the risk; mitigation is shared where noted. 

|**ID**|**Risk**|**L**|**I**|**Mitigation**|**Owner**|**Review**<br>**trigger**|
|---|---|---|---|---|---|---|
|R-01|**Bridge gap is bigger than estimated**<br>(154 commits of core changes;<br>`conduit-ffi` surface larger than the<br>old bridge)|H|M|`A0`produces a method-by-method<br>`conduit-ffi` → contract gap table<br>before`A3`;`A3`implements only the<br>contract surface; contract driven by<br>what the UI needs; full P1 surface<br>prioritised|Manoj|M1 audit;<br>M3|
|R-02|**PC Mode on Windows is complex**<br>(virtual display, taskbar/tiling, focus<br>rules, Win32 window control)|H|H|Reuse the proven Linux approach<br>(`linux/crates/conduit-mirror`,<br>scrcpy virtual display) — no new<br>mirror protocol; stage basic PC Mode<br>in P2-07 first, multi-monitor DPI in P3-<br>12; cut order §10.4; in-app honest<br>status if unavailable|Manoj|M4 start|
|R-03|**Tracks block each other through**<br>**contract churn**|M|H|Frozen v1 at M1; add-only rule;`X1`<br>changelog; one factory file; boundary<br>test; CI splits fake vs Rust; contract PR<br>early|Both|Every PR|
|R-04|**Windows-exclusive features hit**<br>**platform walls**(cfapi, virtual camera,<br>MSIX identity, Share contract)|H|M|All such items are**Gated/Stretch**; 2–3<br>day spike first, documented result; cut<br>list §10.4; user-mode only (no drivers);<br>MSIX-required items grouped behind<br>P3-19|Manoj|M4/M5<br>spikes|
|R-05|**Privacy regression**(toast content<br>persisted by Windows, clipboard<br>history/cloud capture, content in<br>logs/crash reports/fixtures)|M|H|Invariants §4.4; overlay host is the only<br>rich alert UI; generic toast builder<br>takes an enum only (tested); clipboard<br>exclusion formats on every write<br>(tested); sanitized logs; fixture audit;<br>live checklist|Both|Every<br>milestone|
|R-06|**Flutter/FRB/Windows toolchain**<br>**friction**(cargokit, MSVC/CMake, FRB<br>version skew, Fortify/AV scanning)|M|M|Pinned versions<br>(`flutter_rust_bridge` 2.13.0,<br>Flutter pinned, Rust stable MSVC, VS<br>Build Tools);`check-toolchain.ps1`;<br>CI on`windows-latest` catches build<br>rot; upgrade FRB in its own PR with<br>regenerated code|Manoj|Every CI run|
|R-07|**Cable binding (****`IP_UNICAST_IF`) is**<br>**weaker than macOS****`IP_BOUND_IF`**<br>(may not force traffic on all dual-<br>homed setups)|M|M|`A2`spikes on a dual-homed Windows<br>machine; verify with a route check; if<br>unreliable, hide the setting on<br>Windows with an honest explanation<br>rather than silently ignoring it;<br>document on`PLATFORM.md`|Manoj|`A2`spike|
|R-08|**OEM USB/adb quirks and antivirus**<br>**flags on scrcpy**|M|M|Paired-serial rules + guidance; official<br>scrcpy v5.0.1 pinned by SHA-256;<br>never bundle modified binaries; sign<br>releases to reduce AV false positives;<br>diagnostics explains adb state|Manoj|Live testing|
|R-09|**SmartScreen / antivirus distrust of**<br>**unsigned installer**|H|M|Code signing (Azure Trusted Signing or<br>OV/EV cert) documented in §13;<br>timestamped signatures; if unsigned,<br>release notes state it; reproducible<br>deterministic release script|Manoj|M6|

Page **53** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**ID**|**Risk**|**L**|**I**|**Mitigation**|**Owner**|**Review**<br>**trigger**|
|---|---|---|---|---|---|---|
|R-10|**Scope creep from P3**|H|M|Gated/Stretch labels; timebox; never<br>blocks parity; cut order §10.4; each P3<br>needs its own prompt and acceptance|Both|M5 planning|
|R-11|**One developer becomes unavailable**|M|M|Zero-block guarantee §8.2: each track<br>runs alone; contract + notes are the<br>handoff; small PRs; no shared<br>uncommitted state|Both|Any<br>milestone|
|R-12|**Shared-crate regression breaks**<br>**Mac/Linux/Android/Swift**|M|H|`#[cfg(windows)]` scope only; §14.4<br>sign-off; root gates + CI on PR; no<br>shared-crate change mixed with UI PRs|Manoj|Every<br>shared PR|
|R-13|**Imported ****`origin/windows` fixtures**<br>**or docs contain personal device data**<br>(phone serials, real notifications)|M|H|`A0`/`B0`audit all imported test<br>fixtures/docs before merge; sanitize or<br>synthesize; never commit<br>serials/network details;<br>`CLAUDE.local.md` stays ignored|Both|M0–M1|
|R-14|**Windows 10 differences**(missing<br>WinRT/capture/CFAPI/virtual camera<br>behaviors)|M|M|`HostCapabilities` flags; Win11-first<br>policy; honest disabled copy; one<br>Win10 22H2 smoke pass per release;<br>no untested API on 10|Both|M3 onwards|
|R-15|**Global hotkey conflicts and**<br>**keyboard layout issues**(non-US<br>layouts, chords taken by other apps)|M|L|`RegisterHotKey` failure reported in<br>Settings; chords user-editable;<br>normalize and display current layout<br>properly; test with a non-US layout if<br>possible|Manoj + Yashas|M2/M5|
|R-16|**Flutter resource usage /**<br>**performance**(startup time, RAM,<br>mirror CPU)|M|M|Record baselines at M3/M6<br>(`PERF.md`); budgets defined after<br>baseline and tracked; avoid polling;<br>coalesce streams; release-build<br>profiling|Manoj|M3, M6|
|R-17|**Explorer shell extension instability**<br>(COM shim crash affecting Explorer)|M|H|First cut uses plain Send-To shortcuts +<br>CLI (no in-Explorer code); COM<br>`IExplorerCommand` isolated in a<br>separate minimal DLL/package that<br>fails safe; MSIX packaging option;<br>never inject into Explorer processes|Manoj|`A9`|
|R-18|**Unicode, long paths, spaces,**<br>**reserved names**in files/CLI/installer|M|M|Tests with Unicode/spaces/long<br>names; local path handling uses<br>Windows APIs; download naming<br>sanitizes reserved names (`CON`,`NUL`,<br>trailing dots); installer current-user<br>paths|Manoj|`A3`/`A8`|
|R-19|**Licensing/notices**(scrcpy Apache-<br>2.0, fonts, Android APK redistribution<br>if bundled)|L|M|Ship license notices; bundle only<br>official unmodified binaries; APK<br>distribution permission is explicitly<br>granted by the project (GPL app) and<br>version/hash recorded; GPL source<br>availability is the repo|Manoj|M6|
|R-20|**Notification listener health gaps**<br>**from Android**(MessagingStyle B-2,<br>rebind after disconnect,<br>`Notification.when` A-5) make<br>alerts look broken on Windows|M|M|These are shared-core/Android issues<br>tracked on`main`;the Windows UI<br>reports`listenerHealthy` honestly<br>and surfaces a "re-check" action; do<br>not hide warnings; coordinate fixes in<br>shared code, not Windows hacks|Manoj<br>(coordination) +<br>Yashas (honest UI)|Live testing|

Page **54** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **13. Release and distribution** 

#### **13.1 Versioning and artifacts** 

- **Versioning:** the Windows app version follows the repository release tag (the existing Windows build script accepts a CalVer-style <mark>`-Version 2026.12.6`</mark> ; the release workflow stamps the tag's version into <mark>`pubspec.yaml`</mark> build metadata, the installer and the exe). The <mark>`conduitApiVersion`</mark> is independent and unchanged by app releases. 

- **Artifacts per release:** 

   **1.** <mark>`Conduit-Setup-<version>.exe`</mark> — Inno Setup installer, **per-user, no admin required** by default (installs under <mark>`%LOCALAPPDATA%\Programs\Conduit`</mark> ), Start Menu shortcut with explicit AppUserModelID, optional desktop shortcut, optional "start with Windows", uninstaller. Offers "Remove settings and paired phones" during uninstall (credentials are removed with paired phones; local settings/caches removed only if chosen). 

   **2.** <mark>`Conduit-<version>-win64.zip`</mark> — portable: exe + required DLLs + scrcpy bundle; no installer needed; settings still live in <mark>`%APPDATA%`</mark> / <mark>`%LOCALAPPDATA%`</mark> . 

   **3.** <mark>`SHA256SUMS.txt`</mark> with both. Optionally <mark>`.msix`</mark> from P3-19. 

- **Source archive/notices:** GPL-3.0-or-later (repo), <mark>`LICENSE`</mark> + third-party notices for scrcpy, fonts, Material Symbols and any bundled binaries. No proprietary blobs. 

- **No auto-update.** "About" shows the version and a "Open releases page" button that calls <mark>`openExternalUri`</mark> only when clicked (the app itself makes no network request). 

#### **13.2 Build pipeline** 

**1.** Tag pushed to the repository triggers <mark>`release.yml`</mark> (existing workflow extended) on <mark>`windows-latest`</mark> . 

**2.** Steps: checkout → Rust + Flutter pinned → <mark>`scripts/build-windows.ps1 -Version <tag> -Installer - Zip`</mark> → optional signing (if secrets present) → checksums → attach to GitHub Release → publish release notes (Windows section prepended to the existing release notes). 

**3.** Signing: preferred **Azure Trusted Signing** (certificate profile in CI) or an OV/EV code-signing certificate with <mark>`signtool sign /fd SHA256 /tr /td <timestamp-url>`</mark> on the exe, installer and uninstaller. When secrets are absent the workflow succeeds and the release notes mark the build as **unsigned** . Never commit certificates or passwords; document secret names in <mark>`windows/README.md`</mark> (no values). 

**4.** Reproducibility: lockfiles committed ( <mark>`Cargo.lock` ,</mark> <mark>`pubspec.lock` )</mark> , pinned Flutter and FRB versions, pinned scrcpy SHA-256, pinned GitHub Actions SHAs. 

**5.** A failed release run never leaves a draft release with partial assets: attach artifacts only after all builds succeed. 

#### **13.3 Release checklist (executed by** **`I2` )** 

- ☐ <mark>`ci.yml`</mark> green on the release commit (all jobs). 

- ☐ `I2` checklist and <mark>`WINDOWS-LIVE-CHECK.md`</mark> all required rows <mark>`pass`</mark> (or documented accepted limitations). 

- ☐ Version stamped consistently: exe file version, About screen, installer name, zip name, tag. 

- ☐ Fresh Windows 11 VM: install → onboarding → pair → P1/P2 happy path → uninstall (with and without data removal). Windows 10 22H2 smoke pass. 

- ☐ Portable zip runs from a different folder/user profile without admin. 

- ☐ No diagnostics/log file contains content, serials or tokens (inspect a fresh run). 

Page **55** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

- ☐ Uninstall leaves no startup entry, shortcut, shell verb, scheduled task or running process. 

- ☐ Third-party notices and LICENSE present in installer and zip. 

- ☐ Release notes: Windows section (new features, fixes, known limitations, unsigned notice if applicable). 

- ☐ Both developers sign off in the release PR. 

Page **56** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **14. Conventions and team protocol** 

#### **14.1 Commits, branches, PRs** 

- Branch names: <mark>`win/bootstrap`</mark> , <mark>`win/platform` ,</mark> <mark>`win/ui` ;</mark> short-lived topics may be <mark>`win/<track>/<topic>`</mark> . Prompt sessions end with **uncommitted changes or a local commit only if the developer asked** — the developer decides when to commit/push. 

- Commit messages follow the repository's existing style: short imperative subject with an optional area prefix ( <mark>`Windows: ...` ,</mark> <mark>`Windows host: ...`</mark> , <mark>`Windows UI: ...` )</mark> , body explaining why, no secrets/content. 

- PRs: small, single-purpose; body uses the template: **What / Why / Files touched / Contract change (none | X1 link) / Gates run (exact commands + results) / Live verification (or "not phone-dependent") / Screenshots for UI** . Draft PRs are welcome for work in progress; CI must be green to merge. 

- Do not merge your own PR while the other track's required CI check is red for a shared reason without noting it; cross-track review is requested only for contract and shared-doc changes. 

#### **14.2 Code style** 

- **Rust:** <mark>`rustfmt`</mark> defaults; <mark>`thiserror`</mark> errors; no <mark>`unwrap` /</mark> <mark>`expect`</mark> in library code; <mark>`zeroize`</mark> on secret buffers; <mark>`#[cfg(windows)]`</mark> around Windows-only modules; keep <mark>`conduit_host`</mark> free of Flutter/FRB; comments explain why, not what; user-facing strings in English and never containing content. 

- **Dart/Flutter:** follow <mark>`windows/analysis_options.yaml`</mark> ( <mark>`flutter_lints`</mark> ); <mark>`const`</mark> constructors; no generatedcode imports outside the two bridge files; widgets in <mark>`lib/ui/**` ,</mark> controllers/state in <mark>`lib/app/**`</mark> , contract in <mark>`lib/bridge/**` ;</mark> no business logic inside widgets; no direct <mark>`dart:io`</mark> process spawning from UI code (host does it). 

- **C++ runner:** minimal, only what Flutter/Windows requires (window class, messages, DPI manifest, single instance hand-off if not in host). Keep changes commented and small. 

- **PowerShell:** <mark>`Set-StrictMode -Version Latest`</mark> , <mark>`$ErrorActionPreference = 'Stop'`</mark> , argument arrays, no string interpolation of untrusted values, no <mark>`Invoke-Expression` ,</mark> <mark>`-WhatIf` -</mark> style checks where destructive. 

- **Markdown/docs:** wrap at ~110 columns like the existing docs, fenced commands with language, no secrets, update the "Contents" when adding top-level sections. 

#### **14.3 Privacy rules for development artifacts** 

- Never put phone serials, IP addresses, Wi-Fi names/passwords, notification text, OTPs, clipboard contents, file contents, keys or tokens into commits, tests/fixtures, PR descriptions, screenshots, notes files, prompts to Claude, or issue comments. Use placeholders ( <mark>`<serial>` ,</mark> <mark>`<message>` )</mark> . 

- Logs are sanitized by construction; when debugging, log IDs, states, counts, timings and error codes only. 

- Screenshots for PRs use fake scenarios or synthetic data; if a real device screenshot is ever needed, blur or avoid notifications/messages and never include serials ( <mark>`adb devices`</mark> output). 

- The git-ignored <mark>`CLAUDE.local.md`</mark> and <mark>`scripts/probes/results/`</mark> remain local; never force-add them. 

#### **14.4 Shared** **`crates/**` changes — sign-off rule** 

A Windows change may touch shared crates only when it is genuinely shared logic or a Windows-specific branch. Allowed examples: <mark>`#[cfg(windows)]`</mark> implementations inside existing modules (like <mark>`adb_command`</mark> in <mark>`crates/conduit-transport/src/hooks.rs` )</mark> , a bug fix that affects all hosts, and additive cross-platform API where Swift/Kotlin/Linux callers keep compiling unchanged. 

Page **57** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

Requirements for any shared-crate PR: 

**1.** Separate PR, titled <mark>`core: <what>`</mark> (not mixed with Windows host/UI changes). 

**2.** Prefer <mark>`#[cfg(windows)]`</mark> so macOS/Linux code paths are byte-identical in behaviour. 

**3.** Run and report: root <mark>`cargo test --workspace`</mark> ; if <mark>`conduit-ffi`</mark> public API changed, also Android <mark>`./gradlew test`</mark> and Swift <mark>`swift test --package-path macos`</mark> when a Mac is available — otherwise rely on CI and state that in the PR; if transport/VFS behaviour changed, Linux <mark>`cargo test --manifest-path linux/Cargo.toml --workspace`</mark> . 

**4.** Both developers acknowledge in the PR thread before merge (this is the only mandatory cross-review). 

**5.** No new dependency in shared crates unless it builds on all hosts and is justified in the PR. 

**6.** Update <mark>`Cargo.lock`</mark> and confirm no <mark>`panic = "abort"`</mark> anywhere. 

#### **14.5 Documentation map and update rules** 

|**Document**|**Owner**|**When to update**|
|---|---|---|
|`windows/docs/PORTING-STATUS.md`|both (own rows)|End of every session: feature/status moves, blockers, live<br>verification date|
|`windows/docs/BRIDGE-CONTRACT.md`|both (add-only)|Every contract addition (`X1`)|
|`windows/docs/PLATFORM.md`|Manoj|Architecture of`conduit_host`, service list, commands,<br>diagnostic codes, platform limitations (cable binding, UIPI,<br>Win10 gaps)|
|`windows/docs/UI.md`|Yashas|Design system, look tokens, screen map, navigation, keyboard<br>shortcuts, accessibility notes, demo mode|
|`windows/docs/WINDOWS-LIVE-CHECK.md`|both (own rows)|After each live verification run|
|`windows/docs/DECISIONS.md`|Manoj (append), Yashas<br>may propose|Any new ADR (copy format from §5.5)|
|`windows/docs/PERF.md`|Manoj|M3 and M6 measurements|
|`windows/README.md`,<br>`windows/CLAUDE.md`|Manoj|Build commands, prerequisites, agent rules; update when the<br>contract boundary changes|
|Root`README.md`,`AGENTS.md`,`CLAUDE.md`,<br>`docs/HANDOFF.md`|Manoj (single writer)|At M1 and before 1.0 (Windows host section; AGENTS and<br>CLAUDE in the same change)|
|`windows/docs/WINDOWS-PORT-PLAN.md`,<br>`WINDOWS-PROMPTS.md`|shared baseline|Only by agreement of both developers (note changes in the<br>doc's change log at the end)|

#### **14.6 Working with Claude in this project** 

- Use **one prompt from Doc 2 per session** ; start in Plan mode with extended thinking on for A/B prompts that touch more than two files. Approve the plan before it edits. 

- Keep the project instructions / Constitution (§2 of Doc 2) in the session so invariants are always in context. The prompts assume the model can read the repo and run PowerShell commands on Windows. 

- The model reads the shared blocks, the prompt, the plan sections it references, the notes file of the owner, and the files it needs — nothing more. Avoid pasting large files into the conversation; point to paths. 

- The model must run the prompt's verification commands and report actual outputs (never claim a check ran if it did not). If a command cannot run on the current machine (no phone, no Inno Setup, no Mac), it says so and records it as <mark>`not run`</mark> — no guessing. 

- **No commit, push or branch creation unless the developer explicitly asks in that session.** 

- End every session with the notes-file update and a short report (format in Doc 2 §2, block S2). 

Page **58** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

#### **14.7 Decision log and change control for this plan** 

- ADRs start in §5.5 of this plan; new ones are appended to <mark>`windows/docs/DECISIONS.md`</mark> in the same incremental style (Context, Decision, Consequences). If a decision changes an earlier one, mark the old one <mark>`Superseded by ADR-xxx`</mark> rather than deleting it. 

- Changes to this plan itself: either developer may propose; both must agree (message or PR review); the document's header version increments (1.0 → 1.1 …) and a row is added to the change log below. 

- The prompts in Doc 2 follow the plan; if a prompt conflicts with the plan, the plan wins and the prompt is fixed. 

##### **Plan change log** 

|**Version**|**Date**|**Author**|**Change**|
|---|---|---|---|
|1.0|2026-12-28|Manoj + Yashas|Initial approved plan (Option A, two tracks, Bridge|
||||Contract v1, P0–P3 backlog)|

Page **59** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

### **15. Appendices** 

#### **Appendix A — Target** **`windows/` file tree** 

Legend: **[A]** Manoj · **[B]** Yashas · **[S]** shared (add-only / agreed) · _(existing)_ already in <mark>`origin/windows`</mark> . Names of new modules are indicative; the existing names from <mark>`origin/windows`</mark> are kept unless a rename is agreed. 

|`windows/`<br>`├─ README.md                                   [A] (existing, rewritten)`|
|---|
|<br>`├─ CLAUDE.md                                   [A] (existing, updated)`<br>|
|`├─ pubspec.yaml, pubspec.lock                  [split] (existing)`|
|<br>`├─ analysis_options.yaml                       [B] (existing)`|
|`├─ flutter_rust_bridge.yaml                    [A] (existing)`<br>|
|`├─ .metadata, .gitignore                       [A]`|
|<br>`├─ assets/                                     [B]`|
|`│  ├─ fonts/ (Plus Jakarta Sans, MaterialSymbolsRounded)   (existing)`<br>|
|`│  ├─ themes/terminal-themes.json, THIRD_PARTY_NOTICES.md  (existing)`<br>|
|`│  └─ tray/ app_icon_1024.png, tray_*.ico/png              (existing)`|
|`├─ docs/`|
|`│  ├─ PORTING-STATUS.md                        [split rows] (existing, rewritten)`<br>|
|`│  ├─ BRIDGE-CONTRACT.md                       [S] (new, M1)`|
|`│  ├─ WINDOWS-PORT-PLAN.md                     [S] (copy of Doc 1)`|
|`│  ├─ WINDOWS-PROMPTS.md                       [S] (copy of Doc 2)`<br>|
|`│  ├─ WINDOWS-LIVE-CHECK.md                    [split rows] (new, M2)`|
|<br>`│  ├─ PLATFORM.md                              [A] (new)`|
|`│  ├─ UI.md                                    [B] (new)`|
|`│  ├─ DECISIONS.md                             [A appends] (new)`|
|`│  ├─ PERF.md                                  [A] (new)`|
|`│  └─ mac-design-spec.md                       (existing)`|
|`├─ lib/`|
|<br>`│  ├─ main.dart                                [B] (existing, refactored)`|
|`│  ├─ app/                                     [B] controllers, env, stores, settings, theme store …`<br>|
|`│  ├─ bridge/`<br>|
|`│  │  ├─ conduit_api.dart                      [S] (new, M1)`|
|`│  │  ├─ models.dart                           [S] (new, M1)`|
|`│  │  ├─ conduit_api_factory.dart              [B] (new, M1)`|
|<br>`│  │  ├─ fake_conduit_api.dart                 [B] (new, M1)`<br>|
|`│  │  ├─ fake_scenarios.dart                   [B] (new, M1)`<br>|
|`│  │  ├─ rust_conduit_api.dart                 [A] (new, M2)`<br>|
|`│  │  └─ rust_bridge.dart                      [A] (generated setup)`|
|<br>`│  ├─ src/rust/**                              [A, generated] (existing; never hand-edited)`|
|`│  ├─ design/                                  [B] tokens, themes (Pixel + Liquid Glass), motion, widgets`<br>|
|`│  ├─ ui/`|
|<br>`│  │  ├─ shell/                                [B] workspace, nav pill, window chrome, command palette`|
|`│  │  ├─ screens/home, alerts, files, apps, mirror, camera, pc_mode, settings, onboarding, remote_pc … [B]`<br>|
|`│  │  ├─ overlays/                             [B] fake/preview overlay presenter + visual spec source`|
|<br>`│  │  └─ widgets/                              [B]`|
|`│  └─ util/                                    [B]`<br>|
|`├─ test/                                       [B]`|
|<br>`│  ├─ bridge/ (fake scenarios, boundary_test.dart, contract_behavior_test.dart)`|
|`│  ├─ ui/ (widget tests per screen)`<br>|
|`│  ├─ golden/ (look tokens key surfaces)`|
|`,`<br>`│  └─ fixtures/ (synthetic only — audited)`|
|<br>`├─ integration_test/                           [split files]`|
|`│  ├─ fakeflowstest.dart                     [B]`|
|`__`<br>`│  └─ backendsmoketest.dart                  [A]`|
|`__`<br>`├─ rust/                                       [A]`<br>`│  ├─ Cargotoml (workspace root package) Cargolock`|
|`.   , .`<br>`│  ├─ flutterrustbridge.yaml (in windows/)`|
|`__`<br>`│  ├─ src/api/**                               [A] FRB API: session, pairing, alerts, files, apps,`|
|`│  │                                              media, mirror, pc_mode, shell, settings, diagnostics …`<br>|
|`│  ├─ src/frbgenerated.rs (generated)`|
|`_`<br>`│  ├─ host/                                    [A] crate conduit_host (no Flutter/FRB)`|
|`│  │  ├─ Cargo.toml`<br>|
|`│  │  └─ src/ lib.rs, creds.rs, prefs.rs, adb.rs, clipboard.rs, net.rs (mdns/adapters/gateway/cable/ble),`|
|<br>`│  │           proc.rs, scrcpy.rs, shell/ (tray, hotkey, single_instance, window, monitor, dialog,`|

Page **60** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

```
│  │           alert_host, power, focus, smtc, jumplist, shell_ext), pcmode.rs, remote_pc.rs,
│  │           media/ (mf decode, capture, encode, audio), cloudfiles.rs, vault.rs, diag.rs
│  ├─ cli/                                     [A] crate/binary conduit-cli
│  └─ tests/                                   [A] integration tests, mock companion support
├─ rust_builder/                               [A] (existing cargokit plugin)
├─ scripts/                                    [A]
│  ├─ build-windows.ps1, fetch-scrcpy-windows.ps1   (existing, extended)
│  ├─ check-toolchain.ps1, run-windows.ps1, test-windows.ps1 (new)
│  └─ phone-serial.ps1                        (new, paired-serial resolver)
└─ windows/                                    [A] (existing runner + installer)
   ├─ runner/ main.cpp, flutter_window.cpp, win32_window.*, Runner.rc, resources, runner.exe.manifest (DPI v2)
   └─ installer/conduit.iss
```

Also touched outside <mark>`windows/`</mark> (Manoj): <mark>`.github/workflows/ci.yml` ,</mark> <mark>`.github/workflows/release.yml`</mark> (Windows jobs only), <mark>`.gitignore`</mark> , <mark>`README.md` ,</mark> <mark>`AGENTS.md` ,</mark> <mark>`CLAUDE.md` ,</mark> <mark>`docs/HANDOFF.md`</mark> (pointer section), and optional <mark>`#[cfg(windows)]`</mark> lines in <mark>`crates/**` .</mark> 

#### **Appendix B — Bridge Contract domain index (quick reference)** 

|**Domain**<br>D1 Lifecycle &<br>capabilities|**Methods**<br>`initialize`, `dispose`,`appInfo`,`capabilities`|**Streams**<br>—|**Snapshot getters / notes**<br>`initialize` returns<br>`HostCapabilities`|
|---|---|---|---|
|D2 Session & transport|`connect`,`disconnect`, `probeNow`,`setRouteHold`,<br>`setTransportMode`, `setLanEndpoints`,<br>`setCableInterface`, `redialWhenIdle`,<br>`lanLocalAddress`, `ping`,`setHideSensitiveApps`,<br>`networkAdapters`|`session`,`usbPresence`,<br>`lanEndpoints`|`sessionSnapshot`|
|D3 Phones, pairing & BLE|`setActivePhone`, `renamePhone`,`forgetPhone`,<br>`startCodePairing`, `submitPairingCode`,<br>`startQrPairing`, `cancelPairing`,`acceptUsbPair`,<br>`declineUsbPair`, `bleStatus`,`startBleFind`,<br>`stopBleFind`|`phones`, `pairing`,<br>`usbPairOffers`, `ble`|`phoneRoster`|
|D4 Alerts & calls|`dismissAlert`, `dismissAllAlerts`,`sendTestAlert`,<br>`answerCall`, `declineCall`|`alerts`, `call`|`alertSnapshot`,<br>`callSnapshot`|
|D5 Overlay host|`showOverlay`, `updateOverlay`,`dismissOverlay`,<br>`dismissAllOverlays`|`overlayActions`|—|
|D6 Clipboard & text|`setClipboardSync`, `copyClipboardToPhone`,<br>`sendTextToPhone`|`clipboard`|`clipboardStatus`|
|D7 Telemetry & media|`playerAction`|`telemetry`,<br>`nowPlaying`|`telemetrySnapshot`,<br>`nowPlayingSnapshot`|
|D8 Files & transfers|`vfsRoots`, `listDirectory`,`searchFiles`,`statFile`,<br>`thumbnail`, `enqueueDownload`, `enqueueUpload`,<br>`transferHistory`, `cancelTransfer`,<br>`clearTransferHistory`, `createDirectory`,<br>`renamePath`, `deletePath`|`transfers`|—|
|D9 Apps|`listApps`, `appIcon`,`appInfo`,`launchApp`,`stopApp`,<br>`uninstallApp`, `installApk`|`apps`,`appOperations`|—|
|D10 Handoff & share|`respondToHandoff`, `respondToShare`,<br>`sendUriToPhone`|`incomingHandoff`,<br>`incomingShares`|—|
|D11 Mirror, camera,<br>scrcpy|`scrcpyStatus`, `startMirror`,`stopMirror`,<br>`startCamera`, `stopCamera`,`cameraOptions`,<br>`stopRecording`, `adbBridgeInfo`,<br>`setAdbBridgeEnabled`, `armWirelessAdb`|`mirror`, `camera`,<br>`wirelessScrcpy`|`mirrorSnapshot`,<br>`cameraSnapshot`;<br>recording starts via<br>`MirrorRequest.record`|
|D12 PC Mode, windows,<br>levels, Remote PC|`startPcMode`, `stopPcMode`,`openAppWindow`,<br>`closeAppWindow`, `focusAppWindow`,<br>`setMediaVolume`, `setBrightness`,`startRemotePc`,<br>`stopRemotePc`|`pcMode`, `appWindows`,<br>`deviceLevels`,<br>`remotePc`|`pcModeSnapshot`,<br>`deviceLevelsSnapshot`<br>, `remotePcSnapshot`|

Page **61** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**Domain**|**Methods**|**Streams**|**Snapshot getters / notes**|
|---|---|---|---|
|D13 Surfaces & live input|`listSurfaces`, `sendTouch`,`sendScroll`,`sendKey`,<br>`sendText`, `sendEdit`|`surfaces`,<br>`surfaceFrames`|—|
|D14 Shell, dialogs,<br>power, focus, settings,<br>diagnostics|`configureShell`, `shellInfo`,`pickFile`,`pickFiles`,<br>`pickFolder`, `pickSaveFile`,`powerSnapshot`,<br>`focusSnapshot`, `getSettings`, `updateSettings`,<br>`resetSettings`, `runDiagnostics`,<br>`diagnosticsText`, `openExternalUri`|`shellEvents`,`power`,<br>`focus`,<br>`settingsStream`,<br>`problems`|—|
|D15 Windows-exclusive<br>(P3, reserved)|`vaultStatus`, `verifyHello`,`setVaultLockEnabled`,<br>`proximityLockState`, `setProximityLockEnabled`,<br>`shellIntegrationStatus`,<br>`setShellIntegrationEnabled`,<br>`respondToIncomingShellFiles`,<br>`cloudFilesStatus`, `setCloudFilesMountEnabled`,<br>`setVirtualCameraActive`,<br>`requestGenericSystemToast`|`incomingShellFiles`|Activated per feature via<br>`X1`|

#### **Appendix C — Prompt index (see Doc 2 for full prompts)** 

|**Prompt**<br>`Z0`Day-0 Bootstrap|**Owner**<br>Either (runs once)|**Milestone**<br>M0|**Covers**<br>Import`windows/` onto`main`,docs, first CI run|
|---|---|---|---|
|`A0`Platform audit|Manoj|M1|Audit, toolchain, CI, baseline smoke, docs, fixture privacy<br>review|
|`A1`Host foundation|Manoj|M2|Creds, prefs, adb, proc hygiene, clipboard, logging, bundled<br>APK asset|
|`A2`Network services|Manoj|M2–M4|mDNS, adapters, gateway, hops, cable binding, BLE|
|`A3`Bridge v1|Manoj|M2–M3|FRB over current core,`RustConduitApi`, pairing, roster, USB<br>pair, setup grants|
|`A4`Win32 shell services|Manoj|M2–M5|Window, monitors/DPI, hotkeys, tray, single instance,<br>dialogs, alert host, Focus Assist, SMTC, power, generic toasts|
|`A5`Mirror/Camera/Wireless scrcpy|Manoj|M3–M4|scrcpy bundle, session manager, recording, wireless<br>hardening, ADB bridge|
|`A6`PC Mode host|Manoj|M4|PC Mode, app windows, Game Mode, levels, multi-monitor<br>DPI|
|`A7`Media path & Remote PC|Manoj|M4–M5|MF decode spike, audio, screen capture/recording, Remote<br>PC, virtual webcam spike|
|`A8`Packaging, CI, release, CLI|Manoj|M5–M6|`conduit-cli`,installer, zip, signing, release workflow,<br>diagnostics, perf|
|`A9`Windows-exclusive platform|Manoj|M5|Send to phone shell, Share target, Cloud Files, Hello vault,<br>XInput, proximity lock, jump lists|
|`B0`Contract + FakeConduitApi|Yashas|M1|Contract files, fakes, scenarios, boundary test, factory|
|`B1`Design system & shell|Yashas|M2|Pixel + Liquid Glass tokens, workspace, nav, window chrome,<br>states|
|`B2`Home, Now Playing, quick actions|Yashas|M2–M5|Home, telemetry, player, Send to Phone, power/SMTC<br>settings UI|
|`B3`Alerts & calls UX|Yashas|M2–M5|Alert list, overlay spec, call panel, Focus Assist, generic toast<br>setting|
|`B4`Pairing & Settings|Yashas|M2–M5|Pairing flows, roster, settings sections, setup wizard, vault,<br>BLE|
|`B5`Files & Apps|Yashas|M2–M5|Files browser, transfers, media, apps, Cloud Files status|

Page **62** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**Prompt**|**Owner**|**Milestone**|**Covers**|
|---|---|---|---|
|`B6`Mirror, Camera, PC Mode UI|Yashas|M2–M5|Mirror/camera controls, PC Mode UI host, Game Mode,<br>Remote PC, capture UI|
|`B7`Search, themes, shortcuts, a11y|Yashas|M4|Command search, theme studio, shortcut editor, accessibility|
|`B8`Fake scenarios, tests, Windows-<br>exclusive UX|Yashas|M4–M5|Golden/widget tests, demo mode, onboarding, shell<br>integration UX, live check rows|
|`B9`Integration polish|Yashas|M5–M6|Real-backend switch, error/empty/loading audit, perf polish,<br>final QA|
|`X1`Contract Change Request|Either|any|Add-only contract change template|
|`I1`M3 integration day|Either (joint)|M3|First real-phone gate|
|`I2`Release candidate gate|Manoj leads,<br>Yashas verifies|M6|Release checklist §13.3|

#### **Appendix D — References** 

Repository ( <mark>`main` )</mark> : 

- <mark>`AGENTS.md` ,</mark> <mark>`CLAUDE.md`</mark> — hard rules (mirrors; must agree) 

- <mark>`README.md`</mark> — product overview and host list 

- <mark>`docs/HANDOFF.md`</mark> — master reference; §10.7b–o for post-audit features; §15 Linux port 

- <mark>`docs/design/2026-12-25-one-conduit-plan.md`</mark> — shared features/flow contract for all hosts 

- <mark>`docs/design/2026-12-13-anywhere-link-plan.md`</mark> — upstream hop probing (TTL 2–4) 

- <mark>`docs/linux/PLAN.md` ,</mark> <mark>`docs/linux/STATUS.md`</mark> , <mark>`docs/linux/TESTING.md`</mark> — parity matrix and live-check model 

- <mark>`docs/perf/`</mark> — Phase 0 and Linux performance baselines 

- <mark>`crates/conduit-ffi/src/`</mark> — current FFI surface ( <mark>`lib` ,</mark> <mark>`device` ,</mark> <mark>`files` ,</mark> <mark>`apps_camera` ,</mark> <mark>`handoff` ,</mark> <mark>`share` ,</mark> <mark>`media` ,</mark> <mark>`adb_bridge` ,</mark> <mark>`pairing`</mark> , <mark>`ble` ,</mark> <mark>`phones` ,</mark> <mark>`remote_pc` ,</mark> <mark>`surfaces` ,</mark> <mark>`usb_pair` )</mark> 

- <mark>`crates/conduit-transport/src/hooks.rs`</mark> — <mark>`CREATE_NO_WINDOW`</mark> adb spawn (already on <mark>`main`</mark> ) 

- <mark>`crates/conduit-protocol/src/`</mark> — protocol v3, frame, pairing, BLE, player, surfaces codecs; <mark>`testdata/*.hex`</mark> 

- <mark>`linux/crates/conduit-e2e`</mark> , <mark>`linux/crates/conduit-mirror` ,</mark> <mark>`linux/crates/conduit-scrcpy`</mark> — references for mock companion, mirror/PC Mode and scrcpy orchestration 

- <mark>`.github/workflows/ci.yml`</mark> , <mark>`linux.yml` ,</mark> <mark>`release.yml`</mark> — CI and release conventions 

- <mark>`scripts/probes/`</mark> — probe conventions (results stay local, git-ignored) 

On <mark>`origin/windows`</mark> (read with <mark>`git show origin/windows:<path>`</mark> while not merged): 

- <mark>`windows/README.md`</mark> — build/run instructions, prerequisites, scrcpy bundle notes 

- <mark>`windows/CLAUDE.md`</mark> — Windows rules (overlay alerts, clipboard exclusions, <mark>`CREATE_NO_WINDOW`</mark> , bridge rules) 

- <mark>`windows/docs/PORTING-STATUS.md`</mark> — inherited status and open items (PC Mode live test, Explorer mount, Media Foundation decoder, first CI installer run, Ctrl+F/Ctrl+R) 

- <mark>`windows/docs/mac-design-spec.md`</mark> — measured Mac design specification for the Flutter UI 

- <mark>`windows/docs/`</mark> — design spec and port status 

- <mark>`windows/scripts/build-windows.ps1`</mark> , <mark>`windows/scripts/fetch-scrcpy-windows.ps1`</mark> — build and pinned scrcpy v5.0.1 (SHA-256 verified) 

- <mark>`windows/rust/host/`</mark> — existing <mark>`conduit_host`</mark> services (creds <mark>`CNDW`</mark> v1, adb rules, clipboard, LAN interfaces, mDNS, prefs) 

Page **63** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

- <mark>`windows/pubspec.yaml` ,</mark> <mark>`windows/rust/Cargo.toml`</mark> , <mark>`windows/rust/host/Cargo.toml`</mark> — toolchain and dependency facts (FRB 2.13.0, Dart SDK ^3.14.0, Flutter 3.50.x in CI) 

External references (implementation time): Microsoft Learn — Cloud Files API (cfapi), Media Foundation ( <mark>`IMFDXGIDeviceManager` ,</mark> decoder/encoder MFTs), <mark>`Windows.Graphics.Capture` ,</mark> <mark>`SystemMediaTransportControls` ,</mark> <mark>`SHQueryUserNotificationState` ,</mark> <mark>`RegisterHotKey` ,</mark> <mark>`Shell_NotifyIcon`</mark> , <mark>`SendInput` ,</mark> <mark>`UserConsentVerifier`</mark> , <mark>`DataTransferManager`</mark> (Share), <mark>`Windows.Devices.Bluetooth`</mark> , <mark>`IP_UNICAST_IF` ,</mark> Windows clipboard cloud/history format names, Inno Setup documentation, flutter_rust_bridge 2.x documentation, scrcpy documentation. 

#### **Appendix E — Glossary** 

|**Term**|**Meaning**|
|---|---|
|**ADR**|Architecture Decision Record — short "Context / Decision / Consequences" note (§5.5,`DECISIONS.md`)|
|**ADB bridge**|Conduit's encrypted tunnel carrying adb (and other local clients) to the phone without exposing adbd<br>on the network; local end binds`127.0.0.1`|
|**AUMID**|Windows Application User Model ID — identity used by shortcuts, jump lists, toast notifications and<br>SMTC|
|**Bridge Contract**|The frozen Dart interface (`ConduitApi`,`models.dart`)shared by the two tracks (§9)|
|**cfapi**|Windows Cloud Files API — user-mode API for placeholder sync roots in Explorer (P3-03)|
|**CNDW**|Credential payload format used by`conduit_host` for `keyring` entries|
|**Concealed clipboard**|Secret clipboard content flagged so Conduit never syncs it; on Windows written with<br>`ExcludeClipboardContentFromMonitorProcessing` and the history/cloud opt-out formats|
|**D3D11VA**|Direct3D 11 video acceleration — hardware H.264 decoding/encoding path for Media Foundation|
|**DPAPI**|Windows Data Protection API — per-user encryption behind Credential Manager and the optional vault|
|**DPI awareness v2**|Per-monitor DPI awareness mode in the Windows app manifest; required for crisp multi-monitor UI|
|**DXGI Desktop Duplication**|Low-level Windows API for capturing a monitor's output on the GPU|
|**Fake mode /****`CONDUIT_FAKE`**|Running the Flutter app with`FakeConduitApi` (no Rust, no phone) for development, demos and tests|
|**FRB**|`flutter_rust_bridge`— generates Dart bindings for the Rust bridge crate|
|**Gated / Stretch / Candidate**|P3 delivery tiers: built if time allows after parity / post-1.0 candidate / recorded only|
|**Jump list**|Taskbar right-click menu of tasks for the app (P3-10)|
|**LanAccessGuard**|Phone-side guard allowing non-loopback binds only in Wireless Mode with a pairing present, with<br>lockout|
|**MF / MFT**|Media Foundation / Media Foundation Transform (decoder or encoder component)|
|**Overlay host**|The native, non-activating, always-on-top window process that renders alert toasts and the call panel<br>without stealing focus|
|**Paired-phone-only rule**|Every adb command targets only the verified paired phone serial (`-s <serial>`, `pm path`<br>`com.conduit.companion`) — never "first device", never bare`adb`|
|**PC Mode**|scrcpy virtual display presented as a desktop-like window with taskbar, tiling and app windows|
|**Remote PC**|The phone controlling this PC: screen capture + input injection from the phone, consented per session|
|**scrcpy**|Open-source Android screen mirroring/control tool; bundled pinned v5.0.1 on Windows|
|**Shizuku**|Android tool sharing adbd TCP 5555; Conduit never closes or moves 5555|
|**SMTC**|Windows System Media Transport Controls — media overlay and hardware media keys (P3-17)|
|**Surface**|A phone-side rendered frame stream (screen/camera or app surface) carried over the tunnel; input<br>coordinates are normalized|
|**Track A / Track B**|Manoj (platform & Rust) / Yashas (Flutter app & UX)|

Page **64** of **65** 

Conduit v2 · Windows Port · Master Plan 

Conduit for Windows — Master Plan 

**Doc 1 of 2** 

|**Term**|**Meaning**|
|---|---|
|**UAC / UIPI**|User Account Control / User Interface Privilege Isolation — `SendInput` cannot drive elevated windows<br>from a non-elevated process; documented honestly|
|**UHID**|scrcpy's virtual HID mode (used for gamepad forwarding where supported)|
|**WASAPI**|Windows audio API; playback for phone sound and loopback capture for Remote PC audio|
|**WinRT**|Windows Runtime APIs (Bluetooth LE, Share, Windows.Graphics.Capture, UserConsentVerifier, SMTC,<br>toasts)|
|**Zero-click USB pairing**|Plugging in a valid paired-phone-rule device offers pairing with a 6-digit SAS confirmation, no code<br>typing or QR|
|**W-Pn-NN**|Work item IDs (phase n, item NN) used across both documents and status tracking|

_End of Doc 1 — Conduit for Windows: Master Plan, Feature Backlog & Work Division (v1.0, 2026-12-28)._ 

Page **65** of **65** 

Conduit v2 · Windows Port · Master Plan 

