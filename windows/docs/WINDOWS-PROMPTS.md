<!-- Converted from Conduit-Windows-Master-Prompts.pdf (2026-12-31). Text is unchanged; only the format is Markdown. -->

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

## Master Prompt Pack 

(Claude Opus 5.6 / "claude ultra") 

|**DOCUMENT**|Doc 2 of 2 — Master prompts for implementing the Windows port|
|---|---|
|**COMPANION**|`Conduit-Windows-Port-Master-Plan.md`(Doc 1 — the plan, backlog, work division, Bridge Contract)|
|**VERSION**|1.0 — 2026-12-28|
|**FOR**|**Manoj**(Track A — Windows Platform & Rust, prompts`A0`–`A9`) ·**Yashas**(Track B — Flutter App & UX,<br>prompts`B0`–`B9`)|
|**SHARED PROMPTS**|`Z0`Day-0 Bootstrap (either runs once) ·`X1`Contract Change Request (either) ·`I1`M3 Integration Day<br>(joint) ·`I2`Release Candidate Gate (Manoj leads)|
|**DESIGNED FOR**|Claude Opus 5.6 ("claude ultra") with extended thinking and tool use (Claude Code / Claude with repo<br>access on Windows)|
|**R EPOSITORY**|`main` @`0d87306`; plan documents copied to`windows/docs/WINDOWS-PORT-PLAN.md`and<br>`windows/docs/WINDOWS-PROMPTS.md`after Day 0|

Conduit v2 · Windows Port — Doc 2 of 2 

**Version 1.0 — 2026-12-28** 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

## Contents 

|**0. How to use this prompt pack .......................................................................................................................... 3**|
|---|
|0.1 Who runs what, in what order ............................................................................................................................................. 3|
|0.2 The session ritual (do this every time) ................................................................................................................................. 3|
|0.3 Environment assumptions (stated to the model in every prompt) ...................................................................................... 3|
|0.4 If you are using the Claude desktop app or web instead of Claude Code ............................................................................ 4|
|**1. How these prompts are engineered for Opus-class Claude .............................................................................. 5**|
|**2. Shared blocks (paste once per session / project instructions) .......................................................................... 6**|
|S0 — Project Constitution .......................................................................................................................................................... 6|
|S1 — Universal session opener .................................................................................................................................................. 8|
|S2 — Reporting contract ............................................................................................................................................................ 9|
|S3 — Notes-file protocol (agent memory) ............................................................................................................................... 10|
|**3. Day 0 —****`Z0` Bootstrap prompt (either runs once) .......................................................................................... 11**|
|**4. Track A — Manoj's prompts (****`A0`–****`A9`) ............................................................................................................ 13**|
|`A0`— Platform audit, toolchain, CI baseline, docs ................................................................................................................... 13|
|`A1`— Host foundation: creds, prefs, adb, processes, clipboard, logs ...................................................................................... 15|
|`A2`— Network services: mDNS, adapters, gateway, cable binding, BLE .................................................................................. 17|
|`A3`— Bridge v1: FRB over current core +`RustConduitApi`.................................................................................................. 19|
|`A4`— Win32 shell services + native overlay alert host ............................................................................................................. 21|
|`A5`— Mirror, Camera, Wireless scrcpy + ADB bridge ............................................................................................................... 24|
|`A6`— PC Mode host services .................................................................................................................................................... 26|
|`A7`— Media path, Remote PC, capture, gated media spikes ................................................................................................... 28|
|`A8`— Packaging, CI, release,`conduit-cli`, diagnostics, performance ................................................................................. 30|
|`A9`— Windows-exclusive platform features ............................................................................................................................ 32|
|**5. Track B — Yashas's prompts (****`B0`–****`B9`) ............................................................................................................ 34**|
|`B0`— Bridge contract files,`FakeConduitApi`, scenarios, boundary test .............................................................................. 34|
|`B1`— Design system, looks, workspace shell, navigation ........................................................................................................ 36|
|`B2`— Home, Now Playing, quick actions, Send to Phone, telemetry ....................................................................................... 38|
|`B3`— Alerts, calls, overlay spec, Focus Assist, generic toast setting ........................................................................................ 40|
|`B4`— Pairing, phone roster, settings, setup wizard, vault, BLE ................................................................................................ 42|
|`B5`— Files and Apps ................................................................................................................................................................. 44|
|`B6`— Mirror, Camera, PC Mode UI, Game Mode, Remote PC, capture UI .............................................................................. 46|
|`B7`— Command search, theme studio, shortcut editor, accessibility...................................................................................... 48|
|`B8`— Fake scenarios/tests/demo + Windows-exclusive UX .................................................................................................... 50|
|`B9`— Integration polish, legacy retirement, final QA .............................................................................................................. 52|
|**6. Contract and integration prompts (****`X1`, ****`I1`, ****`I2`) .............................................................................................. 54**|
|`X1`— Contract Change Request (add-only) .............................................................................................................................. 54|
|`I1`— M3 integration day: first real phone on Windows.......................................................................................................... 55|
|`I2`— M6 release candidate gate ............................................................................................................................................. 56|
|**7. Prompt index and dependency map ............................................................................................................. 58**|
|7.1 Index ................................................................................................................................................................................... 58|
|7.2 Dependency map ................................................................................................................................................................ 59|
|**8. Troubleshooting prompts ............................................................................................................................. 60**|
|`T-DIAG`— A gate is red and you do not know why ................................................................................................................. 60|
|`T-CONTRACT`— A contract member is missing, ambiguous or looks wrong ........................................................................... 61|
|`T-FAKE`— Fake and core disagree / a screen breaks only with one of them.......................................................................... 62|
|`T-HANDOFF`— End the session cleanly when running out of context ..................................................................................... 63|

Page **2** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

### **0. How to use this prompt pack** 

#### **0.1 Who runs what, in what order** 

|**Order**|**Prompt**|**Who**|**When**|
|---|---|---|---|
|1|`Z0`Day-0 Bootstrap|Either developer (Manoj first; run once)|M0, Day 0|
|2|`B0`(contract + fake) and`A0`<br>(audit/CI/toolchain)|Yashas (`B0`) and Manoj (`A0`) in parallel — they touch different<br>files|M1, week 1|
|3|`A1`–`A9`|Manoj, in the order listed in §7 (dependencies)|M2 → M6|
|3|`B1`–`B9`|Yashas, in order (§7)|M2 → M6|
|4|`X1`|Either, whenever the contract needs an addition|any|
|5|`I1`|Either/both when P1 is ready (M3)|end of week 5|
|6|`I2`|Manoj leads, Yashas verifies|M6|

Each prompt is self-contained (it assumes only the shared blocks and the plan documents). Run **one prompt per Claude session** . Do not merge two prompts into one message; if a prompt is marked "2–3 sessions", run it again in a fresh session saying "continue prompt A3, session 2 of 2" — the notes file and repo state carry the continuity. 

#### **0.2 The session ritual (do this every time)** 

**1.** Open the repository root ( <mark>`%USERPROFILE%\OneDrive\Desktop\Conduit`</mark> or the clone you are using) in Claude Code / Claude with repository access on Windows. **One prompt per session.** 

**2. Set the project instructions once** (or paste at the top of the session): the **Constitution S0** (§2). If you already put it in <mark>`CLAUDE.md`</mark> / project instructions, just say "Constitution S0 is in effect". 

   - Tip: keep S0 in a scratch note or in the project's custom instructions; do not put the whole prompt pack in the project instructions. 

**3. Start a session** and paste **S1 opener** + the prompt block (e.g. `A3` or `B1` ) you are running. 

**4.** Use **plan mode / extended thinking** . For any prompt that touches more than one file, the model must: read the listed files, post a short numbered plan with exact file paths and its intended checks, and wait for your "go". Review that plan like a tech lead: is anything out of scope? is it editing the other track's files? is it reading before guessing? 

**5.** Approve the plan. The model implements, runs the verification commands, updates its notes file, and reports using **S2** . 

**6. You** review the diff and decide when to commit, push and open the PR. The model never commits, pushes or creates branches unless you explicitly tell it to in that session. 

**Recommended model settings:** Claude Opus 5.6 ("claude ultra"), extended thinking on, tool use on (reads, edits, shell/PowerShell), a generous turn budget (prompts are designed for long autonomous runs). Start each prompt in Plan mode; switch to execution after approving the plan. If the session gets very long (compaction warning), end it, check the notes file, and continue the prompt in a fresh session. 

#### **0.3 Environment assumptions (stated to the model in every prompt)** 

- Windows 10/11 x64, PowerShell 7+ or Windows PowerShell 5.1, Git, Rust (stable MSVC), Visual Studio Build Tools, Flutter (pinned in <mark>`windows/README.md`</mark> ), optionally Inno Setup and a connected paired Android phone. 

- The repository root is the current working directory. The plan documents are at <mark>`windows/docs/WINDOWSPORT-PLAN.md`</mark> (and usually also at <mark>`%USERPROFILE%\Downloads\Conduit-Windows-Port-Master-Plan.md` )</mark> . 

Page **3** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

The prompts refer to "the plan" and give section numbers; the model reads the in-repo copy if present, otherwise the Downloads copy. 

- A phone may or may not be attached. If a command needs a phone and none is present, the model says so and marks the item <mark>`not run (no phone)`</mark> — it never fakes a result. 

- The model can read and run PowerShell commands, but **must not** send commits/pushes/branches without the developer's explicit instruction, and must not print secrets. 

#### **0.4 If you are using the Claude desktop app or web instead of Claude Code** 

The prompts still work, but the model must be able to read files and run commands. If it cannot run commands, it must end its report with a "Commands for the developer to run" list and mark all verification as <mark>`not run (no shell access)`</mark> — never as passed. 

Page **4** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

### **1. How these prompts are engineered for Opus-class Claude** 

Opus-class models do their best work when the _goal_ and the _rules_ are unambiguous and the _implementation details_ are left to them. They are very good at following long-lived constraints, using tools to verify their own work, and self-correcting against failing tests. These prompts are built around that: 

|**Technique used in every prompt**|**Why it improves the result on Opus-class models**|
|---|---|
|**Role + ownership framing**("You are Track A's pair<br>programmer; Yashas owns the Flutter UI files")|Anchors decisions and prevents the model from "helpfully" editing the other track's<br>files, which is the biggest risk to the zero-block guarantee.|
|**Constitution + the 3 most relevant invariants**<br>**repeated inside the prompt**|Long contexts lose details; the handful of invariants that could actually be violated by<br>_this_task are restated next to the task.|
|**Explicit read-first list with file paths and "what to**<br>**extract"**|Grounds the model in the real code and existing conventions instead of guessing, and<br>stops it from reading the entire repo (token waste) or from reading too little.|
|**One objective per prompt, with an "Out of scope**<br>**/ do not touch" list**|Prevents scope creep and half-finished extra features; keeps sessions reviewable.<br>Splitting by milestone makes each session fit comfortably in context.|
|**Plan first, then execute**(for anything touching >1<br>file)|With extended thinking, the model reasons about the design once, you catch wrong<br>directions cheaply, and the edit phase becomes mechanical and fast.|
|**Contract reference instead of re-specifying the**<br>**interface**|The model reads the single source of truth (`conduit_api.dart`/ plan §9) instead of<br>inventing names; add-only rule stops unilateral breaking changes.|
|**Acceptance checklist + exact machine-verifiable**<br>**commands**|Gives the model a target to iterate against: it runs the commands, fixes failures, and<br>only reports success with real output.|
|**"Report actual outputs; say not run"**|Blocks the classic failure of claiming a check that never ran; keeps the developer's<br>trust in the report.|
|**Enumerated stop-and-ask conditions**|The model knows exactly when to stop instead of guessing (contract gaps, shared-<br>crate changes, personal data, destructive operations).|
|**Notes-file memory (read first, write last)**|Cross-session continuity without cramming history into the prompt; each session<br>starts cheap and ends with a durable handoff, even across the two developers.|
|**Explicit reporting format (S2)**|Makes each session's result reviewable in 30 seconds and gives the other track the<br>exact information they need (contract changes, feature IDs, blockers).|
|**"Smallest correct change" + repo conventions**|Keeps diffs reviewable and consistent with the codebase's style (Rust`thiserror`/no<br>`unwrap`,Dart lints, PowerShell style).|
|**Batching and tool discipline**|Prompts tell the model to batch independent reads, prefer`grep`/file reads over<br>dumping whole files, and avoid re-reading the entire plan each turn. Faster sessions,<br>less context churn.|
|**Clear permission to use tools and iterate**|Opus-class agents verify themselves; the prompts explicitly allow running tests/builds<br>and iterating until green (within ownership).|

**What the prompts deliberately do** **_not_ do:** dictate line-by-line code, hide the acceptance criteria, mix several milestones, ask for "nice to have" refactors outside scope, or pretend a command ran when it could not. Where a platform detail is genuinely a decision (e.g. how to marshal a WinRT API), the prompt states the requirement and the constraint, not the exact implementation. 

##### **Reading guide for each prompt block:** 

|`ROLE / CONTEXT      ── who the model is and what exists`|
|---|
|`READ FIRST           ── exact files + what to extract from them`|
|`OWNERSHIP            ── may edit / must not touch`|
|`OBJECTIVE            ── one clear outcome, mapped to feature IDs`|
|`STEPS                ── ordered, with design constraints where they matter`|
|`ACCEPTANCE           ── checkable done-when list`|
|`VERIFY               ── commands to run; report actual output`|
|`STOP AND ASK         ── enumerated conditions to stop instead of guessing`|
|`REPORT               ── S2 format + notes-file update`|

Page **5** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

### **2. Shared blocks (paste once per session / project instructions)** 

#### **S0 — Project Constitution** 

Put this in the project instructions / custom instructions (or paste it as the first message of a session). Every prompt assumes it is in effect. 

```
CONSTITUTION S0 — Conduit for Windows (applies to every session)
```

```
WHO WE ARE
```

- <mark>`You are helping Manoj (Track A: Windows platform & Rust) and Yashas (Track B: Flutter app & UX) add Windows as the third host of Conduit v2, next to macos/ and linux/.`</mark> 

- <mark>`Conduit is a local-first, zero-account, zero-telemetry continuity suite between a computer and an Android phone (package com.conduit.companion). Shared Rust core: crates/ (conduit-protocol, conduit-transport, conduit-vfs, conduit-webdav, conduit-ffi). Windows host: windows/ — Flutter UI (lib/), flutter_rust_bridge layer (rust/), Flutter-free host crate conduit_host (rust/host/), and the Windows runner/installer. - Authoritative plan: windows/docs/WINDOWS-PORT-PLAN.md (Doc 1; also at %USERPROFILE%\Downloads\Conduit-Windows-Port-Master-Plan.md if not yet in the repo). Read the sections your prompt names.`</mark> 

###### <mark>`DOCUMENT PRECEDENCE`</mark> 

- <mark>`1) Repository hard rules (AGENTS.md, CLAUDE.md, docs/HANDOFF.md) for invariants and product behaviour. 2) windows/docs/WINDOWS-PORT-PLAN.md for the Windows plan, ownership and feature backlog.`</mark> 

- <mark>`3) windows/docs/BRIDGE-CONTRACT.md + windows/lib/bridge/conduit_api.dart + models.dart for the shared interface (frozen v1, add-only, changelog on every addition).`</mark> 

```
HARD INVARIANTS (all work, always)
```

- <mark>`Privacy: zero telemetry; no network calls beyond the paired phone. Never log, print, persist, commit or paste notification text, OTPs, clipboard contents, file contents, session keys, pairing secrets, credential payloads, device serials, IP/SSID details or tokens. Wipe secret buffers (zeroize).`</mark> 

- <mark>`Alerts: rich alerts are in-app/native overlay windows only. Windows system toasts persist text in the Action Center database and must never carry phone content. The opt-in generic system toast (P3-14) accepts an enum only. - Clipboard: every clipboard write sets ExcludeClipboardContentFromMonitorProcessing, CanIncludeInClipboardHistory = 0, CanUploadToCloudClipboard = 0.`</mark> 

- <mark>`ADB isolation: every device-level adb command uses -s <serial> for the paired phone only (state device, usb: and model: present, no host:port / 127.0.0.1: / mDNS serials, pm path com.conduit.companion succeeds; CONDUIT_PHONE_SERIAL / ANDROID_SERIAL override). Never plain adb, never "first device", never another USB device. Every adb spawn on Windows uses CREATE_NO_WINDOW and children are tied to a Job Object.`</mark> 

- <mark>`Port 5555 is shared with Shizuku: wireless scrcpy arms/reuses it, never moves adbd to another port, never closes 5555 on disarm, never 'adb connect <phone-ip>:5555'. Cable-free arming only via the paired TLS Wireless debugging port, serial-matched, disconnected after.`</mark> 

- <mark>`scrcpy: never set SDL_MAC_BACKGROUND_APP=1. Bundle only the pinned official scrcpy v5.0.1 (SHA-256 verified); no modified binaries.`</mark> 

- <mark>`Rust: never panic = "abort"; no unwrap/expect in library code (tests may use them); tokio + thiserror; FFI types flat and Send+Sync; root cargo test --workspace must stay green.`</mark> 

- <mark>`Shared crates/**: only #[cfg(windows)] additions or fixes that keep macOS/Linux/Android/Swift building; separate PR, both developers acknowledge before merge (plan section 14.4).`</mark> 

- <mark>`Listeners bind 127.0.0.1 only. Remote paths are jailed under /sdcard; never delete/rename /, /sdcard, /storage, /storage/emulated/0.`</mark> 

- <mark>`Shell: argument arrays only, never string-interpolated commands; no unsandboxed cmd.exe/PowerShell.`</mark> 

- <mark>`Never write "AndroLaunch" anywhere. Honest UI for missing permissions/capabilities.`</mark> 

- <mark>`Do not block the UI isolate with I/O.`</mark> 

```
OWNERSHIP (see plan section 8.1)
```

- <mark>`Manoj (Track A) owns: windows/rust/**, windows/windows/** (runner, installer), windows/scripts/**, windows/rust_builder/**, .github/** Windows jobs, #[cfg(windows)] parts of crates/**, and`</mark> 

- <mark>`windows/lib/bridge/rust_bridge.dart, rust_conduit_api.dart, windows/lib/src/rust/** (generated).`</mark> 

- <mark>`Yashas (Track B) owns: everything else under windows/lib/** (UI, controllers, design system, FakeConduitApi), windows/assets/** (UX), windows/test/**, windows/integration_test/** (UI files), UI docs.`</mark> 

- <mark>`Shared, add-only, changelog required: windows/docs/BRIDGE-CONTRACT.md, windows/lib/bridge/conduit_api.dart, windows/lib/bridge/models.dart.`</mark> 

- <mark>`Only edit files your prompt allows. Never edit the other track's files; propose a change in your notes file instead. The UI may import generated FRB code ONLY from rust_bridge.dart / rust_conduit_api.dart (legacy files on windows/test/bridge/boundary_allowlist.txt until migrated; the list only shrinks).`</mark> 

- <mark>`Root AGENTS.md / CLAUDE.md / README.md / docs/HANDOFF.md and windows/README.md / windows/CLAUDE.md are written by Manoj only.`</mark> 

```
GIT
```

- <mark>`Never run commit, push, branch, rebase, reset, stash or PR commands unless the developer explicitly asks in this session. Read-only git commands are fine.`</mark> 

Page **6** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

###### <mark>`WORKING RULES`</mark> 

- <mark>`Read before you write. Batch independent file reads. Use rg/grep to locate, then read what you need. Do not dump whole large files into your replies.`</mark> 

- <mark>`For work touching more than one file or involving a design choice: enter plan mode, post a short numbered plan with exact file paths and checks, and wait for approval before editing.`</mark> 

- <mark>`Make the smallest correct change that satisfies the acceptance criteria. No drive-by refactors, no new dependencies without stating why the standard library / existing deps cannot do it and getting approval. - Run the verification commands yourself and iterate until they pass. If something cannot run on this machine (no phone, no Inno Setup, no Mac), report it as "not run" with the reason. NEVER claim a command ran or passed when it did not.`</mark> 

- <mark>`Ask only when blocked, when a decision is expensive to reverse, when you need a shared-crate change, or when a stop condition in the prompt applies. Otherwise make the reasonable choice, note it, and continue.`</mark> `- Update your notes file (S3) at the end of every session, then report in S2 format.` 

Page **7** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **S1 — Universal session opener** 

Paste this at the top of each session, followed by the prompt block. 

```
SESSION OPENER S1
You are working in the Conduit repository (current directory) on the Windows port. Constitution S0 is in
effect. The plan is windows/docs/WINDOWS-PORT-PLAN.md (if missing, %USERPROFILE%\Downloads\
Conduit-Windows-Port-Master-Plan.md). I am Manoj (Track A) / Yashas (Track B) — [pick one].
Before doing anything:
1. Read your notes file (windows/.agents/notes/manoj-notes.md or yashas-notes.md). If it does not exist,
   create it from the S3 template.
2. Read the prompt block below in full, then read the files it lists under READ FIRST plus the plan sections
   it cites.
3. If the task touches more than one file or has a design choice: output a short numbered plan with exact
   files you will create/edit and the commands you will run, and wait for my "go". Otherwise proceed.
Rules: do not commit/push/create branches unless I explicitly say so in this message. Do not edit files
outside the prompt's ownership. Run the prompt's verification commands yourself and report actual results.
Finish by updating your notes file and posting the report in S2 format.
```

```
----- PROMPT -----
[paste Z0 / A0...A9 / B0...B9 / X1 / I1 / I2 here]
```

Page **8** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **S2 — Reporting contract** 

Every session ends with exactly this report (as the final message), plus updates to the notes file on disk. 

```
REPORTING CONTRACT S2 — final message template
## Session report — <PROMPT ID> — <YYYY-MM-DD>
**Outcome:** <done | partially done — one sentence>
**Feature IDs touched:** <W-Px-NN: old status -> new status, or "none">
**Files changed:**
- <path> — <what changed> (new | edited | generated | deleted)
**Contract:** <unchanged | X1 added: list members/models | blocked: proposal below>
**Verification (actual results):**
- `<command>` -> <pass/fail + the key line of output, e.g. "12 passed, 0 failed">
- <what could not be run, and why: "not run — no phone attached" / "not run — Inno Setup missing">
**Decisions & deviations:** <1–4 bullets; anything you chose that the plan did not dictate; any deviation
from the prompt and why>
**Known issues / risks:** <bullets or "none">
**Notes file:** updated at windows/.agents/notes/<name>-notes.md
**Suggested next prompt:** <e.g. "A4 (second half: overlay host)" or "nothing — waiting on A3">
**For the other track (if anything):** <contract addition they must implement, or "nothing">
```

Page **9** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **S3 — Notes-file protocol (agent memory)** 

- **Paths:** <mark>`windows/.agents/notes/manoj-notes.md`</mark> (Manoj / Track A) and <mark>`windows/.agents/notes/yashasnotes.md`</mark> (Yashas / Track B). The root <mark>`.gitignore`</mark> already ignores <mark>`.agents/` ,</mark> so these are never committed. 

- **Read first** at the start of every session; **update last** before the final report. 

- Keep it under ~150 lines: current state, verified facts, blockers, next three steps, short session log. Replace stale content instead of endlessly appending. 

- Never write secrets, serials, IPs, SSIDs, notification/clipboard/file content, keys or tokens into it. 

```
# <Manoj | Yashas> — Track <A | B> notes
Updated: <YYYY-MM-DD HH:MM> · Contract: v1 (+<N> add-only entries) · Branch: <branch> · Last prompt: <ID>
## Now
- <current state in 3–6 bullets: what works, what is in progress, what is next>
## Verified on this machine (real Windows / real phone)
- <YYYY-MM-DD> <what was verified, build/commit, result>   (IDs/timings only — no content)
## Environment facts
- Flutter <version> · Rust <version> · Inno Setup <yes/no> · phone attached <yes/no/which model only>
## Blocked / waiting on
- <item> — <owner> — <what is needed>
## Contract requests pending
- <X1 request or "none">
## Next three steps
1. <prompt + concrete next action>
2. ...
3. ...
## Session log (newest first)
- <YYYY-MM-DD> <PROMPT>: <outcome, files, gates run>
## Do not put here
serials, IPs, SSIDs, notification text, clipboard/file content, keys, tokens, real phone numbers.
```

Page **10** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

### **3. Day 0 —** **`Z0` Bootstrap prompt (either runs once)** 

**Owner:** either developer (Manoj runs first if both are available) · **Milestone:** M0 · **Feature:** W-P0-01 · **Sessions:** 1 

- `PROMPT Z0 — DAY-0 BOOTSTRAP (Constitution S0 + S1 apply; you are running as the developer who pasted this)` <mark>`CONTEXT main is at 0d87306 ("One Conduit: the Mac and the Linux app together"). The unmerged branch origin/windows contains a Flutter-based Windows app under windows/ (plus old edits elsewhere that we do NOT want). We are reviving only windows/ onto main as the third host. Plan: windows/docs/WINDOWS-PORT-PLAN.md (or %USERPROFILE%\Downloads\Conduit-Windows-Port-Master-Plan.md), sections 2, 3, 5 and 9. READ FIRST - Plan sections 2, 3.2, 5.2, 9.2. - git status --porcelain ; git branch --show-current ; git log --oneline -3 - git ls-tree --name-only origin/windows -- windows   (top-level of the imported folder) - .gitignore (root) ; git show origin/windows:windows/.gitignore - .github/workflows/ci.yml (current main version; understand its job style, pinned actions, concurrency) - git show origin/windows:.github/workflows/ci.yml (read ONLY the windows job at the end; do not copy the rest over main's newer file) - %USERPROFILE%\Downloads\Conduit-Windows-Port-Master-Plan.md and Conduit-Windows-Master-Prompts.md (to copy into windows/docs/; if the Downloads path is unreadable, say so and skip that copy)`</mark> 

###### <mark>`OBJECTIVE`</mark> 

- <mark>`Create branch win/bootstrap from main, import ONLY windows/ from origin/windows, add the plan docs, add a Windows CI job, verify the import is clean, and make one local commit. Do NOT push, do NOT open a PR. STEPS 1. Confirm the worktree is clean (git status --porcelain empty) and you are on main. If not, stop and ask. Confirm origin/windows exists (git rev-parse --verify origin/windows). If the ref is missing, stop and tell the developer to run: git fetch origin. 2. Create the branch: git switch -c win/bootstrap main 3. Import the folder: git checkout origin/windows -- windows Then verify ONLY windows/ is staged/changed: git status --short should show only paths under windows/. If anything outside windows/ changed, stop and report (do not revert silently). 4. Copy the two plan documents into windows/docs/ as WINDOWS-PORT-PLAN.md and WINDOWS-PROMPTS.md. 5. Update ignore rules only where needed: the imported windows/.gitignore may already ignore build outputs; the root .gitignore must ignore /windows/build/, /windows/.dart_tool/, /windows/rust/target/ if not already covered. Do not duplicate rules that are already covered; do not change unrelated ignore rules. 6. Add the Windows CI job(s) to the current .github/workflows/ci.yml (keep every existing job exactly as it is): - Port the windows build job from git show origin/windows:.github/workflows/ci.yml, adapted to main's style: same pinned action SHAs for checkout/Flutter where main already uses them (reuse main's pinned versions), permissions already set at workflow level, keep the workflow's existing concurrency. - Job "windows-app" (or "windows"): runs-on windows-latest, timeout-minutes 60, PowerShell shell, working-directory windows, steps: checkout, pinned Flutter (use the version the existing windows job pins; if none, latest stable and note it), run flutter pub get, flutter analyze, flutter test, then powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Zip. - Do NOT edit .github/workflows/release.yml in Z0 (that is A8's work). - Validate the YAML syntax (e.g. python -c "import yaml,sys; yaml.safe_load(open('.github/workflows/ci.yml'))" if python is available, or careful inspection); report if no validator is available. 7. Light verification only (the full build runs in A0): if Flutter is installed, run `flutter --version`; if not, note it. Do not start a long Windows build in this prompt unless it is quick. 8. Review the staged diff summary: git diff --cached --stat. Expect hundreds of files, all under windows/ (plus the docs and ci.yml and .gitignore edits). Confirm no secrets or personal files are obvious in the file names. 9. Ask the developer to confirm the commit, then make ONE local commit (only if they confirm in this session): suggested message "Windows: revive the Windows app from the port branch" with a short body listing the import, docs, and CI job. Do not push. 10. Print the exact commands the developer should run next: git push -u origin win/bootstrap, open a PR to main titled "Windows: bootstrap the Windows host on main", and after merge create the two working branches: git switch -c win/platform main and git switch -c win/ui main (or from the merge commit).`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] win/bootstrap exists, branched from main; only windows/ imported from origin/windows. - [ ] windows/docs/WINDOWS-PORT-PLAN.md and WINDOWS-PROMPTS.md present. - [ ] Root .gitignore covers the Windows build outputs (without breaking unrelated rules). - [ ] ci.yml has the Windows job(s) and no existing job was modified. - [ ] No file outside windows/, .github/workflows/ci.yml and .gitignore changed. - [ ] One local commit made only after developer confirmation; nothing pushed.`</mark> 

###### <mark>`STOP AND ASK IF`</mark> 

- <mark>`The worktree is dirty, origin/windows is missing, or `git checkout origin/windows -- windows` touches`</mark> 

Page **11** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

```
  files outside windows/.
- main's ci.yml structure makes the port ambiguous (e.g. job names/Flutter version unclear).
- The Downloads docs cannot be read (then skip copying them and say so in the report).
- Anything looks like a secret or personal data in the imported file list.
VERIFY (run and report actual output)
- git status --short
- git diff --cached --stat (or git show --stat HEAD after commit)
- git branch --show-current
- (if available) flutter --version
REPORT: S2 format. Update windows/.agents/notes/manoj-notes.md OR yashas-notes.md (whichever developer you are)
with the bootstrap result and M1 next steps (A0 for Manoj, B0 for Yashas). Suggested next prompt: A0 and B0
in parallel.
```

Page **12** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

### **4. Track A — Manoj's prompts (** **`A0` –** **`A9` )** 

Manoj owns the Windows platform and Rust side. Each prompt below is complete; paste S1 + the prompt block. The `A` prompts can run in parallel with `B` prompts as long as ownership rules are respected. Dependencies between `A` prompts are shown in §7. 

#### **`A0` — Platform audit, toolchain, CI baseline, docs** 

**Owner:** Manoj · **Milestone:** M1 · **Features:** W-P0-03, W-P0-04, W-P0-05 · **Sessions:** 1–2 

```
PROMPT A0 — PLATFORM AUDIT, TOOLCHAIN, CI BASELINE, DOCS (Constitution S0 + S1 apply)
```

```
CONTEXT
```

```
You are Track A (Manoj). The Windows host has just been bootstrapped onto main (branch win/platform off the
win/bootstrap merge). Before any feature work we need the real gap analysis, a reproducible toolchain check,
green Windows CI and consistent docs. Yashas (Track B) is authoring the frozen Dart contract in parallel
(prompt B0) — its files may or may not exist yet.
```

- <mark>`READ FIRST (batch these reads; do not read whole large files unless listed) - Plan sections 3.3, 4.4, 5.2–5.5, 10.2 (M1), 11.1–11.2, 14.5 and the §9.6 domain list.`</mark> 

- <mark>`AGENTS.md, CLAUDE.md (short, read in full), README.md, the Contents of docs/HANDOFF.md.`</mark> 

- <mark>`windows/README.md, windows/CLAUDE.md, windows/docs/PORTING-STATUS.md.`</mark> 

- <mark>`windows/rust/Cargo.toml, windows/rust/host/Cargo.toml; list windows/rust/src/api; list windows/lib/src/rust. - windows/scripts/build-windows.ps1 (header/params + main steps), windows/scripts/fetch-scrcpy-windows.ps1. - crates/conduit-ffi/src/**: list public items (rg "pub (async )?fn|pub struct|pub enum|pub trait|interface " crates/conduit-ffi/src).`</mark> 

- <mark>`.github/workflows/ci.yml and release.yml (job names, action pins, triggers only).`</mark> 

- <mark>`If present after B0: windows/docs/BRIDGE-CONTRACT.md, windows/lib/bridge/conduit_api.dart, models.dart.`</mark> 

- <mark>`windows/test and windows/integration_test: file names only at first; see the privacy scan step.`</mark> 

```
OBJECTIVE
```

```
Produce a factual audit of the Windows bridge against current conduit-ffi, make the toolchain and Windows CI
reproducible, finish the small doc integration, and provide a safe paired-serial helper. Do not start
feature implementation from A1+ here.
```

```
STEPS
```

<mark>`1. Create/refresh windows/.agents/notes/manoj-notes.md from the S3 template; record environment versions.`</mark> 

<mark>`2. BRIDGE AUDIT (read-only analysis): rewrite windows/docs/PORTING-STATUS.md as the living status page with (a) a short "Baseline & legend" section, (b) a "Capability gap" table: Capability | Core source (crates/conduit-ffi/src/*.rs) | Old Windows bridge (wrapped / partial / missing) | Contract domain (D1–D14) | Plan item (W-...). Cover every item in plan §3.3 plus anything else you find by comparing the FFI public items with windows/rust/src/api/**. (c) A "Baseline audit" section: what currently builds/passes/fails. 3. CONTRACT REVIEW (from the Rust side): if the B0 contract files exist, check every member for implementability with conduit-ffi + conduit_host (no new core behaviour required) and note any blockers in the notes file and PORTING-STATUS ("Contract review notes for Track B"). Do NOT edit the shared contract files yourself.`</mark> 

<mark>`4. TOOLCHAIN SCRIPT: add windows/scripts/check-toolchain.ps1 (strict mode, no network): checks git; flutter + dart (print versions); cargo/rustc and the x86_64-pc-windows-msvc target; MSVC build tools (vswhere or link.exe); cmake + ninja from Visual Studio; Inno Setup (ISCC) as WARN if missing; scrcpy bundle presence/hash (point to fetch-scrcpy-windows.ps1, do not fetch). Print a PASS/WARN/FAIL table and exit 1 if any FAIL. Support -Json for scripts. (Use compiler/Versions checks appropriate for Windows.) 5. CI: complete the Windows jobs in .github/workflows/ci.yml (leave all existing jobs untouched): a "windows-rust" job: Rust stable MSVC, rust-cache (pin action SHA consistent with the repo's existing pins), `cargo test --manifest-path windows/rust/Cargo.toml`, and `cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc`.`</mark> 

- <mark>`The "windows-app" job from Z0 must run flutter analyze, flutter test, and scripts/build-windows.ps1 -Zip in working-directory windows. Do not edit release.yml. Validate the YAML.`</mark> 

<mark>`6. LOCAL CHECKS (run what this machine supports; record exact results):`</mark> 

- <mark>`cargo test --manifest-path windows/rust/Cargo.toml`</mark> 

- <mark>`cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc`</mark> 

- <mark>`if Flutter is present: cd windows; flutter pub get; flutter analyze; flutter test`</mark> 

- <mark>`if the toolchain is present and time allows: cd windows; powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Zip -SkipTests ; record success/failure, do not hide failures. Fix only Windows-owned blockers that are clearly part of the bootstrap (your files). Anything in windows/lib/** or windows/test/** that fails: record it for Track B (do not rewrite the UI).`</mark> 

<mark>`7. PRIVACY / FIXTURE AUDIT: scan windows/test, windows/integration_test, windows/docs, windows/scripts, windows/macos for likely personal data (real device serials, phone numbers, real message text, real SSIDs, tokens). Do NOT print any matched content anywhere; report only file paths + category of concern ("serial-like token", "long natural-language message", etc.) in PORTING-STATUS under "Privacy audit — Track B cleanup". Fix anything in files you own; list the rest for Yashas (B0).`</mark> 

Page **13** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

<mark>`8. HELPER: add windows/scripts/phone-serial.ps1 implementing the paired-phone-only serial rules: reads `adb devices -l`, honours CONDUIT_PHONE_SERIAL / ANDROID_SERIAL overrides, accepts only state device with usb: and model: fields, excludes host:port, 127.0.0.1:, mDNS/TLS serials, verifies `adb -s <serial> shell pm path com.conduit.companion`, prints ONLY the chosen serial to stdout, errors on zero/multiple matches. Include a `-SelfTest` mode with synthetic fixture text (fake serials like "TESTSERIAL01" — never real ones) covering valid/override/invalid/ambiguous cases.`</mark> 

<mark>`9. DOCS:`</mark> 

- <mark>`root README.md: add Windows to the host list and a one-line pointer to windows/README.md.`</mark> 

- <mark>`AGENTS.md and CLAUDE.md: add the SAME short Windows host section (windows/ workspace rules, contract boundary, pointer to windows/CLAUDE.md, Windows gate commands). They must never disagree.`</mark> 

- <mark>`docs/HANDOFF.md: add a short "Windows host" pointer near the architecture/hosts section (do not rewrite history).`</mark> 

- <mark>`windows/README.md: rewrite build/prereq/run instructions for Windows developers (remove any "verified on a dev Mac" framing), document check-toolchain, build zip, installer, run, tests, FRB codegen version.`</mark> 

- <mark>`windows/CLAUDE.md: add ownership/boundary rules (UI never imports generated code; contract add-only; overlay alerts native; shared-crate sign-off; no commit without approval).`</mark> 

- <mark>`windows/docs/PLATFORM.md: create skeleton (architecture of conduit_host, module map, commands). - PORTING-STATUS.md status legend from plan §7.1; mark W-P0-03/04/05 status.`</mark> 

```
ACCEPTANCE
```

- <mark>`[ ] PORTING-STATUS.md has the full capability-gap table and baseline audit with real results.`</mark> 

- <mark>`[ ] check-toolchain.ps1 works and reports PASS/WARN/FAIL correctly on this machine.`</mark> 

- <mark>`[ ] ci.yml has windows-rust and windows-app jobs; no existing job changed; YAML valid.`</mark> 

- <mark>`[ ] phone-serial.ps1 -SelfTest passes; script prints no serial lists.`</mark> 

- <mark>`[ ] Docs updated; AGENTS.md and CLAUDE.md Windows sections are identical text.`</mark> 

- <mark>`[ ] Privacy audit result recorded without any content.`</mark> 

- <mark>`[ ] Contract review notes written (or "contract pending" recorded).`</mark> 

```
VERIFY (run, report actual output)
```

- <mark>`cargo test --manifest-path windows/rust/Cargo.toml`</mark> 

- <mark>`cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc`</mark> 

- <mark>`powershell -ExecutionPolicy Bypass -File windows\scripts\check-toolchain.ps1`</mark> 

- <mark>`powershell -ExecutionPolicy Bypass -File windows\scripts\phone-serial.ps1 -SelfTest`</mark> 

- <mark>`cd windows; flutter analyze ; flutter test    (if Flutter is installed)`</mark> 

- <mark>`git status --short ; git diff --stat`</mark> 

```
STOP AND ASK IF
```

- <mark>`The audit finds a contract member that cannot be implemented without a new core behaviour (report it, do not change shared crates here).`</mark> 

- <mark>`A build failure is clearly outside windows/ (root workspace or toolchain) and not obviously environmental.`</mark> 

- <mark>`You find personal data: report file paths + category only; never paste the content.`</mark> 

- <mark>`CI changes would require altering existing jobs or adding repo secrets.`</mark> 

```
REPORT: S2 + update notes file. Suggested next: A1 (host foundation) + finish any blocking B0 items.
```

Page **14** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`A1` — Host foundation: creds, prefs, adb, processes, clipboard, logs** 

**Owner:** Manoj · **Milestone:** M2 · **Features:** W-P0-01/02? no — W-P1-02 (cred), W-P1-03 (clipboard), W-P1-10 (prefs), P3-13 asset · **Sessions:** 2–3 

###### `PROMPT A1 — HOST FOUNDATION (Constitution S0 + S1 apply)` 

###### <mark>`CONTEXT`</mark> 

```
You are Track A (Manoj). The inherited conduit_host (windows/rust/host) has early versions of creds, adb,
clipboard, prefs and net code. Harden and complete the P1 foundation modules first; the bridge (A3) will
call them. Yashas's contract in windows/lib/bridge/conduit_api.dart is the source of truth for semantics.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §4.4 (invariants 1–9, 13, 15, 17), §5.2–5.4, §6 rows 1–6 and 33, §7 (W-P1-02, W-P1-03, W-P1-10), §9 (D6 Clipboard, D14 settings/pick*, models AppSettings/SettingsPatch/Diagnostics).`</mark> 

- <mark>`windows/rust/Cargo.toml, windows/rust/host/Cargo.toml.`</mark> 

- <mark>`windows/rust/host/src/**: lib.rs, creds, adb, clipboard, prefs, net (read the existing implementations).`</mark> 

- <mark>`If present: windows/lib/bridge/conduit_api.dart + models.dart (names/semantics only).`</mark> 

- <mark>`crates/conduit-transport/src/hooks.rs (adb_command / CREATE_NO_WINDOW reference).`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
Make conduit_host a rock-solid, tested foundation for credentials, preferences storage, adb discovery and
execution, process hygiene, clipboard privacy and sanitized logging — with zero Flutter/FRB dependency.
```

###### <mark>`STEPS`</mark> 

<mark>`1. PREFS (windows/rust/host/src/prefs.rs): a small atomic JSON document store used by the bridge for AppSettings: load() -> Option<String>, save(&str) -> Result. Path %APPDATA%\Conduit\settings.json (functions take a path for tests). Atomic write (temp file in same dir + flush/sync + replace), corrupt file moved aside to settings.corrupt.json (never crash), size cap (e.g. 4 MiB), no secrets in this file (document it). Cross-platform for unit tests; Windows path resolution behind cfg(windows).`</mark> 

<mark>`2. CREDS (creds.rs): Windows Credential Manager via keyring 3 (windows-native feature), preserving the CNDW v1 payload format of the inherited code so existing paired entries keep working; API: store(phone_id, secret), load(phone_id), delete(phone_id), list ids if the backend allows (else track ids in prefs), zeroize buffers; all failures typed with thiserror (no unwrap/expect). Tests: CNDW encode/decode round-trip with synthetic values + a cfg(windows) Credential Manager round-trip using a unique test key that is deleted at the end (never use a real phone id).`</mark> 

<mark>`3. ADB (adb.rs): locate_adb in order: dir of current exe, bundled scrcpy directory (if present), PATH, %ANDROID_HOME%\platform-tools, %ANDROID_SDK_ROOT%\platform-tools. Paired-serial validation (state device, usb: and model:, excludes host:port, 127.0.0.1:, mDNS/TLS serials) matching the plan and the existing rules; parse `adb devices -l` from a string for tests; list_phones(); run(serial, args, timeout) that ALWAYS passes -s <serial>, spawns with CREATE_NO_WINDOW on Windows (cfg(windows)) with stdout/stderr capped, returns typed errors; forward/remove_forward; has_companion (pm path com.conduit.companion); package-name validation; install/uninstall/force-stop helpers. Unit tests with synthetic `adb devices -l` outputs incl. Arduino/other devices, TCP serials, mDNS serials and multiple phones.`</mark> 

<mark>`4. PROCESS HYGIENE (proc.rs): spawn children with CREATE_NO_WINDOW; put each long-lived child (adb server interactions are short, scrcpy is long) into a Job Object with KILL_ON_JOB_CLOSE so nothing outlives the app; graceful_stop(pid): try WM_CLOSE for windows, then `taskkill /PID <pid>` without /F, wait, then /F only as last resort; never kill by image name; never use bare `taskkill /IM`. Pure argument-builder tests. 5. CLIPBOARD (clipboard.rs): implement Windows clipboard text + image read/write (arboard 3 where it helps, but exclusion formats must be set explicitly through Win32 APIs via windows-sys):`</mark> 

- <mark>`On EVERY write register/set the formats ExcludeClipboardContentFromMonitorProcessing,`</mark> 

- <mark>`CanIncludeInClipboardHistory (DWORD 0) and CanUploadToCloudClipboard (DWORD 0) alongside the data; use the exact names/values per Microsoft's clipboard documentation.`</mark> 

- <mark>`On read, report whether the clipboard content carries the exclusion formats; if so, mark it concealed (the bridge must never upload concealed content to the phone).`</mark> 

- <mark>`API: get_text(limit) -> Option<String>, set_text(&str, concealed: bool), get_image() -> Option<(w,h,rgba)>, set_image(w,h,rgba, concealed), change_token() (GetClipboardSequenceNumber), is_concealed(). Never log content. Handle clipboard-open contention with bounded retries.`</mark> 

- <mark>`Tests: cfg(windows) round-trip when an interactive clipboard is available (save/restore the previous clipboard text afterwards; skip cleanly if the clipboard cannot be opened, e.g. headless CI).`</mark> 

<mark>`6. SANITIZED LOGGING (log.rs or diag.rs): small size-rotated file logger under`</mark> 

- <mark>`%LOCALAPPDATA%\Conduit\logs (1 MiB x 3), plus API that accepts only structured safe fields (event code, counts, durations, enum states) — no raw content strings; helpers to redact paths to basenames. Do not expose arbitrary string logging to callers that handle content.`</mark> 

<mark>`7. COMPANION APK ASSET (optional resource, for W-P3-13): resolve windows/assets/companion/companion.apk plus companion.json (version, sha256). Verify SHA-256 before returning info; if missing, return None (no error). Document in windows/README.md how to build/produce the APK (android/ gradlew) — do NOT commit a binary APK unless the developer explicitly asks.`</mark> 

<mark>`8. FRB exposure is NOT part of this prompt (A3 wires the Dart contract). Keep host modules usable from Rust directly and cross-platform where possible (cfg(windows) around Windows-only pieces, stubs/errors elsewhere) so `cargo test` in windows/rust runs on any developer machine for pure logic.`</mark> 

```
ACCEPTANCE
```

Page **15** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`[ ] All modules have unit tests (pure logic runs everywhere; Windows-specific tests cfg(windows)).`</mark> 

- <mark>`[ ] cargo test --manifest-path windows/rust/Cargo.toml passes; cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc passes.`</mark> 

- <mark>`[ ] No unwrap/expect in non-test code; errors typed with thiserror.`</mark> 

- <mark>`[ ] Clipboard writes always carry the three exclusion formats (verified by a Windows test or documented skip with reason); concealed reads are detected.`</mark> 

- <mark>`[ ] Every adb spawn has -s <serial>, CREATE_NO_WINDOW and Job Object attachment; graceful stop sequence implemented.`</mark> 

- <mark>`[ ] No content or secrets in logs; CNDW v1 round-trip compatible.`</mark> 

- <mark>`[ ] Companion APK resolution + hash verify implemented and documented.`</mark> 

```
VERIFY
```

- <mark>`cargo test --manifest-path windows/rust/Cargo.toml`</mark> 

- <mark>`cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc`</mark> 

- <mark>`cargo test --workspace  (should still pass; no shared crates should be needed for A1)`</mark> 

```
STOP AND ASK IF
```

- <mark>`keyring 3 windows-native is not available/behaves unexpectedly; propose the smallest alternative. - Clipboard exclusion formats cannot be verified on this machine without risking the developer's clipboard (ask before testing with real clipboard content — use a synthetic marker string).`</mark> 

- <mark>`You believe a shared crate change is required (should not be for A1).`</mark> 

```
REPORT: S2 + notes. Suggested next: A3 (bridge v1) uses these modules; A2 (net) and A4 (shell) can follow.
```

Page **16** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`A2` — Network services: mDNS, adapters, gateway, cable binding, BLE** 

##### **Owner:** Manoj · **Milestone:** M2–M4 · **Features:** W-P2-03, W-P2-04 · **Sessions:** 2–3 

###### `PROMPT A2 — NETWORK SERVICES (Constitution S0 + S1 apply)` 

###### <mark>`CONTEXT`</mark> 

```
You are Track A (Manoj). The core transport already knows how to dial LAN endpoints, probe upstream hops
and bind a cable on macOS. Windows needs host services for adapters, mDNS, gateway discovery, cable binding
and BLE. Read the shared core first; do not re-implement protocol logic that already exists in crates/.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §6 rows 9–14, §7 (W-P2-03, W-P2-04), §9 (D2 Session & transport: NetworkAdapter, LanEndpoint, setLanEndpoints, setCableInterface, redialWhenIdle, lanLocalAddress; D3 BLE).`</mark> 

- <mark>`docs/design/2026-12-13-anywhere-link-plan.md (upstream hops context).`</mark> 

- <mark>`crates/conduit-transport/src/** — search for: cable, bound_if, IP_BOUND_IF, lan_local, mdns, _conduit, endpoint, upstream, ble, gateway. Understand what the core expects from a host.`</mark> 

- <mark>`crates/conduit-protocol/src/lan.rs and ble.rs (service name, TXT/tag format, crypto helpers).`</mark> 

- <mark>`crates/conduit-ffi/src/{lib,ble,pairing,device}.rs (what is already exported to hosts).`</mark> 

- <mark>`linux/crates/conduit-platform/** and linux/crates/conduit-adb/** for prior art on mDNS/interfaces.`</mark> 

- <mark>`windows/rust/host/src/net*.rs (inherited host code; mdns-sd 0.22, if-addrs 0.13 already dependencies). - windows/rust/host/Cargo.toml (you own dependencies; adding the `windows` crate for WinRT BLE is allowed with the smallest feature set).`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
Deliver conduit_host::net: adapter inventory, LAN endpoint discovery (mDNS + gateway), upstream-hop inputs,
Windows Ethernet cable binding (or an honest documented limitation) and WinRT BLE — each with tests.
```

###### <mark>`STEPS`</mark> 

<mark>`1. ADAPTERS: list network adapters with index/LUID, friendly name, description, wired/wireless type (IfType), up/down, IPv4/IPv6 addresses (IPv4 + ULA/link-local, filter RFC1918/link-local/ULA), gateway. Use GetAdaptersAddresses or if-addrs + Windows APIs. Provide pure classification functions (tested) and a struct matching the contract's NetworkAdapter semantics.`</mark> 

<mark>`2. GATEWAY: default gateway for the active network (GetBestRoute2 / GetIpForwardTable2). Expose to the bridge as an endpoint source "gateway"; upstream hop probing (TTL 2–4) stays in core — verify whether core already handles it via set_lan_endpoints and document.`</mark> 

<mark>`3. mDNS: responder + browser for the Conduit service using mdns-sd 0.22 with the exact service type, TXT fields and rotating HMAC tag defined in crates/conduit-protocol (reuse the protocol helpers; never copy crypto). Emit discovered endpoints (source mdns) to the bridge. If another host's behaviour is unclear, read linux/crates/conduit-platform and crates/conduit-transport.`</mark> 

<mark>`4. ENDPOINT DISCOVERY: combine sys.lan hosts (if core provides), mDNS results, gateway and BLE-provided addresses into the stream the UI sees; dedupe and mark source. The core call set_lan_endpoints stays the only way endpoints reach the transport.`</mark> 

<mark>`5. CABLE BINDING: inspect how core applies set_cable_interface on macOS. If there is no Windows implementation, add a `#[cfg(windows)]` socket option path in the shared transport crate using IP_UNICAST_IF (IPv4) / IPV6_UNICAST_IF (IPv6) plus binding to the interface's source address; keep the change minimal, cfg-gated, with unit tests for option construction where testable. This is a shared-crate change: separate PR, run root `cargo test --workspace`, both developers acknowledge (plan §14.4). Spike it on a dual-homed machine if available; if cable binding cannot be made reliable, hide the capability on Windows (honest UI) and record exact findings in windows/docs/PLATFORM.md. Do not ship a silent no-op. 6. BLE: WinRT via the `windows` crate (Windows.Devices.Bluetooth, Bluetooth.Advertisement, Bluetooth.GenericAttributeClient) as required by the core ble.rs protocol: advertisement watcher (filter by the Conduit service/tag), and GATT interactions for finder/tags. Detect adapter absence and report available=false honestly. Keep WinRT usage inside cfg(windows); pure mapping code tested.`</mark> 

<mark>`7. Integrate with the bridge in A3 (do not edit lib/bridge/rust_conduit_api.dart here unless A3 has already created it and you are adding the net methods — coordinate; prefer exposing plain Rust APIs now and let A3 wire them).`</mark> 

<mark>`8. Document in windows/docs/PLATFORM.md: how discovery works on Windows, what cable binding supports, BLE limits, and any setup needed for mDNS (loopback/local only, no firewall prompt expected).`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] Adapter/gateway classification tests (pure) pass; capability honest when no adapter.`</mark> 

- <mark>`[ ] mDNS responder/browser uses protocol helpers, no duplicated crypto; loopback test or documented verification.`</mark> 

- <mark>`[ ] Cable binding: implemented + tested in shared crate behind cfg(windows), or a written, approved limitation recorded in PLATFORM.md (no silent no-op).`</mark> 

- <mark>`[ ] BLE watcher compiles and handles adapter-missing gracefully; protocol mapping tested.`</mark> 

- <mark>`[ ] cargo test --manifest-path windows/rust/Cargo.toml + host cross-check pass; root cargo test --workspace passes if shared crates changed.`</mark> 

- <mark>`[ ] PLATFORM.md updated.`</mark> 

###### <mark>`VERIFY`</mark> 

- <mark>`cargo test --manifest-path windows/rust/Cargo.toml`</mark> 

- <mark>`cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc`</mark> 

Page **17** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`cargo test --workspace   (required if crates/** changed)`</mark> 

- <mark>`Optional on dual-homed machine: a short probe documented in PLATFORM.md showing which interface traffic uses.`</mark> 

- <mark>`STOP AND ASK IF - Core has no interface for supplying gateway/BLE endpoints and protocol changes look necessary. - Windows cable binding needs a different approach than socket options (explain options before choosing). - BLE protocol details in core are ambiguous or require phone-app changes. - Shared-crate sign-off is needed (prepare the separate PR summary and stop before merging anything).`</mark> 

```
REPORT: S2 + notes + PLATFORM.md. Suggested next: A3 (bridge) so the net APIs become reachable from Flutter.
```

Page **18** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`A3` — Bridge v1: FRB over current core +** **`RustConduitApi`** 

**Owner:** Manoj · **Milestone:** M2–M3 · **Features:** W-P0-02 (Rust half), W-P1-01, W-P1-02, W-P1-03, W-P1-04, W-P105, W-P1-06, W-P1-11, W-P1-12 (all bridge halves), W-P2-01, W-P2-02, W-P2-05, W-P2-06 (core input) · **Sessions:** 3–4 (split: 1 = lifecycle/session/pairing/roster; 2 = alerts/clipboard/telemetry/player; 3 = files/apps/handoff/mirror hooks; 4 = wiring <mark>`RustConduitApi`</mark> + tests) 

```
PROMPT A3 — BRIDGE v1: FRB OVER CURRENT CORE + RustConduitApi (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track A (Manoj). windows/lib/src/rust/** is generated from the old bridge in windows/rust/src/api/**
against an older conduit-ffi. main has moved 154 commits ahead (session snapshots/epochs, roster, zero-click
USB pairing, BLE, surfaces, remote PC, player RPCs, live input, cable binding, VFS search, setup grants).
Yashas is building the UI against FakeConduitApi using windows/lib/bridge/conduit_api.dart + models.dart
(frozen v1; see plan §9). Your job: make windows/rust/src/api/** a thin, typed FRB 2.13 surface over the
CURRENT crates/conduit-ffi + conduit_host, and implement windows/lib/bridge/rust_conduit_api.dart so every
ConduitApi member that belongs to P1/P2-core works. Host-only services (shell, overlay host, scrcpy process,
PC Mode host, Media Foundation, etc.) are later prompts (A4–A7); for those members, return notSupported
until their host service exists, but keep the Dart file compiling and honest.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §3.3, §5.1–5.4, §9 in full (D1–D15, models table, §9.7 add-only rule, §9.9 reviewer checklist), §11.1. - windows/lib/bridge/conduit_api.dart and models.dart (the frozen contract; if missing, stop and tell the developer to run B0 first). - windows/lib/bridge/rust_conduit_api.dart, rust_bridge.dart (if they exist) and windows/lib/src/rust/** (structure only — generated).`</mark> 

- <mark>`windows/rust/src/api/**: every file; windows/rust/Cargo.toml; windows/flutter_rust_bridge.yaml; windows/pubspec.yaml (rust_lib_conduit_windows dependency and flutter_rust_bridge version).`</mark> 

- <mark>`crates/conduit-ffi/src/*.rs: lib.rs, device.rs, pairing.rs, phones.rs, usb_pair.rs, ble.rs, files.rs, apps_camera.rs, handoff.rs, share.rs, media.rs, adb_bridge.rs, remote_pc.rs, surfaces.rs, plus the main ConduitClient / listeners / SessionSnapshot / session_epoch / problems definitions. Use rg to list public methods before reading whole files.`</mark> 

- <mark>`crates/conduit-transport, crates/conduit-vfs only when a mapping question requires it (do not modify). - windows/docs/PORTING-STATUS.md (A0 gap table) and windows/docs/BRIDGE-CONTRACT.md changelog.`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
A regenerated FRB binding + RustConduitApi that implements the P1/P2-core contract faithfully, with typed
error mapping, snapshot-then-stream ordering and coalescing, and zero generated types in public signatures.
```

###### <mark>`STEPS`</mark> 

<mark>`1. Decide the FRB API shape. Keep existing api/ files where the old surface is still useful, but the contract (D1–D14) is the target. Each FRB function returns a flat Rust struct/enum that maps 1:1 to the Dart contract model, or a simple primitive/Uint8List. No UniFFI types in FRB signatures. Convert UniFFI errors to a single flat BridgeError { code: String, message: String, detail: Option<String> } using a mapping table (core error variants -> FailureCode names from plan §9.3); never put content in message/detail. 2. Lifecycle & capabilities (D1): initialize host state (call conduit_host for path resolution, singleinstance check if A4 is done, prefs/creds readiness), return HostCapabilities (windows version, build, isWindows11, feature probes that exist now; unknown/future ones false until their prompt). appInfo. 3. Session & transport (D2): wrap ConduitClient connect/disconnect/route/transport-mode/lan endpoints/ cable interface/redial/ping/hide-sensitive-apps and the core session snapshot + session_epoch listeners. Stream bridge pattern: expose FRB StreamSink or a polling-free Rust->Dart stream for each contract Stream; map core route/phase enum values to contract enums exactly (unknown -> error/disconnected, never crash). Coalesce session snapshots to <= 10 Hz latest-wins in Rust or Dart (state which and keep it). usbPresence maps from core USB presence (only paired-phone serials; do not expose serial to UI). 4. Pairing & phones (D3): roster (phones.rs), setActivePhone/rename/forget, code pairing + QR (pairing.rs, QR payload string; qrPng optional if core generates it), cancel, USB pair offers (usb_pair.rs). For QR pairing: return the exact payload core expects; the UI renders the QR in Flutter. BLE stays notSupported until A2 wiring lands (or wire if A2 already finished). 5. Alerts & calls (D4): map the notification tracker/list stream (alertSnapshot + alerts), dismiss, dismissAll, sendTestAlert; CallState stream + answer/decline. Respect isSilent/isStale/isSensitive from the current model; otp only when the core extracts it. Never log alert text. 6. Clipboard & text (D6): use A1 clipboard.rs; publish metadata only (ClipboardStatus); sync enable toggle; copyClipboardToPhone reads current PC clipboard and sends (skip if concealed); sendTextToPhone. 7. Telemetry, Now Playing (D7): telemetry snapshot+stream (coalesced), nowPlaying snapshot+stream, playerAction mapping to the player RPCs that exist in core (if a player RPC is missing, map the enum but return notSupported for that action; do not reimplement the player). Artwork Uint8List passthrough. 8. Files & transfers (D8): vfsRoots/listDirectory/searchFiles (vfs_search)/statFile/thumbnail, download/ upload via the core transfer queue with progress stream (coalesced), history, cancel, clear, createDirectory/renamePath/deletePath (the core path jail remains the only enforcement; never pre-validate paths with a weaker rule). localPath arguments come from host dialogs (A4) or transfers. 9. Apps (D9): listApps, appIcon, appInfo, launchApp, stopApp, uninstallApp, installApk, appOperations`</mark> 

Page **19** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`stream. All adb-backed operations go through A1 adb.rs with the paired serial only. 10. Handoff & share (D10): streams + respond + sendUriToPhone. 11. Mirror hooks (D11, minimal here): scrcpyStatus from A5 bundle check if present else hostUnavailable; startMirror/stopMirror/startCamera/stopCamera/cameraOptions/stopRecording/adbBridgeInfo/ setAdbBridgeEnabled delegate to the conduit_host scrcpy module if A5 exists, otherwise return notSupported with capability false. Remember the contract semantics: recording is requested via MirrorRequest.record at session start; stopRecording(sessionId) finalises gracefully and returns the saved path or null (see plan §9.6 D11). armWirelessAdb is A5. 12. Reserved D15: implement each as notSupported (or the real call if the A9 host module already exists). Exact method names as in plan §9.6. 13. Host D14: capabilities/shellEvents/configureShell/shellInfo/dialog calls/power/focus/settings/ diagnostics/params — implement settings (via A1 prefs; AppSettings JSON schema from models.dart, defaults for every field, SettingsPatch merge), problems stream, openExternalUri (explicit user click only, http/https only), and return notSupported / empty streams for shell/dialog/power/focus until A4 exists. Do not fake success. 14. Dart side: write windows/lib/bridge/rust_conduit_api.dart (RustConduitApi implements ConduitApi) and keep rust_bridge.dart for init. Translate BridgeError -> ConduitFailure(FailureCode, message, detail) with a complete switch and a safe fallback (internal). Every stream exposed as a broadcast stream; snapshot-then-stream documented per domain. No print of content. Do NOT import generated code anywhere except rust_conduit_api.dart / rust_bridge.dart. 15. REGENERATE FRB with flutter_rust_bridge_codegen generate (version 2.13.x as in pubspec/Cargo.toml), commit the generated windows/lib/src/rust/** and windows/rust/src/frb_generated.rs. Never hand-edit generated files. If old generated Dart files in lib/src/rust are no longer referenced, delete them via regeneration (do not touch anything under lib/ outside bridge/rust_*.dart and src/rust/**). 16. Tests: Rust unit tests for each pure mapping (core error -> FailureCode; route -> ConnectionRoute; snapshot -> SessionSnapshot; alert -> AlertItem with synthetic content; telemetry clamping; settings patch merge + defaults + corrupt JSON fallback). Dart: a small test that constructs RustConduitApi against a running mock or the dev machine (skip cleanly if Rust lib cannot load) — at minimum verify error mapping and enum mapping functions if they are pure; otherwise document. 17. Update windows/docs/BRIDGE-CONTRACT.md changelog ONLY if you had to add a member/field (it must be an X1 add-only change; procedure in plan §9.7; mark Rust done). Update PORTING-STATUS.md rows and windows/docs/PLATFORM.md with the FRB/Dart architecture you built.`</mark> 

- <mark>`ACCEPTANCE - [ ] cargo test --manifest-path windows/rust/Cargo.toml passes; host cross-check compiles. - [ ] flutter_rust_bridge_codegen generate succeeds; generated files committed-as-changes (not hand-edited). - [ ] cd windows; flutter analyze clean (your files; report any pre-existing UI errors separately); cd windows; flutter test passes (Yashas's tests included — they must not import generated code). - [ ] Every ConduitApi member is implemented in RustConduitApi (real call or notSupported when the host service is a later prompt); no member throws UnimplementedError.`</mark> 

- <mark>`[ ] Failure mapping: every core error variant maps to a documented FailureCode; no raw panic/unwrap. - [ ] No secrets/content in errors, logs or generated comments; no unwrap/expect in library code. - [ ] Boundary test still passes (only rust_bridge.dart / rust_conduit_api.dart / src/rust/** import generated code).`</mark> 

###### <mark>`VERIFY`</mark> 

- <mark>`cargo test --manifest-path windows/rust/Cargo.toml - cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc - cd windows; flutter_rust_bridge_codegen generate - cd windows; flutter analyze`</mark> 

- <mark>`cd windows; flutter test`</mark> 

- <mark>`cargo test --workspace   (shared crates untouched; confirm still green)`</mark> 

- <mark>`STOP AND ASK IF`</mark> 

- <mark>`A contract member cannot be mapped from current conduit-ffi without a core change (list the member, the core gap, the smallest proposal; do not change crates/** silently). - A core error or state has ambiguous mapping to the contract enum. - The old bridge code contains logic that should move into shared crates or conduit_host (explain). - FRB codegen version mismatch between Cargo.toml and pubspec.yaml; propose the upgrade as its own PR. REPORT: S2 + notes. Suggested next: A4 (shell + overlay host) then A5 (scrcpy) to replace the notSupported`</mark> `members; wire them into the bridge as they land.` 

Page **20** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`A4` — Win32 shell services + native overlay alert host** 

**Owner:** Manoj · **Milestone:** M2–M5 · **Features:** W-P1-04 (host half), W-P1-09, W-P1-10 (host half), W-P2-12 (hotkeys), W-P3-09, W-P3-14, W-P3-15, W-P3-17 · **Sessions:** 4–5 (split: 1 = window/monitors/tray/singleinstance/hotkeys/dialogs; 2 = event loop, sidecar, and overlay host; 3 = Focus Assist/power/SMTC/generic toasts) 

```
PROMPT A4 — WIN32 SHELL SERVICES + NATIVE OVERLAY ALERT HOST (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track A (Manoj). conduit_host needs the Windows-native shell services behind contract D14 (shell,
dialogs, power, focus), D5 (overlay host) and the D15 additions for generic toasts; the bridge (A3) already
declares them as notSupported. Yashas specifies overlay visuals (plan §6 row 7–8, §9 AlertPresentation /
OverlaySpec); you implement the host that renders them natively without stealing focus.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §4.4 (invariants 3, 5, 17–19, 21), §5.2–5.4, §6 rows 7–8, 15–21, 27–29, §9 D5, D14, D15 (requestGenericSystemToast, GenericToastKind), §12 R-05/R-15, §13 (AUMID/startup).`</mark> 

- <mark>`windows/lib/bridge/conduit_api.dart + models.dart (ShellEvent, ShellConfig, HotkeyBinding, FileDialogRequest, PowerState, FocusState, OverlaySpec, OverlayAction, AlertPresentation, GenericToastKind, ShellInfo). - windows/rust/host/src/**: lib.rs and existing modules; windows/rust/Cargo.toml.`</mark> 

- <mark>`windows/rust/src/api/**: shell.rs and any existing tray/hotkey/overlay code from the old bridge.`</mark> 

- <mark>`windows/CLAUDE.md (Windows rules: overlay alerts, single runner/Rust singleton), windows/windows/runner/** (window class, runner window proc) and windows/windows/runner/runner.exe.manifest.`</mark> 

- <mark>`Yashas's overlay visual spec if present: windows/docs/UI.md or notes in windows/.agents/notes/yashas-notes.md (read only; never edit). If not present use neutral tokens from windows/docs/mac-design-spec.md.`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
A conduit_host::shell module (pure logic testable cross-platform; Win32 behind cfg(windows)) providing the
app window chrome helpers, monitor/DPI inventory, native dialogs, tray icon, global hotkeys, single-instance
forwarding, power/focus/SMTC hooks, the non-activating overlay alert host and the enum-only generic toast
builder — each wired into FRB + RustConduitApi and tested.
```

###### <mark>`STEPS`</mark> 

<mark>`1. EVENT-LOOP THREAD: one dedicated thread owns a hidden message-only (or top-level invisible) window and pumps Win32 messages. All shell modules post to it (WM_APP+ messages). No Win32 API is called from FRB worker threads directly. Shutdown posts WM_QUIT and joins. Document the thread model in PLATFORM.md. 2. MONITORS & DPI: EnumDisplayMonitors + GetMonitorInfoW (work area, not raw bounds), per-monitor DPI v2 awareness in runner.exe.manifest (dpiAwareness PerMonitorV2), WM_DPICHANGED handling; expose monitor work-area math (pure function tested) and a stream/event for monitor changes (WM_DISPLAYCHANGE). Window position/size persistence helper (clamp to work area).`</mark> 

<mark>`3. SINGLE INSTANCE: named mutex (Local\\ConduitApp.<fixed id>) created at init; on second launch signal the first instance (registered window message + WM_COPYDATA or named pipe) with its argv + any conduit:// URI, then exit 0. First instance emits SecondInstanceEvent/DeepLinkEvent on shellEvents. Parse and validate conduit:// URIs (allowlist hosts/actions; reject anything else). Pure parser tests. 4. TRAY: Shell_NotifyIcon (NOTIFYICON_VERSION_4) with icons from windows/assets (two states connected/ disconnected), tooltip from ShellConfig.systrayTooltip, left-click toggles workspace (TrayClickedEvent), right-click context menu built from ShellConfig.trayMenu -> TrayCommandEvent or direct action IDs. Handle TaskbarCreated (Explorer restart) by re-adding. Remove icon on dispose. The Flutter window's own show/hide/minimise-to-tray is driven by the app (listener on shellEvents / window manager); host only owns the icon; document the split with the runner.`</mark> 

<mark>`5. GLOBAL HOTKEYS: RegisterHotKey on the event-loop thread from ShellConfig.hotkeys (normalize chord strings "Ctrl+Alt+M" -> MOD_* + VK; pure parser tests incl. non-US layouts caveat). Report per-chord success/failure in ShellInfo.failedHotkeys and shellEvents (HotkeyEvent). Unregister on reconfigure/ dispose. Never swallow a failure; conflicts stay visible.`</mark> 

<mark>`6. START ON LOGIN: HKCU\Software\Microsoft\Windows\CurrentVersion\Run value "Conduit" pointing to the installed exe (quoted path), toggled by startOnLogin / startupEnabled; pure-ish helper + cfg(windows) test using a temp value name if safe (clean up).`</mark> 

<mark>`7. DIALOGS: IFileOpenDialog/IFileSaveDialog (COM, STA on a dedicated thread or inside the event-loop thread) for pickFile/pickFiles/pickFolder/pickSaveFile with FileDialogRequest filters, initial dir, suggested name, multi-select. Return full local paths to the caller over the bridge only; paths are never logged. Support owner HWND = main window if known.`</mark> 

<mark>`8. OVERLAY ALERT HOST (ADR-004): implement showOverlay/updateOverlay/dismissOverlay/dismissAllOverlays from OverlaySpec. One layered, non-activating, top-most, tool-window native window per overlay (or a small pool/stack), created with WS_POPUP, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED; show with ShowWindow(SW_SHOWNOACTIVATE) and SetWindowPos(HWND_TOPMOST,`</mark> 

- <mark>`SWP_NOACTIVATE); never call SetForegroundWindow/SetFocus. Position per spec.position using the work area of the monitor that has the foreground window (topRight/bottomRight/topCenter with 16 px margin). Render content natively (Direct2D/DirectWrite or GDI+ with rounded rect, shadow-free, colours/fonts from the token set Yashas documents; fallback to neutral Surface/OnSurface values) with app label, title, body, OTP affordance highlighted, and action buttons (primary/secondary/dismiss) from spec.actions. Mouse clicks on buttons (WM_LBUTTONUP on a child or hit-tested region) emit OverlayAction(overlayId, actionId, timestamp) on the overlayActions stream; clicking body opens the app (raises TrayCommandEvent or a dedicated action per spec if defined). Mouse input must work without the window ever becoming the`</mark> 

Page **21** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`foreground window. Auto-dismiss after spec.autoDismissAfter (timer) unless hovered (optional; if you implement hover, the timer pauses while the pointer is over the overlay). Click-through outside the overlay is never enabled on the overlay itself (so buttons receive clicks); keep it out of Alt-Tab and taskbar. Respect reduce-motion/transparency settings if present in OverlaySpec.tokenSet; at minimum no animation, instant show/hide (safe). Call-kind ("callPanel") shows Answer/Decline and stays until the bridge dismisses it or the ring ends; never shows identity. Handle WM_DPICHANGED, per-monitor DPI, high-contrast (SystemParametersInfo / HKCU flags -> fall back to solid system colours). 9. OVERLAY WIRING: the bridge's alert/call handling (in Rust, from Yashas's presentation requests: the UI calls showOverlay with the AlertPresentation it built) is the only driver. The host never accesses the alert store itself. When an overlay action is clicked, do NOT mutate alert state in the host — emit OverlayAction; the UI/bridge decides (dismiss, copy OTP, answer/decline call) and calls back. 10. FOCUS ASSIST (W-P3-09): poll/subscribe SHQueryUserNotificationState on a timer (e.g. every 2 s, and on state changes) -> FocusState stream with mode normal/quietHours/presentation/fullScreenApp/locked/ unknown. The host does not decide policy; the bridge/Dart combines FocusState with the setting focusModeBehavior (deliver|queue|suppress) and decides whether to call showOverlay. Pure mapping function tested for every QUERY_USER_NOTIFICATION_STATE value.`</mark> 

<mark>`11. POWER (W-P3-15): subscribe to power notifications (WM_POWERBROADCAST via a top-level hidden window or PowerRegisterSuspendResumeNotification) and power-status changes (GetSystemPowerStatus) -> PowerState stream (suspended, onBattery, batteryPercent, changedAt). Keep-awake: hold SetThreadExecutionState(ES_SYSTEM_REQUIRED | ES_CONTINUOUS) ONLY while a caller says a mirror/PC Mode/Remote PC session is active (keepAwakeHeld in PowerState); release immediately on stop/error/ dispose. Never hold it while idle. Document verification with `powercfg /requests`.`</mark> 

<mark>`12. SMTC (W-P3-17): when NowPlaying changes and the setting allows, update SystemMediaTransportControls (title/artist/album/artwork as the phone shares; play/pause/next/previous mapped back to playerAction through OverlayAction-like callback or a dedicated bridge call). Clear on stop/disconnect/disable. If WinRT SMTC interop is unstable from Rust, implement it via a small helper in the runner C++ (C++/ WinRT) exposed to conduit_host through a narrow C ABI; document the choice in PLATFORM.md (no new Flutter plugins). Capability honest when unavailable.`</mark> 

<mark>`13. GENERIC SYSTEM TOASTS (W-P3-14): requestGenericSystemToast(GenericToastKind) builds a Windows toast whose payload is produced ONLY from the enum (three fixed strings from one const map: phoneAlert, call, transferDone). The function signature accepts nothing else; a unit test asserts the produced XML does not accept interpolation (e.g. builder functions take the enum; no &str parameter). Requires AUMID (set in runner + shortcut). Off by default: the host would still only send when called; settings gate in bridge/UI. Toast activation opens the app (single-instance/deep-link event). Remove toast on exit if possible. Document Action Center persistence in copy (Yashas).`</mark> 

<mark>`14. WIRE THE BRIDGE: replace notSupported in RustConduitApi / FRB api for configureShell, shellInfo, shellEvents, pick*, powerSnapshot/power, focusSnapshot/focus, overlay methods, overlayActions, requestGenericSystemToast. Keep event streams broadcast/coalesced. No content in logs. 15. TESTS: pure tests for chord parsing/normalisation, deep-link parsing, power/focus enum mapping, overlay placement math, generic-toast enum builder, monitor work-area math, WM_DPICHANGED rect computation, shell-event serialization. cfg(windows) tests for tray registration failure path and overlay window styles (GetWindowLongPtr check on a created-but-not-shown window in a test) where safe; otherwise document manual verification in WINDOWS-LIVE-CHECK (platform rows). Update PLATFORM.md (modules, thread model, message IDs, limitations e.g. elevation, secure desktop) and WINDOWS-LIVE-CHECK rows for overlay no-focus, tray, hotkeys, dialogs, Focus Assist, power, SMTC, generic toasts.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] Overlay appears without stealing focus (foreground window unchanged) and is absent from Alt-Tab and taskbar; action clicks emit OverlayAction; call panel has Answer/Decline; no content persisted/logged. - [ ] Tray icon returns after Explorer restart; menu items emit TrayCommandEvent; icon removed on dispose. - [ ] Hotkey conflicts reported in ShellInfo.failedHotkeys and events; reconfigure unregisters old chords. - [ ] Second launch forwards argv/deep link and exits; invalid URIs rejected.`</mark> 

- <mark>`[ ] Dialogs open on the correct owner and return paths; paths never logged.`</mark> 

- <mark>`[ ] FocusState maps every SHQueryUserNotificationState value (unit tests).`</mark> 

- <mark>`[ ] PowerState updates on suspend/resume; keep-awake only while session active (`powercfg /requests` clean when idle).`</mark> 

- <mark>`[ ] SMTC media keys control the phone when enabled (live) and clear on disconnect.`</mark> 

- <mark>`[ ] Generic toast function cannot receive phone content (compile-time + test); off by default. - [ ] cargo test --manifest-path windows/rust/Cargo.toml passes; host cross-check compiles; flutter analyze and flutter test still pass; boundary test passes.`</mark> 

###### <mark>`VERIFY`</mark> 

- <mark>`cargo test --manifest-path windows/rust/Cargo.toml`</mark> 

- <mark>`cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc`</mark> 

- <mark>`cd windows; flutter_rust_bridge_codegen generate (if api changed) ; flutter analyze ; flutter test - cargo test --workspace   (if shared crates touched) - Manual (record in WINDOWS-LIVE-CHECK platform rows): overlay no-focus, tray, hotkey conflict, single instance, dialogs, Focus Assist toggle, suspend/resume, `powercfg /requests`, SMTC media keys.`</mark> 

###### <mark>`STOP AND ASK IF`</mark> 

- <mark>`A WinRT API (SMTC, toasts) cannot be called from conduit_host cleanly and needs the runner C++ helper (explain the interop boundary) or needs MSIX identity that is not planned until P3-19 (then gate the capability and return notSupported).`</mark> 

- <mark>`Yashas's overlay token spec is missing or contradicts the neutral fallback (ask for the spec; do not invent final visuals).`</mark> 

- <mark>`Secure desktop / elevated windows behaviour requires a decision (default: do nothing and document).`</mark> 

Page **22** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

```
- Focus Assist polling interval or keep-awake policy needs a different default than stated.
```

```
REPORT: S2 + notes + PLATFORM.md + WINDOWS-LIVE-CHECK platform rows. Suggested next: A5 (scrcpy manager
+ ADB bridge) or A6 (PC Mode host) depending on which member the UI needs first.
```

Page **23** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`A5` — Mirror, Camera, Wireless scrcpy + ADB bridge** 

**Owner:** Manoj · **Milestone:** M3–M4 · **Features:** W-P1-07, W-P1-08, W-P2-09 · **Sessions:** 2–3 (split: 1 = scrcpy bundle/args/session manager/mirror+camera+recording; 2 = wireless arm/re-arm + Shizuku-safe rules; 3 = ADB bridge proxy + live verification) 

```
PROMPT A5 — MIRROR, CAMERA, WIRELESS SCRCPY + ADB BRIDGE (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track A (Manoj). Mirroring, camera, recording and PC Mode/app windows all use the bundled scrcpy
v5.0.1 (plan ADR-007). The inherited windows/rust code has early scrcpy controllers; on main the reference
implementations are linux/crates/conduit-mirror (PC Mode/app windows/scrcpy orchestration) and the macOS
host. The bridge (A3) exposes D11; scrcpy members are notSupported until this prompt lands.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §4.4 (invariants 8–10: Shizuku/5555 rules, scrcpy env, job objects), §6 rows 22, 9, §7 W-P1-07, W-P1-08, W-P2-09, §9 D11 + models (MirrorOptions, MirrorRequest, MirrorState, MirrorPhase, ScrcpyStatus, CameraOption, WirelessScrcpyStatus, AdbBridgeInfo), §12 R-08.`</mark> 

- <mark>`windows/lib/bridge/conduit_api.dart + models.dart (D11 signatures; note recording starts via MirrorRequest.record and stopRecording(sessionId) finalises). - windows/scripts/fetch-scrcpy-windows.ps1 and windows/README.md (pinned scrcpy version + SHA-256 and patch notes), windows/assets or vendor folder layout for the scrcpy bundle. - windows/rust/host/src/** existing scrcpy/adb helper code; windows/rust/src/api/** old mirror code. - linux/crates/conduit-mirror/src/** (how scrcpy is launched, virtual display, app window, Game Mode, PC Mode, wireless arm); crates/conduit-ffi/src/adb_bridge.rs (ADB bridge surface in core); crates/conduit-ffi/src/apps_camera.rs (camera/recording surface); crates/conduit-transport/src/hooks.rs (adb flags).`</mark> 

- <mark>`docs/HANDOFF.md sections on wireless scrcpy / Shizuku / port 5555 (rg "5555|Shizuku" docs/HANDOFF.md).`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
A tested conduit_host::scrcpy module + ADB bridge wiring that runs the bundled scrcpy under strict process
and privacy rules, manages mirror/camera/recording sessions with a state stream, supports wireless Arming
without violating Shizuku/5555, and exposes the ADB bridge bound to 127.0.0.1 — all reachable through
RustConduitApi.
```

###### <mark>`STEPS`</mark> 

<mark>`1. BUNDLE: verify fetch-scrcpy-windows.ps1 pins scrcpy v5.0.1 with SHA-256 and fails closed; extend it if needed to unpin nothing. ScrcpyStatus reflects available, version, bundledHashOk; do not hardcode absolute paths in UI. Keep license notices in the packaging (A8). 2. SCRCPY ARGS BUILDER (pure, heavily unit-tested): given MirrorRequest (mode mirror|camera, options maxSize/bitrate/maxFps/rotation/screenOff/stayAwake/showTouches, record flag, cameraFacing/cameraId), the paired serial, and the scrcpy bundle: build the full argument vector and environment: - always `--serial <paired serial>` (resolved by A1 rules, never first device); - `--record=<temp/final path>` when record is true (path under %LOCALAPPDATA%\Conduit or user's Videos per A8 decision; sanitize; never a path containing the serial); - camera mode args as the Linux/mac implementation uses; validate cameraId against cameraOptions; - environment inherits but NEVER sets SDL_MAC_BACKGROUND_APP (assert removed, even if present in parent); remove any inherited ADB_* env that could redirect to another device unless required; - screenOff/stayAwake/rotation/touches flags; maxSize/bitrate/fps validated ranges. Tests for builders cover every option combination and injection-shaped values. 3. PROCESS LAUNCH: CreateProcessW (or std::process with creation_flags CREATE_NO_WINDOW) + Job Object KILL_ON_JOB_CLOSE from A1 proc.rs; capture stderr into a bounded ring buffer that is sanitized (scrcpy lines only, no user content assumed, still never logged beyond event codes + line counts); detect early exit with error mapping (no device/serial -> phoneOffline/adbNotFound; camera busy -> conflict/etc.); no console window flashes. Track the scrcpy window title/PID for focus/close by A6; closing gracefully must send WM_CLOSE to the scrcpy SDL window first so recording finalises, then wait, then terminate via job/pid (never by image name).`</mark> 

<mark>`4. SESSION MANAGER: state machine idle -> starting -> running -> stopping -> idle/error with one active mirror session and one camera session (separate contract streams mirror/camera; reject concurrent start with conflict). startMirror(request) returns MirrorState; stopMirror() stops and emits idle; startCamera similar. MirrorState.recording + recordElapsed updates (1 Hz coalesced) while recording; sessionId stable per session. Camera recording: stopRecording(sessionId) ends the camera session gracefully and returns the saved path; for mirror it finalises the recording while the mirror may continue or stop per scrcpy behaviour (verify with scrcpy; document what stopRecording does to the running session; if scrcpy cannot finalise mid-run, stopRecording stops the session gracefully, returns the path, and state goes idle — state which behaviour and make it deterministic and tested via the builder/unit tests). stopRecording returns null when sessionId does not match or nothing recorded. Never expose recording path in logs. cameraOptions(phoneId) returns facing + camera id labels from core/scrcpy probing; cache per phone. 5. WIRELESS SCRCPY (W-P2-09, Shizuku-safe): implement the state machine for WirelessScrcpyStatus: unavailable (no Wi-Fi route/no pairing) -> probing -> needsCable (paired TLS Wireless debugging port not available and no USB) -> ready. armWirelessAdb(): with USB present or through the paired TLS Wireless debugging port (serial-matched, verified, disconnected after), arm or re-arm adbd TCP 5555; if 5555 is already open, reuse it; NEVER move adbd to another port; NEVER close 5555 on disarm; NEVER`</mark> 

Page **24** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>``adb connect <phone-ip>:5555`; connect scrcpy over the encrypted bridge only (the Conduit ADB bridge / tunnel), not direct network adb. Put every command decision in a pure builder with unit tests asserting the forbidden strings never appear. Record exact platform limits in PLATFORM.md. If the core already exposes helpers for wireless scrcpy (rg "5555|arm_wireless|wireless_adb" crates/), reuse them; do not duplicate protocol logic.`</mark> 

<mark>`6. ADB BRIDGE (W-P1-08): expose core adb_bridge through the bridge: setAdbBridgeEnabled(true|false) starts the local proxy bound to 127.0.0.1 ONLY (assert bind address in a test), port reported in AdbBridgeInfo (choose ephemeral/fixed per core; document), routes through the tunnel; disabled by default; stopping closes listener + connections; no inbound firewall prompt should appear (loopback). Never use port 5555 for the proxy. adbBridgeInfo() returns supported/running/localPort.`</mark> 

<mark>`7. WIRE THE BRIDGE: replace D11 notSupported members in RustConduitApi + FRB api (scrcpyStatus, startMirror, stopMirror, mirror, mirrorSnapshot, startCamera, stopCamera, camera, cameraSnapshot, cameraOptions, stopRecording, adbBridgeInfo, setAdbBridgeEnabled, armWirelessAdb, wirelessScrcpy). Streams broadcast; errors mapped to ConduitFailure codes.`</mark> 

<mark>`8. TEARDOWN: dispose stops sessions gracefully; app exit closes windows via WM_CLOSE first (so MP4s are playable), job object kills stragglers; no scrcpy/adb process survives app exit (test by killing app during mirror and checking process list manually; record in WINDOWS-LIVE-CHECK).`</mark> 

<mark>`9. TESTS + DOCS: unit tests for args/env builders, state machine, wireless state machine, forbidden-command assertions, recording path derivation, error mapping. Update PLATFORM.md (scrcpy invocation, recording semantics, wireless arm steps, ADB bridge port policy, teardown) and WINDOWS-LIVE-CHECK platform rows (mirror USB, rotation, screen off, recording playable, camera, stopRecording, wireless arm/re-arm with 5555 still open after disarm, ADB bridge loopback only, no leftover processes).`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] Mirror and camera start/stop through RustConduitApi with correct args; SDL_MAC_BACKGROUND_APP never set; every command uses -s <paired serial>; no console windows flash.`</mark> 

- <mark>`[ ] Recording start (MirrorRequest.record) and stopRecording(sessionId) produce a playable file and return its path; null when nothing to finalise; no path/log leaks.`</mark> 

- <mark>`[ ] Wireless state machine + armWirelessAdb obey Shizuku/5555 rules (unit tests assert forbidden commands absent); status explains needsCable honestly.`</mark> 

- <mark>`[ ] ADB bridge binds 127.0.0.1 only; start/stop/status work; port not 5555.`</mark> 

- <mark>`[ ] Teardown leaves no orphan scrcpy/adb processes; job objects attached.`</mark> 

- <mark>`[ ] cargo test --manifest-path windows/rust/Cargo.toml passes; host cross-check compiles; flutter analyze/test pass; boundary test passes; root cargo test --workspace still passes.`</mark> 

###### <mark>`VERIFY`</mark> 

- <mark>`cargo test --manifest-path windows/rust/Cargo.toml`</mark> 

- <mark>`cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc`</mark> 

- <mark>`cd windows; flutter_rust_bridge_codegen generate (if api changed) ; flutter analyze ; flutter test`</mark> 

- <mark>`cargo test --workspace   (if shared crates touched)`</mark> 

- <mark>`Live (record in WINDOWS-LIVE-CHECK platform rows, using phone-serial.ps1 for the serial; never toggle Wi-Fi/data on a phone the PC depends on): mirror, camera, record, wireless arm + disarm (5555 stays open), ADB bridge loopback.`</mark> 

###### <mark>`STOP AND ASK IF`</mark> 

- <mark>`The scrcpy build lacks a flag the Linux reference uses (record which and propose the degraded behaviour). - Wireless scrcpy needs a core/protocol change (list it; do not add direct adb connect fallbacks).`</mark> 

- <mark>`Camera probing needs a permission the phone must grant first (surface honest guidance via W-P2-05). - Recording path choice (Videos\Conduit vs app data) needs a user-facing decision; propose the default and let the developer confirm.`</mark> 

```
REPORT: S2 + notes + PLATFORM.md + live-check rows. Suggested next: A6 (PC Mode host) reusing the scrcpy
session/window managers you just built.
```

Page **25** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`A6` — PC Mode host services** 

**Owner:** Manoj · **Milestone:** M4 · **Features:** W-P2-07, W-P2-08, W-P2-11, W-P3-12 · **Sessions:** 3–4 (split: 1 = virtual display + PC Mode window + teardown; 2 = app windows + Win32 window control; 3 = taskbar/tiling/levels/Game Mode; 4 = multi-monitor DPI + live verification) 

###### `PROMPT A6 — PC MODE HOST SERVICES (Constitution S0 + S1 apply)` 

###### <mark>`CONTEXT`</mark> 

```
You are Track A (Manoj). PC Mode presents the phone's virtual display(s) as desktop windows on Windows, with
app windows launched individually, a taskbar/start surface, tiling/snap and quick settings levels. The
reference implementation is linux/crates/conduit-mirror (and scrcpy's --new-display / virtual display and
per-app window support). Do not invent a new mirror protocol; reuse scrcpy and A5's session/process layer.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §4.4 (19–20), §6 rows 19–20, §7 W-P2-07, W-P2-08, W-P2-11, W-P3-12, §9 D12 + models (PcModeRequest, PcModeState, AppWindowInfo, DeviceLevels, MirrorState kind pcMode/appWindow), §12 R-02. - linux/crates/conduit-mirror/src/** (PC Mode, virtual display args, app window, Game Mode, levels) and crates/conduit-ffi/src/apps_camera.rs (levels, app window RPCs) + crates/conduit-protocol for any relevant RPCs. rg "new-display|virtual display|pc_mode|PcMode|game_mode|GameMode" across the repo.`</mark> 

- <mark>`windows/rust/host/src/scrcpy.rs and shell modules from A5/A4; windows/lib/bridge/conduit_api.dart + models.dart (D12).`</mark> 

- <mark>`Yashas's PC Mode UI spec in windows/docs/UI.md or .agents notes (read-only).`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
conduit_host::pcmode + shell window-control services that implement PC Mode, app windows, Game Mode launch,
device levels and multi-monitor placement, exposed through RustConduitApi, with unit-tested pure logic and
live verification on Windows 11.
```

###### <mark>`STEPS`</mark> 

<mark>`1. VIRTUAL DISPLAY + PC MODE SESSION: startPcMode(PcModeRequest) launches scrcpy with virtual display args matching Linux (size from monitorIndex/matchMonitorResolution or customWidth/Height, dpi), plus a Conduit-managed outer window (or a borderless scrcpy window positioned on the chosen monitor work area) that behaves like a desktop surface: title "PC Mode — <phone label>", minimise/maximise/close, remembers bounds per phone (prefs), keep-awake tied to A4 power service. PcModeState stream (active, sessionId, virtualDisplayId, monitorIndex, phase, windowCount, lastError). Clean teardown stops scrcpy gracefully (WM_CLOSE), closes all app windows, releases job/power. If scrcpy's virtual display is unavailable in the bundled version or on the connected phone, report notSupported/unavailable honestly — never fake. 2. TASKBAR / START SURFACE: provide the host-side pieces the Flutter PC Mode UI needs: enumerate running phone app windows (AppWindowInfo: windowId mapped from app window handle, packageName, title, displayId, bounds, isFocused), focus/close app windows, a quick-settings overlay hook (volume/brightness via levels), and a start/app drawer that lists phone apps (data comes from D9 listApps; host launches via openAppWindow). Decide with Yashas's spec whether the taskbar is drawn by Flutter inside the PC Mode window or native; document the split; host owns Win32 operations only.`</mark> 

<mark>`3. APP WINDOWS: openAppWindow(packageName) launches that app in its own scrcpy window (the Linux approach — separate scrcpy process per app window or scrcpy's multi-window support, whichever Linux uses; reuse its exact flags), tracks its HWND; closeAppWindow(windowId) sends WM_CLOSE then bounded wait then job/pid; focusAppWindow(windowId) uses SetForegroundWindow with the standard foreground-lock mitigation (attach thread input / AllowSetForegroundWindow as appropriate), never steals focus unexpectedly. appWindows stream updates on window create/destroy/move/focus; app window bounds persist per package.`</mark> 

<mark>`4. WIN32 WINDOW HELPERS: EnumWindows filtering by PID/class/title, IsWindowVisible, DWM cloaking check (DWMWA_CLOAKED), IVirtualDesktopManager::IsWindowOnCurrentVirtualDesktop, GetWindowLongPtr/SetWindowLongPtr, SetWindowPos, ShowWindow, monitor-from-window (MonitorFromWindow + work area). Pure helpers where possible (filtering predicate, bounds math) with tests. Never touch elevated windows (document UIPI limit). 5. TILING / SNAP: PC Mode windows snap to monitor work-area halves/quadrants (Win+arrow style) via SetWindowPos; a pure layout function computes the rects; handle WM_DISPLAYCHANGE by re-clamping. Basic snap in P2-07; multi-monitor/DPI refinements in step 7.`</mark> 

<mark>`6. GAME MODE: launch with the scrcpy/Game Mode options Linux uses (keyboard/mouse mapping, true-mouse mode, fullscreen where supported; existing scrcpy patches/options only). Enter/exit reliably; on exit release pointer capture (ClipCursor(NULL), unclip), release any keys sent via scrcpy; never leave the user's pointer trapped. If a Game Mode option is not supported by the bundled scrcpy, hide it (capability) — do not approximate with SendInput hacks here. Profiles storage belongs to UI/settings; host takes options. 7. LEVELS (W-P2-11): deviceLevelsSnapshot/stream + setMediaVolume/setBrightness from core device-level RPCs; DeviceLevels honesty flags (levelsAvailable, volumeAvailable, brightnessAvailable) mapped exactly from core responses; if the phone reports unavailable, expose false (UI disables). Refuse Wi-Fi/Airplane quick toggles while the PC is on the phone's hotspot (same rule as Mac): implement the guard where the toggle would be acted on, or in bridge if the core provides it; unit-test the decision function.`</mark> 

<mark>`8. MULTI-MONITOR & PER-MONITOR DPI (W-P3-12): monitorIndex selects display; virtual display size presets matched to that monitor's pixel size; move/resize across 100%/150%/200% monitors yields crisp rendering and correct hit testing (Flutter per-monitor DPI v2 + native window DPI change handling); restore layouts per phone after restart; fallback to primary when a monitor disappears. Document what works and limits.`</mark> 

<mark>`9. WIRE THE BRIDGE: D12 pcMode snapshot/stream/start/stop, appWindows stream/open/close/focus, deviceLevels snapshot/stream/setMediaVolume/setBrightness. Coalesce bounds/focus streams to <= 10 Hz;`</mark> 

Page **26** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`levels on change. Errors -> ConduitFailure. Capabilities: PcMode availability reflected (e.g. via scrcpyStatus/capabilities — coordinate an X1 only if a flag is truly needed; otherwise honest start error). 10. TESTS + DOCS: pure tests for layout/snap math, monitor selection, window predicate, hotspot guard, levels mapping, state machine transitions (start/stop/failure/teardown). PLATFORM.md section for PC Mode (architecture, window ownership, what is native vs Flutter, limitations). WINDOWS-LIVE-CHECK platform rows: PC Mode start/teardown, virtual display size, app window open/close/focus, taskbar/start, snap, levels, Game Mode exit without stuck pointer, multi-monitor move/resize at mixed DPI, monitor disconnect.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] PC Mode starts on the selected monitor with a managed window, app windows open individually, and teardown leaves no scrcpy process or window behind.`</mark> 

- <mark>`[ ] App windows tracked in appWindows; focus/close work; elevated-window limits documented.`</mark> 

- <mark>`[ ] Levels reflect core honesty; unavailable levels disabled; hotspot toggle guard implemented + tested.`</mark> 

- <mark>`[ ] Game Mode launches/exits with the Linux-equivalent scrcpy options; pointer never left captured.`</mark> 

- <mark>`[ ] Multi-monitor/DPI behaviour verified or explicitly documented as partial with the gap listed.`</mark> 

- <mark>`[ ] cargo test --manifest-path windows/rust/Cargo.toml passes; host cross-check compiles; flutter analyze/test pass; boundary test passes; root cargo test --workspace unchanged.`</mark> 

- <mark>`[ ] PLATFORM.md + WINDOWS-LIVE-CHECK platform rows updated with real results.`</mark> 

###### <mark>`VERIFY`</mark> 

- <mark>`cargo test --manifest-path windows/rust/Cargo.toml`</mark> 

- <mark>`cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc`</mark> 

- <mark>`cd windows; flutter_rust_bridge_codegen generate (if api changed) ; flutter analyze ; flutter test`</mark> 

- <mark>`cargo test --workspace   (if shared crates touched)`</mark> 

- <mark>`Live on Windows 11 with phone (record results; use phone-serial.ps1; never bare adb): PC Mode flows above.`</mark> 

###### <mark>`STOP AND ASK IF`</mark> 

- <mark>`The bundled scrcpy v5.0.1 does not support the virtual display/app-window options the Linux reference relies on (report the flag diff; propose fallback or version bump as its own decision).`</mark> 

- <mark>`Implementing the taskbar natively vs in Flutter is not settled by Yashas's spec (propose the split).`</mark> 

- <mark>`A device-level RPC does not exist in core (list it; do not reimplement in Windows).`</mark> 

- <mark>`Game Mode needs input remapping beyond scrcpy options (that would be P3-07 XInput work, not this prompt).`</mark> 

```
REPORT: S2 + notes + PLATFORM.md + live-check rows. Suggested next: A7 (media path + Remote PC) or A8
(packaging/CLI) — whichever the milestone needs first.
```

Page **27** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`A7` — Media path, Remote PC, capture, gated media spikes** 

**Owner:** Manoj · **Milestone:** M4–M5 · **Features:** W-P2-06 (presentation), W-P2-10, W-P3-05, W-P3-06, W-P3-11, W- P3-16 · **Sessions:** 4–5 (split: 1 = Remote PC baseline + consent/indicator; 2 = DXGI capture + MF encode + GPU pipeline; 3 = Windows.Graphics.Capture record/snapshot; 4 = MF decode spike + WASAPI audio; 5 = virtual webcam spike) 

```
PROMPT A7 — MEDIA PATH, REMOTE PC, CAPTURE, GATED MEDIA SPIKES (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track A (Manoj). This prompt covers: Remote PC (the phone controls this PC: capture -> encode ->
stream over the tunnel; input from phone -> SendInput), its GPU upgrade, Windows.Graphics.Capture
record/snapshot, the gated Media Foundation decode path (P3-05/ADR-007) and the virtual webcam spike
(P3-06). Gated items must be spiked and cut cleanly if not green; they never destabilise P1/P2.
```

- <mark>`READ FIRST - Plan §4.4 (1–4, 17–19), §5.5 ADR-006/007, §6 rows 23–26, §7 W-P2-06, W-P2-10, W-P3-05, W-P3-06, W-P3-11, W-P3-16, §10.3/10.4 cut rules, §9 D12 (RemotePcRequest/State), D13 (surfaces/input), §9.7 X1. - crates/conduit-ffi/src/remote_pc.rs, surfaces.rs, media.rs; crates/conduit-protocol/src/{remote_pc, surfaces,media}.rs (or equivalent) — the existing capture/input protocol. Search macOS/Linux hosts for Remote PC and surface presentation to see what the core already does vs what the host supplies. - windows/lib/bridge/conduit_api.dart + models.dart (D12, D13). - windows/docs/decisions placeholder DECISIONS.md; windows/rust/Cargo.toml (adding `windows` crate features for WinRT Media/Graphics.Capture is allowed; keep features minimal and document).`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
Ship working Remote PC baseline + GPU pipeline, capture/record/snapshot, and complete the gated media
spikes with recorded results and honest capability flags — everything behind the contract and testable.
```

###### <mark>`STEPS`</mark> 

<mark>`1. REMOTE PC BASELINE (W-P2-10): implement startRemotePc(RemotePcRequest)/stopRemotePc + state stream. Flow: explicit consent per session (requireConsent true -> RemotePcState.phase awaitingConsent until the UI confirms; never auto-start); monitor picker (monitorCount/selectedMonitor); capture the selected monitor (GDI BitBlt or DXGI Duplication baseline), downscale/convert, encode H.264 (Media Foundation software encoder baseline), feed the core remote_pc stream (use existing FFI/transport; do not invent a new protocol); input events from the phone (touch/mouse/keyboard/text) -> SendInput (absolute + relative mouse, scancode keys, Unicode text); UIPI limit: input cannot reach elevated windows or secure desktop — document honestly. Visible indicator: RemotePcState.capturingInput + host-side tray/overlay indicator (reuse A4 overlay or tray state) stating "Remote PC active"; one-click stop from tray/workspace. No capture outside an active consented session. Pure tests for input-event mapping; live test on LAN/USB. 2. REMOTE PC GPU PIPELINE (W-P3-16): DXGI Desktop Duplication capture (handle access-lost/device-removed by reinit or fallback), Media Foundation hardware H.264 encoder MFT (IMFDXGIDeviceManager + D3D11 device), adaptive bitrate driven by core RTT/feedback if available; monitor picker; optional WASAPI loopback audio OFF by default (consent line covers audio; indicator says when audio on). Measure latency/CPU vs baseline on this machine and record in PLATFORM.md/PERF.md. Fallback to baseline on any adapter/driver failure (DXGI_ERROR_DEVICE_REMOVED etc.) — never crash. Feature flag: baseline default until measurements show improvement; `remotePcPipeline: baseline | gpu` internal option documented. 3. WINDOWS.GRAPHICS.CAPTURE (W-P3-11): record a window/monitor to MP4 (Media Foundation Sink Writer, H.264, optional WASAPI loopback audio off by default; 30 s 1080p test playable and timed), pause/stop, tray indicator while recording; snapshot monitor/window/region -> PNG -> confirmation -> send to phone as image (through the existing hello/share or D8 upload to /sdcard/Pictures or incoming folder; use the right existing contract path, propose X1 only if a new member is needed). GraphicsCapturePicker requires an HWND: use the Flutter main window HWND (obtain from runner via a small exported getter or FindWindow for our process window; document). Never capture secure/protected content (respect the API's result). Cancel/stop always finalises or deletes the partial file. New contract members (if any) via X1. 4. MEDIA FOUNDATION DECODE SPIKE (W-P3-05, gated): prove hardware (D3D11VA) + software H.264 decoder MFT on a synthetic elementary stream; render via D3D11 into a child HWND or a shared texture presented in Flutter (prove the texture path: e.g. engine texture registration via runner or child-window overlay); measure latency/CPU vs scrcpy on this machine and record; test DXGI_ERROR_DEVICE_REMOVED recovery; deliver a written spike result in windows/docs/DECISIONS.md + PLATFORM.md and a capability flag (nativeMirrorAvailable). If the spike is not green in the time box, record why and keep scrcpy default; do NOT wire a half-working engine into MirrorRequest.engine. 5. PHONE SOUND + AUDIO (WASAPI): implement phone audio playback via WASAPI (only when the core/surface stream provides audio; otherwise no-op/notSupported and document). Tie mute/volume to device levels. Remote PC loopback audio as in step 2. All audio resources released on stop.`</mark> 

<mark>`6. SURFACES PRESENTATION (W-P2-06): map core surface frames + input (D13) to whatever the host must do on Windows (texture registration or child HWND presentation; coordinate mapping; keyboard/text/edit RPCs already in core). If the Mac/Linux Core surfaces are presented purely in-UI, implement only the host pieces (texture/HWND) and let Yashas's Flutter views consume frames; document the split. Input is only accepted while a user-visible surface session is active; never inject without an active session. 7. VIRTUAL WEBCAM SPIKE (W-P3-06, stretch): 2-day spike to determine whether a Media Foundation virtual camera can be registered by our packaging (identity/MSIX requirement, Win11 only). Record result; if not`</mark> 

Page **28** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`green, leave capability false and stop. Do not implement a half-working webcam.`</mark> 

<mark>`8. WIRE BRIDGE + CAPABILITIES: D12 Remote PC members, any X1 additions for capture/record; capability flags (mediaFoundationAvailable, nativeMirrorAvailable, virtualCameraSupported) honest. Feature-flag native mirror engine until proven.`</mark> 

<mark>`9. TESTS + DOCS: pure tests for input mapping, monitor selection, encoder settings validation, capture state machine (start/stop/cancel finalises or deletes), audio flag defaults. PLATFORM.md: media pipeline architecture, Remote PC security indicator/consent, UIPI limits, capture privacy, measured numbers. WINDOWS-LIVE-CHECK rows: Remote PC consent -> capture -> input -> stop; audio off by default; record 30 s clip playable; snapshot -> send to phone; native engine only if green.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] Remote PC requires explicit consent, shows an unmistakable active indicator, stops cleanly, captures and injects input only while active; elevated-window limit documented.`</mark> 

- <mark>`[ ] GPU pipeline measured and falls back to baseline on failure (or recorded as not yet default with`</mark> 

- <mark>`numbers).`</mark> 

- <mark>`[ ] 30 s 1080p recording plays; cancel deletes partial; snapshot flow works with valid HWND; no secure content captured; no capture outside a session.`</mark> 

- <mark>`[ ] MF decode spike has a written go/no-go with numbers and capability flag; scrcpy remains default.`</mark> 

- <mark>`[ ] Virtual webcam spike has a written go/no-go; capability flag matches.`</mark> 

- <mark>`[ ] No content in logs; files only in the chosen user-visible folders; no orphan capture/audio resources.`</mark> 

- <mark>`[ ] cargo test --manifest-path windows/rust/Cargo.toml passes; host cross-check compiles; flutter`</mark> 

- <mark>`analyze/test pass; boundary test passes; root cargo test --workspace unaffected.`</mark> 

###### <mark>`VERIFY`</mark> 

- <mark>`cargo test --manifest-path windows/rust/Cargo.toml`</mark> 

- <mark>`cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc`</mark> 

- <mark>`cd windows; flutter_rust_bridge_codegen generate (if api changed) ; flutter analyze ; flutter test`</mark> 

- <mark>`cargo test --workspace   (if shared crates touched)`</mark> 

- <mark>`Live/manual measurements recorded in PLATFORM.md / PERF.md; spike results in DECISIONS.md.`</mark> 

```
STOP AND ASK IF
```

- <mark>`Core has no Remote PC stream/consent surface yet (list exact missing FFI/RPCs — do not invent protocol in Windows).`</mark> 

- <mark>`Rendering surfaces or capture pickers require a runner C++ change beyond a small HWND getter (propose the boundary; keep it minimal and documented).`</mark> 

- <mark>`A gated spike needs more than the stated time box or touches installers/signing (stop, record result).`</mark> 

- <mark>`Audio loopback or virtual camera requires certification/packaging decisions (record and leave capability false).`</mark> 

```
REPORT: S2 + notes + PLATFORM.md + DECISIONS.md + PERF/live-check rows. Suggested next: A9 (Windows-exclusive
platform features) or A8 (packaging/CLI) as the milestone dictates.
```

Page **29** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`A8` — Packaging, CI, release,** **`conduit-cli` , diagnostics, performance** 

**Owner:** Manoj · **Milestone:** M5–M6 · **Features:** W-P3-08, W-P2-13 (host half), W-P3-19, release artifacts, performance (M6) · **Sessions:** 3–4 (split: 1 = conduit-cli; 2 = installer/zip/release workflow/signing docs; 3 = diagnostics/diag text + perf measurements; 4 = MSIX/winget spike if gated time allows) 

```
PROMPT A8 — PACKAGING, CI, RELEASE, CONDUIT-CLI, DIAGNOSTICS, PERFORMANCE (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track A (Manoj). The app must be reproducible to build, install per-user without admin, ship as a
portable zip, expose a scriptable CLI (plan ADR-010), produce sanitized diagnostics and measured
performance. The inherited repo already has windows/scripts/build-windows.ps1,
fetch-scrcpy-windows.ps1, windows/windows/installer/conduit.iss, a portable zip path and CI/release jobs.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §4.4 (invariants 1–4, 13, 15, 21), §5.5 ADR-008/009/010, §7 W-P2-13, W-P3-08, W-P3-19, §10.3, §11.1–11.2, §11.5, §12 R-09/R-18/R-19, §13.`</mark> 

- <mark>`windows/README.md, windows/scripts/build-windows.ps1, fetch-scrcpy-windows.ps1, windows/windows/installer/ conduit.iss, windows/pubspec.yaml (version/build number), .github/workflows/{ci,release}.yml. - windows/lib/bridge/conduit_api.dart + models.dart (DiagnosticCheck, DiagnosticsReport, JsonValue, AppInfo, HostCapabilities). - linux/crates for any existing diagnostics text style (rg "doctor|diagnostics" linux/ docs/). - windows/rust/Cargo.toml and host modules (A1–A7 outputs) for what can be checked.`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
A tested `conduit-cli` binary; installer, zip and release workflow that build and stamp version consistently
with signing documented; `runDiagnostics`/`diagnosticsText` producing sanitized text; performance baselines
recorded; optional MSIX/winget spike result. Every shared-crate and Windows invariant holds.
```

###### <mark>`STEPS`</mark> 

<mark>`1. CONDUIT-CLI (W-P3-08): add a binary target (e.g. crate `conduit-cli` in windows/rust/ or a bin in the workspace) over conduit_host + conduit-ffi; no Flutter dependency. Commands: status, devices, connect, disconnect, pair (code flow; prints QR payload/sas only to the terminal, never logs), send <paths>, ls <remotePath>, get <remotePath> <localPath>, rm <remotePath>, clip get|set (content only when the user explicitly asks; never logs), mirror [--record], doctor, diagnostics; --json for read commands; --help per command; documented exit codes (0 ok, 1 generic, 2 usage, 3 no phone/not paired, 4 adb missing, 5 permission, 6 timeout). Same paired-phone-only adb rules (use host adb module), same privacy rules, no console popups for children (CREATE_NO_WINDOW), no telemetry. Argument parsing with an already-present crate or std (prefer std/minimal; justify any new dependency). Integration tests for parsing, exit codes, --json shape, and a mock companion test if feasible (see plan §11.3 mock companion note). README section documents every command. 2. DIAGNOSTICS (W-P2-13 host half): implement runDiagnostics() and diagnosticsText() in conduit_host using AppInfo/HostCapabilities/DiagnosticCheck: adb path (basename or redacted) + version, scrcpy presence + hash ok + version, companion version when reachable, tunnel status (route/phase only), permissions (on-phone grants reported as unknown unless queried), adapters (names/types; NO IPs), Windows version + capability flags, keyring availability, cloud files/hello availability. "Copy diagnostics" text is sanitized: no serials, no IPs, no SSIDs, no usernames (replace user profile path segments with %USERPROFILE%), no content. A unit test runs diagnosticsText against a populated report and asserts the absence of injected sentinel secrets/paths. problems stream pass-through from core.`</mark> 

<mark>`3. BUILD SCRIPT + VERSION STAMPING: ensure build-windows.ps1 accepts -Version/-Build (or derives from pubspec), stamps exe file version, installer (AppVersion), zip name; builds Rust via cargokit; bundles scrcpy + licenses; -Zip and -Installer switches; fails closed on missing scrcpy hash. scripts/run-windows.ps1 (build + run, -Fake to launch CONDUIT_FAKE=demo, -Release option) and scripts/test-windows.ps1 (runs the gates in plan §11.1 and prints a summary). Keep PowerShell strict mode, argument arrays.`</mark> 

<mark>`4. INSTALLER (conduit.iss): per-user install under %LOCALAPPDATA%\Programs\Conduit, no admin prompt; Start Menu shortcut with explicit AppUserModelID (must match runner/SMTC/toasts constant); optional desktop shortcut and "start with Windows" task matching the HKCU Run value name; uninstaller with optional "Remove settings and paired phones" (credentials removed via creds module/cleanup on uninstall if selected; at minimum document the exact keys/paths touched and remove startup registration + shell integration entries registered by A9); close running app gracefully; license/third-party notices included; SHA-256 listing generated. Test the uninstall cleanliness live (M6/I2) and record results. 5. RELEASE WORKFLOW: extend .github/workflows/release.yml (existing jobs untouched): Windows job on windows-latest triggered by tag/manual dispatch: install Rust/Flutter pinned, run build-windows.ps1 -Version <tag> -Installer -Zip, optional signing step only when secrets exist (signtool SHA-256 timestamped; Azure Trusted Signing or cert documented in README with secret NAMES only), generate SHA256SUMS.txt, attach to the GitHub release, prepend Windows notes section. If unsigned, mark the release notes clearly. Never leave a partial draft release. Update ci.yml windows jobs to run the full gates (§11.1) and upload the zip artifact for PRs with short retention.`</mark> 

<mark>`6. MSIX + WINGET (W-P3-19, gated): spike whether a sparse/unpackaged MSIX is viable alongside zip/Inno (start menu identity needed? does it give Share target/AUMID cleanly?). Write a go/no-go in DECISIONS.md; if go and time allows, add packaging script + manifest validation only (no release job change until verified). Record what MSIX enables (P3-02 Share target) and that it requires P3-19.`</mark> 

<mark>`7. PERFORMANCE (M6): measure and record in windows/docs/PERF.md (methodology per docs/perf/): cold start to`</mark> 

Page **30** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`interactive workspace; idle working set/private bytes with 0 and 1 phone; idle CPU; mirror start latency and steady CPU (scrcpy; native if A7 gate passed); installer + installed + zip sizes; RAM of CLI idle. Define budgets from the M3 baseline; flag >15% regressions. No tuning that risks correctness without approval; record findings.`</mark> 

<mark>`8. PLATFORM.md + README: update build/CLI/diagnostics/release/signing documentation (secret names only, never values). PORTING-STATUS rows.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] conduit-cli builds and `doctor` works on a clean machine; `status --json` is valid JSON; tests cover parsing/exit codes; README lists every command.`</mark> 

- <mark>`[ ] diagnosticsText contains no serials/IPs/SSIDs/usernames/content (sentinel test proves it).`</mark> 

- <mark>`[ ] build-windows.ps1 -Zip and -Installer produce consistently versioned artifacts; sha256 file generated.`</mark> 

- <mark>`[ ] release.yml Windows job builds/attaches artifacts and marks unsigned builds; existing release jobs unchanged; workflows YAML valid; actions pinned.`</mark> 

- <mark>`[ ] Installer per-user, AUMID consistent, uninstall cleanup paths documented; licenses present.`</mark> 

- <mark>`[ ] ci.yml windows jobs green-equivalent locally where possible; full gates documented.`</mark> 

- <mark>`[ ] PERF.md has real numbers; MSIX/winget spike result recorded (go/no-go or "not attempted").`</mark> 

- <mark>`[ ] cargo test --manifest-path windows/rust/Cargo.toml passes; host cross-check compiles; flutter analyze/test pass; root cargo test --workspace unchanged.`</mark> 

###### <mark>`VERIFY`</mark> 

- <mark>`cargo test --manifest-path windows/rust/Cargo.toml`</mark> 

- <mark>`cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc`</mark> 

- <mark>`cargo build --release --manifest-path windows/rust/Cargo.toml (or per crate target conduit-cli) ; windows\rust\target\release\conduit-cli.exe doctor ; ... status --json ; ... --help`</mark> 

- <mark>`cd windows; powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Zip`</mark> 

- <mark>`cd windows; powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Installer  (if Inno Setup installed; else "not run — ISCC missing")`</mark> 

- <mark>`cd windows; flutter analyze ; flutter test`</mark> 

- <mark>`cargo test --workspace`</mark> 

- <mark>`Validate YAML of changed workflows; inspect zip/installer contents list (no secrets, licenses present).`</mark> 

###### <mark>`STOP AND ASK IF`</mark> 

- <mark>`Inno Setup or signing secrets are absent on this machine (record "not run" for the artifact; never fake).`</mark> 

- <mark>`A release-workflow change would alter existing non-Windows jobs or needs repo secrets.`</mark> 

- <mark>`A new CLI dependency seems necessary (justify or use std).`</mark> 

- <mark>`MSIX/Share identity requires a packaging decision that affects P3-02 scope (record go/no-go only).`</mark> 

```
REPORT: S2 + notes + PLATFORM.md/PERF.md/README updates. Suggested next: A9 (Windows-exclusive platform
features) if not done, then I2 (release candidate gate).
```

Page **31** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`A9` — Windows-exclusive platform features** 

**Owner:** Manoj · **Milestone:** M5 (+ gated in M7) · **Features:** W-P3-01, W-P3-02, W-P3-03, W-P3-04, W-P3-07, W-P310, W-P3-18 · **Sessions:** 4–5 (split: 1 = Hello vault + jump lists/taskbar overlay/thumbnail toolbar; 2 = Send to phone + shell integration status; 3 = Cloud Files spike; 4 = XInput/gamepad + BLE proximity lock spike; 5 = Share target only if MSIX is viable) 

```
PROMPT A9 — WINDOWS-EXCLUSIVE PLATFORM FEATURES (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track A (Manoj). These are the Windows-only differentiators from plan §7.5. If a member is not
reserved in the contract (D15), add it add-only through X1 first (plan §9.7). Gated/Stretch items are time-
boxed spikes: record go/no-go in DECISIONS.md and never let them destabilise parity. The UI parts are
Yashas's (B4/B5/B6/B8).
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §4.4 (all privacy/network rules), §5.5 ADR-005, §6 rows 30–32, §7.5 W-P3-01/02/03/04/07/10/18, §9 D15 + model addenda (VaultStatus, ProximityLockState, ShellIntegrationStatus, ShellIntegrationKind, IncomingShellFiles, CloudFilesStatus, GenericToastKind), §12 R-04/R-17, §13.1.`</mark> 

- <mark>`windows/lib/bridge/conduit_api.dart + models.dart (D15 members, currently notSupported). - windows/docs/BRIDGE-CONTRACT.md changelog; windows/rust/host/src/** (A1 creds/prefs/adb, A4 shell event loop/overlay, A2 BLE, A5 transfer/upload paths); windows/rust/src/api/**. - windows/scripts/phone-serial.ps1 and windows/docs/PLATFORM.md.`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
Implement the Ship platform items (Hello vault, jump lists/taskbar overlay/thumbnail toolbar, Send to phone,
shell integration status) and complete the Gated/Stretch spikes (Cloud Files, XInput, BLE proximity lock,
Share target behind MSIX) with honest capabilities and tests — each wired through the bridge.
```

###### <mark>`STEPS`</mark> 

<mark>`1. SEND TO PHONE (W-P3-01, Ship): per-user Send-To shortcut(s) under %APPDATA%\Microsoft\Windows\SendTo ("Send to Conduit.lnk" invoking the installed exe or conduit-cli with a --send-to argument list / via the single instance channel) that forwards selected file paths to the running instance (or starts it); single-instance handler (A4) parses --send-to paths safely (argument array; no shell), validates they exist and are files/dirs, and emits IncomingShellFiles on the stream; respondToIncomingShellFiles(id, accept) queues uploads to the active phone's configured incoming folder (default /sdcard/Download/Conduit) via the existing transfer engine (D8), with progress visible in transfers; no upload without a connected paired phone (honest failure). Dragging files onto the app window arrives the same way if Flutter supports drop; otherwise document. A first-cut COM IExplorerCommand context-menu handler is optional and isolated: if attempted, keep it in a separate minimal DLL that fails safe and registers/unregisters per-user; if time-boxed out, record that Send-To + drag/drop is the 1.0 verb. Add setShellIntegrationEnabled (sendToPhone) toggling the shortcut (removed on uninstall). Unit tests for argument parsing, path validation, queueing. Pure helper for building .lnk via IShellLinkW (COM) on the event-loop STA thread. 2. JUMP LISTS / TASKBAR OVERLAY / THUMBNAIL TOOLBAR (W-P3-10, Ship): set an explicit AppUserModelID in runner + installer shortcut + host (single constant); ICustomDestinationList jump list with tasks (Open Conduit, Mirror phone, Send file…, Settings) whose invocation (even when app not running) launches the exe with a jump-list argument that the single-instance handler turns into JumpListEvent; Recent category only if it contains no phone content (default: no Recent). Taskbar overlay icon (ITaskbarList3::SetOverlayIcon) driven by ShellConfig.overlayIconState (none/connected/searching/problem) + tooltip; clear on exit. Thumbnail toolbar buttons (ITaskbarList3::ThumbBarAddButtons) for Mirror/Stop mirror with events. All on the STA/event-loop thread; clean unregister on dispose; tests for state -> icon decision. Ensure AUMID matches A4 generic-toasts and A8 installer. 3. HELLO VAULT (W-P3-04, Ship): vaultStatus, verifyHello(reason) using Windows.Security.Credentials.UI. UserConsentVerifier (WinRT; if interop from conduit_host is unreliable, small runner C++ helper over a narrow C ABI as in A4; document). setVaultLockEnabled(true) requires a successful verification; when enabled, sensitive bridge operations (forgetPhone, renamePhone?, toggling wireless mode, revealing paired phone details, diagnostics copy if configured) first require a successful verifyHello (or an unlocked window with timeout) implemented in the bridge/host; cancelling returns cancelled and leaves data intact. Secret material in a DPAPI CurrentUser-encrypted vault record (CryptProtectData with UI_FORBIDDEN where appropriate; zeroize buffers). Capability windowsHelloAvailable honest (no PIN/biometric configured -> unavailable). Unit tests for vault protection round-trip (cfg(windows) with synthetic data, cleaned up) and pure policy decisions. Never weaken existing Credential Manager storage. 4. BLE PROXIMITY LOCK (W-P3-18, Stretch): after BLE parity (A2) is live-verified, add an off-by-default setting backend: proximityLockState/setProximityLockEnabled; watch the paired phone's BLE tag RSSI; if out of range beyond a grace period (default e.g. 60 s, configurable) call LockWorkStation() on the event-loop thread; never lock during explicit disconnect, sleep transitions, or when paused. 1-day spike first: measure false-lock risk; if not acceptable, leave available=false and record. Unit-test the policy state machine with synthetic RSSI timelines. No location data stored.`</mark> 

<mark>`5. CLOUD FILES (W-P3-03, Gated): 3-day time-boxed spike on Windows 11 with cfapi (CfRegisterSyncRoot, CfConnectSyncRoot, callbacks: FETCH_PLACEHOLDERS, FETCH_DATA, VALIDATE_DATA, CANCEL_FETCH_DATA, QUERY_FILE_INFO, CLOSE_COMPLETION for dehydration, DELETE/RENAME, etc.) mapping to the core VFS interface: enumeration -> placeholders, open -> hydrate, save -> upload, delete/rename obeying the`</mark> 

Page **32** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`/sdcard jail; per-phone sync root "Conduit - <label>"; "Free up space" dehydration; offline state clear; unpair removes sync root + cache. Determine earliest: does CfRegisterSyncRoot work unpackaged on Windows 11? Record go/no-go with evidence in DECISIONS.md. If go, implement cloudFilesStatus/ setCloudFilesMountEnabled + capability cloudFilesAvailable; if no-go or time-box hit, leave capability false and record why (Yashas's Files UI shows honest status). This is user-mode only — no drivers.`</mark> 

<mark>`6. XINPUT CONTROLLER (W-P3-07, Gated): only if the bundled scrcpy supports gamepad/UHID forwarding on the target Android; otherwise map an XInput controller (XInputGetState) to the existing Game Mode key map while a Game Mode/app/surface session is active (capture in Game Mode window; release ALL keys on disconnect/stop/device removal). Per-app profiles are stored by UI/settings; host exposes controller state/events and a capability. Test the mapping logic pure. Record go/no-go and limits.`</mark> 

<mark>`7. SHARE TARGET (W-P3-02, Gated on MSIX P3-19): only if A8's MSIX spike is go and a package is being built; implement the ShareTarget extension (DataTransferManager/Share contract) delivering text/URI/files to IncomingShellFiles/incoming share stream after user confirmation; otherwise record "cut — requires MSIX" and leave shellIntegrationStatus(shareTarget).available false. Never claim available.`</mark> 

<mark>`8. WIRE THE BRIDGE: implement D15 members for all shipped items; add only X1-approved members for anything new; capability flags honest; update BRIDGE-CONTRACT changelog (Rust done) for each addition. Shell integration status streams/values correct.`</mark> 

<mark>`9. UNINSTALL/LEGACY: every registry/shortcut/sync-root/startup item registered by these features is removed by the uninstaller (A8) and by the feature toggle; document exact locations in PLATFORM.md.`</mark> 

<mark>`10. TESTS + DOCS: pure tests for arg parsing/path validation, shell integration state, vault policy, proximity policy, controller mapping, cloud files callback mapping (where pure); cfg(windows) round-trips where safe. PLATFORM.md sections per feature; WINDOWS-LIVE-CHECK platform rows (send-to with spaces/ Unicode, jump list cold start, overlay icon, Hello verify/cancel, proximity lock on a test device, cloud files spike evidence, controller no stuck keys). DECISIONS.md go/no-go entries.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] Send to phone uploads N selected files to the active phone with progress/cancel; disabled setting hides verb; no upload when no phone; uninstall removes shortcut.`</mark> 

- <mark>`[ ] Jump list tasks work cold and warm; overlay icon reflects state and clears on exit; AUMID consistent; thumbnail buttons work or are documented as cut.`</mark> 

- <mark>`[ ] Hello vault: enabling requires verification; cancel leaves data; DPAPI round-trip test passes; capability honest.`</mark> 

- <mark>`[ ] Proximity lock / Cloud Files / XInput / Share target each have a recorded go/no-go; implemented ones are tested and honest; cut ones have capability false and no half-working UI path.`</mark> 

- <mark>`[ ] All D15 members respond truthfully (implemented or notSupported + capability false); X1 changelog updated for any addition.`</mark> 

- <mark>`[ ] cargo test --manifest-path windows/rust/Cargo.toml passes; host cross-check compiles; flutter analyze/test pass; boundary test passes; root cargo test --workspace unchanged.`</mark> 

- <mark>`[ ] PLATFORM.md, DECISIONS.md, WINDOWS-LIVE-CHECK rows updated.`</mark> 

###### <mark>`VERIFY`</mark> 

- <mark>`cargo test --manifest-path windows/rust/Cargo.toml`</mark> 

- <mark>`cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc`</mark> 

- <mark>`cd windows; flutter_rust_bridge_codegen generate (if api changed) ; flutter analyze ; flutter test`</mark> 

- <mark>`cargo test --workspace   (if shared crates touched)`</mark> 

- <mark>`Manual live checks recorded (Send-To from Explorer, jump list, taskbar overlay, Hello prompt, etc.).`</mark> 

###### <mark>`STOP AND ASK IF`</mark> 

- <mark>`An X1 addition needs a new model shape not described in the plan (propose names and wait or record in X1).`</mark> 

- <mark>`Cloud Files fails unpackaged and MSIX is not yet viable (record no-go; do not chase drivers).`</mark> 

- <mark>`Hello/SMTC WinRT interop needs a runner C++ helper (state the ABI; keep it minimal and documented). - scrcpy lacks gamepad/UHID support and XInput would need a protocol addition (record no-go for gated item). - Any feature would require elevation, a driver, or a network call beyond the phone (out of scope by plan).`</mark> 

```
REPORT: S2 + notes + PLATFORM.md + DECISIONS.md + live-check rows. Suggested next: I2 (release candidate
gate) once Yashas reports B9 complete.
```

Page **33** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

### **5. Track B — Yashas's prompts (** **`B0` –** **`B9` )** 

Yashas owns the Flutter app, design system, UX, fakes and tests. Every `B` prompt runs against <mark>`FakeConduitApi` ;</mark> no Rust, no phone, no Windows-specific host needed. <mark>`flutter analyze`</mark> and <mark>`flutter test`</mark> are the inner loop. The prompts below are complete; paste S1 + the prompt block. Dependencies between `B` prompts are in §7. 

#### **`B0` — Bridge contract files,** **`FakeConduitApi` , scenarios, boundary test** 

**Owner:** Yashas · **Milestone:** M1 · **Features:** W-P0-02 · **Sessions:** 2–3 (split: 1 = <mark>`models.dart`</mark> ; 2 = <mark>`conduit_api.dart`</mark> + factory; 3 = <mark>`FakeConduitApi`</mark> + scenarios + boundary test + docs) 

```
PROMPT B0 — BRIDGE CONTRACT FILES, FakeConduitApi, SCENARIOS, BOUNDARY TEST (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track B (Yashas). Before any UI work, the shared Dart contract between the Flutter app and the Rust
platform must exist and be frozen at v1 (plan §9). Manoj is doing A0 (audit/toolchain) in parallel and will
review your contract files from the Rust side. The inherited windows/lib/** files still import generated
FRB code directly; they will be migrated in B1–B9. This prompt creates the contract, the fake implementation
with scripted scenarios, the factory, and the boundary test that keeps UI code away from generated code.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §9 in full (§9.1–9.9), §5.3–5.4, §7.1 (status values), §8.1 (ownership), §10.2 (M1), §11.1, §11.3. - windows/docs/WINDOWS-PORT-PLAN.md if present, otherwise %USERPROFILE%\Downloads\Conduit-Windows-Port-Master-Plan.md (the §9 content is the same; if B0 runs before A0 copied docs, the Downloads copy is the source).`</mark> 

- <mark>`windows/lib/** file list and the existing bridge/rust/frb imports (rg "src/rust|rust_lib_conduit_windows| dart:ffi" windows/lib) — you need the list for the allowlist.`</mark> 

- <mark>`windows/pubspec.yaml (SDK constraints, dependencies, assets), windows/analysis_options.yaml.`</mark> 

- <mark>`windows/docs/mac-design-spec.md only for context on terminology (not needed for the contract).`</mark> 

- <mark>`windows/CLAUDE.md if present.`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
Create windows/lib/bridge/models.dart, conduit_api.dart, fake_conduit_api.dart, fake_scenarios.dart,
conduit_api_factory.dart, windows/docs/BRIDGE-CONTRACT.md and windows/test/bridge/boundary_test.dart +
boundary_allowlist.txt, so that the app can run entirely on the fake (CONDUIT_FAKE=<scenario>) with
flutter analyze clean and flutter test passing.
```

###### <mark>`STEPS`</mark> 

<mark>`1. NOTES: create/refresh windows/.agents/notes/yashas-notes.md from S3. Record env (Flutter/Dart versions). 2. models.dart: implement every type in plan §9.5 and the addenda in §9.6 (D15 included) as plain immutable Dart classes (const constructors where possible, final fields, == / hashCode over fields, copyWith where useful) and enums with lowerCamelCase values. Rules:`</mark> 

- <mark>`No imports other than dart:async, dart:typed_data, dart:collection if needed. NO Flutter imports, no codegen (no freezed/json_serializable/build_runner). - Async/stream models carry int sequence as specified. FailureCode enum contains every value in §9.3. - ConduitFailure implements Exception with code, message, detail?; toString() prints code only plus safe message — never dump payloads. Add const constructors for common failures. - Enum values EXACTLY as listed in §9.5/§9.6 (e.g. TransportMode {auto, usbOnly, wifiOnly}; ConnectionRoute; AlertKind; PlayerAction; TransferDirection/TransferState; MirrorPhase; OverlayActionSpec kinds; etc.). Where §9.5 says "enum: a, b, c", those are the normative names.`</mark> 

- <mark>`Mapping helpers (pure Dart functions) may live in a separate bridge/mapping.dart if you prefer but keep models.dart self-contained for the contract.`</mark> 

<mark>`3. conduit_api.dart: declare `const int conduitApiVersion = 1;` and `abstract interface class ConduitApi` with every member in §9.4 (lifecycle) and §9.6 D1–D15, exact names and parameter/return types as specified. Include the D11 recording semantics comment (MirrorRequest.record starts recording; stopRecording(sessionId) finalises and returns path or null) and the adbBridgeInfo/setAdbBridgeEnabled members. Imports: dart:async, dart:typed_data, models.dart only. No Flutter imports. Use a doc comment per domain referencing Dn; do not restate the whole plan.`</mark> 

<mark>`4. fake_conduit_api.dart: `class FakeConduitApi implements ConduitApi` with real behaviour for every member backed by in-memory state and a controllable clock: `FakeConduitApi({String scenario = 'demo', DateTime? now})`, `void advance(Duration d)` (fires timers/due stream events deterministically in tests),`</mark> 

- <mark>``void failNext(String method, FailureCode code, {String? message})` for failure injection, and a getter recording overlay presentations/requests for assertions. Streams are broadcast controllers; every live domain implements snapshot-then-stream ordering (snapshot reflects current state; subscribe returns`</mark> 

- <mark>`current snapshot first via stream or the documented pattern you write down). Coalesce like the real bridge would (telemetry/progress <=10 Hz). No fake may throw UnimplementedError for a P1/P2 member in the demo, connectedUsb, disconnected, errorScan scenarios; D15 members return notSupported unless the scenario states otherwise. No print of content.`</mark> 

<mark>`5. fake_scenarios.dart: implement at least every scenario in plan §9.8 with coherent HostCapabilities, coherent SessionSnapshot/route/phase, phone roster and per-domain state. Each scenario is a data`</mark> 

Page **34** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`definition applied by FakeConduitApi. The `demo` scenario shows a friendly, populated app (connected USB phone, a few alerts, sample files tree, sample apps, telemetry, now playing) — all synthetic, no real personal data ever. `windows10Fallbacks` sets Win11-only capabilities false. `errorScan` lets the UI trigger each FailureCode on a representative action.`</mark> 

<mark>`6. conduit_api_factory.dart: `ConduitApi createConduitApi({String? fakeScenario})` — returns FakeConduitApi when `const String.fromEnvironment('CONDUIT_FAKE')` is non-empty (value = scenario name; empty default 'demo' when defined as 1/true?) or fakeScenario != null; otherwise imports RustConduitApi lazily/ directly (Manoj creates rust_conduit_api.dart in A3; if the file does not exist yet, create a minimal placeholder factory comment? NO — do not create files you do not own). Handle this precisely: the factory file is owned by you with Manoj's review; until A3 lands, use a conditional approach: if windows/lib/bridge/rust_conduit_api.dart does not exist, create the factory with a TODO comment and a clear UnsupportedError when CONDUIT_FAKE is empty, and note in yashas-notes.md that Manoj must plug in RustConduitApi.create() in A3. The critical rule: when CONDUIT_FAKE is set, the factory must NOT import or load the generated Rust bindings (use deferred import or a compile-time branch structured so fake runs never touch rust_bridge.dart). Document how you achieved this.`</mark> 

<mark>`7. BOUNDARY TEST: windows/test/bridge/boundary_test.dart: walk windows/lib/**/*.dart, read each file, find imports of lib/src/rust/**, package:rust_lib_conduit_windows/**, or dart:ffi. Allowed always: bridge/rust_bridge.dart, bridge/rust_conduit_api.dart, anything under lib/src/rust/. Files inherited from origin/windows that still import generated code go in windows/test/bridge/boundary_allowlist.txt (one relative path per line, sorted, with a header comment limiting it to inherited files pending migration). The test fails if (a) a violation is not in the allowlist, (b) an allowlist entry no longer violates (stale — must shrink), or (c) an allowlist entry is under lib/ui/**, lib/design/** or lib/bridge/fake_*.dart. Generate the initial allowlist from the actual current violations; do not guess. Print offending paths in the failure message.`</mark> 

<mark>`8. BRIDGE-CONTRACT.md: write windows/docs/BRIDGE-CONTRACT.md mirroring plan §9 (purpose, files, conventions, lifecycle, model table, D1–D15 signatures, versioning, changelog table with row "2026-12-28 | v1.0 | Initial contract frozen from Master Plan §9 | Manoj + Yashas | M1 | skeleton | skeleton"). This file is shared add-only; you author it now, Manoj updates the Rust column/rows as he implements. 9. PRIVACY/FIXTURE REVIEW (your files): scan windows/test/**, windows/integration_test/**, windows/assets/** for real device serials, phone numbers, message text, SSIDs or tokens (do NOT paste matches anywhere); replace with synthetic data. Record what you fixed in yashas-notes.md. Coordinate results from A0's scan (check manoj-notes.md if it exists).`</mark> 

<mark>`10. LANGS/ANALYSIS: add windows/test/bridge/ so `cd windows; flutter analyze` and `cd windows; flutter test` pass. Existing UI files that fail analyze only because they import generated code not yet regenerated: record them for A3; do not edit them in B0. If `flutter test` currently fails due to inherited tests importing old code, note the counts in your notes; you are not required to fix inherited UI tests in B0 unless they are in test/bridge or pure-unit tests you own — report the baseline honestly.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] models.dart + conduit_api.dart compile with `flutter analyze` clean and contain every §9.5/§9.6 type/enum/member with exact names; no Flutter imports; conduitApiVersion == 1.`</mark> 

- <mark>`[ ] FakeConduitApi implements every ConduitApi member (no noSuchMethod tricks); demo, disconnected, connectedUsb, errorScan scenarios run end to end in tests; every §9.8 scenario exists and is constructible; HostCapabilities consistent per scenario.`</mark> 

- <mark>`[ ] Factory selects fake when CONDUIT_FAKE is set without touching generated bindings; behavior documented.`</mark> 

- <mark>`[ ] boundary_test.dart passes with the generated allowlist; allowlist rules enforced (new violation fails, stale entry fails, UI/design/fake entries rejected).`</mark> 

- <mark>`[ ] BRIDGE-CONTRACT.md mirrors §9 with changelog row.`</mark> 

- <mark>`[ ] Inherited fixture privacy review done (yours); any personal data replaced with synthetic data.`</mark> 

- <mark>`[ ] Tests in windows/test/bridge/ cover fake scenarios' core invariants (snapshot/stream consistency, advance() determinism, failure injection, version constant).`</mark> 

###### <mark>`VERIFY`</mark> 

- <mark>`cd windows; flutter pub get`</mark> 

- <mark>`cd windows; flutter analyze - cd windows; flutter test test/bridge`</mark> 

- <mark>`cd windows; flutter test            (report inherited failures honestly if any, with counts) - git status --short ; git diff --stat`</mark> 

###### <mark>`STOP AND ASK IF`</mark> 

- <mark>`Plan §9 has an ambiguity that would change a member's meaning or type (list it; propose wording for X1 before freezing; both developers must agree).`</mark> 

- <mark>`A contract member cannot be implemented by Manoj without a core change (ask Manoj; do not add hacks). - The inherited test suite contains real personal data and you cannot tell what is safe to synthesize. - `flutter analyze` on inherited files fails for reasons unrelated to the contract (record baseline and carry on; do not rewrite UI files in B0).`</mark> `REPORT: S2 + notes. Suggested next: B1 (design system + shell on the fake). Manoj runs A3 in parallel.` 

Page **35** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`B1` — Design system, looks, workspace shell, navigation** 

**Owner:** Yashas · **Milestone:** M2 · **Features:** W-P1-09 (UI shell parts), W-P1-10 (shell + settings frame), design foundation for all later B prompts · **Sessions:** 2–3 

```
PROMPT B1 — DESIGN SYSTEM, LOOKS, WORKSPACE SHELL, NAVIGATION (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track B (Yashas). The inherited windows/lib/ contains a ported design system and shell built against
old code and the Mac design spec. We are now on the frozen Bridge Contract v1 (FakeConduitApi). This prompt
re-bases the design system and the app shell on the contract, delivers both looks (Pixel and Liquid Glass,
user-selected in Settings — same flow as the Mac/Linux "One Conduit" plan) and the workspace navigation,
and makes the app boot on the fake. All later B prompts build screens inside this shell.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §1.2–1.3, §5.1–5.3, §6 rows 15–19 (tray/window/monitors as they appear in UI), §7 W-P1-09/10, §9 (D1, D14 ShellEvent/ShellConfig/HostCapabilities/AppSettings appearance + settings shell, §8.2 fake mode), §11.5 (accessibility), §8.1 ownership, §9.2 factory + boundary rule.`</mark> 

- <mark>`docs/design/2026-12-25-one-conduit-plan.md (the two looks and shared flow), docs/design/* (any other current design docs), windows/docs/mac-design-spec.md, windows/lib/** existing design/theme/shell files (list first; read tokens, palettes, shell, navigation, theme store, main.dart, app/env).`</mark> 

- <mark>`windows/lib/bridge/{conduit_api.dart, models.dart, fake_conduit_api.dart, conduit_api_factory.dart} (yours from B0), windows/test bridge tests.`</mark> 

- <mark>`windows/pubspec.yaml (fonts/assets declared), windows/assets/** (fonts, themes, icons).`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
A flutter-analyze-clean Flutter app that boots through createConduitApi() (fake by default with
CONDUIT_FAKE=1) into a polished Windows workspace shell: Pixel and Liquid Glass looks switchable at runtime,
window chrome, navigation (Home, Alerts, Files, Apps, Mirror, PC Mode, Settings + others as the inherited
navigation has), theme store persisted through AppSettings, responsive/DPI-aware layout, keyboard-first
navigation, and an AppEnv/controller layer that depends only on ConduitApi.
```

###### <mark>`STEPS`</mark> 

<mark>`1. Read the inherited lib structure and produce a short migration map (in yashas-notes.md): which existing files are reused/refactored vs replaced; every old Rust import goes to the allowlist or is removed as its screen is migrated in later prompts.`</mark> 

<mark>`2. Design tokens: keep the inherited measured tokens (mac-design-spec) for both looks. Structure: lib/design/tokens (colors, typography using Plus Jakarta Sans + MaterialSymbolsRounded, spacing, radii, elevation, motion durations), lib/design/theme (PixelTheme, LiquidGlassTheme as ThemeData + custom extension(s) or an AppLook ThemeExtension holding surfaces/glass/vibrancy tokens). At most one visual-effect/backdrop surface per window (plan invariant 19); Liquid Glass translucency must degrade to solid when transparency is disabled or reduce-motion is on. No new font assets unless already present. 3. App shell: custom Flutter window chrome that still honours native minimise/maximise/close, Aero Snap, per-monitor DPI and Narrator names (the native window frame stays real: use a drag region + window buttons over the runner background, not a borderless hack that breaks snap; document the approach in windows/docs/UI.md). Layout: left/top navigation rail or pill matching the One Conduit design (sidebar with Home, Alerts with unread badge, Files, Apps, Mirror/Camera, PC Mode/Remote PC, Settings), a compact Windows density, min window size, 100%–200% scaling, narrow-window behaviour. Keyboard: Tab traversal, visible focus rings, Enter/Space activation, Ctrl+1..9 for sections if the Mac/Linux apps have equivalents (check docs).`</mark> 

<mark>`4. AppEnv/controllers: lib/app/env.dart holds ConduitApi + controllers/stores; each controller exposes ChangeNotifier/ValueNotifier/Stream-backed state derived ONLY from ConduitApi. Create controllers for session, shell events, settings, phones, alerts, clipboard, telemetry/player, files/transfers, apps, mirror/camera, pc mode/remote pc, shell/power/focus, diagnostics — at least the ones the shell needs now; stub the rest for later prompts (no UI imports of generated code). Subscribe once; dispose properly; snapshot-then-stream per domain (plan §9.3). Map FailureCode to localized/plain user copy with retry. 5. Shell on the contract: call api.initialize() once; subscribe session/phones/shellEvents; configureShell from settings (hotkeys placeholder, tray menu ids, overlayIconState derived from session, closeToTray/ startMinimized); handle TrayCommandEvent/HotkeyEvent/JumpListEvent/SecondInstanceEvent/DeepLinkEvent (navigate or trigger the matching controller action; leave actions that do not exist yet as TODO hooks for later prompts). Window: show/hide via runner window manager only if already provided; otherwise document what A4 will expose and wire events to controller callbacks.`</mark> 

<mark>`6. Settings frame + appearance: Settings screen shell with sections General, Connection, Alerts, Files, Mirror & Camera, Keyboard shortcuts, Appearance, About & Diagnostics (empty/placeholder bodies where the prompt that owns them lands later), with the Appearance section working now: look switch Pixel/Liquid Glass, reduce motion, compact mode — persisted through getSettings/updateSettings (SettingsPatch) and reflected immediately. Theme store listens to settingsStream. 7. Fake boot: with CONDUIT_FAKE=demo (or 1) the app boots straight to the workspace with the demo scenario; CONDUIT_FAKE=disconnected shows onboarding-ish empty state hooks (full onboarding is B8); no Rust code is loaded. 8. Tests: widget tests for shell navigation, theme switch (Pixel vs Liquid Glass token assertions), settings persistence via FakeConduitApi, focus traversal smoke, narrow/wide layout golden tests (pixel + glass, demo scenario). Golden tests should be tolerant of platform font rendering (use bundled fonts explicitly;`</mark> 

Page **36** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

```
   document how to regenerate with `flutter test --update-goldens`).
```

<mark>`9. Docs: create windows/docs/UI.md (design system, looks, tokens, shell architecture, navigation map, how to run fake mode, how to update goldens). Update PORTING-STATUS rows (W-P1-09/10 UI parts).`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] `cd windows; flutter analyze` zero issues; `flutter test` passes (fake); app boots with`</mark> 

- <mark>``flutter run -d windows --dart-define=CONDUIT_FAKE=demo` (if a Windows host is available) or`</mark> 

- <mark>``flutter test` covers boot.`</mark> 

- <mark>`[ ] Both looks implemented and switchable at runtime through AppSettings; no more than one visual-effect surface per window; reduced motion honoured.`</mark> 

- <mark>`[ ] Shell shows navigation, session indicator from the contract, shell events wired to controller hooks.`</mark> 

- <mark>`[ ] Controllers depend only on ConduitApi; new/refactored files under lib/ that you touched do not import generated code; boundary allowlist only shrinks (no new entries).`</mark> 

- <mark>`[ ] Widget/golden tests cover shell, theme switch, settings persistence, focus smoke.`</mark> 

- <mark>`[ ] UI.md written; PORTING-STATUS rows updated.`</mark> 

###### <mark>`VERIFY`</mark> 

- <mark>`cd windows; flutter analyze`</mark> 

- <mark>`cd windows; flutter test`</mark> 

- <mark>`cd windows; flutter test --update-goldens  (only if you added/changed goldens and verified them visually)`</mark> 

- <mark>`rg "src/rust|rust_lib_conduit_windows|dart:ffi" windows/lib  (confirm only allowed files; allowlist shrinks)`</mark> 

- <mark>`STOP AND ASK IF`</mark> 

- <mark>`The inherited design spec and the One Conduit two-look requirement conflict (report both; do not invent a third look).`</mark> 

- <mark>`A shell behaviour needs a contract member that does not exist (propose X1; do not reach into Rust code). - The runner window is not resizable / breaks snap with the planned chrome (coordinate with Manoj; window messages are A4's).`</mark> 

- <mark>`Fonts/assets are missing from windows/assets (do not copy them from the Mac/Linux apps without confirming licence/asset presence).`</mark> 

```
REPORT: S2 + notes + UI.md. Suggested next: B2 (Home, Now Playing, quick actions) or B3 (Alerts & calls UX).
```

Page **37** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`B2` — Home, Now Playing, quick actions, Send to Phone, telemetry** 

**Owner:** Yashas · **Milestone:** M2–M5 · **Features:** W-P1-11, W-P1-12 (UI), W-P1-03 (UI controls/feedback), W-P3-15 (UI), W-P3-17 (UI settings) · **Sessions:** 2–3 

```
PROMPT B2 — HOME, NOW PLAYING, QUICK ACTIONS, SEND TO PHONE, TELEMETRY (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track B (Yashas). Build the Home/Now Playing experience of the Windows workspace on the frozen
contract and FakeConduitApi (B0/B1). It must match the One Conduit flow: connection hero with honest state,
battery/telemetry, quick actions, Now Playing controls, Send-to-phone composer, clipboard toggle/feedback,
and the settings for power/keep-awake and SMTC (the host services behind them land in A4; your UI uses the
contract members and stays honest when capabilities are false).
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §7 W-P1-03, W-P1-11, W-P1-12, W-P3-15, W-P3-17; §9 D2 (session), D6 (clipboard), D7 (telemetry/media), D10 (handoff/share), D14 (power/focus settings), models Telemetry, NowPlaying, MediaMetadata, PlayerAction, PowerState, ClipboardStatus, HandoffRequest, IncomingShare, ConnectionRoute, SessionSnapshot. - docs/design/2026-12-25-one-conduit-plan.md (Home/Mac flow), windows/docs/mac-design-spec.md, inherited lib screens for Home/Now Playing/quick actions (read before replacing; reuse visual details). - B1 shell/controllers and windows/lib/bridge/** (FakeConduitApi scenarios: connectedUsb, connectedWifi, pairedOffline, disconnected, demo, windows10Fallbacks).`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
A polished Home screen with honest connection states, telemetry tiles, quick actions, clipboard toggle,
Now Playing card and Send-to-phone composer, plus the power/SMTC settings section and widget/golden tests
on the fake — no generated-code imports, no Rust.
```

###### <mark>`STEPS`</mark> 

<mark>`1. CONNECTION HERO: show SessionSnapshot route/phase with honest labels and actions per state (searching USB, connecting, online USB, online Wi-Fi with lanLocalAddress when provided, paired-offline with retry, no phone). Buttons: Connect / Disconnect (api.connect/disconnect), Probe now (api.probeNow), Route hold toggle (api.setRouteHold). Show usbPresence hints without serials. Never claim Wi-Fi is ready when the route is usb. Use status colours + icons + text (not colour alone). 2. TELEMETRY TILES: battery %, charging, network type, signal, storage free/total — formatted (e.g. GB), graceful for nulls, coalesced stream updates, skeleton/loading and error states. From telemetry stream + snapshot.`</mark> 

<mark>`3. QUICK ACTIONS: clipboard sync toggle (setClipboardSync) with ClipboardStatus metadata only ("Copied to phone"/"Copied from phone", never content); copy clipboard to phone now (copyClipboardToPhone) disabled when off; Send text/link to phone (sendTextToPhone); Open mirror (navigates/calls the mirror controller placeholder until B6); Capture/screenshot placeholders only if contract exists; focus/keep-awake indicator from PowerState.keepAwakeHeld; session actions "Start on login / close to tray" links into Settings. 4. NOW PLAYING: metadata (title/artist/album/artwork), progress (duration/position; local ticker between stream updates, no busy loop), play/pause/next/previous/seek driven by playerAction; disable controls the metadata says are unavailable; nothing-playing state. Respect that metadata only exists when the phone shares it. 5. SEND TO PHONE: composer for text or URL (validate URL for sendUriToPhone), recent sends kept only in memory (never persisted content); phone-side incoming handoff/share requests (incomingHandoff, incomingShares) shown as confirm cards ("Open on this PC?" / "Save to phone?" accept/dismiss -> respondToHandoff / respondToShare), with no content persisted or logged. When a handoff has a localPath valid only in session cache, explain it exists for this session. 6. SETTINGS SECTIONS (working controls persisted via updateSettings): Alerts → overlay enabled/position/ timeout/focus behaviour/call overlay/OTP actions (the UI controls for B3's behaviour — coordinate reuse of the same settings widgets if B3 already created them; you own both); Connection → transport mode (auto/usbOnly/wifiOnly), hide sensitive apps; Clipboard → sync enable; Mirror → keep awake (P3-15), SMTC integration toggle (P3-17, disabled with reason when capability false); Shell → start with Windows, close to tray, start minimized. Power/SMTC capability honesty: when power/smtc unavailable, explain. 7. WINDOWS 10 FALLBACK: windows10Fallbacks scenario shows disabled controls with honest reasons rather than hiding everything without explanation (copy has "why" + fix hint). 8. FAKE SCENARIO HOOKS: ensure the scenarios listed in READ FIRST produce distinguishable visuals; add tests asserting each state renders the right label/action. 9. TESTS: widget tests for connection states (all ConnectionRoute/phase combos), telemetry null/charging, clipboard metadata feedback, Now Playing controls + disabled state, send composer validation, handoff/ share confirm cards, settings persistence (changes survive controller recreation with FakeConduitApi), golden tests for Home in demo + pairedOffline for both looks. 10. DOCS: update windows/docs/UI.md (Home map, states, quick actions, settings covered) and PORTING-STATUS rows (UI parts).`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] Home renders every honest connection state with correct actions and uses only ConduitApi. - [ ] Telemetry, Now Playing, clipboard metadata, send-to-phone, handoff/share cards implemented with empty/ loading/error states and tested.`</mark> 

- <mark>`[ ] Settings controls for alerts/connection/clipboard/mirror keep-awake/SMTC/shell persist via updateSettings`</mark> 

Page **38** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`and reflect capability honesty. - [ ] No content persisted/logged/printed; no generated-code imports; boundary allowlist only shrinks. - [ ] flutter analyze clean; flutter test passes; goldens for both looks updated and reviewed. - [ ] UI.md + PORTING-STATUS updated. VERIFY - cd windows; flutter analyze - cd windows; flutter test - rg "src/rust|rust_lib_conduit_windows|dart:ffi" windows/lib STOP AND ASK IF - The contract lacks a member your UI needs (propose X1 add-only; do not reach into Rust). - The One Conduit plan and the inherited Home design disagree on flow (follow the One Conduit plan and note the difference). - A capability explanation needs wording that could be mistaken for a guarantee (keep honest; ask if unsure).`</mark> 

```
REPORT: S2 + notes + UI.md. Suggested next: B3 (Alerts, calls, overlay spec) or B4 (Pairing & Settings).
```

Page **39** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`B3` — Alerts, calls, overlay spec, Focus Assist, generic toast setting** 

##### **Owner:** Yashas · **Milestone:** M2–M5 · **Features:** W-P1-04 (UI half), W-P3-09 (UI), W-P3-14 (UI) · **Sessions:** 2–3 

```
PROMPT B3 — ALERTS, CALLS, OVERLAY SPEC, FOCUS ASSIST, GENERIC TOAST SETTING (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track B (Yashas). Alerts are the heart of Conduit: notification list, calls panel, overlay toasts.
On Windows the privacy rule is strict: rich alerts are in-app/native overlay windows driven by the host
(plan ADR-004); system toasts never carry phone content and the optional generic system toast is off by
default. Manoj implements the native overlay host from YOUR visual spec (A4); in fake mode you render an
in-app approximation for demos/tests and record presentations via FakeConduitApi's overlay methods.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §4.4 (invariant 3), §5.5 ADR-004, §6 rows 7–8, 27, §7 W-P1-04, W-P3-09, W-P3-14, §9 D4 (alerts/call), D5 (overlay host), D14 (FocusState, settings alerts), models AlertItem, AlertSnapshot, CallState, AlertPresentation, OverlaySpec, OverlayActionSpec, OverlayAction, FocusState, GenericToastKind. - docs/HANDOFF.md section 7.1 (current notification bugs/behaviour) and the Mac/Linux alert/call UI code references in docs/design/2026-12-25-one-conduit-plan.md; windows/docs/mac-design-spec.md; inherited windows/lib alert/notification/call/overlay files.`</mark> 

- <mark>`windows/lib/bridge/** (scenarios alertsBurst, alertsQuietHours, focusAssistQueue, ringingCall, errorScan).`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
Deliver the Alerts screen, Call UI, overlay presentation spec + fake overlay presenter, Focus Assist-aware
behaviour, generic system toast setting, and tests — with rich local previews and zero content in logs.
```

###### <mark>`STEPS`</mark> 

<mark>`1. ALERTS SCREEN: list grouped by Today/Earlier, live vs stale (isStale) styling, ongoing pinned, silent section (isSilent / quiet), sensitive apps hidden per settings (show placeholder row, never content), OTP affordance: tap-to-copy (copy OTP to PC clipboard as concealed? follow contract: UI calls clipboard setter only if a contract member exists — otherwise copy via host clipboard through existing D6? If no contract copy-OTP member exists, propose X1; do not add dart:io hacks) and the OTP never logged/persisted. Dismiss one (dismissAlert), dismiss all (dismissAllAlerts), send test alert (sendTestAlert — the host /core generates a synthetic alert; ensure the UI explains what it does). Show listenerHealthy warning: when false, a prominent honest banner explaining how to fix (Android notification access) — never hide. Empty state, disconnected state, error state; search/filter by app if the Mat has it.`</mark> 

<mark>`2. CALLS: CallState ringing -> show call panel state in the app (and via overlay); answer (answerCall) and decline (declineCall) wire to the contract. The UI never shows caller identity (the phone does not share it). After answer/decline, state updates from the stream.`</mark> 

<mark>`3. OVERLAY SPEC (the visual contract for A4): write windows/docs/OVERLAY-SPEC.md (or a section of UI.md) with exact layout, sizes, font sizes/weights (bundled fonts), colours/surfaces for Pixel and Liquid Glass looks, spacing, icon usage, the three variants (toast, banner, callPanel), action button order and labels (dismiss / primary / secondary), OTP reveal affordance, auto-dismiss timing, position margins, reduced motion, high-contrast fallback, and the overlayId/key rules. This spec is what conduit_host renders natively; keep it implementable with Direct2D/DirectWrite/GDI. Notify Manoj in yashas-notes.md when it is ready (he reads it for A4).`</mark> 

<mark>`4. OVERLAY PRESENTER (fake + host call): implement AlertOverlayCoordinator that turns incoming AlertItem / CallState into OverlaySpec (respecting settings: overlayEnabled, overlayPosition, overlayTimeout, callOverlayEnabled, otpActions, Focus mode behaviour) and calls api.showOverlay/updateOverlay/ dismissOverlay. Subscribe to overlayActions: map actionId -> dismissAlert (dismiss), answerCall/declineCall (call), copy OTP (copy + dismiss). On the fake, FakeConduitApi records presentations (so tests can assert exactly what would be shown) and emits overlayActions when the fake overlay is tapped. In the app (real host) the native overlay is shown by conduit_host; also provide an in-app "Overlay preview" in Settings / demo for design review using the same spec (Flutter approximation fine).`</mark> 

<mark>`5. FOCUS ASSIST (W-P3-09): controller subscribes api.focus; behaviour per setting focusModeBehavior: deliver (always call showOverlay), queue (do not show; increment a "while you were away" count; queued alerts remain in the list and a banner offers "Show queued" in-app), suppress (no overlay; list still records alerts). Calls still surface unless callOverlayEnabled false or the user disabled calls during focus (decide per setting; document). Show current FocusState subtly on Alerts/Home when not normal. Unit-test the policy function for every FocusState × setting × alert kind, including unknown (neutral). 6. GENERIC SYSTEM TOAST SETTING (W-P3-14): Settings › Alerts toggle "Show a generic Windows notification" (off by default). When enabled AND capability systemToastAvailable, the coordinator calls api.requestGenericSystemToast(GenericToastKind.phoneAlert) (only the enum) at most once per coalesced burst; UI copy warns that Windows Action Center keeps a history (now content-free). Never offers sending content. When capability false, disabled with explanation. Test that the coordinator never passes content to this call.`</mark> 

<mark>`7. TESTS: widget tests for alert list states (live/stale/silent/sensitive/ongoing/OTP/listener unhealthy/ empty), call panel states, overlay coordinator mapping (alerts/calls/focus settings/otp), overlay actions round-trip through FakeConduitApi, Focus Assist policy matrix, generic toast setting (default off, enum only), golden tests for Alerts screen (alertsBurst, alertsQuietHours) in both looks + overlay preview cards matching OVERLAY-SPEC.`</mark> 

<mark>`8. DOCS: update UI.md (Alerts, calls, overlay, focus) + PORTING-STATUS rows (UI parts) + the overlay spec.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

Page **40** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`[ ] Alerts screen covers every state including listener unhealthy banner; OTP affordance never logs or persists; sensitive rows never show content. - [ ] Call flow wired; no identity shown.`</mark> 

- <mark>`[ ] OVERLAY-SPEC written for A4 (variants, tokens, sizes, actions, timing, high contrast, reduced motion). - [ ] Coordinator builds OverlaySpec and handles overlayActions (dismiss/copy OTP/answer/decline) tested against FakeConduitApi recorded presentations. - [ ] Focus Assist matrix implemented and tested; queued alerts not lost.`</mark> 

- <mark>`[ ] Generic system toast off by default, enum-only, capability-aware, warned copy.`</mark> 

- <mark>`[ ] No content in logs/tests; flutter analyze clean; flutter test passes; boundary allowlist only shrinks. - [ ] UI.md, OVERLAY-SPEC, PORTING-STATUS updated.`</mark> 

- <mark>`VERIFY - cd windows; flutter analyze - cd windows; flutter test - rg "src/rust|rust_lib_conduit_windows|dart:ffi" windows/lib STOP AND ASK IF`</mark> 

- <mark>`Copying an OTP to the PC clipboard requires a contract member that does not exist (propose X1: e.g. setClipboardConcealedText(text) — never persist; wait for approval).`</mark> 

- <mark>`The One Conduit plan's alert behaviour differs from the Windows overlay rules (Windows overlay is the default; report the difference).`</mark> 

- <mark>`The overlay spec needs a primitive the native host is unlikely to render (simplify; ask Manoj).`</mark> 

```
REPORT: S2 + notes + UI.md + OVERLAY-SPEC. Suggested next: B4 (Pairing & Settings) or B5 (Files & Apps).
```

Page **41** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`B4` — Pairing, phone roster, settings, setup wizard, vault, BLE** 

**Owner:** Yashas · **Milestone:** M2–M5 · **Features:** W-P1-02, W-P1-10 (UI), W-P2-01, W-P2-02, W-P2-03, W-P2-04, W- P2-05 (UI), W-P3-04 (UI), W-P3-18 (UI) · **Sessions:** 3–4 

```
PROMPT B4 — PAIRING, PHONE ROSTER, SETTINGS, SETUP WIZARD, VAULT, BLE (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track B (Yashas). Pairing and settings are where honesty matters most: every permission, grant,
capability and failure must be explained plainly with a fix. You build all pairing flows (code, QR,
zero-click USB offer), the multi-phone roster, every Settings section, the guided phone setup/grant
checklist, the Hello vault controls and BLE finder UI against the frozen contract and FakeConduitApi.
Manoj's A3/A9/A2/§A1 implement the host side; on the fake everything works with scenarios.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §4.4 (invariant 17 honest permissions), §6 rows 1–5, 10–14, 32, §7 W-P1-02, W-P1-10, W-P2-01/02/03/04/05, W-P3-04, W-P3-18, §9 D1, D2 (network adapters, cable, hide sensitive apps), D3 (roster, pairing, USB pair, BLE), D14 (settings, pick*), D15 (vault, proximity lock), models PairedPhone, PhoneRoster, PairingSession, PairingMethod, PairingStage, UsbPairOffer, BleStatus, NetworkAdapter, AppSettings, SettingsPatch, VaultStatus, ProximityLockState.`</mark> 

- <mark>`docs/HANDOFF.md sections on pairing, multi-phone, zero-click USB pairing, BLE, phone setup grants (rg "zero-click|roster|BLE|grant|Notification access" docs/HANDOFF.md); docs/design/2026-12-25-one-conduit-plan.md; windows/docs/mac-design-spec.md; inherited windows/lib pairing/settings/setup/wireless files. - windows/lib/bridge/** (scenarios pairingCode, pairingQr, zeroClickOffer, multiPhone, connectedWifi, pairOffline, windows10Fallbacks, errorScan).`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
Complete Pairing flows, phone roster, all Settings sections with persistence, guided phone setup with live
re-checks, vault and BLE/proximity UI, with tests for every state and failure — fake only, no generated code.
```

###### <mark>`STEPS`</mark> 

<mark>`1. PAIRING UI: entry points (first run / Add phone). - Code flow: startCodePairing -> PairingSession stage progression (starting, awaitingPhone, awaitingCode); numeric code entry; submitPairingCode; cancel; expires/timeout states; failure copy per FailureCode (pairingFailed, pairingTimeout, invalidArgument). Never log or persist the code.`</mark> 

- <mark>`QR flow: startQrPairing -> if qrPng present show image, else render QR in Flutter from qrPayload (use an existing pure-Dart QR dependency if already in pubspec, or add a small one with justification; or ask Manoj whether host should return PNG — do not add a new package without stating why). Show expiry countdown; cancelPairing.`</mark> 

- <mark>`Zero-click USB offer: usbPairOffers stream -> dialog with 6-digit SAS, phone label if present, Accept (acceptUsbPair) / Decline (declineUsbPair), countdown to expiresAt, explicit explanation that the phone and PC must show the same code; never auto-accept; expiry returns to idle. All transitions tested with FakeConduitApi (including failNext injections).`</mark> 

<mark>`2. ROSTER: phones stream + phoneRoster snapshot: list of paired phones (label, model?, androidVersion?, lastSeen?, active marker, wirelessEnabled?), set active (setActivePhone), rename (renamePhone via inline edit dialog), forget (forgetPhone → confirmation dialog with warning that credentials are removed; if vault lock is enabled, the call may fail with confirmation-required — surface verifyHello flow first). Empty state → Add phone. Switching mid-session shows the transition honestly. Tests for 0/1/many/removed. 3. SETTINGS — COMPLETE ALL SECTIONS (persist via updateSettings; every control reflects AppSettings, resets via resetSettings with confirmation):`</mark> 

- <mark>`General: start with Windows, start minimized, close to tray, language/region? (only if app supports it), "Run setup again" link (B8 onboarding).`</mark> 

- <mark>`Connection: transport mode, use network cable (networkAdapters list for wired adapters → setCableInterface, status honest when adapter list empty; "redial when idle" action → redialWhenIdle), wireless scrcpy enable + status (wirelessScrcpy stream: unavailable/probing/needsCable/ready/failed with detail and "Arm wireless adb" → armWirelessAdb; explain the cable/Wireless-debugging requirement honestly), hide sensitive apps, Add phone / roster shortcut, BLE finder (bleStatus, startBleFind/stopBleFind, adapterName when available; capability honest when bleAvailable false).`</mark> 

- <mark>`Alerts: reuse the controls from B2/B3 (overlay enable/position/timeout, focusModeBehavior, call overlay, OTP actions, generic system toasts) — do not duplicate implementations; move shared widgets to one place. - Files: incoming folder (default /sdcard/Download/Conduit; edit with validation under /sdcard), confirm delete, Cloud Files status from D15 cloudFilesStatus (availability + detail; toggle only when A9 implements it; otherwise show "not available on this build" with capability reason).`</mark> 

- <mark>`Mirror & Camera: default maxSize/bitrate/maxFps, keep awake, engine picker (scrcpy; native only when capability nativeMirrorAvailable), recording/screenshot folder info (read-only text if host decides).`</mark> 

- <mark>`Keyboard shortcuts: placeholder until B7 if not done yet.`</mark> 

- <mark>`Appearance: from B1.`</mark> 

- <mark>`Advanced / Privacy: vault lock (below), BLE proximity lock (below).`</mark> 

- <mark>`About & Diagnostics: app info, capability summary, open-source notices link/file (no network), "Copy diagnostics" (runDiagnostics/diagnosticsText) and Problems list (problems stream), "Run diagnostics" action with per-check status ok/warn/fail/skipped + fixHint; copy puts sanitized text on clipboard (never logs). Show "Not available yet" honestly when host returns notSupported / empty until A8.`</mark> 

<mark>`4. GUIDED PHONE SETUP / GRANTS (W-P2-05): a checklist screen (also reachable from onboarding):`</mark> 

Page **42** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`companion installed/version, Notification access, All Files Access, Restricted Settings (Android 15/16 explanation), USB debugging, battery optimisation hint, and any RPC results the contract exposes. Each step: status (ok / missing / unknown), plain explanation, "how to fix" steps, re-check button that re-reads live via the contract. Do not claim a grant is done when the contract says unknown. If the contract lacks a member to re-check one grant, propose an X1 addition rather than faking it.`</mark> 

<mark>`5. VAULT (W-P3-04): Settings › Advanced → "Require Windows Hello for sensitive actions": status from vaultStatus (helloAvailable, lockEnabled, locked, lastVerifiedAt). Enable → calls verifyHello('Enable vault lock'): success → setVaultLockEnabled(true); cancel/failure → stays off with message. Disable → verifyHello first. When verifyHello returns false, never flip state locally. Capability false → disabled with explanation. Proximity lock (W-P3-18): toggle (available only when capability ready), grace period seconds numeric field with validation; shows ProximityLockState (engaged/pausedReason) and honest "this is a stretch feature; requires BLE" copy when unavailable.`</mark> 

<mark>`6. HONESTY PASS: every failure code maps to copy with a next action; every unsupported capability explains itself; no dead controls (disabled always has a tooltip/subtitle reason).`</mark> 

<mark>`7. TESTS: widget tests per pairing flow (happy + failure + cancel + timeout), roster operations, each settings section persistence round-trip via FakeConduitApi + settingsStream, cable adapter picker, wireless status states, vault enable/cancel/disable flows with fake verify results, setup checklist states, diagnostics screen (success, partial, notSupported), golden tests for Settings sections and pairing in both looks where valuable.`</mark> 

<mark>`8. DOCS: UI.md (Settings map, pairing flows, setup checklist model, vault) + PORTING-STATUS rows.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] Code, QR and zero-click USB pairing UIs complete with every stage/failure test; nothing auto-accepts; codes/SAS never logged/persisted.`</mark> 

- <mark>`[ ] Roster complete (activate/rename/forget + empty/many).`</mark> 

- <mark>`[ ] Every Settings section exists with controls persisted through AppSettings; reset works with confirmation; capability-disabled controls explain themselves.`</mark> 

- <mark>`[ ] Setup/grant checklist uses only contract data, re-checks live and never overstates.`</mark> 

- <mark>`[ ] Vault and proximity lock UI honest, verification-first, no local state flips on cancel.`</mark> 

- <mark>`[ ] Diagnostics UI shows real checks/Problems or honest not-available.`</mark> 

- <mark>`[ ] flutter analyze clean; flutter test passes; boundary allowlist only shrinks; no content in logs.`</mark> 

- <mark>`[ ] UI.md + PORTING-STATUS updated.`</mark> 

###### <mark>`VERIFY`</mark> 

- <mark>`cd windows; flutter analyze`</mark> 

- <mark>`cd windows; flutter test`</mark> 

- <mark>`rg "src/rust|rust_lib_conduit_windows|dart:ffi" windows/lib`</mark> 

###### <mark>`STOP AND ASK IF`</mark> 

- <mark>`A contract member is missing for a setup grant, QR payload rendering, or vault flow (propose X1 add-only with exact names; do not reach into Rust).`</mark> 

- <mark>`Adding a QR rendering package seems necessary (state the package, licence, size; wait for approval).`</mark> 

- <mark>`A Settings control would require a host capability not in HostCapabilities (propose X1; do not fake).`</mark> 

```
REPORT: S2 + notes + UI.md. Suggested next: B5 (Files & Apps) or B6 (Mirror/Camera/PC Mode UI).
```

Page **43** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`B5` — Files and Apps** 

**Owner:** Yashas · **Milestone:** M2–M5 · **Features:** W-P1-05, W-P1-06, W-P3-03 (UI status), W-P3-01 (send-to UX surface in Files/Activity as applicable) · **Sessions:** 2–3 

```
PROMPT B5 — FILES AND APPS (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track B (Yashas). Build the Files browser (phone /sdcard roots, navigation, search, thumbnails,
transfers) and Apps manager (installed apps, icons, launch/stop/info/uninstall/install APK) on the frozen
contract and FakeConduitApi. Manoj's A3 wraps the core VFS/app operations; root-protection and path jail are
enforced in core/host — your UI confirms destructive actions and presents typed errors honestly.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §4.4 (invariants 14, 15, 17), §6 row 21 (dialogs), §7 W-P1-05, W-P1-06, W-P3-03, §9 D8 (files/transfers), D9 (apps), D14 (pickFile/pickFolder/pickSaveFile/pickFile multi), models VfsRoot, VfsEntry, VfsStat, TransferInfo, TransferState, AppEntry, AppDetails, AppOperation, CloudFilesStatus.`</mark> 

- <mark>`docs/design/2026-12-25-one-conduit-plan.md (Files/Apps flow), docs/HANDOFF.md file/app sections, inherited windows/lib files/apps/transfers screens, windows/docs/mac-design-spec.md.`</mark> 

- <mark>`windows/lib/bridge/** scenarios filesSmall, filesEmpty, filesPermissionDenied, transfersRunning, errorScan, disconnected; fake failure injection.`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
Pixel/Liquid-Glass-consistent Files and Apps screens with complete state handling (loading, empty, error,
disconnected, permission denied), transfers with progress/cancel/history, safe destructive confirms, and
tests on the fake.
```

###### <mark>`STEPS`</mark> 

<mark>`1. FILES BROWSER: roots from vfsRoots (internal/sdcard/media/downloads/dcim) as sidebar/breadcrumb start; listDirectory lazy per folder; breadcrumbs; sort (name/size/date/type); grid/list toggle if inherited design has it; image thumbnails via thumbnail(path) cached per path in memory only (never persisted); icons per mime/type; search (searchFiles with debounce, under current folder, limit); pull-to-refresh/ refresh; stat details sheet (statFile) with size/date/mime and path; create folder (createDirectory), rename (renamePath), delete (deletePath recursive for folders) — ALL with explicit confirmation dialog for delete; never allow delete/rename of protected roots (/, /sdcard, /storage, /storage/emulated/0): disable the actions and explain (host/core still enforces). Typed error surface: permissionDenied -> guidance (All Files Access), notFound, phoneOffline -> banner with retry. Empty folder state; large folder virtualization (ListView.builder).`</mark> 

<mark>`2. TRANSFERS: downloads: choose local save (pickSaveFile/pickFolder) -> enqueueDownload; uploads: pick local file(s) (pickFiles) or drag-drop paths if already in contract -> enqueueUpload to current folder (default target when from app: incoming folder). transfers stream + transferHistory: progress bar (bytes, %), running/queued/paused/done/failed/cancelled states, cancel (cancelTransfer), clear history (clearTransferHistory), retry on failed if the contract supports re-enqueue (call enqueue again with same inputs). Show a compact transfers tray/activity panel reachable from Files and Home. Incoming shell files (D15 incomingShellFiles) if available: confirm card "Send N files from Explorer to phone?" -> respondToIncomingShellFiles(id, accept) and show them in transfers. Never show full local user paths in persistent history (basenames only per contract).`</mark> 

<mark>`3. CLOUD FILES STATUS (W-P3-03): in Files sidebar, when cloudFilesStatus.available is true show the mount status (mounted/not, phoneId, detail) and a clear explanation that files may also be browsed in-app; when false, no dead UI — at most a short note in Settings (B4 already has the toggle) and a mention in Files help/empty state if relevant. Never pretend a drive is mounted.`</mark> 

<mark>`4. APPS: listApps(refresh) grid/list with icons (appIcon lazy, memory cache), search/filter (all/user/system), running badge (isRunning) if provided; app row actions: launch (launchApp), force stop (stopApp with confirm for running apps if the design says so), app info sheet (appInfo: version, installer, dates, storage, permissions summary), uninstall (uninstallApp — confirmation with package name), install APK (pickFile filter .apk -> installApk; show package-name validation failures and adb errors mapped to copy; progress via appOperations stream). Confirm before uninstall; keep system-app warnings if data says so. Error/empty/disconnected states. Refresh debounced; no polling storm.`</mark> 

<mark>`5. FILE PICKERS: all file/folder picking goes through the contract's pick* members (host native dialogs on Windows); never use dart:io file system paths for user files except reading nothing. The fake implements pickers with deterministic synthetic paths for tests.`</mark> 

<mark>`6. TESTS: widget tests for Files (folders, breadcrumbs, sort, search, empty, permission denied, phone offline, delete confirm blocks protected roots, create/rename validation), thumbnails fallback, transfers (queue/progress/cancel/fail/done, clear history, retry), incoming shell files confirm, Apps (list, search, icon fallback, launch, force-stop confirm, info, uninstall confirm, install APK failure mapping, empty/ error), Cloud Files status on/off. Golden tests for Files (filesSmall) and Apps (demo) in both looks. 7. DOCS: UI.md (Files/Apps/transfers maps) + PORTING-STATUS rows.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] Files: roots, lazy navigation, search, thumbnails, stat, create/rename/delete with confirm + root protection disabled with explanation, typed errors handled; no content/path leaks in logs.`</mark> 

- <mark>`[ ] Transfers: upload/download with progress, cancel, history, failed state, clear; incoming shell files confirmation; basenames only in history UI.`</mark> 

Page **44** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`[ ] Cloud Files status shown honestly. - [ ] Apps: list/icon/search, launch, stop, info, uninstall, install APK with mapped errors; operations stream shown. - [ ] No generated-code imports; boundary allowlist only shrinks; no content in logs. - [ ] flutter analyze clean; flutter test passes; goldens updated. - [ ] UI.md + PORTING-STATUS updated. VERIFY - cd windows; flutter analyze - cd windows; flutter test - rg "src/rust|rust_lib_conduit_windows|dart:ffi" windows/lib STOP AND ASK IF - A contract member is missing for a Files/Apps action (e.g. rename conflict or permission mapping) — propose X1; do not add dart:io or platform channels in UI. - The inherited Files/Apps design conflicts with the One Conduit flow (follow One Conduit; note differences). - Installing APK from the bundled companion asset needs an asset path not exposed by the contract (ask Manoj; bundled APK is installed by the host, not the UI).`</mark> `REPORT: S2 + notes + UI.md. Suggested next: B6 (Mirror, Camera, PC Mode UI, Game Mode, Remote PC, capture UI).` 

Page **45** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`B6` — Mirror, Camera, PC Mode UI, Game Mode, Remote PC, capture UI** 

**Owner:** Yashas · **Milestone:** M2–M5 · **Features:** W-P1-07 (UI), W-P1-08 (UI), W-P2-06/07/08/09/10/11 (UI), W-P305/06/07/11/12/16 (UI) · **Sessions:** 3–4 

```
PROMPT B6 — MIRROR, CAMERA, PC MODE UI, GAME MODE, REMOTE PC, CAPTURE UI (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track B (Yashas). Mirroring, camera, PC Mode, Game Mode, Remote PC and capture are mostly native
work (scrcpy windows, PC Mode host, Media Foundation, SendInput — Manoj's A5/A6/A7). Your job is the Flutter
control surfaces and state presentation: presets, start/stop, recording controls, wireless scrcpy status,
ADB bridge toggle, PC Mode setup + taskbar/start/app drawer (if the PC Mode UI is Flutter-drawn per spec),
Remote PC consent + active indicator + monitor picker, capture/record controls, and all capability-honest
disabled states.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §4.4 (invariant 3/17), §5.5 ADR-007, §6 rows 22–26, §7 W-P1-07, W-P1-08, W-P2-06/07/08/09/10/11, W-P3-05/06/07/11/12/16, §9 D11, D12, D13, D14 (settings), D15 (setVirtualCameraActive), models ScrcpyStatus, MirrorOptions, MirrorRequest, MirrorState, MirrorPhase, CameraOption, WirelessScrcpyStatus, AdbBridgeInfo, PcModeRequest, PcModeState, AppWindowInfo, DeviceLevels, RemotePcRequest, RemotePcState, SurfaceInfo, SurfaceFrame, TouchInput, ScrollInput, KeyInput, EditInput.`</mark> 

- <mark>`docs/linux/PLAN.md + docs/linux/STATUS.md (how PC Mode/app windows/levels are presented on Linux), the Linux/Flutter or GTK PC Mode UI references, docs/design/2026-12-25-one-conduit-plan.md, windows/docs/UI.md (yours), windows/docs/mac-design-spec.md, inherited windows/lib mirror/pc_mode/scrcpy files. - windows/lib/bridge/** scenarios mirrorRunning, cameraRunning, wirelessNeedsCable, pcModeRunning, remotePcConsent, windows10Fallbacks, errorScan.`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
Complete, tested Flutter surfaces for every mirror-family feature on the frozen contract (fake renders
presentation states and lets tests simulate transitions), plus the UI side of PC Mode/Game Mode/Remote PC/
capture/virtual webcam/XInput capability, honest across capabilities and errors.
```

###### <mark>`STEPS`</mark> 

<mark>`1. MIRROR SCREEN: scrcpyStatus card (available/version/bundledHashOk; unavailable -> explanation). Presets form bound to settings: maxSize, bitrate, maxFps, rotation, screenOff, stayAwake, showTouches, engine (scrcpy always; native only if capabilities.nativeMirrorAvailable and setting allows). Start (startMirror MirrorRequest mode mirror, record from a "Record while mirroring" toggle) / Stop (stopMirror); state from mirror stream/snapshot: idle/starting/running/stopping/error; recording elapsed + stopRecording(sessionId) action returning path (display basename + "Recorded to <folder>" no full path); error copy per FailureCode. Mirror session note: the video itself is a native scrcpy window, not inside Flutter — explain in UI (button to focus/close handled by host; if the contract has no focus window member, keep it simple).`</mark> 

<mark>`2. CAMERA SCREEN: cameraOptions(phoneId) picker (facing/id/label), startCamera/stopCamera (mirror mode camera), camera stream state, recording toggle (MirrorRequest.record) + stopRecording(sessionId) ends recording/session per contract; explain camera light indicator is controlled by phone settings and never persisted. Camera error states (busy, permission).`</mark> 

<mark>`3. WIRELESS SCRCPY + ADB BRIDGE (W-P2-09, W-P1-08): wirelessScrcpy status card: unavailable/probing/ needsCable/ready/failed with detail code copy that explains what is needed (USB cable or paired Wireless debugging) and an "Arm wireless adb" button (armWirelessAdb) only when meaningful; text explains port 5555 is shared and left alone. ADB bridge card: adbBridgeInfo (supported/running/localPort) + setAdbBridgeEnabled toggle; text says it binds 127.0.0.1 only and is off by default. Errors honest. 4. PC MODE UI: setup panel (startPcMode PcModeRequest): phone, monitor (from a monitor list if contract exposes one; otherwise monitorIndex numeric/primary with explanation), match monitor resolution vs custom width/height/dpi, keepAwake, taskbar position; Start/Stop; pcMode stream state (active, windowCount, phase, error). If Yashas's UI spec says the PC Mode taskbar/start menu/app drawer is Flutter-drawn inside a host window, build those widgets (running app windows from appWindows with focus/close -> focusAppWindow/ closeAppWindow, start/app drawer from listApps -> openAppWindow, quick settings with volume/brightness sliders from deviceLevels + setMediaVolume/setBrightness disabled when unavailable) and document in UI.md the split with the native host. Game Mode: a launch panel (options that the contract/settings expose; Game Mode session state arrives via existing streams) and a clear exit affordance; do not invent a Game Mode mapping editor in this prompt unless a contract member for mappings exists (propose X1 or leave to P3-07/B8). 5. REMOTE PC UI (W-P2-10): consent flow is mandatory: Start -> consent explanation (what will be captured, that input can be injected, monitor selection, audio off by default, UAC/elevated windows limitation) -> explicit confirm -> startRemotePc; state stream phases: awaitingConsent, active, stopped, error; visible prominent "Remote PC active" indicator inside the app (banner + stop button) in addition to host tray indicator; Stop -> stopRemotePc. Never auto-start. Tests assert no start without confirm.`</mark> 

<mark>`6. CAPTURE / RECORD (W-P3-11) UI: if the X1 members exist (check BRIDGE-CONTRACT changelog): a small Capture/Record panel (record window/monitor, pause/stop, elapsed + tray indicator copy; snapshot monitor/ window/region -> confirm -> send to phone). If not implemented by A7 yet: capability hidden, no dead buttons. Virtual webcam (W-P3-06) toggle only when capabilities.virtualCameraSupported with explicit "visible on phone while active" copy and setVirtualCameraActive; XInput controller card only when capability exists (W-P3-07); show honest unavailable copy in Settings/windows10Fallbacks.`</mark> 

Page **46** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

<mark>`7. SURFACES (W-P2-06): if the contract's surfaces/surfaceFrames are presented in Flutter (check with plan: presentation may be host-side), provide a SurfaceView widget that renders frames and sends normalized input (touch/scroll/key/text/edit) only during an active, user-visible session; show an "Input active" indicator. In fake mode generate synthetic frames (solid colour/pattern) and assert coordinate normalization in unit tests. Keep this additive; do not block on it.`</mark> 

<mark>`8. TESTS: widget tests for mirror start/stop/error/recording flow, camera options/record, wireless states, ADB bridge toggle, PC Mode setup + streams, taskbar/app window controls (if built), levels disabled states, Remote PC consent gate (cannot start without confirm; indicator visible; stop), capture panel capability gating, surfaces input normalization; golden tests for Mirror screen and Remote PC consent in both looks with relevant scenarios.`</mark> 

<mark>`9. DOCS: UI.md sections for Mirror/Camera/PC Mode/Remote PC/Capture with the split between Flutter UI and native host windows; capability matrix table. PORTING-STATUS rows.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] Mirror and camera screens cover all states, presets, recording (start via record flag, stop via stopRecording(sessionId)) and errors, using only contract calls.`</mark> 

- <mark>`[ ] Wireless scrcpy + ADB bridge cards reflect status honestly with correct actions and explanations.`</mark> 

- <mark>`[ ] PC Mode setup/state complete; Flutter-drawn taskbar/start/quick settings implemented if specified; Game Mode launch/exit present; no stuck/dead controls.`</mark> 

- <mark>`[ ] Remote PC requires explicit consent, shows active indicator, stops cleanly; tests enforce gate.`</mark> 

- <mark>`[ ] Capture/virtual webcam/XInput/surfaces are capability-gated with honest copy; no dead UI when unsupported.`</mark> 

- <mark>`[ ] No generated-code imports; boundary allowlist only shrinks; no content in logs.`</mark> 

- <mark>`[ ] flutter analyze clean; flutter test passes; goldens reviewed; UI.md + PORTING-STATUS updated.`</mark> 

###### <mark>`VERIFY`</mark> 

- <mark>`cd windows; flutter analyze`</mark> 

- <mark>`cd windows; flutter test`</mark> 

- <mark>`rg "src/rust|rust_lib_conduit_windows|dart:ffi" windows/lib`</mark> 

```
STOP AND ASK IF
```

- <mark>`Whether the PC Mode taskbar/start is Flutter-drawn or native is unclear (ask Manoj / read A6 notes; record the decision in UI.md before building it).`</mark> 

- <mark>`A contract member for capture/Game Mode/controller/surfaces is missing (propose X1 add-only; do not reach into Rust).`</mark> 

- <mark>`A native scrcpy window cannot be focused/hidden from the contract (ask for an X1 member rather than using dart:ffi/window hacks).`</mark> 

- <mark>`You would need to embed video frames in Flutter for scrcpy (scrcpy stays a native window in 1.0).`</mark> 

```
REPORT: S2 + notes + UI.md + PORTING-STATUS. Suggested next: B7 (Command search, theme studio, shortcut
editor, accessibility).
```

Page **47** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`B7` — Command search, theme studio, shortcut editor, accessibility** 

**Owner:** Yashas · **Milestone:** M4 · **Features:** W-P2-12, W-P1-10 (keyboard shortcuts), accessibility pass (§11.5) · **Sessions:** 2–3 

```
PROMPT B7 — COMMAND SEARCH, THEME STUDIO, SHORTCUT EDITOR, ACCESSIBILITY (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track B (Yashas). Parity with main includes the command palette, Theme Studio and keyboard shortcut
editor, plus the Windows keyboard-first ergonomics and accessibility. The host registers global hotkeys
(A4 via configureShell); you edit the bindings, persist them in AppSettings.shell.hotkeys and surface
registration failures honestly (ShellInfo.failedHotkeys).
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §7 W-P2-12, W-P1-10 (Keyboard shortcuts), §6 rows 16–20 (hotkeys, window, monitors/DPI), §9 D14 (ShellConfig, HotkeyBinding, ShellInfo, ShellEvent, ShellEvent HotkeyEvent, AppSettings.shell, appearance), §11.5 (accessibility/UX checks), §12 R-15.`</mark> 

- <mark>`docs/design/2026-12-25-one-conduit-plan.md (command search/theme studio/shortcut editor flow), docs/HANDOFF.md entries for theme studio, command search, shortcuts (rg "command|palette|theme studio| shortcut|Ctrl\\+" docs/HANDOFF.md docs/design), windows/docs/mac-design-spec.md, inherited windows/lib theme/shortcut/search files (if any) and windows/assets/themes.`</mark> 

- <mark>`windows/docs/UI.md (yours), windows/lib/bridge/** (settings, errorScan, windows10Fallbacks).`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
A Ctrl+K command palette that searches screens, settings and actions and executes them; Theme Studio with
live preview and user theme persistence; keyboard shortcut editor that persists and reconfigures the host
hotkeys with conflict reporting; a full accessibility and keyboard-navigation pass with automated tests
where possible.
```

###### <mark>`STEPS`</mark> 

<mark>`1. COMMAND PALETTE (Ctrl+K / Ctrl+Shift+P? use Ctrl+K per plan): overlay search field with fuzzy search over a registry (navigation destinations; settings sections/controls; actions: connect/disconnect, probe now, toggle clipboard sync, start/stop mirror, send to phone, copy diagnostics, switch look, etc.). Recent commands (in memory or non-secret settings), grouped results, keyboard navigation (arrows/Enter/Esc), screen-reader labels. Ctrl+F focuses the search field of the current screening surface (Files, Apps, Alerts) where one exists; Ctrl+R refreshes the current list (Files/Apps) — implement these two explicitly (they were open items in the inherited port status). Register a single Shortcuts/Actions layer so shortcuts do not conflict with text fields.`</mark> 

<mark>`2. SHORTCUT EDITOR (Settings › Keyboard shortcuts): list actions (toggle workspace, start/stop mirror, send to phone, command palette, focus search, etc. — the default set from the Mac where equivalents exist, with Ctrl/Alt/Shift/Win chords). Edit chord: capture next key combo with a recorder widget (modifier-only invalid), show conflict with another action, validate against reserved Windows chords (Win+L, Alt+F4, Ctrl+Alt+Del, etc.) and refuse or warn, normalize to "Ctrl+Alt+M" format matching the contract. Save via updateSettings; then call configureShell with HotkeyBinding list; show ShellInfo.failedHotkeys inline ("Windows or another app is already using Ctrl+Alt+M — choose another") and keep the failed binding visible. Reset to defaults. Unit tests for chord normalization/format/conflict detection; widget tests for recorder.`</mark> 

<mark>`3. THEME STUDIO: editor for a user theme (seed/accent colours, surface tint, density?, look: Pixel/Liquid Glass), live preview on a representative sample (Home card + alert card + button set) using the actual tokens; save user themes to AppSettings.appearance.themeId plus the theme library asset/store (persisted through the contract's settings or an existing mechanism — if no contract member exists for user theme assets, store minimal JSON inside AppSettings? propose X1 for theme asset persistence if needed; do not write arbitrary files from UI). Import/export theme JSON as text in the UI (copy/paste, no network). Theme corruption must fall back to default. Tests for token derivation, save/load, fallback.`</mark> 

<mark>`4. ACCESSIBILITY PASS (§11.5): audit every screen built so far: keyboard traversal order, visible focus rings, Semantics labels/buttons/headings (Narrator), contrast of text/icons on both looks (check with computed contrast ratios in tests for token pairs), 100%/150%/200% text scale (no clipped critical text), reduce motion respected, disabled controls have tooltips/reasons, live regions for connection state and alerts where appropriate, no colour-only meaning. Fix issues in your files; list any needing Manoj (native host/runner) in notes. Add widget tests for semantics of key screens and a contrast test over token pairs. 5. KEYBOARD-ONLY SMOKE: test navigation from launch to Home -> Settings -> back, open/close palette, run a command, edit a shortcut, all via keyboard events in widget tests.`</mark> 

<mark>`6. TESTS: palette search/execute/recent, Ctrl+F/Ctrl+R paths, shortcut recorder/validation/conflicts + configureShell payload assertions via FakeConduitApi recorded calls, theme studio save/load/corrupt, contrast test, text scale golden smoke (optional).`</mark> 

<mark>`7. DOCS: UI.md (command palette registry, shortcut list, theme studio, accessibility notes) + PORTING-STATUS rows.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] Ctrl+K palette searches screens/settings/actions and executes; recent commands; keyboard operation.`</mark> 

- <mark>`[ ] Ctrl+F focuses current search, Ctrl+R refreshes current lists; shortcut layer has no text-field conflicts. - [ ] Shortcut editor persists via updateSettings, calls configureShell, shows failedHotkeys with reasons, refuses/warns reserved chords, resets to defaults; unit + widget tests.`</mark> 

Page **48** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`[ ] Theme Studio live preview, save/load/fallback, no arbitrary file writes from UI. - [ ] Accessibility audit complete: semantics, focus, contrast test, text scale, reduced motion; remaining native issues noted for Manoj. - [ ] No generated-code imports; boundary allowlist only shrinks; no content in logs. - [ ] flutter analyze clean; flutter test passes; UI.md + PORTING-STATUS updated. VERIFY - cd windows; flutter analyze - cd windows; flutter test - rg "src/rust|rust_lib_conduit_windows|dart:ffi" windows/lib STOP AND ASK IF - Theme persistence needs a contract member (propose X1 with exact shape; do not write to disk from UI). - A default shortcut clashes with a Windows system chord or Flutter text editing (propose different default). - Accessibility issues are in native overlay host / runner (list them for Manoj; do not touch his files).`</mark> `REPORT: S2 + notes + UI.md. Suggested next: B8 (Fake scenarios, tests, demo + Windows-exclusive UX).` 

Page **49** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`B8` — Fake scenarios/tests/demo + Windows-exclusive UX** 

**Owner:** Yashas · **Milestone:** M4–M5 · **Features:** W-P3-13 (onboarding UI), W-P3-01/02/10 (UI/settings), W-P304/07/11/12/16/18 (UI entries), demo mode, golden/widget test completion, live-check UI rows · **Sessions:** 3 

```
PROMPT B8 — FAKE SCENARIOS/TESTS/DEMO + WINDOWS-EXCLUSIVE UX (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track B (Yashas). This prompt completes the fake layer for every scenario in plan §9.8, builds the
first-run onboarding wizard (W-P3-13) and the UX for Windows-exclusive features (Send to phone/Share,
jump lists/taskbar overlay, generic toasts already in B3, etc.), and ensures the whole product is demoable
and tested on the fake without Rust or a phone.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §7 W-P3-13 and all P3 items' UI parts (§7.5), §9.8 (scenario list), §9 D15 (shell integration: shellIntegrationStatus, setShellIntegrationEnabled, incomingShellFiles, respondToIncomingShellFiles), D14 (ShellEvent JumpListEvent/SecondInstanceEvent/DeepLinkEvent), §10.2 M5, §11.3, §11.4, §11.5. - docs/design/2026-12-25-one-conduit-plan.md, docs/HANDOFF.md onboarding/setup passages, inherited windows/lib onboarding/setup/demo files, windows/docs/UI.md and OVERLAY-SPEC (yours), windows/docs/ BRIDGE-CONTRACT.md changelog (to see which X1 members exist now).`</mark> 

- <mark>`windows/lib/bridge/fake_*.dart (yours), windows/test/** (all).`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
Onboarding wizard, shell-integration UX, complete fake scenarios + test coverage summary, demo mode
polish, and UI live-check rows. Everything runs with CONDUIT_FAKE=1 and no Rust.
```

###### <mark>`STEPS`</mark> 

<mark>`1. ONBOARDING (W-P3-13): shown on fresh profile (no settings / first run flag in non-secret settings) or "Run setup again": steps as in plan: welcome + privacy explanation (local only, no account/telemetry) → companion check/install offer (manual install with honest unknown-sources guidance + a "choose APK" path via pickFile when contract allows; bundled APK info via capability/appInfo if exposed — if no contract member exists for companion APK info, ask via X1) → Developer options + USB debugging guide (regenerate steps for common OEMs incl. vivo/OriginOS notes from docs/HANDOFF.md) → connect + pair (reuse B4 flows; zero-click offer may appear) → grants checklist (reuse B4 component) → pick look (Pixel / Liquid Glass) → done. Every step skippable back/forward, re-checkable live, never blocks "Continue in demo mode" (switches to CONDUIT_FAKE=demo-like state in dev/demo or explains demo mode availability; on the real app it may allow skipping pairing and land on Home with the honest disconnected state). Never claims a grant is done when not verified.`</mark> 

<mark>`2. SHELL INTEGRATION UX (W-P3-01/02/10 UI): Settings › Integrations (or General): toggles for Explorer "Send to Conduit", Share sheet (only if supported/available; otherwise disabled with "requires MSIX package" explanation), jump list tasks, taskbar overlay icon — driven by shellIntegrationStatus(kind) and setShellIntegrationEnabled(kind, bool); show detail when unavailable. Incoming shell files (incomingShellFiles) can also show in Files/transfers (B5) — provide a global confirmation dialog/route reachable from any screen when the app receives them, with file count/basenames only, Accept -> upload with progress, Decline -> respondToIncomingShellFiles(false). JumpListEvent/SecondInstanceEvent/DeepLinkEvent handling: route tasks/args/deep-links to the matching controller action or screen; unknown -> ignore safely. 3. COMPLETE FAKE SCENARIOS: ensure every scenario in §9.8 exists, has coherent fake behaviour for ALL contract members the UI calls in that scenario (no surprise UnimplementedError/notSupported on a P1/P2 member in a normal scenario), deterministic with advance(), and a documented one-line description. Add a scenario catalog test that constructs each scenario, boots the main controllers, and pumps a frame without exceptions. Include windows10Fallbacks, errorScan, focusAssistQueue, multiPhone, pairing*, etc.`</mark> 

<mark>`4. DEMO MODE: document and wire `flutter run -d windows --dart-define=CONDUIT_FAKE=demo` and scripts/run-windows.ps1 -Fake (Manoj adds the script flag in A8; you document usage in UI.md/README request to Manoj). Demo mode offers an in-app scenario switcher (debug/demo only, e.g. a palette command "Switch demo scenario") that rebuilds AppEnv with another FakeConduitApi — for design reviews; not shipped enabled in release unless the developer says so (document). 5. TEST COMPLETION: summarise tests per screen/controller (coverage map in UI.md or windows/docs/TEST-MAP.md); fill gaps for: Alerts overlay coordinator, Settings all sections, Onboarding, Shell integration dialogs, Remote PC consent, pairing flows, Files/Apps errors, Command palette, Theme Studio, Shortcut editor. Ensure boundary allowlist shrinks further as legacy screens are retired; no new entries. Add `integration_test/fake_flows_test.dart` (Flutter integration test on fake): onboarding skip → Home → Settings look switch → Files browse → Mirror start/stop → Alerts list → Palette. If integration tests cannot run on this machine, ensure they compile via `flutter test integration_test -d windows` only if a Windows host exists; otherwise report not run.`</mark> 

<mark>`6. LITE ONBOARDING/LIVE-CHECK UI ROWS: update windows/docs/WINDOWS-LIVE-CHECK.md UI rows (owned by you) with checks: onboarding skip/complete, shell integration toggles, incoming shell files confirm, palette, theme studio, shortcut conflict, accessibility keyboard-only walk, high DPI layouts. Keep platform rows to Manoj.`</mark> 

<mark>`7. DOCS: UI.md final content for onboarding, integrations, demo mode, test map; PORTING-STATUS rows.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] Onboarding wizard complete, skippable, live re-checks, demo escape; matches plan W-P3-13.`</mark> 

Page **50** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`[ ] Shell integration UX + incoming shell files confirmation + shell event routing implemented, driven by contract status (honest when unavailable).`</mark> 

- <mark>`[ ] Every §9.8 scenario exists, boots, pumps without exceptions, documented; demo scenario switcher works in fake mode only.`</mark> 

- <mark>`[ ] Test map complete; new tests pass; boundary allowlist only shrinks; no generated-code imports in UI.`</mark> 

- <mark>`[ ] Windows-exclusive UI entries (capture/virtual webcam/XInput/proximity/cloud files where applicable) are capability-gated with honest explanation — no dead controls.`</mark> 

- <mark>`[ ] flutter analyze clean; flutter test passes; UI.md, TEST-MAP/UI.md, live-check UI rows, PORTING-STATUS updated.`</mark> 

###### <mark>`VERIFY`</mark> 

- <mark>`cd windows; flutter analyze`</mark> 

- <mark>`cd windows; flutter test`</mark> 

- <mark>`rg "src/rust|rust_lib_conduit_windows|dart:ffi" windows/lib`</mark> 

- <mark>`(if Windows host available) cd windows; flutter test integration_test -d windows   (or report not run)`</mark> 

###### <mark>`STOP AND ASK IF`</mark> 

- <mark>`A P3 UX needs a contract member that does not exist and has not been added via X1 (propose X1; do not fabricate availability).`</mark> 

- <mark>`Demo-mode gating in release builds needs a product decision (default: only when CONDUIT_FAKE is set).`</mark> 

- <mark>`Bundled companion APK info/install needs a contract member (propose X1 with Manoj).`</mark> 

- <mark>`A legacy screen cannot be moved off generated code without a host member that does not exist yet (record in notes + keep allowlist entry with reason; it must be empty by B9).`</mark> 

```
REPORT: S2 + notes + UI.md + live-check rows. Suggested next: B9 (integration polish, legacy retirement,
final QA) once A-track parity is reported.
```

Page **51** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`B9` — Integration polish, legacy retirement, final QA** 

**Owner:** Yashas · **Milestone:** M5–M6 · **Features:** boundary allowlist emptied, final QA, release-notes UI copy, legacy retirement · **Sessions:** 2–3 

```
PROMPT B9 — INTEGRATION POLISH, LEGACY RETIREMENT, FINAL QA (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
You are Track B (Yashas). All screens exist on the contract and the fake. Now retire the inherited legacy
layers (old controllers/stores talking to the old generated bridge), make the boundary allowlist EMPTY,
harden every screen for real-backend use (Manoj's RustConduitApi), and do the final UI QA for release
candidate I2.
```

###### <mark>`READ FIRST`</mark> 

- <mark>`Plan §5.2 (ownership), §8.2 (zero-block), §9.2 boundary rule (allowlist must be empty by B9), §10.2 M5/M6, §11.3–11.5, §13.3, §14.5 docs map.`</mark> 

- <mark>`windows/test/bridge/boundary_allowlist.txt (current entries) and boundary_test.dart.`</mark> 

- <mark>`windows/lib/** full file list with the generated-code import search (rg "src/rust|rust_lib_conduit_windows| dart:ffi" windows/lib).`</mark> 

- <mark>`windows/docs/BRIDGE-CONTRACT.md changelog (final contract state), windows/docs/PORTING-STATUS.md, windows/docs/UI.md, windows/.agents/notes/manoj-notes.md (what is implemented / notSupported on the Rust side), windows/docs/PLATFORM.md.`</mark> 

- <mark>`Inherited legacy files still in the allowlist and any unused old controllers/stores.`</mark> 

###### <mark>`OBJECTIVE`</mark> 

```
Zero UI imports of generated code (empty allowlist), legacy code removed, every screen honest against the
real backend's capability matrix, final QA and golden refresh, release-notes UI copy and a complete UI test
suite — then support I2.
```

###### <mark>`STEPS`</mark> 

<mark>`1. LEGACY RETIREMENT: migrate or delete every remaining legacy file that imports generated code or old bridge types (delete only if unreferenced after migration; keep history in git). Remove dead controllers/ stores from origin/windows that were superseded by the contract controllers. Empty windows/test/bridge/boundary_allowlist.txt (keep the file with a header comment) and confirm boundary_test passes. Do not edit anything under bridge/rust_*.dart or lib/src/rust/**.`</mark> 

<mark>`2. REAL-BACKEND HONESTY MATRIX: read manoj-notes.md/PLATFORM.md for which contract members are implemented vs notSupported on the real backend and what capabilities are true/false per Windows version. Ensure every screen handles: notSupported (explain, hide/deactivate), not paired/offline, permissionDenied, adbNotFound, timeout, cancelled — with copy and a next action. No screen may crash or show a spinner forever on a notSupported call. Add a widget test that injects each FailureCode through FakeConduitApi into the main controllers and asserts an error UI, not an exception.`</mark> 

<mark>`3. ERROR/EMPTY/LOADING AUDIT: go screen by screen (Home, Alerts, Files, Apps, Mirror, Camera, PC Mode, Remote PC, Settings sections, Onboarding, Diagnostics, Palette): every async list has loading/empty/error states; every destructive action confirms; every disabled control has a reason; no raw exception strings leak; no content in logs. Fix what is yours; list what needs Manoj.`</mark> 

<mark>`4. CROSS-SCREEN POLISH: unify terminology (phone, PC, workspace; no "AndroLaunch"; Windows naming — Explorer, Ctrl, tray), spacing/typography consistency across both looks, window resize behaviour, 100%–200% scaling check, narrow window, high contrast, reduced motion, focus restoration after dialogs. Refresh/verify all goldens for both looks with the scenarios that matter (Home, Alerts, Files, Apps, Mirror, Settings, Onboarding) — inspect them.`</mark> 

<mark>`5. FINAL QA RUN (fake + real): run the full fake QA: flutter analyze; flutter test; fake integration test (if Windows host); manual keyboard-only walk; demo mode walk. If a real Windows build with Rust exists on this machine and Manoj's runtime is ready, do a joint smoke (with Manoj's notes) on a test phone only if the developer asks — otherwise mark "awaiting I2 hardware run".`</mark> 

<mark>`6. RELEASE NOTES UI COPY: draft the user-facing Windows release-notes section (new features, both looks, Windows-exclusive features included, known limitations incl. honest unsigned notice and any cut P3 items, where the app stores data, how to uninstall) in windows/docs/RELEASE-NOTES-DRAFT.md for Manoj to merge in I2. No marketing overclaims; every limitation stated.`</mark> 

<mark>`7. DOCS FINAL: UI.md complete (screen map, navigation, design tokens, looks, overlay spec pointer, palette, shortcuts, accessibility summary, demo mode, test map, known limitations). PORTING-STATUS UI rows updated to final statuses. WINDOWS-LIVE-CHECK UI rows complete.`</mark> 

<mark>`8. TESTS: ensure all tests listed in UI.md test map exist and pass; no skipped tests without a reason comment; no tests requiring Rust or a phone.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] boundary_allowlist.txt is empty; boundary_test passes; `rg "src/rust|rust_lib_conduit_windows|dart:ffi" windows/lib` shows only bridge/rust_bridge.dart, bridge/rust_conduit_api.dart and lib/src/rust/**.`</mark> 

- <mark>`[ ] Legacy controllers/files still importing generated code are migrated or deleted; no dead references.`</mark> 

- <mark>`[ ] Every screen handles notSupported/offline/permission/timeout per the real-backend capability matrix; failure-injection widget test passes.`</mark> 

- <mark>`[ ] Error/empty/loading audit complete; destructive actions confirm; disabled controls explain; no raw error strings; no content in logs.`</mark> 

- <mark>`[ ] Goldens refreshed and reviewed for both looks; terminology pass done (no "AndroLaunch").`</mark> 

Page **52** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

- <mark>`[ ] RELEASE-NOTES-DRAFT.md written with honest limitations; UI.md, PORTING-STATUS, live-check UI rows final. - [ ] flutter analyze clean; flutter test passes (report counts); fake integration test result recorded (or "not run — no Windows host"). VERIFY - cd windows; flutter analyze - cd windows; flutter test - rg "src/rust|rust_lib_conduit_windows|dart:ffi" windows/lib - (if Windows host) cd windows; flutter test integration_test -d windows - git status --short ; git diff --stat STOP AND ASK IF - A legacy file cannot be migrated because the real backend lacks the member (record in notes for Manoj; keep the allowlist entry ONLY with a written reason in the PR description — target remains empty by I2). - Real-backend behaviour contradicts the contract semantics (report to Manoj; do not work around in UI). - The release notes need product decisions (feature cut/keep) — ask both developers via notes; do not guess. - I2 hardware run needs a phone or machine you do not have (report and hand off). REPORT: S2 + notes + UI.md + PORTING-STATUS + live-check rows + RELEASE-NOTES-DRAFT. Suggested next: support`</mark> `Manoj's I2 release candidate gate; then post-1.0 work is M7.` 

Page **53** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

### **6. Contract and integration prompts (** **`X1` ,** **`I1` ,** **`I2` )** 

#### **`X1` — Contract Change Request (add-only)** 

**Owner:** either developer · **When:** whenever an `A` or `B` prompt needs a contract member or model field that does not exist yet · **Sessions:** 1 

```
PROMPT X1 — CONTRACT CHANGE REQUEST (add-only) (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
The Bridge Contract v1 (windows/lib/bridge/conduit_api.dart + models.dart, mirrored in windows/docs/
BRIDGE-CONTRACT.md) is frozen. Changes are ADD-ONLY and logged in the changelog (plan §9.7). You are the
developer who needs the addition; the other developer must be able to implement it in their track within
one day. Breaking changes (rename/remove/change type or meaning/default) are NOT allowed in the 1.x series —
if you think one is needed, stop and ask the developer.
```

###### <mark>`CHANGE REQUEST`</mark> 

- <mark>`Requested by: <Manoj | Yashas>   Date: <YYYY-MM-DD>`</mark> 

- <mark>`Prompt/feature that needs it: <e.g. A7 W-P3-11 / B6 capture UI>`</mark> 

- <mark>`What is missing (1–3 sentences):`</mark> 

- <mark>`Proposed exact addition(s) — Dart signatures / model fields / enum values with defaults:`</mark> 

- <mark>````dart`</mark> 

- <mark>`// e.g. in models.dart class ScreenCaptureRequest { ... }`</mark> 

- <mark>`// e.g. in conduit_api.dart under D15 Future<ScreenCaptureState> startScreenCapture(ScreenCaptureRequest request);`</mark> 

```
  ```
```

- <mark>`Why it cannot be done with existing members (be specific):`</mark> 

- <mark>`How the OTHER track implements it without waiting: Fake behaviour/scenario vs Rust behaviour/notSupported, capability flag involved (must be honest).`</mark> 

- <mark>`Breaking? Must be NO — confirm types are new/additive, optional named params have defaults, new fields are nullable or defaulted, new enum values are documented as "treat unknown as fallback".`</mark> 

```
STEPS
```

<mark>`1. READ: plan §9.3, §9.6, §9.7; windows/lib/bridge/conduit_api.dart + models.dart; windows/docs/ BRIDGE-CONTRACT.md changelog; the feature's "Done when" in plan §7.`</mark> 

<mark>`2. Verify the addition is truly needed and minimal (one member/field if possible). Prefer an existing pattern (same naming, same failure semantics, same stream/snapshot pattern).`</mark> 

<mark>`3. Edit (both developers may edit these three shared files for an X1 PR, add-only, nothing else in the PR):`</mark> 

- <mark>`windows/lib/bridge/models.dart — add types/fields; new fields nullable or with defaults; update equality/copyWith.`</mark> 

- <mark>`windows/lib/bridge/conduit_api.dart — add member(s) with doc comments naming the plan ID and model.`</mark> 

- <mark>`windows/docs/BRIDGE-CONTRACT.md — mirror the change + append a changelog row:`</mark> 

- <mark>`| <date> | v1.0+ | <one-line change> | <author> | <reason> | <Rust: not done/pending/done> | <Fake: ...> |`</mark> 

<mark>`4. Implement the addition in YOUR track immediately:`</mark> 

- <mark>`Yashas: FakeConduitApi + scenario + test (deterministic).`</mark> 

- <mark>`Manoj: RustConduitApi + FRB API + host implementation or honest notSupported + capability false until implemented; test for mapping.`</mark> 

<mark>`5. Leave the other track's implementation to them; mark the changelog column "pending" for them and put a line in your notes file under "For the other track". Do not edit the other track's files.`</mark> 

<mark>`6. Run: cd windows; flutter analyze ; flutter test ; (if Rust changed) cargo test --manifest-path windows/rust/Cargo.toml. Report.`</mark> 

<mark>`7. Tell the developer exactly what the other track must do (one sentence in the report).`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] Add-only (no renames/removals/type changes); defaults/nullable keep both implementations compiling. - [ ] Changelog row added with both columns honest.`</mark> 

- <mark>`[ ] Your track's implementation + test done; other track's TODO stated in report/notes.`</mark> 

- <mark>`[ ] flutter analyze + flutter test pass; Rust gates pass if touched.`</mark> 

###### <mark>`STOP AND ASK IF`</mark> 

- <mark>`The change would be breaking or would change a default/meaning.`</mark> 

- <mark>`You need a new FailureCode — allowed add-only, but state how UI treats unknown codes (fallback copy).`</mark> 

- <mark>`You are unsure which track owns the new model's semantics (both developers should agree first).`</mark> 

```
REPORT: S2 + notes + changelog. Suggested next: continue the prompt that needed the change.
```

Page **54** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`I1` — M3 integration day: first real phone on Windows** 

**Owner:** either developer (joint) · **Milestone:** M3 · **Gate:** P1 exit · **Sessions:** 1 (run jointly / on the same machine if possible) 

```
PROMPT I1 — M3 INTEGRATION DAY: FIRST REAL PHONE ON WINDOWS (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
Both tracks report P1 complete: Manoj has host foundation, FRB v1/RustConduitApi P1 subset, scrcpy manager
and shell services; Yashas has P1 screens on FakeConduitApi with tests. Now prove the P1 loop on a real
Windows 11 machine with the built app and a real paired phone. This is a verification-and-fix day, not a
feature day. Remember the live-testing safety rules (plan §11.4) and the paired-phone-only adb rules.
```

```
READ FIRST
```

```
- Plan §7.3 (P1 table), §10.2 M3, §11.1, §11.4, §12 (selected risks), §13.3.
- windows/docs/PORTING-STATUS.md (statuses), windows/docs/WINDOWS-LIVE-CHECK.md (rows), windows/docs/
  PLATFORM.md, windows/docs/UI.md, notes files of both developers.
- windows/scripts/test-windows.ps1 (or the commands in §11.1), windows/scripts/build-windows.ps1.
```

###### <mark>`OBJECTIVE`</mark> 

```
Walk the P1 golden path on the installed/zipped build against the real phone, record every result in
WINDOWS-LIVE-CHECK.md (never any content/serials), fix defects you own, and give a go/no-go for moving to
P2 with a written exception list for anything not verified.
```

###### <mark>`STEPS`</mark> 

<mark>`1. PRE-FLIGHT: confirm clean branch/worktree, note commit ids. Resolve the phone serial with windows/scripts/phone-serial.ps1 (never bare adb; never print the serial in the report). Confirm the phone is not the PC's internet source (ask the developer; if it is, do not toggle Wi-Fi/data/tethering/ airplane mode or reboot).`</mark> 

<mark>`2. GATES: run the automated gates from plan §11.1 (root cargo test, windows Rust workspace tests, flutter analyze, flutter test, build-windows.ps1 -Zip). Record counts.`</mark> 

<mark>`3. INSTALL & LAUNCH: install the build (or run the zip). Verify: app launches, no console windows flash, single instance, tray icon appears, window chrome/DPI okay.`</mark> 

<mark>`4. P1 GOLDEN PATH (record each row: pass/fail/blocked + date + build):`</mark> 

- <mark>`a. Pair the phone over USB (code pairing; QR if available). Verify credential stored (restart app → still paired) and nothing secret in logs.`</mark> 

- <mark>`b. Connect over USB; Home shows honest route/phase; telemetry updates.`</mark> 

- <mark>`c. Alerts: real notification appears in the in-app/native overlay without stealing focus; dismiss action; call panel if a call can be triggered safely; no Windows content toast in Action Center.`</mark> 

- <mark>`d. Clipboard text both ways; verify Win+V history and cloud clipboard do NOT capture the phone text (exclusion formats); copy from phone shows metadata feedback only.`</mark> 

- <mark>`e. Files: browse /sdcard, download a file (with a space/Unicode name), upload a file, cancel a transfer, delete requires confirm and root protection blocks protected roots.`</mark> 

- <mark>`f. Apps: list, launch an app, force-stop, app info; install an APK if available.`</mark> 

- <mark>`g. Mirror: start over USB (no console window), control works, rotation/screen off toggle, recording start (record flag)/stopRecording(sessionId) yields a playable file; camera start/stop if hardware`</mark> 

   - <mark>`allows.`</mark> 

- <mark>`h. Wi-Fi failover: with Wi-Fi pairing set, unplug USB → route switches within 15 s without losing the session (if the phone is not the PC's uplink; otherwise record blocked).`</mark> 

- <mark>`i. Restart app: state returns; no orphan scrcpy/adb processes after stop/kill.`</mark> 

<mark>`5. FIXES: for each failure decide owner by file ownership (plan §8.1). Fix your own files now with tests; if the failure is in the other track, write a precise repro + log excerpt (no content) in the notes file for the other developer. Do not edit the other track's files. Re-run affected checks after fixes. 6. OUTCOME: update WINDOWS-LIVE-CHECK rows (your own rows only), PORTING-STATUS statuses, notes files. Write a short "I1 outcome" block in both notes files: pass/fail per item, exception list with reasons, go/no-go for P2, top 5 defects with owners. If a P1 item cannot be verified (e.g. no hardware), mark blocked and state what is needed — do not claim pass.`</mark> 

###### <mark>`ACCEPTANCE`</mark> 

- <mark>`[ ] Automated gates green (actual counts recorded).`</mark> 

- <mark>`[ ] Every P1 item from §7.3 has a live row: pass, or fail/blocked with a written exception + owner.`</mark> 

- <mark>`[ ] No invariant violation observed; if one is found it is fixed or recorded as a release blocker.`</mark> 

- <mark>`[ ] Notes files + PORTING-STATUS + live-check updated; I1 outcome block written.`</mark> 

- <mark>`[ ] No secrets/serials/content recorded anywhere.`</mark> 

###### <mark>`STOP AND ASK IF`</mark> 

- <mark>`The developer's phone is the PC's internet connection and a check would require toggling connectivity. - A fix needs a shared-crate change (plan §14.4 sign-off) or an X1 contract change (use X1). - A P1 defect is architectural (needs a decision, not a patch) — record and ask before rewriting.`</mark> 

```
REPORT: S2 + the I1 outcome block in both notes files. Suggested next: A6/A5/A3-P2 for Manoj, B4/B6/B7 for
Yashas, per the exception list.
```

Page **55** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`I2` — M6 release candidate gate** 

**Owner:** Manoj leads, Yashas verifies · **Milestone:** M6 · **Gate:** 1.0 release candidate · **Sessions:** 1–2 

- `PROMPT I2 — M6 RELEASE CANDIDATE GATE (Constitution S0 + S1 apply)` <mark>`CONTEXT M5 is reported complete: P1/P2 implemented and tested, P3 Ship items implemented or explicitly cut, P3 gated spikes recorded. Now produce and verify the 1.0 release candidate: versioned installer + portable zip, green CI, clean-machine install → onboarding → pair → daily loop → uninstall, privacy inspection, docs and release notes. This is a gate: unverified claims block release. READ FIRST - Plan §10.3 (release criteria), §10.4 (cut order), §13 in full (versioning, artifacts, pipeline, checklist), §11.1–11.5, §12 risk register, §14.5 docs map. - windows/docs/PORTING-STATUS.md (final statuses), windows/docs/WINDOWS-LIVE-CHECK.md, windows/docs/PLATFORM.md, windows/docs/UI.md, windows/docs/PERF.md, windows/docs/DECISIONS.md, windows/docs/RELEASE-NOTES-DRAFT.md, both notes files. - .github/workflows/ci.yml + release.yml (Windows jobs), windows/scripts/*.ps1, windows/windows/installer/ conduit.iss, windows/pubspec.yaml. OBJECTIVE Build the RC artifacts, run the full automated + live checklist, verify privacy and uninstall cleanliness, confirm every release criterion is met or explicitly waived by both developers, and publish the release checklist result + release notes draft. STEPS 1. CI + GATES: confirm CI is green on the release commit (all jobs). Locally run the full gate list from plan §11.1 (record actual outputs/counts): root cargo test --workspace; windows Rust tests; host cross-check; flutter analyze; flutter test; build-windows.ps1 -Zip; build-windows.ps1 -Installer (if Inno Setup present; else record not run and say who will run it). 2. VERSION STAMPING: verify exe file version, About screen, installer name, zip name and tag all agree (build-windows.ps1 -Version <tag>). Check public API/contract version (conduitApiVersion 1) unchanged. 3. ARTIFACT INSPECTION: unzip the portable zip in a temp dir and list contents: exe, DLLs, scrcpy bundle, LICENSE + third-party notices, no debug symbols, no test fixtures, no .agents notes, no secrets, no logs. Compute SHA256SUMS.txt for installer + zip. Record sizes. 4. CLEAN WINDOWS 11 VM / FRESH PROFILE TEST (if a VM or clean profile is available; otherwise record exactly what was done on the dev machine with a new local user profile and note the gap): - Install per-user (no admin prompt) → shortcut AUMID correct → launch → onboarding runs. - Pair a phone (zero-click USB or code), complete grants checklist honestly, pick look. - Walk the P1 + P2 happy path (connect, alerts overlay no-focus, clipboard both ways + Win+V check, files upload/download, apps, mirror + recording, PC Mode basic, Remote PC consent/stop, tray/hotkeys/ jump lists, diagnostics copy sanitized). - Uninstall (a) keeping data and (b) removing data: no leftover startup entry, shortcut, shell verb, sync root, scheduled task, running process; when data removed, credentials/settings/cache gone. - Windows 10 22H2 smoke (if available): core loop only; capability-gated features honest. 5. PRIVACY AUDIT: run the app through the happy path, then inspect %APPDATA%\Conduit, %LOCALAPPDATA%\Conduit (settings, logs, cache) and Action Center: no notification text, OTPs, clipboard contents, file contents, session keys, pairing secrets, serials, tokens. Copy diagnostics → verify sanitized (no serials/IPs/ usernames). Generic system toast (if enabled in test) contains no phone content. Fix/flag any finding. 6. LIVE CHECK COMPLETION: every required row in WINDOWS-LIVE-CHECK.md is pass or documented accepted limitation approved by both developers. List any remaining fails with severity and decision. 7. RELEASE CRITERIA CHECK (plan §10.3 + §13.3): produce a checklist table in the report (and in PORTINGSTATUS.md or docs/RELEASE-CHECKLIST.md) with criterion | status | evidence (command/row/artifact). P3 Ship items done or hidden behind capability flag with a written cut note; gated/stretch results recorded. PERF.md numbers present. Docs complete (README, windows/README, PORTING-STATUS, PLATFORM, UI, DECISIONS, live-check, release notes). 8. RELEASE NOTES: finalize the Windows section (features, both looks, Windows-exclusive items included, known limitations, data locations, uninstall, unsigned notice if signing secrets absent). Prepare tag instructions and the manual dispatch steps; do NOT tag/push/publish without the developer's explicit instruction in this session. 9. SIGN-OFF: record both developers' sign-off (names/date) in the report and PORTING-STATUS when all is met. If any criterion fails, output NO-GO with the blocker list and owners. ACCEPTANCE`</mark> 

- <mark>`[ ] CI green on release commit; local gates recorded with actual outputs.`</mark> 

- <mark>`[ ] Installer + zip + SHA256SUMS produced and version-consistent; contents inspected (no secrets/notes/ fixtures; licenses present).`</mark> 

- <mark>`[ ] Clean-profile install → onboarding → P1/P2 path → uninstall (both modes) verified or gaps explicitly recorded with a decision.`</mark> 

- <mark>`[ ] Privacy audit passed (no content in app data/logs/Action Center; diagnostics sanitized).`</mark> 

- <mark>`[ ] All WINDOWS-LIVE-CHECK required rows pass or have accepted limitations; release-criteria checklist complete with evidence.`</mark> 

- <mark>`[ ] Release notes finalized; tag/publish instructions ready; nothing pushed/tagged unless explicitly asked.`</mark> 

Page **56** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

|`- [ ] GO or`|`NO-GO recorded with blockers/owners.`|
|---|---|
|`VERIFY`||

- <mark>`cargo test --workspace - cargo test --manifest-path windows/rust/Cargo.toml - cargo check --manifest-path windows/rust/host/Cargo.toml --target x86_64-pc-windows-msvc - cd windows; flutter analyze ; flutter test - cd windows; powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Zip -Version <tag> - cd windows; powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Installer -Version <tag> - windows\rust\target\release\conduit-cli.exe doctor - (manual) install/uninstall/privacy checks as above; record in WINDOWS-LIVE-CHECK/RELEASE-CHECKLIST. STOP AND ASK IF - Any release criterion fails and the fix needs a scope change or cut decision (both developers decide). - Signing secrets are absent (ship unsigned with notice? ask the developer; never commit secrets). - A privacy finding is found (fix before release; do not waive without explicit developer sign-off). - Tagging/publishing is desired (only on explicit developer instruction). REPORT: S2 + release-criteria checklist + GO/NO-GO + release notes. Suggested next: publish release per`</mark> `developer's instruction; M7 backlog (gated/stretch P3) follows.` 

Page **57** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

### **7. Prompt index and dependency map** 

#### **7.1 Index** 

|**Prompt**|**Owner**|**Milestone**|**Required inputs (besides**<br>**S0/S1 + plan)**|**Produces**|
|---|---|---|---|---|
|`Z0`|Either (once)|M0|`origin/windows`|`win/bootstrap` branch: `windows/` + plan docs + CI Windows<br>job|
|`A0`|Manoj|M1|Bootstrapped`windows/`|`PORTING-STATUS.md` gap table, `check-toolchain.ps1`,<br>`phone-serial.ps1`,CI windows jobs, docs, privacy scan|
|`B0`|Yashas|M1|Plan §9 (does not need A0)|`conduit_api.dart`,`models.dart`, `FakeConduitApi`,<br>scenarios, factory, boundary test + allowlist,`BRIDGE-`<br>`CONTRACT.md`|
|`A1`|Manoj|M2|A0; B0 contract names|`conduit_host`:prefs, creds (CNDW), adb, proc/job objects,<br>clipboard exclusions, sanitized logs, APK asset|
|`A2`|Manoj|M2–M4|A0; core LAN/BLE protocol|adapters, gateway, mDNS, endpoints, cable binding, WinRT BLE|
|`A3`|Manoj|M2–M3|A1;**B0 contract files**|FRB API v1 over current`conduit-ffi`, `RustConduitApi`<br>(P1/P2-core), tests|
|`A4`|Manoj|M2–M5|A1; B3 overlay spec (can<br>start with neutral tokens)|event-loop, monitors/DPI, single instance, tray, hotkeys,<br>dialogs, overlay host, Focus Assist, power, SMTC, generic toast<br>enum|
|`A5`|Manoj|M3–M4|A1, A3|scrcpy bundle verify, args builder, session manager, recording,<br>camera, wireless arm, ADB bridge 127.0.0.1|
|`A6`|Manoj|M4|A4, A5; Yashas PC Mode UI<br>split|PC Mode host, app windows, Game Mode launch, levels, multi-<br>monitor/DPI|
|`A7`|Manoj|M4–M5|A5, A6|Remote PC baseline + GPU, capture/record, MF decode spike,<br>WASAPI, surfaces host, webcam spike|
|`A8`|Manoj|M5–M6|A1–A7 (for diag/perf)|`conduit-cli`,diagnostics, installer/zip versioning, release<br>workflow, PERF.md, MSIX spike|
|`A9`|Manoj|M5|A1, A2, A4, A8|Send-to-phone, ShellIntegration status, jump<br>lists/overlay/thumb bar, Hello vault, Cloud<br>Files/XInput/proximity/Share spikes|
|`B1`|Yashas|M2|B0|tokens/looks, shell, navigation, controllers, settings frame, fake<br>boot, UI.md|
|`B2`|Yashas|M2–M5|B1|Home, telemetry, Now Playing, quick actions, Send to Phone,<br>handoff/share cards, power/SMTC settings|
|`B3`|Yashas|M2–M5|B1|Alerts, calls, OVERLAY-SPEC, overlay coordinator, Focus Assist<br>policy, generic toast setting|
|`B4`|Yashas|M2–M5|B1, B2/B3 controls|pairing flows, roster, all Settings sections, setup/grants, vault,<br>BLE/proximity UI, diagnostics UI|
|`B5`|Yashas|M2–M5|B1|Files, transfers, incoming shell files confirm, Cloud Files status,<br>Apps|
|`B6`|Yashas|M2–M5|B1; A6 split note for PC<br>Mode UI|Mirror, Camera, wireless/ADB cards, PC Mode UI, Game Mode,<br>Remote PC consent, capture/virtual cam/XInput gating,<br>surfaces|
|`B7`|Yashas|M4|B1, B2–B6|command palette (Ctrl+K/Ctrl+F/Ctrl+R), Theme Studio,<br>shortcut editor, accessibility pass|
|`B8`|Yashas|M4–M5|B2–B7|onboarding AG, shell integration UX, complete fake scenarios,<br>demo mode, test map, UI live-check rows|

Page **58** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

|**Prompt**|**Owner**|**Milestone**|**Required inputs (besides**<br>**S0/S1 + plan)**|**Produces**|
|---|---|---|---|---|
|`B9`|Yashas|M5–M6|all B; manoj notes|empty allowlist, legacy retirement, honesty matrix, final<br>QA/goldens, release-notes draft|
|`X1`|Either|any|—|add-only contract change + changelog + own-track<br>implementation|
|`I1`|Either/both|M3|A0–A5, B0–B6, real phone +<br>Windows 11|P1 live verification, I1 outcome, go/no-go for P2|
|`I2`|Manoj leads|M6|all A/B|RC artifacts, release checklist, GO/NO-GO, release notes|

#### **7.2 Dependency map** 

```
Z0 (either)
 ├─► A0 ──► A1 ──► A3 ──► A5 ──► A6 ──► A7 ──► A8 ──► A9
 │            │      ▲      │      │      │
 │            ├─► A2 ┘      │      └──► (A8 needs all)
 │            └─► A4 ───────┴───────────────────────────► (A9 needs A1,A2,A4,A8)
 │
 └─► B0 ──► B1 ──► B2 ──► B3 ──► B4 ──► B5 ──► B6 ──► B7 ──► B8 ──► B9
              │                                   ▲
              └───────────────────────────────────┘ (B2–B6 can be reordered; B4 needs B2/B3 controls)
Cross-track only via the frozen contract:
 B0 ◄────────────► A3 (contract files are the interface; A0 reviews contract from Rust side)
 B3 OVERLAY-SPEC ─► A4 (host renders it; A4 can start with neutral tokens)
 B6 PC Mode UI split ◄─► A6 (who draws taskbar/start; wait for note)
 B9 ◄── manoj-notes.md (real-backend capability matrix)
 I1 needs P1 halves from A + B;  I2 needs everything.
```

**Recommended parallel work sequence** (one prompt per session; alternate if you like): 

|**Week (indicative)**|**Manoj (Track A)**|**Yashas (Track B)**|
|---|---|---|
|Day 0|`Z0`|`Z0`(verify)|
|Week 1|`A0`|`B0`|
|Weeks 2–3|`A1`→`A2`(first half) →`A3`(sessions 1–2)|`B1`→`B2`→`B3`|
|Weeks 4–5|`A3`(sessions 3–4) →`A4`(sessions 1–2) →`A5`|`B4`→`B5`→`B6`(first half)|
|End week 5|`I1`(joint)|`I1`(joint)|
|Weeks 6–8|`A2`(rest) →`A4`(session 3) →`A5`(rest) →`A6`→`A7`<br>(first half)|`B6`(rest) →`B4`(rest) →`B7`|
|Weeks 9–11|`A7`(rest) →`A8`→`A9`|`B8`→ `B2/B3`polish →`B9`(start)|
|Weeks 12–13|`A8`(rest) →`I2`|`B9`(finish) →`I2`|

Page **59** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

### **8. Troubleshooting prompts** 

Use these short prompts when a session or a gate goes wrong. They assume S0 + S1 (paste S1 first, then the block). They do not replace the main prompts; run the relevant main prompt again after the problem is fixed. 

#### **`T-DIAG` — A gate is red and you do not know why** 

```
TROUBLESHOOTING T-DIAG — RED GATE (Constitution S0 + S1 apply)
```

```
CONTEXT
```

```
<which command> fails: <paste the failing output, removing anything that looks like personal data>.
```

- <mark>`STEPS 1. Identify the layer: shared crates / windows Rust workspace / FRB codegen / Flutter Dart / build script / runner C++ / CI YAML. Do not change code yet.`</mark> 

<mark>`2. Read the smallest relevant files; reproduce the failure once if fast. Check whether it is a stale generated file, version skew (FRB 2.13.x, Flutter pin), missing tool (MSVC, CMake, Inno Setup), or a real code bug.`</mark> 

<mark>`3. If it is environmental: record the missing tool and the exact install step; do not edit code to work around it.`</mark> 

<mark>`4. If it is a real bug in your files: fix the root cause minimally and re-run the failing command plus the gates that cover the touched area. If it is in the other track's files: do NOT edit them; write a precise repro in your notes under "For the other track" and continue with something else.`</mark> 

<mark>`5. Check `git status` to make sure no generated/build output is about to be added or a stray file from the other track was touched.`</mark> 

```
REPORT: S2 — include root cause, the fix, the exact command output after the fix, and which gates remain red.
```

Page **60** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`T-CONTRACT` — A contract member is missing, ambiguous or looks wrong** 

|`TROUBLESHOOTING T-CONTRACT — CONTRACT GAP (Constitution S0 + S1 apply)`|
|---|
|`CONTEXT`|
|`In prompt <ID> I need <capability>. The contract has <member(s)> but <what is missing/wrong>.`|
|`STEPS`|
|`1. Re-read plan §9.6 (the domain) and §9.7 (add-only rule) and windows/lib/bridge/conduit_api.dart +`<br>`models.dart + windows/docs/BRIDGE-CONTRACT.md changelog. Check the changelog: maybe it was already added.`<br>`2. If a member exists that solves it: use it; do not add another.`|
|`3. If an addition is needed: do NOT edit the shared files inside a normal prompt. Write the complete X1`<br>`block (see prompt X1) into your notes file under "Contract requests pending", with exact Dart signature`<br>`and model shape, and tell the developer in the report. If the developer asks you to proceed, run prompt X1.`<br>`4. If the member looks semantically wrong: stop and ask the developer; do not reinterpret silently.`|

```
REPORT: S2 — why the existing contract cannot do it, exact proposed addition, what the other track must do.
```

Page **61** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`T-FAKE` — Fake and core disagree / a screen breaks only with one of them** 

```
TROUBLESHOOTING T-FAKE — FAKE VS REAL MISMATCH (Constitution S0 + S1 apply)
```

###### <mark>`CONTEXT`</mark> 

```
<screen/flow> works with FakeConduitApi but fails with RustConduitApi (or vice versa): <behaviour, no
content/secrets in the description>.
```

###### <mark>`STEPS`</mark> 

<mark>`1. Re-read plan §9.3–9.4 (ordering: subscribe then snapshot; sequence; coalescing; errors) and the domain’s Dn signature. Check stream ordering, initial snapshot, error type and enum mapping first.`</mark> 

<mark>`2. Reproduce the Rust side via the narrowest path (conduit-cli / small test / logs with content removed) or ask Manoj for a Rust-side test result via the notes file.`</mark> 

<mark>`3. Determine the truth from the contract + plan §9: if the contract is ambiguous, use T-CONTRACT to propose clarification; if one implementation deviates, fix the side you own (Yashas: fake/UI; Manoj: Rust mapping) and add a test that pins the agreed behaviour.`</mark> 

<mark>`4. Never change the shared contract semantics inside this troubleshooting session.`</mark> 

```
REPORT: S2 — which side deviated, evidence, fix + test, contract clarification request if any.
```

Page **62** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

Conduit for Windows — Master Prompt Pack 

**Doc 2 of 2** 

#### **`T-HANDOFF` — End the session cleanly when running out of context** 

```
TROUBLESHOOTING T-HANDOFF — SESSION HANDOFF (Constitution S0 + S1 apply)
```

- <mark>`CONTEXT The session is ending before the prompt is complete (context/compaction/time). Do not start new work. STEPS 1. Stop editing. Run `git status --short` and list changed files.`</mark> 

```
The session is ending before the prompt is complete (context/compaction/time). Do not start new work.
```

<mark>`2. Update your notes file (S3): current state, what was verified, what is half-done (file + exact next action), contract requests pending, blockers. 3. In the other developer's notes file section "From <your name>" (append a short line ONLY in the notes folder, which is git-ignored) state anything they need to know. 4. Post the S2 report with Outcome = "partially done", the exact place to resume, and remaining gates not yet run. Do not claim any command you did not run.`</mark> 

```
REPORT: S2 + resume instructions. Next session: paste S1 + the same prompt with "continuing session N".
```

_End of Doc 2 — Conduit for Windows: Master Prompt Pack (v1.0, 2026-12-28). Doc 1:_ _<mark>`Conduit-Windows-PortMaster-Plan.md` .</mark>_ 

Page **63** of **63** 

Conduit v2 · Windows Port · Master Prompt Pack 

