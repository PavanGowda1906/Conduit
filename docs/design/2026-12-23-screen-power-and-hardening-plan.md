# Screen power, reliability and UX polish: phased plan (2026-12-23)

Status: **approved 2026-12-23. Phase 0 done (1a). Phase 1 done and verified live (1b, 1c). Phase 2 done and verified live (1d). Phase 3a and the Mac part of 3a-2 done, committed and running on the user's Mac since 2026-12-24. The second slice of 3a-2 (the player's own controls) is being built. Phase 3b planned, waiting for the user.**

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
stayed put. The clicks themselves were never held back here; since 2026-12-28 the second one is, but only while the phone's own
home screen is in front (1e). It must flush: a pipe is fully buffered, and without that the line only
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

## 1e. The double-tap on every phone (2026-12-28)

1d works only where a setting can be held. The Samsung J6 (ArrowOS) and the POCO (MIUI) still locked. ArrowOS' switch is a
private preference of its launcher, and no key a shell may set was found for MIUI/HyperOS, One UI or ColorOS. So nothing here
depends on a brand.

**Why the click must be held.** A launcher acts on the *second press* (`GestureDetector.onDoubleTap`), before the click is over.
Hearing of the double click afterwards is too late. Holding every second click would break double-taps in apps.

**The phone says what is in front.** `PhoneShellCommand.watchFront` / `shell::watch_front` prints `HOME`, `AWAY`, `LOCKED`
(asks for a PIN), `ASLEEP` or `SLEPT`, driven by Android's event log, with a look every 3 s for phones that keep none. Home is
whatever `cmd package query-activities` lists for `CATEGORY_HOME`. No app's name leaves the phone. No `awk`: Android 9's crashes.

| Where the double-tap is | What happens |
|---|---|
| In the picture, home in front | The client keeps the second press (350 ms after the last tap, 100 px around it), the app darkens or lights the panel |
| In the picture, anything else | Every click goes to the phone |
| On the glass, vivo | 1d, unchanged |
| On the glass, other brands | The launcher locks the phone. Android 10+ says who did it (`mLastSleepReason`). If the phone asks for no PIN yet, Conduit wakes it and darkens only the panel; else it says so and names the launcher's own switch. It can't be prevented |
| A click on a sleeping phone's picture | Wakes it (`KEYCODE_WAKEUP`) and opens the lock screen |

The Mac's client reads the state from a file named by `CONDUIT_PHONE_FRONT` (`scripts/scrcpy-home-click.patch`); on Linux the
mirror is Conduit's own and asks directly (`embed/double_click.rs`). Not known (no watcher, a scrcpy without the patch): nothing
is held.

**Seen on simulated phones** with a home screen that locks as ArrowOS' does: Android 11 to 17, 3 states each (without the
watcher it locks; with it only the first click arrives and the pair is reported; undone without a PIN, left alone with one). After a
wake the watcher said `HOME` within 0.65 to 0.86 s (15 and 17, before it also asked for the PIN); a double-click before that still locks. An app is told in under 0.2 s.
Android 9 and 10: only the watcher, since those images can't show a picture. **Not yet seen on a real J6, POCO or vivo.**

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
click and done nothing for the glass. In 1e it came back without the delay: the phone says beforehand that home is in front.

- **Fallback:** when the phone does get locked (power button, or neither route works), replace the frozen frame with
  "Phone is locked" and a Wake button.

**Exit:** 20 of 20 double-clicks on the mirror, and 20 of 20 double-taps on the phone if 0.3 allows it, with no
lock and the video still moving.

### Phase 3: connection reliability, and Settings in its own window

**3a. Settings window** (asked for by the user on 2026-12-24; independent of the connection work, so it goes first)

- Settings leaves the bottom pill. ⌘, opens it in its own window, as in other Mac apps, with exactly the content it has today.
  Today ⌘, already exists but only switches the main window to the Settings page.
- A gear button at the top right of Home opens the same window, for anyone who does not use the shortcut. Its tooltip shows ⌘,.
- One window: a second ⌘, brings it to the front. It remembers its size and place, closes with ⌘W, and leaves the main window alone.
- Activity moves from ⌘7 to ⌘6 and to the end of the pill (the user's choice), so ⌘1-⌘6 run left to right: Home, Files, Apps,
  Alerts, Mirror & Camera, Activity. The Go menu uses the same order. "Go to Settings" goes away, because
  ⌘, does the same; ⌘7 is free. Shortcuts a user has changed keep their keys, also when one of them is on ⌘6;
  Activity then has no key, and Settings says who holds it. One exception: a saved list that is exactly the old pill order (Activity ⌘5,
  Mirror ⌘6, Settings ⌘7) follows the new order.
- What assumes a single window today and must change with it:
  - `WorkspaceWindowController.windowWillClose` makes Conduit a menu-bar-only app again. With two windows, only closing the last one
    may do that, or the Dock icon and menus vanish under an open Settings window. The decision goes into a pure type in Helpers.
  - `DisplayRefreshObserver` watches one window only, so the Settings window needs its own visibility for its animations.
  - ⌘F and ⌘R act on `currentSection`; with Settings in front they must act on Settings (shortcut search, permission refresh).
  - Recording a shortcut must stop when the *Settings* window closes, or the global hot keys stay paused.
  - A closed Settings window releases its views, as the main one does: HANDOFF measured Settings as the most expensive screen.
  - The page's bottom space for the floating pill goes away.
- First failing tests: closing either of two windows keeps the Dock icon and closing the last one drops it; ⌘F and ⌘R follow the
  front window; the pill has six sections without Settings, and their default keys are ⌘1-⌘6 in order; a saved list that still names
  "Go to Settings", or has something else on ⌘6, loads without losing the rest.

**Exit:** tests above, and live: ⌘, and the gear open the one window, ⌘6 shows Activity; closing it in either order leaves Conduit as before.

**3a-2. Home, Now Playing and the ambient background** (asked for by the user on 2026-12-24; built after the Settings window)

Two clickable layouts were drawn: horizontal (the player across the top) and vertical (a tall player at the side). The user wants
both, chosen in Settings. Horizontal is the default; the choice is remembered and changes Home at once.

Two slices. **Mac only:** both layouts, the filled card, the ambient background, with today's picture and controls. **Phone and Mac:**
the sharper picture, position and the new controls; it needs a new phone app, so the user is asked before it is installed.

- **Home layout.** The Auto-Sync Clipboard switch leaves Home; it stays in Settings, the status menu and its shortcut. Screenshot
  Handoff stays. The six quick controls form an even grid; Screenshot Handoff, Clipboard (send / get once) and Storage become three
  equal cards; the gear sits at the top right. Nothing else goes missing: the phone's name, route and latency, battery with charger and
  temperature, Pair via QR, the error banner, the call card and Push / Pull all stay.
- **Nothing playing** is the usual state here, so it must look right: the card shrinks to a slim row and the quick controls move up.
  Notification access off says so in the same row. Both layouts are checked at 960 x 640 (the smallest window), 1120 x 740 (the
  default) and larger; the quick controls must be visible without scrolling at the default size.
- **Now Playing card.** The picture fills the whole card: the sharp picture, a soft enlarged copy of it wherever its shape does not
  reach, and a dark fade under the text. A new track cross-fades. Without a picture the card uses the theme colours, never a blank box.
- **Sharper pictures and more controls** need a new phone app: see "second slice" below. Seen on the V2437 (2026-12-24): the YouTube
  app offers play, pause, next, seek and a thumbs rating (`getRatingType()` 2), and no previous or speed. Android's own
  `TransportControls` has no shuffle or repeat, so those appear only as an app's own extra button.
- **Ambient background.** Only while the theme follows Now Playing. The picture is shrunk and blurred once per track, then drawn behind
  every section and the Settings window, with a slow cross-fade between tracks. Cards become slightly see-through tints, not glass; this
  amends principles 2 and 3 of `macos/DESIGN.md` for this one theme setting. The light theme gets a light version. It
  changes per song or video, not with every video frame as on YouTube: the phone hands over a still picture only.
  With Reduce Motion there is no drift; a hidden window draws nothing; paused or stopped fades back to the chosen theme.
- **Privacy.** Titles and pictures stay in memory, as today: never logged, never written to disk.
- First failing tests: picture placement for square and wide pictures in both card shapes; text contrast of
  at least 4.5:1 over white, black and busy pictures in light and dark; ambient off when the theme does not follow Now Playing.

**Exit:** tests above; live with YouTube and one music app; Release-build CPU and memory with Home open while playing and while paused,
compared with today's build.

**3a-2, second slice: the player's own controls** (asked for again by the user on 2026-12-24, with the phone's media card as the example)

Read from the V2437 while a song played (SimpMusic, a Media3 app): seeking, speed and four *extra buttons* of the app's own (Like, Shuffle,
Repeat, Radio), each with a name and an icon; `getRatingType()` 0, so Like is an extra button there and a rating on YouTube.

- **A record of its own.** `PlayerState` travels as a new push `telemetry.player`, right after `telemetry.media`, and as the answer to
  `player.get`. `telemetry.get`, `telemetry.media` and `media.control` stay byte for byte, so old and new apps mix freely. The phone
  says it can with `CAP_PLAYER` in its hello. The Mac's feed can start before the hello's answer is in, so until then it simply asks;
  an older phone app answers 404 and the Mac shows the plain card. The byte layout is in the header of `conduit-protocol/src/player.rs`.
- **What it holds**: whether the position moves on, position, duration, speed, can seek, can set speed, rating kind and rating, volume
  and its maximum, a number for the picture, and up to 6 of the app's own buttons {id, label, icon number}.
- **Rating** goes by `getRatingType()` alone: SimpMusic sets the "can rate" bit with type 0. An app with buttons of its own gets none from us:
  YouTube Music has Like and Dislike there, takes thumbs as well, and reports "disliked" for a song nobody rated. **10 s back / forward** is a seek from the
  Mac, not rewind / fast-forward, which every app treats differently.
- **`player.command`**: seek, own button, rating, speed, volume. Refused (409) when another app plays by now, so a late click never lands
  in the wrong app. A button's id is looked up in the app's live list at the click.
  Measured on OriginOS 6: a paused app gets frozen and its buttons do not wake it, so the phone first seeks to where the track stands. And
  OriginOS silently drops volume changes by an app that is not on the screen, whatever its permissions: the phone then answers 403 and the
  Mac sets the volume with `cmd audio set-volume` over the verified adb link. Without adb the click is taken back, with the reason shown.
- **`player.icon`**: a small white PNG with alpha, only for buttons shown right now. The Mac tints it and keeps it in memory. When an app has
  no usable icon, the button shows its label, or its first letter where space is short.
- **`player.artwork`**: at most 1024 px and 512 KiB, with the number it belongs to. The Rust feed fetches it once per number (an album's next
  song usually has the same one) and never asks for the small picture again. It does so beside the updates, which never wait for a
  picture, and tries again after a failure. Only the bitmap the app handed to Android: no file, URL or network access.
- **Traffic.** A push goes out on a change only: another state, or a position more than 1.5 s from where it should be by now. No ticking.
- **Mac.** Played part as the wave, the rest as a line, with the times; drag or click to seek; VoiceOver steps 10 s. The tall card puts
  the app's own two buttons around previous / play / next, as the phone's card does, and the rest in a second line. The wide card has one
  line. Volume sits at the top right. What an app does not offer is not shown. PC Mode's Quick Settings keeps its three buttons for now.
- **Clicks show at once** and are taken back when the phone refuses, or when it has not followed after 2 s.
- **Repeat in SimpMusic 2.9.0** is that app's fault (read in its source, seen on the phone): it passes a Repeat from outside, by its own
  button or by the standard request, to its inner player only. The song then loops while the app says "off". Conduit shows the state and
  says so instead of sending the click (`PlayerQuirks`; to be removed once SimpMusic is fixed).
- **Sound output** (asked for on 2026-12-25): a button beside the app's name, the phone or this Mac. See HANDOFF, "Phone sound on the Mac".
  Measured over the encrypted Wi-Fi link with sound alone: uncompressed sound had 38 ms of gaps in 16 s with 80 ms of buffer, none in 24 s
  with 150 ms, and with 200 ms one of 2 ms in 50 s, then none in 3 minutes (nor with 400 ms beside it). A killed stream was back after 1 s.
- **Stutter while mirroring: much less, not gone.** It comes while the phone starts or switches apps: its sound then arrives late, in
  bursts, and the 80 ms buffer ran dry. Measured over the Wi-Fi link with the mirror's own settings while switching apps without a pause,
  silence put in over about 20 s: 80 ms of buffer 806, 934, 960 and 2459 ms; 150 ms 128, 376, 379 and 383 ms; 200 ms 104, 188 and 298 ms.
  Now 150 ms for every window over Wi-Fi: the sound trails the mirror's picture by about 100 ms, where 200 ms would make it 150. The link
  was fine meanwhile (ping 5 to 8 ms on average), and neither a 2 Mbit/s picture nor a higher priority for scrcpy's server or for the
  companion's bridge threads showed a gain; adbd's priority cannot be raised from the shell.
- **The sound has a stream of its own over Wi-Fi** (asked for on 2026-12-25). Every window opens there with `--no-audio` and `.sound` runs
  beside it, so two windows no longer play it twice (on USB they still do) and the phone can be chosen beside an open window. Silence and
  skipped sound together, in ms per second while switching apps without a pause (its own stream: uncompressed, 200 ms of buffer; in the
  mirror's connection: Opus, 150 ms):
  | | runs | mean |
  |---|---|---|
  | in the mirror's connection, 6 Mbit/s, 1600 px | 26 31 23 36 11 41 | 28 |
  | in the mirror's connection, 16 Mbit/s, native | 66 33 | 49 |
  | own stream, 6 Mbit/s, 1600 px | 5 6 14 | 8 |
  | own stream, 16 Mbit/s, native | 3 39 58 26 | 31 |
  | own stream, Sharp (h265, 16 Mbit/s, native) | 21 | |

  So the picture stays at 6 Mbit/s and 1600 px, where the sound gains most. Sharp, for those who pick it, is no longer cut to 8 Mbit/s and
  1600 px over Wi-Fi (one run). The link itself carried 86 to 103 Mbit/s.

  The sound trails the mirror's picture by about 150 ms (200 ms of buffer against 50; calculated, not measured). Seen in the app: the sound
  follows the window after 2 s, goes back to the phone when the window closes or the phone is chosen, and a killed stream is back after
  about 2 s. Not tried: PC Mode, App Windows and a recording Mirror over Wi-Fi; calm use; another router or the phone's hotspot.
- **Privacy.** Labels, titles and pictures stay in memory; `Debug` / `toString` stay redacted; nothing is logged.
- Checked before the phone app is installed: golden bytes shared by Rust and Kotlin (made by hand, by neither encoder); the feed against
  a phone with and without `player.*`; the clock, the time text, the take-back rules and the button places in Swift; real clicks and
  drags in the picture harness. **Still to measure on the V2437:** the real size of the pictures, whether other apps' icons load, whether
  setting the volume works on OriginOS, and which buttons SimpMusic and YouTube show.

**3b. Connection** (diagnosed read-only on 2026-12-24, each finding re-checked by a second reviewer; nothing built)

What is known, and how sure:

| Topic | Finding | Status |
|---|---|---|
| Drops | For hours at night the phone's companion was not listening. Android normally restarts it; nothing in Conduit does when Android does not. | Gap proven in the code; why it stopped is not known |
| Drops | "Connection refused" can be the router answering while the phone is silent. "Local Network blocked" also appears when the Mac simply left Wi-Fi. | Proven |
| Drops | Three times the Mac's own radio changed mode, which took it off Wi-Fi. A few evening lines follow our own withdrawn Phase 1 build. | Timing matches |
| Drops | The log keeps neither when the link was up nor who refused, so drops per day cannot be counted today. | Proven |
| Mirror | A drop freezes the picture for 11-14 s, then the window closes for good. | Proven |
| Mirror | Plugging the phone into the Mac ends a Mirror that runs over Wi-Fi. | Proven in the code |
| Conduit Input | Android removes the service when the app is force-stopped, hidden or disabled, even briefly. Conduit never notices. | Mechanism proven; which one happened needs one phone reading |
| Alerts | A message that arrives while the link is down never alerts. Alerts also expire on a locked or dark Mac, and nothing marks them unread. | Proven |

Order. Each step is test-first and ships on its own:

1. **Know what happens.** One default-level log line when the link becomes active or stops (route, how long it was up),
   one per notification re-sync (seconds away, counts only), and one that says who refused. No addresses, names or content.
   On the phone, keep the listener's start / stop times on disk and read Android's exit reasons at the next start.
2. **Say the right thing.** A refusal from a router does not hide a silent phone, unless that gateway is known to be the
   phone. An offline Mac is never "Local Network blocked" and never "pair again".
3. **The companion comes back.** Restart from the notification listener and when the app opens: at most once per process
   start and once in 15 minutes, never after the user stopped it.
4. **The Mirror survives.** A "Reconnecting" card in the window's place, with Stop, then Reconnect. Opening again by itself
   only if the user has said yes to that, at most 3 times in 10 minutes, never after Stop, Disconnect, sleep, a locked
   Mac or a refusal. The dark-panel wish is held with its own time limit and always released. A running Wi-Fi Mirror is
   kept when the cable goes in.
5. **Conduit Input.** Show the real state (on, off, listed but not running), and offer one click to restore it. Never
   automatic, and not again after the user dismisses the offer.
6. **Alerts.** Unread marks driven by the tracker's own alert decisions; then messages missed during a gap, as one summary
   when there are many; a toast with an open reply is never closed; an older update never replaces a newer one.

Rejected, because the second review showed harm: probing the link on every network change (it can close a healthy Mirror),
raising every state line to the kept log (thousands of lines a night), answering "listener not connected" when Android
returns no list (it would silence the whole session), and replacing a message's post time with the app's own time.

Needs the user: whether a Mirror may open again by itself, one read-only reading of the phone, and a new phone app for
steps 1, 3 and parts of 5.

**Exit:** drops per day, reconnect time and mirror recovery measured before and after.

### Phase 4: performance

- Finish the latency harness already in the working tree; measure p50 / p95 on a Release build over the router.
- Tune bitrate, buffer and codec from those numbers only. Nothing rejected in HANDOFF 10.8 comes back.

**Exit:** a before / after table in `docs/perf/`.

### Phase 5: UX polish loop

Visual design stays as it is; this is about behaviour. Every action gives feedback, every error says what to do,
no dead or lying controls, one shortcut per action whichever window is in front (today the screen toggle has two
separate bindings), and keyboard focus and window placement that persist.

Known already: with macOS's own "Keyboard navigation" setting off, no menu in the app opens by keyboard (Files, Apps, the player's
"more" menu); it needs one shared way for all of them.

Each round: walk every screen on the real devices, list the issues, the user ranks them, fix test-first, repeat until
the user is satisfied.
