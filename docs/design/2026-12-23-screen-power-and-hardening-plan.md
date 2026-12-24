# Screen power, reliability and UX polish: phased plan (2026-12-23)

Status: **approved 2026-12-23. Phase 0 done (1a). Phase 1 done and verified live (1b, 1c). Phase 2 done and verified live (1d). Next: Phase 3.**

Goal: while mirroring, a double-tap (on the phone) or double-click (on the mirror) on the home screen turns off
only the phone's panel. The phone stays unlocked and the mirror stays live. The screen toggle works in both
directions, every time. Quitting the mirror or PC Mode
always leaves the phone's screen on. Then harden the connection and polish the UX.

## 1. What is known

| # | Finding | Evidence | Confidence |
|---|---|---|---|
| A | Double-tap puts the phone to sleep; it is not a panel-off | Three sleeps on 2026-12-23, all `power_sleep_requested` reason 0, `mLastSleepReason=application` (not power button, not timeout) | measured |
| B | The caller is vivo's launcher | It holds `DEVICE_POWER`; the AOSP double-tap settings are off | **inferred**, confirm in Phase 0 |
| C | The phone is *locked* about 0.45 s after the sleep request | `deviceLocked=true` in all three events | measured |
| D | "Off" then "on" reaches the phone at least sometimes | scrcpy server log: off 19:42:32, on 19:42:38, off 19:42:43 | measured |
| E | Starting a mirror with "Turn Screen Off" enabled never sets `PhoneScreenPower.isOff`, so the first shortcut press sends "off" to a dark panel | No launch-path write to the flag; `PhoneQuickActions.toggleScreenOff` flips the flag blindly | proven by reading |
| F | The flag is never reconciled with the phone (signals are fire and forget) | `ScrcpySessionManager.setPhonePanel` returns `kill() == 0` | proven by reading |
| G | After "on", the panel may stay dark although scrcpy reports success | Fits the user's report, D, and the old P8 S2 note ("did not come back cleanly") | **hypothesis**, test in Phase 0 |
| H | The mirror dies when the tunnel drops | 20:04:59: `phoneUnreachable` and scrcpy teardown in the same second; no Mac sleep logged then | measured once |
| I | Conduit Input is switched off on the phone again | Missing from `enabled_accessibility_services` | measured, cause open (10.7i lead) |
| J | Quitting the mirror does not light the panel | The user's report. scrcpy's cleanup logged "Restoring display power" at 20:05:02, using the same call as "on" in D, so this supports G | reported; cause open |
| K | Conduit never checks the screen on exit | Mirror: `mirrorSessionChanged` assumes scrcpy restored it. PC Mode: `finishSession` runs `power-reset 0` only when its journal says Conduit turned the screen off, and `.idle` clears `isOff` even when the restore failed | proven by reading |
| L | Neither exit path wakes a phone that is asleep | scrcpy's cleanup skips a sleeping phone; `power-reset` changes display power, not sleep | read in code; confirm in Phase 0 |

C rules out the obvious fix for the double-tap, "notice the sleep, wake the phone, turn the panel off": by then
the lock screen is up. The sleep has to be **prevented**.

## 1a. Phase 0 results (2026-12-23, V2437, bundled scrcpy, user watching the glass)

| Test | Result |
|---|---|
| Panel off / on by signal, twice, watched | Server logs "turned on", SurfaceFlinger says `powerMode=On`, **the glass stays black** (G, J proven) |
| `power-reset 0`, then a wake key | Still black |
| `cmd display power-off 0; cmd display power-reset 0` in one call | **Lit**, unlocked, mirror live, 648 ms over the bridge |
| Mirror quit with the panel dark | "Restoring display power" logged, still black. The same off + reset pair then lit it |
| Phone asleep, wake key | Lit, on the lock screen |
| Double-click on the mirror's home screen | Sleep, reason application (B confirmed) |
| The launcher's switch | `settings system vivo_dblclick_to_off_screen` (1 = on). The launcher obeys a shell write at once: 1 locks, 0 does nothing |
| Panel dark, double-tap on the glass | No touch events, but the touch driver sends `KEY_WAKEUP` (readable with `getevent` as shell). Android ignores it because it is awake |

Consequences:
- `powerMode` cannot tell a lit panel from a black one, so Conduit must remember that the panel was turned off
  (scrcpy's own output is the source) and always follow scrcpy's "on" with the off + reset pair.
- Double-tap: set the launcher switch to 0 while mirroring (journaled, restored) and do our own detection. On the
  glass, `KEY_WAKEUP` while dark means "turn the panel back on".

## 1b. Phase 1, first build: withdrawn (2026-12-23)

Live: 10 of 10 shortcut presses, relight on quit and the first press after a dark start all worked. Then quitting the
mirror on a *sleeping* phone hung it, and Android's watchdog restarted its system process. Cause, from the watchdog
dump: `cmd display power-off/power-reset` ran 187 ms after the wake key and deadlocked with vivo's own screen-on step.
Any `cmd display power-*` that overlaps a display state change can do this, PC Mode's Screen Off included.

New rules for Phase 1:
- Never send a display power command within a sleep / wake transition. A sleeping phone gets the wake key and nothing else.
- First look for a relight that does not use that command at all (candidate: a brightness nudge after scrcpy's "on").
  Only if none works, keep the pair, and only on a phone that has been awake and settled.
- The state logic, confirmation and tests stay; only the relight step changes.

## 1c. Phase 1 as shipped (2026-12-23)

- **Relight = a held brightness step.** After scrcpy's "on", `screen_brightness` moves by 1 for 0.4 s and back. Measured:
  no step, black; an instant step, black; a held step of 1 or 16, lit; also with automatic brightness. About 0.8 s in
  all, and the user's level is put back. This writes the phone's brightness setting for a moment on every relight.
- **The phone decides** (`PhoneShellCommand.lightScreen`, one shell call): asleep, only the wake key; awake, wait for the
  panel to have power, then the step. The mirror sends no `cmd display power-*` at all.
- **PC Mode and the shortcut without a mirror** still use `cmd display power-*`. Each command now waits on the phone until
  the last sleep and wake are 5 s old, and every wake, relight and power command shares one lane
  (`PhoneScreenPower`). This narrows the deadlock window; it cannot rule out a power key pressed in the same instant.
- `PanelPower` (pure) holds the state; `MirrorPanelController` carries it out; scrcpy's own log lines confirm "off".

| Live check, through the app | Result |
|---|---|
| Shortcut, about 10 presses, slow and fast | pass |
| Quit the mirror with the panel dark | lit |
| Quit the mirror with the panel dark and the phone asleep (the freeze) | lock screen, responsive |
| PC Mode: off, on, off, quit | pass |
| Quit Conduit with the panel dark | lit |
| New watchdog records / display power commands from the mirror | 0 / 0 |

Not checked live: the link dropping while the panel is dark (it relights on reconnect), and the counts are fewer than
the 20 of 20 and 10 of 10 this plan asks for.

## 1d. Phase 2 as built (2026-12-24)

**Decided with the user:** like vivo Office Kit, the mirror takes the double-tap setting over by itself. While mirroring, a
double-tap on the home screen (on the glass or in the mirror) switches only the panel. Not mirroring: unchanged.

**The phone holds the setting, not the Mac.** `PhoneShellCommand.holdDoubleTap` runs on the phone for as long as the mirror
does. It writes `vivo_dblclick_to_off_screen` = 0, prints `HELD`, reports gestures, and writes 1 when its connection ends for
any reason: mirror closed, Conduit quit or crashed, link lost. (The first design had the Mac write 1. On this phone the link
is refused for hours at times, and the user's own setting would have stayed off that long.) The Mac keeps a record of the
phone's serial number only for what the phone cannot repair: a killed watcher or a restart. It is written before the phone is
touched and cleared only after the setting reads 1, so a leftover 0 is never taken for the user's choice. A setting the user
keeps off is never touched, and other brands (`null`) are left alone.

**The phone also decides what counts.** Its touches never leave it; only `TAP2` and `WAKE` do.
- Two short, still taps in one place, timed by the kernel's stamps (lines arrive up to 0.46 s late over the bridge).
- The home screen must be in front when the first tap lands **and** 0.3 s after the second lifts. One check is not enough: two
  quick taps on a back arrow leave an app, and two on an icon open one. The Mac would ask too late to tell. The first check
  costs about 40 ms on the phone, so only a touch after a 0.35 s rest gets one; typing and playing do not.
- Home in front means `mCurrentFocus` and `mFocusedApp` both name `com.bbk.launcher2.Launcher`. vivo prints
  `Window{... Launcher type=1 }`. An open shade takes the focus, so a tap there does nothing.
- Dark glass sends `KEY_WAKEUP` and no touches. So `WAKE` lights the panel, and `TAP2` proves the glass is lit even when
  Conduit believes it is dark (the power button lights it and scrcpy says nothing).

**In the mirror** the scrcpy patch only logs `Conduit: double click`, when the second click is released, if it was short and
stayed put. The clicks themselves are never held back. It must flush: a pipe is fully buffered, and without that the line only
arrived when scrcpy ended. Clicks in a Flex Display mirror are ignored; that is a screen of its own.

**Found by review and fixed (a failing test first, except the PC Mode button, which has only the live check below):** the missing
flush; `echo HELD` into a lost link killed the script before its last step (now a child writes it); mksh loses a SIGTERM sent to a child that is still starting (now SIGKILL);
adb children of the Rust core inherited the watcher's input and kept it open (now close-on-exec); PC Mode's screen button
did not light a panel the Mirror had darkened.

**Measured on the V2437, scripts only:** 3 of 3 real double-taps reported, none from page swipes; synthetic taps through the
real script: reported at home, nothing in an app. The setting was back in under 0.3 s after closing, and in 20 of 20 runs with
the link cut 60 to 700 ms after the start. The checks take about 0.39 s, most of it the deliberate wait.

**Live through the app (2026-12-24, Release build over the bridge, user at the phone, a recorder counting):**
- Double-tap on the glass, repeated: 14 of 14, 7 times dark and 7 times lit, strictly alternating. Mirror live, never locked.
- Once each, all as wanted. Double-click in the mirror: dark, then lit. Double-tap in an app, and on a back arrow that closes the
  app: nothing. Dark, then the power button, then a double-tap: dark again. Mirror closed while dark: lit, setting back at 1, and
  vivo's own double-tap locks the phone again. Conduit quit while dark: lit, setting back at 1.
- PC Mode's Screen Off: off and on alone, and it lights a panel that a double-tap darkened in a Mirror running beside it.
- No new watchdog record.
- Not tested: the full 20 of 20, folders and widgets, Flex Display, and a force-quit of Conduit (only its phone side, by
  killing adb).

**Known limits:** a double-click in the mirror that closes an app may switch the panel, because the Mac asks only after the
click. With three-button navigation, two quick taps on Home while at home count as a double-tap. A double-tap in a home-screen folder or on a widget may darken the panel too, because the launcher is still in
front. If the link drops and the user then turns vivo's gesture off before the phone reconnects, Conduit turns it on again.
After the power button lit the phone, the first press of the *shortcut* is spent on "on".

## 2. Rules for every phase

- Test first: write the failing test, make it pass, then refactor. Swift tests only run in SwiftPM, so new decision
  logic goes into pure types in `macos/Conduit/Helpers/`.
- A phase ends with the four gates green (Rust, Android, Swift, unsigned Xcode build), a live check on the V2437,
  and a HANDOFF update. Each commit needs the user's approval.
- Before each adb batch, check `ro.serialno`; every device call uses `-s`.
- Never toggle the phone's network or reboot it: the phone is the internet uplink.
- Phone setting changes are journaled and restored, and need approval first.

## 3. Phases

### Phase 0: baseline and root cause (no product code)

1. Run the four gates on the current tree. Settle the 17-file uncommitted diff (10.7i).
2. Double-tap: one double-click on the mirror, then one double-tap on the phone, recording who requests the sleep.
3. Find the launcher's double-tap switch: snapshot the three `settings` namespaces, the user flips the switch on the
   phone, diff.
4. Toggle: with a mirror running, send off / on by hand 10 times. After each, record the server log line,
   SurfaceFlinger `powerMode`, `mWakefulness`, and what the user sees on the panel.
5. With the panel dark, check whether the phone still reports touches (decides whether a double-tap on the phone can
   turn it back on).
6. Exit: quit the mirror, then PC Mode, once with only the panel off and once with the phone asleep. After each,
   record `powerMode`, `mWakefulness` and what the user sees. If the panel stays dark, try `power-reset 0` and then a
   wake key, to find what really lights it.

| Toggle result | Fault is in | Fix goes to |
|---|---|---|
| No server log line | scrcpy patch | `scripts/scrcpy-screen-power.patch` |
| "turned on" logged, panel dark | phone display stack | a wake / backlight nudge after "on" |
| Works 10 of 10 | Conduit's state or shortcut routing | Phase 1 state machine alone |

**Exit:** both causes written down with evidence.

### Phase 1: a screen toggle that always tells the truth

- New pure `PanelPowerState` (Helpers): states on / turning off / off / turning on; events: request, server
  confirmation, timeout, mirror started (with or without screen-off), mirror ended, phone slept or woke.
- The first failing test is finding E.
- Confirmation comes from scrcpy's own "Device display turned on/off" output. No confirmation within a deadline:
  retry once, then show an error, never a wrong state.
- Shortcut, Mirror tab switch, menu item and PC Mode all read this one state.
- Plus the device-side fix, if Phase 0 shows G is true.
- **Screen on at exit:** one shared "make sure the screen is on" step runs after the mirror or PC Mode ends (Stop,
  window closed, shortcut, Quit Conduit). It checks the real state, powers the panel on, wakes the phone if it is
  asleep, and checks again. It runs whoever turned the screen off. A phone that was locked shows its lock screen;
  Conduit never unlocks it. The phone's own timeout then applies as usual.
- If the phone cannot be reached at exit, the restore stays pending and runs on reconnect. The flag is cleared only
  after the screen is confirmed on.
- Switching straight from the mirror to PC Mode (or back) must not flash the screen on in between.

**Exit:** 20 of 20 off/on cycles, also after starting with "Turn Screen Off" and after a mirror restart. 10 of 10 exits each
for the mirror and PC Mode leave the screen on, from both panel-off and asleep.

### Phase 2: double-tap turns off only the panel

Built as described in 1d. The first idea, holding back the second click in scrcpy, was dropped: it would have delayed every
click and done nothing for the glass.

- **Fallback:** when the phone does get locked (power button, or neither route works), replace the frozen frame with
  "Phone is locked" and a Wake button.

**Exit:** 20 of 20 double-clicks on the mirror, and 20 of 20 double-taps on the phone if 0.3 allows it, with no
lock and the video still moving.

### Phase 3: connection reliability

- Classify five days of tunnel drops (Mac sleep, Local Network blocked, phone unreachable, refused) before fixing any.
- Mirror survives a drop: keep the window, show "Reconnecting", relaunch when the bridge returns.
- Find what switches Conduit Input off, and offer a one-click restore.
- Then the open items in HANDOFF 7.1 (notifications), 7.3 and 7.4, by user impact.

**Exit:** drops per day, reconnect time and mirror recovery measured before and after.

### Phase 4: performance

- Finish the latency harness already in the working tree; measure p50 / p95 on a Release build over the router.
- Tune bitrate, buffer and codec from those numbers only. Nothing rejected in HANDOFF 10.8 comes back.

**Exit:** a before / after table in `docs/perf/`.

### Phase 5: UX polish loop

Visual design stays as it is; this is about behaviour. Every action gives feedback, every error says what to do,
no dead or lying controls, one shortcut per action whichever window is in front (today the screen toggle has two
separate bindings), and keyboard focus and window placement that persist.

Each round: walk every screen on the real devices, list the issues, the user ranks them, fix test-first, repeat until
the user is satisfied.
