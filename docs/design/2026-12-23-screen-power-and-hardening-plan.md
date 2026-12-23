# Screen power, reliability and UX polish: phased plan (2026-12-23)

Status: **approved 2026-12-23. Phase 0 done (section 1a); Phase 1 next.**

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

- **On the mirror:** the scrcpy client holds back the second click when the launcher is in front and toggles the
  panel instead, so the launcher never sees a double-tap. No phone setting needed. Single taps, drags and
  double-taps inside apps must be unaffected.
- **On the phone (depends on 0.3):** if the launcher's switch can be changed from the shell, turn it off only while
  mirroring (journaled, restored on exit, quit and crash) and detect the double-tap ourselves. If it cannot, the
  user turns it off once in the phone's settings.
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
