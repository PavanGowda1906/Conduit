# What comes next: features, speed, polish and release

Written 2026-12-31, second version of the same day. This is the one list to build from; `docs/HANDOFF.md` section 12 points here.

**What is approved?** The user approved everything in the first version on 2026-12-31: the build order in section 1, table B, and the five
items in table C. **Not approved yet:** everything marked *new* (tables A and D, sections 10 to 13 and 15). Commits, releases and anything on `main`
always need their own yes.

**How sure is it?** Every idea carries one of these marks:

| Mark | Meaning |
|---|---|
| **seen** | It worked on simulated phones (plain Android 9 to 17). Brands can still take it away: a real phone decides |
| **allowed** | Android gives adb the right, or has a public way for apps. Nobody has tried it here |
| **idea** | Believed to work, not looked up or tried |

Size: **S** a few files · **M** both computer apps and often the phone app · **L** a new building block with much testing.
Link: **any** works over Conduit's own encrypted connection · **adb** needs the cable or Screen over Wi-Fi.

## 1. In short

**Done from this plan:** Continue here (section 5), calling somebody by name, the switch for a broken screen (section 6).

**A. First: cooler and steadier** (*new*, section 10). Proposed before any new feature, because the user's Mac gets hot.

1. The wavy music line on Home: Conduit needed 40 to 50 % of a core while music played. **Built and measured on 2026-12-31** (HANDOFF 10.7zb): about 4 % now.
2. Building and testing with less heat and less disk.
3. scrcpy 5.2 in place of 5.0.1.
4. Measure everything again: Mac, Linux, phone battery. The last full numbers are from 2026-12-05, before most features.

**B. Then the approved features, in the approved order**

| | Feature | Size, link | Next step |
|---|---|---|---|
| 1 | **Phone apps in the Dock and the app menu**: WhatsApp starts like a program of the computer | S, adb | One small app bundle for each pinned app on the Mac, a `.desktop` file on Linux; both only tell Conduit what to open. Try first whether macOS starts a bundle that Conduit made itself without a warning. **Built on 2026-12-31** (HANDOFF 10.7zc), to be tried |
| 2 | **What's running on the phone**: timers, deliveries, downloads, navigation as one live line | S, any | Running alerts arrive already and are marked "Ongoing"; how far they are is not sent yet, a small addition to the protocol. Then one line each on Home and in the menu bar. OriginOS keeps some for its island (HANDOFF 10.7u). **Built on 2027-01-01** (HANDOFF 10.7zd), to be tried. Simulated Android 9 to 17: my own test alerts (bar, clocks, directions, no pop-up while it runs, one when done) on all nine. Android's own timer, with Pause and Resume from the computer, on 9 and 11 to 17; on the simulated 10 its clock app posts no alert, as the system refuses it ("No Channel found"). A real download on 9, 13 and 16 |
| 3 | **Light and dark together** | S, adb | Seen on 9 and 11 to 17. Off until switched on, and the phone gets its old setting back |
| 4 | **Pause apps**, from Android 15 also "no internet for this app" | S, adb | Seen on 10 to 17. Must never leave an app paused by accident: a list of what is paused, "wake all", and a time that ends by itself |
| 5 | **Save everything**, then **Moving to a new phone** | L, adb | Begin with what adb gives without tricks: photos, files, install files, list of apps. Say plainly what can't come along (most apps' own data) |
| 6 | **What your phone can do**: a page with a *Try it* button each | S, any | Hides what this phone can't do, and says why |
| 7 | **A second screen**: the phone or tablet as one more display | M, any | Linux first, through the desktop's own way; then the Mac, see C |
| 8 | **Photo or scan from the phone** into the document you are writing | M, any | macOS services on the Mac; clipboard and Files on Linux |
| 9 | **Mouse over the edge**: the computer's mouse and keyboard move over to the phone | M, adb | Game mode's input exists; what is new is the edge |

**C. Approved, and each one changes a written rule** (the rule is rewritten in `CLAUDE.md` in the same commit)

| | What it needs to stay safe | Proposed place |
|---|---|---|
| **Keeping copied texts after a restart** | Encrypted with a key in the Keychain, off until switched on, a time limit, "forget all", never what a password manager hides | after B 3, S |
| **Memory cards in Files** | The jail gets a second root for each card, asked from the phone; the same blocks against deleting a root; tests like those for `/sdcard` | after B 4, M |
| **Text messages (SMS)** | Read only when the page is open, nothing on the disk, off until switched on for that phone. Android 17 holds codes back for three hours from apps they are not meant for; its page names connected companion apps as an exception, to be tried. RCS chats are missing, and it has to say so | after B 5, L |
| **A second screen on the Mac** | Apple does not document the interface, and one project reports that a 27.3 version broke it. Ask at run time whether it is there, otherwise hide the button | with B 7, M |
| **Unlocking the Mac with the phone** | Signal strength alone is not enough: it can be passed on over a distance. So a signed answer from the phone *and* its own unlocking or fingerprint. The password only in the Keychain. **Locking** when the phone leaves comes first, it is harmless | last, L |

**D. New ideas from today's research, waiting for a yes:** section 13. The three I would take first: open an alert's app here, a report
testers can send, the computer's files on the phone.

**Blocked by "no paid Apple account"** (decision of 2026-12-27): the phone as a webcam in every Mac app. Linux has it.
Maybe also Mac widgets, Live Activities (macOS 27.3 and later; they need a widget extension) and actions for the Shortcuts app: whether macOS loads those from an app signed
without an account is unknown. One small test program answers it. It is worth writing early, because B 2 would look best as a Live Activity.

## 2. Every Apple feature, and where Conduit stands

Taken from Apple's own list (support.apple.com/108046 and apple.com/macos/continuity, read 2026-12-31).

| Apple's feature | Conduit | What is missing, how it could be done |
|---|---|---|
| **AirDrop** | have | Share sheet, dragging, whole folders. To other people's devices Google brings AirDrop to phones itself (over 70 models) |
| **AirPlay to Mac** | have | The phone's screen and sound on the computer. The other way, the computer's sound on the phone: M, any, idea |
| **iPhone Mirroring** | have, and more | See section 3: the iPhone has to stay locked meanwhile, and its camera and microphone don't work. New in macOS 27: free window sizes, the Control Center, and protected films play (ours stay black, section 7) |
| **Universal Clipboard** | have | Text and pictures both ways, files into the open app |
| **iPhone calls on the Mac** | have | Answer, end, mute, hold, keypad, record, talk through the computer, call a number or somebody by name. Open: a call history (S, any) |
| **Text Message Forwarding** | partly | Answering an alert works. Reading older texts and starting a chat: approved, section 1 C. Until then: "Messages" as an app window |
| **Handoff** | have | Links and files go both ways. **Continue here** (section 5) goes further than Apple: it needs no help from the app |
| **Notifications and Live Activities** | yes | Alerts, and what's running on the phone (built on 2027-01-01, to be tried) |
| **Continuity Camera: webcam** | Linux only | Mac: blocked, see above. Until then OBS can pass on Conduit's camera window |
| **Continuity Camera: photo or scan** | missing | macOS lets an app offer services in other apps' menus. Take the picture on the phone, straighten the page on the Mac with Apple's own tools, hand it back as picture or PDF. M, any, allowed. Linux: into the clipboard and Files |
| **Continuity Sketch and Markup** | missing | After the scan: draw or sign on the phone, the result lands in the document. M, any, idea |
| **Sidecar (second screen)** | partly | The phone can show and control the computer's screen already. New is a display of its own: Linux through the desktop's official way where it has one, the Mac through an interface Apple does not document (other open apps use it; an update may break it). M, any, allowed |
| **Universal Control** | partly | The phone as touchpad and keyboard is there. The other way is **Mouse over the edge**: a real mouse and keyboard as if plugged into the phone. The Mirror's Game mode does this already, inside its window. M, adb, seen there |
| **Instant Hotspot** | missing | The plain command does not help (refused on 9, 14 and newer). But adb holds the right to switch tethering from Android 11 on, so a small helper like the one for calls may do it. M, adb, allowed. The catch: without any network only the cable or Bluetooth reaches the phone |
| **Auto Unlock** | missing | **Locking** the computer when the phone leaves is safe: M, any (Bluetooth), idea. Unlocking: approved, section 1 C |
| **iPhone widgets on Mac** | missing | **Phone widgets on the desktop**: section 4 |
| **Set up a Mac with an iPhone** | other way round | Conduit sets the phone up from the computer. **Moving to a new phone** is the next part |
| **Apple Pay** | can't be done | Google Pay and banks give no other app that access |
| **Continuity Camera for Apple TV, Mac Virtual Display, Mirror My View** | not for us | They need an Apple TV or a Vision Pro |

Around it, not on Apple's list but part of the feeling:

| | Conduit | |
|---|---|---|
| Find My: let it ring | have | |
| Photos arrive by themselves | have | New photos and screenshots are saved while connected. Open: those taken meanwhile (M, any) |
| Focus on all devices | missing | Do Not Disturb on the phone can be switched (seen on 11 to 17; 9 and 10 need another way). Linux can tell when its own is on. On the Mac it hangs on the Shortcuts question above. S, adb |
| Light and dark together | missing | **Light and dark together**. Seen on 9 and 11 to 17; Android 10 ignores the command without a word, so there the switch stays away. S, adb |

## 3. What Conduit has already that is not on Apple's list

These are finished and hardly anybody knows them. They belong on the page "What your phone can do" and at the top of the README.

- **Use the phone while the computer uses it too.** App windows and PC Mode run on displays of their own. An iPhone has to stay locked
  during iPhone Mirroring.
- **Several phone apps side by side**, each in its own window, and a whole desktop with taskbar and tiling.
- **The phone's camera as a window with recording**, over the cable or Wi-Fi. iPhone Mirroring gives no access to camera and microphone.
- **A phone with a broken screen** can still be used, and its PIN typed on the computer. Mirror comes by itself for it (new, section 6).
- **Made for every brand from Android 9 on**, on a Mac or on Linux, with no account and no server.
- **The phone as a disk** in Finder or the file manager, and apps installed, stopped and removed from the computer.

## 4. New things only Android makes possible

| | What one does with it | Android | How sure | Size, link |
|---|---|---|---|---|
| **Phone apps in the Dock and app menu** | WhatsApp, Maps or a bank app next to the computer's own programs, found by its search too | 10 on (own displays) | app windows exist; the icon is new | S, adb |
| **Pause apps** | "Until 6 pm" or while the computer's Focus is on: the app is grey and silent, nothing is deleted | 10 on | seen on 10 to 17 | S, adb |
| **No internet for this app** | A game without ads, an app that may not phone home | 15 on | the switch is seen on 15 to 17, the effect is not | S, adb |
| **App sets** | "Work" opens three phone apps, placed as you left them | 10 on | idea | S, adb |
| **Phone widgets on the desktop** | The phone's calendar, weather or bus widget lies on the computer's desktop | 10 on | adb may allow it (9 to 17); the picture is not tried | L, adb |
| **A language for each app** | The bank app in English, the rest in Hindi | 13 on | seen on 13 to 17 | S, adb |
| **Tidy up** | Remove what the maker preinstalled, with a way back | 9 on | allowed; a wrong choice can hurt, so only a checked list | M, adb |
| **Save an app** | Keep an app's install file, or put it on another phone of yours | 9 on | allowed | S, adb |
| **Music here, the rest there** | Only the music app plays on the computer, calls and alerts stay on the phone | 13 on | allowed | M, adb |
| **Tap a sticker** | An NFC sticker on the desk opens Mirror, or locks the computer | phones with NFC | idea, simulated phones have none | S, any |
| **A keyboard for everything** | The phone is a Bluetooth keyboard and mouse for a TV or a PC without Conduit | 9 on | a public way for apps; not every brand switches it on | M, none |
| **When … then …** | "When I plug in at the desk, open the work set and mute the phone" | 9 on | idea; only actions Conduit knows, never commands from outside | L, any |
| **Keys for touch games** | W-A-S-D for a game that knows only fingers | 9 on | idea; some makers of games forbid it, and it has to say so | L, adb |
| **Phone shell** | A terminal on the phone, always the right one | 9 on | adb does it already | S, adb |
| **Record PC Mode** | A film of the phone's desktop | 10 on | Mirror and camera can be recorded | S, adb |

## 5. Continue here: done (2026-12-31, HANDOFF 10.7z)

The app that is open on the phone moves into a window on the computer and back, and stays where it was. The user tried it with the vivo: a
half-typed search and a playing video went on. On Android 9, 10, 12 and 13 the phone's whole screen opens instead (accepted by the user).

**Still open:** the Linux app with a real phone, games, an app that refuses other displays, brands other than vivo, and a Mirror that is opened or closed meanwhile.

## 6. Built today: "This phone's screen is broken"

A switch for each phone in Settings › Set up your phone (Mac and Linux). Mirror opens by itself every time that phone connects, once per
visit: one that you close stays closed, a dropped connection brings it back (three tries). Never over PC Mode, the camera or under
Privacy Blur. It grants nothing on the phone; it points to "Keep this Mac allowed", which has its own switch.

## 7. Not doing, and why

- **Both cameras at once**, **WhatsApp files inside alerts**: decided 2026-12-29.
- **Speaking AirDrop, Quick Share or LocalSend**: opens the computer to devices that are not paired; Google does the first two itself.
- **Taking over from Android's own "Continue On"** (new in 17): Google's page says it goes from one Android device to another. The computer is not one.
- **One inbox for all chats**: needs servers and accounts.
- **Showing pages that apps protect**: from Android 12 on nothing on a computer can, and there should be no trick.

## 8. Dates to keep in mind

- **Google's check of developers.** Google's help page: since 2026-09-30 for Indonesia, Singapore and Thailand (its developer page adds Brazil), worldwide in
  2027. Apps installed over adb stay free, so installing the companion by cable goes on working. Installing its file by hand will need a
  registered developer or a one-time set-up on the phone. The free account needs no ID and no fee and covers 50 devices. That is the owner's decision.
- **Android 17's new rules.** The permission for the local network counts only for apps built for 17 (`targetSdk` 37; ours is 35), and who has allowed "Nearby devices" is not asked again.
  Sound in the background fails without a word on 17 for *all* apps unless they are visible or run a proper service: Ring phone and the call sound have to be tried there.

## 9. What adb may do, by Android version

Rights of the shell, read from simulated phones with plain Android. "yes" means the right is there, not that a brand leaves it alone.

| | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 |
|---|---|---|---|---|---|---|---|---|---|
| Move a running app to another display (tried) | depends on the app | yes | yes | yes | yes | yes | yes | yes | yes |
| Dark mode (tried) | yes | no | yes | yes | yes | yes | yes | yes | yes |
| Do Not Disturb (tried) | no | no | yes | yes | yes | yes | yes | yes | yes |
| Pause an app (tried) | no | yes | yes | yes | yes | yes | yes | yes | yes |
| Language for one app (tried) | no | no | no | no | yes | yes | yes | yes | yes |
| Internet off for one app (switch tried) | no | no | no | no | no | no | yes | yes | yes |
| Hotspot by command (tried where it says so) | refused | – | – | taken, no hotspot seen | – | refused | refused | refused | refused |
| Right to switch tethering | no | no | yes | yes | yes | yes | yes | yes | yes |
| Right to read texts | no | yes | yes | yes | yes | yes | yes | yes | yes |
| Right to send texts | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| Right to read the call list | no | no | no | yes | yes | yes | yes | yes | yes |
| Right to place widgets | yes | yes | yes | yes | yes | yes | yes | yes | yes |
| Right to route sound | no | no | no | no | yes | yes | yes | yes | yes |

Android 12L (32) was not tried. "–": the command was not run there.

## 10. Cooler and faster (new)

What was measured on 2026-12-31 on the user's Mac, Release build, Home open, Mirror running: Conduit at **40 to 50 % of one core while something plays, 2 % when paused**.
Home on 2026-12-05: 0.75 %. Proven to be the wavy player line: the real Home page needed 101 % of a core with it and 5 % with its replacement (debug build).
The Fedora machine had used 109 minutes of processor time in 6 hours, much of it for tests: it is shut down after each use.

| | What | Goal | Size |
|---|---|---|---|
| 1 | **The wavy line and the pulsing dot: built on the Mac.** The system's animation layer moves them, nothing is laid out. About 4 % with music in the finished app. Still to do: the rest down to the goal, what keeps the window server at about 50 % of a core, and the same things on Linux (the wave, the ambient background) and in the phone app | under 3 % with music on Home, 0 when hidden | S |
| 2 | **Less heat while building.** Done: the Rust part is only built when it changed. A full day left 14.5 GB of build output (12.5 + 2.0). Debug information only as line numbers, tests of the changed part while working, every gate once before a commit, one simulated phone at a time when the Mac is warm. The slow parts are timed first, then changed | half the disk, less work per change | S |
| 3 | **scrcpy 5.2**, skipping 5.1. 5.1 repairs apps that don't open on some Android 17 phones, recordings after turning, sound that stays captured, and connections that hang (a time limit for sending). It also switched desktop mode on for every display, which broke app starts on some devices; 5.2 makes that a choice (`--vd-desktop-mode`). Our twelve patches have to be fitted, and window sizes now count real pixels. Then try app starts in PC Mode on simulated 17 | same features, fewer faults | M |
| 4 | **Measure again.** The probes on Release builds: Mac (closed, Home, Home with music, Mirror), Linux on Fedora, the phone's battery over a night with and without Conduit, transfer speed over cable and Wi-Fi | a new table in `docs/perf/` | S |
| 5 | **Memory after closing the window.** 117 MB against 35 MB after a fresh start (2026-12-05). Let the window's contents go when it is closed for a while | near a fresh start | M |
| 6 | **Uploads over the cable** were at 9.6 MiB/s against 25.6 down, because each piece waited for the one before. Sending several at once was built on 2026-12-08 and not measured since | measure; near the download | S |
| 7 | **A guard: built.** A script test refuses per-frame animation in the Mac app's pages | runs with every test | S |

## 11. Polish (new)

**Known small flaws, to be cleared together**

- Mac: a second call that rings in the middle of a call restarts the clock. Quitting within the time for Undo after "Clear all". A refused pairing code is reported late with Bluetooth. "Control the computer" and "Control from the computer" look alike.
- Linux: the call card and its pop-up still have the older buttons. Home in the Mac-like look needs 17 px more than a 1120 px window has. "Clear all" and then switching phones within 5 s. Sound output without a media player. The Mac-like Files page has no click test.
- Both: over Wi-Fi a dead link can leave the picture hanging (scrcpy 5.2 may solve it). The note about black pages is missing in PC Mode and app windows.

**Bigger steps**

| | Why | Size |
|---|---|---|
| **One look at every page, first use to daily use** | Each page side by side on Mac, Linux and phone, light and dark, small and large: words, distances, the order of buttons. After that no page changes without its picture | M |
| **More languages** | All three apps speak only English. First take the words out of the code (the script tests already hold them alike), then Hindi and Kannada or whatever the user picks. Has to be read by somebody who speaks it | L |
| **For everybody** | Screen readers: 113 labels on the Mac, only 29 on Linux and 25 on the phone. Every page by keyboard alone, large text, strong contrast, less motion | M |
| **Fewer settings** | The search finds them, but the list has grown. Count what is rarely needed and fold it away | S |
| **Say it when something fails** | Every error answers three questions: what happened, is anything lost, what to do | S |
| **Big files of code** | On Linux `settings.rs` has 3,500 lines and `pcmode.rs` 2,650. Split only when a feature needs to go in there anyway | – |

## 12. Real phones and testing (new)

The main rule says every Android phone from 9 on. Simulated phones hid the fault in Continue here until they were made like real ones, so real phones matter most.

| | What | How |
|---|---|---|
| 1 | **Brands never tried:** Samsung with One UI, Pixel, OnePlus and OPPO, Motorola, Nothing, Honor | Friends with the tester checklist and the report of section 13, one phone each |
| 2 | **Shapes never tried:** foldables, tablets | Simulated first: fold and unfold during Mirror, app windows and Continue here |
| 3 | **Simulated phones like real ones** | Unplugged touch panels and keyboards become the normal set-up of every test that moves or opens windows |
| 4 | **One evening's round** on the vivo and the POCO | The rows still open: the bank app during the Mirror, copying text, saving photos, a call with a Bluetooth headset, two calls at once |
| 5 | **Android 18** | When its first preview comes: the table in section 9 again |

## 13. New ideas from today's research (none approved yet)

| | What one does with it | How sure | Size, link |
|---|---|---|---|
| **Open an alert's app here** | A message arrives; one click opens that app in its own window on the computer. Today there is only "Open on Phone" | app windows exist; whether the right chat opens is not tried | S, adb |
| **A report testers can send** | "Copy report": phone model, versions, what works and what was refused. Never names, numbers, texts, addresses or serials, and one sees it before sending. Without it nobody can help on a phone we don't have | idea | S, any |
| **The computer's files on the phone** | In any phone app's file picker there is "My Mac". Only folders you choose, reading first, off until allowed for that phone. OPPO announced the same for its own phones | allowed (Android's public way for file providers) | M, any |
| **The phone as a microphone** | For video calls on the computer. Linux easily; the Mac needs a sound device such as BlackHole, which some have | idea | M, any |
| **A note on both** | One small pad, the same text on phone and computer. vivo's own kit has notes | idea; needs a rule for what may lie on the disk | S, any |
| **Scan the code on my screen** | A QR code on the computer opens on the phone without holding the camera to it | idea; the Mac can read codes itself | S, any |
| **Battery hints** | "Phone at 15 %" and "full, unplug it" on the computer | the level is there already | S, any |
| **Commands for power users** | `conduit send file`, `conduit open app`, for scripts, Raycast or Shortcuts. Only on the own computer, only what Conduit can do already | idea | M, any |
| **Far away** | The phone at home, you elsewhere. Written down since 2026-12-13 (Anywhere Link, phase 3) and never decided: it needs a meeting point on the internet or the user's own network such as Tailscale | the user's decision | L |

## 14. What others build (new, read or searched on 2026-12-31)

| | What it has | What it means for us |
|---|---|---|
| **AirSync** (Mac only, partly paid) | Alerts, clipboard, media; paid: apps on the Mac, desktop mode, files | Conduit has these, free, and on Linux too |
| **AndroMeld** (Mac; seen only as a search result, its page did not load) | Phone apps in windows, moves the open app over, from Android 16 | Continue here works on Android 11 and from 14 on; the others from 9 on get the whole screen |
| **OPPO O+ Connect** (Mac and Windows, own brands) | Files, apps, clipboard, remote control, on some phones unlocking the computer | Unlocking is approved here as well; the computer's files on the phone are in section 13 |
| **vivo Office Kit** (Mac and Windows, own brand) | Mirror, control, files, notes | Conduit has all but the notes, for every brand |
| **continuity** (free, Mac) | Hotspot switched on through an accessibility service, codes, clipboard | A second way for *Instant Hotspot* (section 2), if the helper fails |
| **iPhone Mirroring, macOS 27** | Free sizes, Control Center, protected films | Sizes we have. Films stay black on Android, whatever the app |

**What sets Conduit apart, and should stay so:** every brand, Mac and Linux, no account, no server, free, and it says honestly what doesn't work.

## 15. The way to the next release (new)

Nothing is released until the user says so. When it is time:

1. Section 10, items 1, 3 and 4 done, and the small flaws of section 11.
2. The evening's round on the vivo and the POCO, and at least one phone of another brand.
3. The page "What your phone can do" and the README show the features hardly anybody knows (section 3). New pictures, a film of 30 seconds.
4. The list "What's new", the tester checklist with the new rows, and a run of the whole installation as a new user on Mac and Linux.
5. Then the user's yes, `main`, the release. Places to offer it afterwards, each its own decision: Homebrew, the Arch user repository, Flathub, F-Droid.

## 16. Sources (read on 2026-12-31)

Read as pages: [scrcpy releases](https://github.com/Genymobile/scrcpy/releases) · Android 17 [features](https://developer.android.com/about/versions/17/features),
[changes for all apps](https://developer.android.com/about/versions/17/behavior-changes-all), [changes for apps built for 17](https://developer.android.com/about/versions/17/behavior-changes-17) ·
developer verification: [help page](https://support.google.com/android-developer-console/answer/16561738), [developer page](https://developer.android.com/developer-verification) ·
[AirSync](https://www.howtogeek.com/airsync-is-androids-answer-to-iphone-continuity-and-i-love-it/) · [continuity](https://github.com/GauravSingla-1/continuity-bridge) ·
O+ Connect: [unlocking](https://digitaltrends.com/phones/oneplus-coloros-17-automatic-pc-unlocking), [on the Mac](https://the-gadgeteer.com/2026/10/06/o-connect-made-me-appreciate-my-oppo-find-n6-all-over-again/) ·
[Live Activities on macOS 27.3](https://www.ideaxecution.com/live-activities-macos-27-3-menu-bar-app/) · [iPhone Mirroring in macOS 27](https://www.igeeksblog.com/iphone-mirroring-features-in-macos-27/) (a beta).

Only from search results, so less sure: AndroMeld, vivo Office Kit, [Mac files on OPPO phones](https://www.gizmochina.com/2025/02/21/oppo-find-n5-brings-o-connect-for-mac-with-seamless-file-sharing-and-remote-desktop/),
the [Mac's undocumented displays](https://github.com/Pinvou/pinvou-agent/pull/914). Apple's own pages about Live Activities on the Mac could not be read.
