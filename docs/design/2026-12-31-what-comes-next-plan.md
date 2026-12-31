# What comes next: Apple's ecosystem, and what only Android can do

Written 2026-12-31. This is the list to build from; `docs/HANDOFF.md` section 12 points here. The older research with its
sources is summed up here, so nothing outside the repository is needed.

**How sure is it?** Every idea carries one of these marks:

| Mark | Meaning |
|---|---|
| **seen** | It worked on simulated phones (plain Android 9 to 17). Brands can still take it away: a real phone decides |
| **allowed** | Android gives adb the right, or has a public way for apps. Nobody has tried it here |
| **idea** | Believed to work, not looked up or tried |

Size: **S** a few files · **M** both computer apps and often the phone app · **L** a new building block with much testing.
Link: **any** works over Conduit's own encrypted connection · **adb** needs the cable or Screen over Wi-Fi.

## 1. In short

**Start now, no decision needed, in this order**

1. **Continue here**: the app that is open on the phone moves, still running, into a window on the computer, and back.
2. **Phone apps in the Dock and the app menu**: WhatsApp starts like a program of the computer.
3. **What's running on the phone**: timers, deliveries, downloads and navigation as one live line on the computer.
4. **Light and dark together**: the phone follows the computer.
5. **Pause apps**: Instagram sleeps while you work; from Android 15 also "no internet for this app".
6. **Save everything**, then **Moving to a new phone**.
7. **What your phone can do**: a page in the app that shows these things with a *Try it* button each.
8. **A second screen**: the phone or tablet as one more display. Linux first; the Mac needs your yes, see below.
9. **Photo or scan from the phone**, straight into the document you are writing.
10. **Mouse over the edge**: the computer's mouse and keyboard move over to the phone, without Mirror.

**Fix before adding**

- **Newer scrcpy.** We bundle 5.0.1. 5.1 and 5.2 repair apps that did not open when clicked on a display of their own on some
  Android 17 phones, recordings after a rotation, and sound that stayed captured. Our twelve patches have to be fitted to it, and 5.1
  changes what window sizes mean. First look whether PC Mode and app windows have that fault at all: Conduit starts apps itself.
- **Linux** has "Call a number" and the new call card's words, but its call card still has the older buttons.
- **Real phones.** Only a vivo, a POCO and a Samsung J6 were ever tried. Samsung's One UI, Pixel, OnePlus/OPPO and Motorola are missing.

**Needs your yes first**

| What | Why it is your decision |
|---|---|
| Reading and writing text messages (SMS) | The most private data on the phone. Chats in the newer RCS format would be missing |
| Unlocking the computer with the phone | The computer's password would have to be stored on it |
| Memory cards in Files | Changes the hard rule that Conduit only touches the phone's own storage |
| Keeping copied texts after a restart | Changes the rule that they never reach the disk |
| A second screen on the Mac | Rests on an interface Apple does not document. Other open apps use it, but a macOS update may break it |

**Blocked by "no paid Apple account"** (your decision of 2026-12-27): the phone as a webcam in every Mac app. Linux has it.
Maybe also Mac widgets, Live Activities (from macOS 27.3 on) and actions for the Shortcuts
app: whether macOS loads those from an app signed without an account is unknown. One small test program answers it, and the answer
decides whether they move to "start now".

## 2. Every Apple feature, and where Conduit stands

Taken from Apple's own list (support.apple.com/108046 and apple.com/macos/continuity, read 2026-12-31).

| Apple's feature | Conduit | What is missing, how it could be done |
|---|---|---|
| **AirDrop** | have | Share sheet, dragging, whole folders. To other people's devices Google brings AirDrop to phones itself (over 70 models) |
| **AirPlay to Mac** | have | The phone's screen and sound on the computer. The other way, the computer's sound on the phone: M, any, idea |
| **iPhone Mirroring** | have, and more | See section 3: the iPhone has to stay locked meanwhile, and its camera and microphone don't work |
| **Universal Clipboard** | have | Text and pictures both ways, files into the open app |
| **iPhone calls on the Mac** | have | Answer, end, mute, hold, keypad, record, talk through the computer, call a number or somebody by name. Open: a call history (S, any) |
| **Text Message Forwarding** | partly | Answering an alert works. Reading older texts and starting a chat needs your yes. Until then: "Messages" as an app window |
| **Handoff** | partly | Links and files go both ways. **Continue here** (section 4) goes further than Apple: it needs no help from the app |
| **Notifications and Live Activities** | partly | Alerts are there. **What's running on the phone** is missing: S, any, idea |
| **Continuity Camera: webcam** | Linux only | Mac: blocked, see above. Until then OBS can pass on Conduit's camera window |
| **Continuity Camera: photo or scan** | missing | macOS lets an app offer services in other apps' menus. Take the picture on the phone, straighten the page on the Mac with Apple's own tools, hand it back as picture or PDF. M, any, allowed. Linux: into the clipboard and Files |
| **Continuity Sketch and Markup** | missing | After the scan: draw or sign on the phone, the result lands in the document. M, any, idea |
| **Sidecar (second screen)** | partly | The phone can show and control the computer's screen already. New is a display of its own: Linux through the desktop's official way where it has one, the Mac through an interface Apple does not document (other open apps use it; an update may break it). M, any, allowed |
| **Universal Control** | partly | The phone as touchpad and keyboard is there. The other way is **Mouse over the edge**: a real mouse and keyboard as if plugged into the phone. The Mirror's Game mode does this already, inside its window. M, adb, seen there |
| **Instant Hotspot** | missing | The plain command does not help (refused on 9, 14 and newer). But adb holds the right to switch tethering from Android 11 on, so a small helper like the one for calls may do it. M, adb, allowed. The catch: without any network only the cable or Bluetooth reaches the phone |
| **Auto Unlock** | missing | **Locking** the computer when the phone leaves is safe: M, any (Bluetooth), idea. Unlocking needs your yes |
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
| **Continue here** | You write a message on the phone and sit down: one click, and the same app with the same half-written text is a window on the computer. "Back to the phone" returns it | 10 on (own displays) | seen, see section 5 | M, adb |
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

## 5. Continue here, the first one to build (written on 2026-12-31, see HANDOFF 10.7z)

**What was tried** (2026-12-31, simulated phones): one app was opened on the phone's own screen, moved to a second display with
`am display move-stack`, and moved back.

| Android | App | Result |
|---|---|---|
| 9 | Settings | goes over and comes back, same process |
| 9 | Contacts, new entry | **the app crashed** on the way and was closed; what was typed is lost |
| 10, 11, 12, 13 | Settings | goes over and comes back, same process and task |
| 14 | Contacts, new entry with typed text | goes over and comes back, **the typed text is still there** |
| 15, 16 | Contacts, new entry | goes over and comes back, same process and task; the text could not be read by the test |
| 17 | Settings | goes over and comes back, same process |

The displays above were Android's own test displays. The window on the computer needs one that **scrcpy** makes, so that was tried too,
with Settings: on 11, 12, 14 and 17 it goes over and comes back, same process. When the window is closed while the app is in it
(scrcpy's `--no-vd-destroy-content`), the app is back on the phone's screen and still running. On 10 it could not be tried: the simulated
phone's video encoder fails (two encoders tried) before scrcpy shows a picture. 13, 15 and 16 were not tried this way.

**Measured afterwards** (HANDOFF 10.7z): the same process does not mean that nothing is lost, because Android may build a page anew when it changes
displays. With exactly the phone's size and density no simulated phone did that. The real one (vivo, Android 16) does it at every move, since the new
display has no touch panel. That is what turning the phone does to an app; text in a new contact was still there afterwards. The user's first try lost a typed search and a video that way, so it was fixed the same day for Android 14 and later (HANDOFF 10.7z).

**Android 9 can't have it:** the window needs a display of its own, which scrcpy makes from Android 10 on. There the button is hidden and Conduit says why.

**Not tried:** a real phone, any brand's own Android, video, games, split screen, and an app that refuses other displays.

**How it should work**

1. *Continue here* stands in the menu bar, on Home and in the search. It does not name the app: that would mean watching all the time what is open on the phone.
2. Conduit makes a display in the size of the phone (as app windows do), moves the task there and shows the window. The phone goes to its home screen.
3. The window has *Back to the phone*. Closing it does the same: nothing may be lost by closing a window. scrcpy's
   `--no-vd-destroy-content` does that, and PC Mode uses it already.
4. If the app ended on the way, Conduit starts it anew in the window and says so. If it refuses other displays, it stays on the phone, and Conduit says that.
5. The name of the app in front is only read at the click, and never logged.
6. An app window that was opened the usual way stays as it is: it starts the app itself, there is nothing to bring back.

**Where it goes in the code:** `AppWindowController.swift` and `features/app_windows.rs` (an app window that starts empty and takes a running
app), `HandOver.swift` and `shell/hand_over.rs` (they find the app in front of a display already), one new vetted command in
`PhoneShellCommand` and `shell.rs` that reads the task and moves it. Nothing new on the phone, no new part of the protocol.

**Done when:** it was tried on simulated 10 to 17 with an app that keeps text, one that does not, one that plays video and one that refuses, with
the connection cut and Conduit quit while the app is on the computer (it has to land on the phone each time), and on one real phone.

## 6. Built today: "This phone's screen is broken"

A switch for each phone in Settings › Set up your phone (Mac and Linux). Mirror opens by itself every time that phone connects, once per
visit: one that you close stays closed, a dropped connection brings it back (three tries). Never over PC Mode, the camera or under
Privacy Blur. It grants nothing on the phone; it points to "Keep this Mac allowed", which has its own switch.

## 7. Not doing, and why

- **Both cameras at once**, **WhatsApp files inside alerts**: decided 2026-12-29.
- **Speaking AirDrop, Quick Share or LocalSend**: opens the computer to devices that are not paired; Google does the first two itself.
- **Taking over from Android's own "Continue On"** (new in 17): it passes activities between Android devices only.
- **One inbox for all chats**: needs servers and accounts.
- **Showing pages that apps protect**: from Android 12 on nothing on a computer can, and there should be no trick.

## 8. A date to keep in mind

Google's check of developers goes worldwide in 2027. Apps installed over adb stay free, so installing the companion by cable goes on
working. Installing its file by hand on the phone will need either a registered developer (ID and 25 dollars; a free account covers 50 devices)
or a waiting time of a day on the phone. That is the owner's decision.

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
