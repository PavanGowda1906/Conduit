# Live checks on a real PC and phone

What tests can't show. Write the date, Windows version, phone model and Android version beside each tick; no serials, names
or phone content. Pairing comes first: its steps are in `PORTING-STATUS.md`, section A3.

## Clipboard (D6)

Tried on 2027-01-02: Windows 11, realme RMX3867, Android 16, over the cable.

- [x] Text both ways: Send text, Copy clipboard to phone, and a copy on the phone; Win+V does not list the phone's text.
- [x] The PC shows "Text received from your phone", the phone "Text received from your computer"; never the text itself. On the phone it is off by default since then (Settings > Clipboard).
- [ ] Pictures both ways, with their notices.
- [ ] Over Wi-Fi.

## A4: around the window (Manoj)

Without a phone:

- [ ] Closing hides the window; the tray icon stays; a click and "Open Conduit" bring it back in front.
- [ ] "Quit Conduit" ends it: no icon left, no `Conduit` process, clipboard empty if Conduit wrote it.
- [ ] Explorer restarted (Task Manager): the icon comes back.
- [ ] Starting Conduit again while it is hidden, minimized and behind another window brings the first one forward.
- [ ] A hotkey works from another program; a chord that another program holds is named in Settings > Shortcuts.
- [ ] "Start with Windows" and "Start minimized": after signing in there is only the icon.
- [ ] Moved window: same place after a restart, also on a second monitor with another scale, and after unplugging that monitor.
- [ ] `powercfg /requests` (as administrator) names no Conduit while nothing of the phone is shown.

With a phone:

- [ ] An alert pops up while typing in another program: the typing goes on there; no taskbar button, not in Alt+Tab.
- [ ] The pop-up is missing in a screenshot (Win+Shift+S) and in a shared screen.
- [ ] Dismiss, Open Alerts and Copy code do what they say; the time stops while the pointer is on the card.
- [x] A call stays until it ends; Answer and Decline work. 2027-01-02, Windows 11, realme RMX3867, Android 16; needs "Calls" on in the phone app.
- [ ] All three positions, 100 % and 150 % scale, a high-contrast theme.
- [ ] "Do not disturb", a presentation and a full-screen app: alerts follow Settings > Alerts.
- [ ] Sleep and wake: connected again within seconds.
- [ ] Media controls on: title and picture in the volume flyout, media keys work; off: gone at once.
- [ ] Generic notification on: it says only "New alert on your phone"; clicking opens Alerts; none left after Quit.

## A5: mirror, camera, without the cable (Manoj)

The mirror runs without noticeable lag since the 60 fps limit: 2027-01-02, Windows 11, realme RMX3867, Android 16; by eye, route not noted.

- [ ] Mirror over USB: opens without a console flash, title is the phone's name, closing it says "idle". Size, rotation, screen off, touches.
- [ ] Record 30 s, "Stop recording": the file is in `Videos\Conduit` and plays. The same by quitting Conduit meanwhile.
- [ ] Camera: front, back, every lens listed; camera in use by another app; Android 11 or older says it can't.
- [ ] Pull the cable while mirroring: "phone offline", no scrcpy process left.
- [ ] End Conduit in Task Manager while mirroring: scrcpy ends too.
- [ ] Wireless: turn on with the cable, pull it, mirror over Wi-Fi. Turn off: Shizuku still works (5555 open).
- [ ] Restart the phone, Wireless debugging on and paired with this PC, no cable: works again by itself after connecting.
- [ ] `netstat -ano`: the bridge listens on `127.0.0.1` only.

## A6: PC Mode (Manoj)

- [ ] Starts on the chosen monitor, text is sharp, at 100 %, 150 % and 200 %. Own size and density too.
- [ ] Two apps open, listed, brought to front, closed. Right click opens a menu. Typing works.
- [ ] Stop, close its window, pull the cable, end Conduit in Task Manager: no Conduit desktop on the phone's own screen; the
  three settings in Developer options are as before (after a crash: at the next connection).
- [ ] An app in its own window without PC Mode; opening it again brings it to the front.
- [ ] Volume and brightness follow; adaptive brightness is on again after Conduit ends.

## A7: Remote PC (Manoj)

- [ ] Opening the page on the phone only asks. Nothing moves before "Allow and start".
- [ ] Pointer, clicks, scrolling, typing (also é, emoji), shortcuts, media keys, on each of two monitors with different scale.
- [ ] The sign stays on top; its Stop and the red bar end it at once. A held key or button is let go.
- [ ] Ends when the phone leaves its page, disconnects, and when this PC is locked. It asks again next time.
- [ ] A UAC prompt: the picture stops, and the phone can't click it.

## A8: installer and command line (Manoj)

- [ ] Installer on a PC without developer tools: no administrator question, starts, one taskbar icon when pinned.
- [ ] Update over a running Conduit: it asks to quit; afterwards still paired.
- [ ] Uninstall with No, install again: still paired. Uninstall with Yes: nothing of `PLATFORM.md`, "What Conduit leaves", is there.
- [ ] `conduit-cli status`, `ls`, `send`, `get`, `rm`, `clip get`, `clip set`, `mirror --record` with the phone, over cable and Wi-Fi.
- [ ] `conduit-cli pair`: No at either question leaves nothing in `conduit-cli doctor`.

## A9: only on Windows (Manoj)

- [ ] Send to > Conduit with three files (spaces, é, a long path), with Conduit running and not running: one card, sent after Send.
- [ ] A folder among them: refused, nothing sent. Switch off: gone from the Send to menu.
- [ ] Jump list: each task with Conduit running, hidden and not running.
- [ ] Badge: green, amber, red; still there after hiding and showing the window and after Explorer restarted; gone after Quit.
- [ ] Hello lock: on needs the PIN; Cancel leaves it off. Forget a phone: Cancel keeps it. The prompt is in front of Conduit.
