"""A call that starts here, by number or by name, and a phone whose screen is broken: with a pretend adb, so nothing is ever dialled."""
from desk import *

CALLS, SETTINGS, SERIAL, NUMBER = f"{BOX}/calls", f"{os.environ['XDG_CONFIG_HOME']}/conduit/settings.json", "PHONE0001", "+49 (0)30 123-456"
with open(f"{BOX}/bin/adb", "w") as f: f.write(f"""#!/bin/bash
cd '{BOX}'; on() {{ [ -e "on-$1" ]; }}
[ "$1" = track-devices ] || echo "$*" >>'{CALLS}'
list() {{ on cable && echo "{SERIAL} device usb:1-1 product:p model:Demo_Phone device:d transport_id:1"; }}
case "$*" in
  "track-devices -l") last=x; while :; do s=$(list); [ "$s" = "$last" ] || {{ last=$s; b=${{s:+$s$'\\n'}}; printf '%04x%s' "${{#b}}" "$b"; }}; sleep 0.2; done ;;
  "devices -l") echo "List of devices attached"; list; exit ;;
esac
on cable || exit 1
case "$*" in
  *"pm path"*) echo package:/data/app/base.apk ;;
  *action.CALL*) on refuses && echo "java.lang.SecurityException: Permission Denial: not allowed" && exit 255; echo "Starting: Intent {{ act=android.intent.action.CALL }}" ;;
  *AskForContacts*) on refuses && exit 1; echo "Starting: Intent {{ cmp=com.conduit.companion/.AskForContacts }}" ;;
  *) exit 1 ;;
esac
exit 0
""")
def on(what): open(f"{BOX}/on-{what}", "w").close()
def off(what): os.remove(f"{BOX}/on-{what}")
def calls(word):
    if not os.path.exists(CALLS): return []
    with open(CALLS) as f: return [l.strip() for l in f if word in l]
def dialled(): return calls("action.CALL")
def settle(**what):
    with open(SETTINGS) as f: s = json.load(f)
    s["phones"][0].update(usb_serial=SERIAL); s.update(whats_new_seen="2999.01.01", **what)
    with open(SETTINGS, "w") as f: json.dump(s, f)
def quit_(p): p.terminate(); p.wait()
def can(want): return any(name(n) == want and st.contains(Atspi.StateType.SENSITIVE) for n, st in walk(app()) if n.get_role_name() in BUTTONS)
def sheet(): return has("Your phone makes the call")
def click_last(want):
    """The window's own button of that name comes first."""
    a = [n for n, st in walk(app()) if n.get_role_name() in BUTTONS and name(n) == want and n.get_n_actions()]
    return a[-1].get_action_iface().do_action(0)
def open_sheet():
    keys.key("ctrl+k"); until(lambda: has("Search"), 4); wait(.5); fill("call a number"); wait(.8); keys.key("enter"); return until(sheet, 6)

on("cable"); settle(theme="dark"); keys = Keys(); app_ = start()
say("connected", until(lambda: has("Quick Controls") or has("Phone screen"), 25)); wait(1.5); size(1120, 820); phone("hang-up")

# ---- A call that starts here ------------------------------------------------------------------------------------------
say("the search opens the window for a number", open_sheet()); wait(.6); picture("dial-1-empty")
say("nothing to call yet", not can("Call"))
for bad in ("*#06#", "192.168.1.20", "12"):
    fill(bad, "Name or number"); wait(.4); say(f"{bad} is no number to call", not can("Call"))
fill(NUMBER, "Name or number"); wait(.4); say("a number as people write it is one", can("Call")); picture("dial-2-number")
say("and nothing was dialled by typing", not dialled())
on("refuses"); click("Call"); say("a phone that refuses: said, and the window stays", until(lambda: has("did not let this computer start a call"), 10) and sheet()); picture("dial-3-refused"); off("refuses")
n = len(dialled()); fill(NUMBER + " ", "Name or number"); wait(.3); click("Call"); say("dialled once, only the digits", until(lambda: len(dialled()) == n + 1, 8) and dialled()[-1].rstrip("'\"").endswith("tel:+4930123456") or f"!! {len(dialled()) - n}")
say("says that it calls", until(lambda: has(f"Calling {NUMBER}"), 3)); wait(.5); picture("dial-4-calling")
phone("dialled"); say("the phone has it: the window closes itself", until(lambda: not sheet(), 8)); say("and the call shows whom it goes to", until(lambda: has(NUMBER), 8) and has("End")); wait(.6); picture("dial-5-up")
open_sheet(); fill("030 999999", "Name or number"); wait(.3); click("Call"); say("no second call in the middle of one", until(lambda: has("in a call already"), 5) and sheet() and len(dialled()) == n + 1); keys.key("esc"); say("Esc closes it", until(lambda: not sheet(), 4))
phone("hang-up"); wait(1)

# ---- Somebody from the phone's contacts -------------------------------------------------------------------------------
def field(): return next((Atspi.Text.get_text(n.get_text_iface(), 0, -1) for n, st in walk(app()) if st.contains(Atspi.StateType.EDITABLE) and name(n) == "Name or number"), None)
open_sheet(); say("an older app on the phone: said once", until(lambda: has("update Conduit on your phone"), 5)); picture("dial-7-old"); keys.key("esc"); wait(.6)
phone("contacts off"); n = len(dialled()); open_sheet(); say("not allowed yet: the window offers it", until(lambda: has("Find people by name") and can("Allow on the phone"), 5)); picture("dial-8-allow")
on("refuses"); click("Allow on the phone"); say("a phone that can't ask: how to do it by hand", until(lambda: has("turn on “Contacts for calls”"), 6)); off("refuses"); picture("dial-8-by-hand")
click("Allow on the phone"); say("the phone asks its user", until(lambda: len(calls("com.conduit.companion/.AskForContacts")) == 2, 5) and has("Answer the question on your phone")); wait(2); say("and nothing opens by itself", not has("Ana Torres")); picture("dial-9-asking")
phone("contacts on"); say("allowed: the favourites are there", until(lambda: has("Ana Torres") and has("आशा राव"), 6) and not has("Okafor") and not has("Answer the question")); wait(.4); picture("dial-10-favourites")
fill("zzz", "Name or number"); say("nobody by that name", until(lambda: has("Nobody found"), 4) and not can("Call")); picture("dial-11-nobody")
fill("okaf", "Name or number"); say("found by a part of the name, shown as plain text", until(lambda: has("Ben <b>Okafor</b>"), 4) and not has("Ana Torres")); wait(.3); picture("dial-12-found")
keys.key("down"); wait(.2); keys.key("enter"); wait(.6); say("Enter only fills in the number", field() == "555 0103" and len(dialled()) == n and can("Call") or f"!! {len(dialled()) - n}"); say("and both numbers stay in the list", len([t for t in texts() if t == "Ben <b>Okafor</b>"]) == 2 or texts()); picture("dial-13-picked")
keys.key("enter"); say("the second Enter calls", until(lambda: len(dialled()) == n + 1, 8) and dialled()[-1].rstrip("'\"").endswith("tel:5550103") or f"!! {len(dialled()) - n}"); say("and says whom", until(lambda: has("Calling Ben <b>Okafor</b>"), 3))
phone("dialled"); say("the call shows the name", until(lambda: not sheet(), 8) and until(lambda: has("Ben <b>Okafor</b>") and has("End"), 8)); wait(.6); picture("dial-14-up"); phone("hang-up"); wait(1)
open_sheet(); until(lambda: has("Ana Torres"), 5); fill("neighbour", "Name or number"); until(lambda: has("Neighbour 9"), 4); [keys.key("down") for _ in range(8)]; wait(.4); picture("dial-15-long"); keys.key("esc"); until(lambda: not sheet(), 4)

keys.key("ctrl+k"); wait(.8); fill("030 777777"); wait(1); say("a number typed into the search is offered", has("Call 030 777777") or [t for t in texts() if "777777" in t]); picture("dial-6-search"); keys.key("esc"); wait(.4); keys.key("esc"); wait(.4)
quit_(app_)
with open(f"{OUT}/app.log") as f: log = f.read()
say("no number and no name in the log", not any(x in log for x in ("4930123456", "123-456", "777777", "999999", "Okafor", "Ana Torres", "555010", "Neighbour")))

# ---- A phone whose screen is broken -------------------------------------------------------------------------------------
TITLE = "This phone's screen is broken"
def row(): return next(((n, st.contains(Atspi.StateType.CHECKED)) for n, st in walk(app()) if n.get_role_name() == "switch" and name(n) == TITLE), (None, None))
# The pretend phone has no picture to show, so an open Mirror says that it stopped.
def mirror(): return has("Mirroring stopped") or has("Connecting") and has("Turn the phone's screen off")
def shut(): click_last("Close"); return until(lambda: not mirror(), 5)
def find_row():
    click("Settings (Ctrl+,)") if has("Settings (Ctrl+,)") else click("Settings"); wait(1)
    if not has("Search settings"): click("All settings"); wait(.8)
    fill("broken screen", "Search settings"); wait(.8); keys.key("enter"); return until(lambda: row()[0], 6)
app_ = start(); until(lambda: has("Phone screen"), 25); wait(2); size(1120, 820)
say("off at first: Mirror does not open by itself", not mirror())
say("the search in Settings finds the switch", find_row()); wait(.6); say("off", row()[1] is False and has("Cracked, dark or without touch")); picture("dial-7-broken-off")
switch(TITLE); say("on: says what it does", until(lambda: row()[1] and has("Mirror opens by itself every time this phone connects. Where"), 5))
say("and Mirror opens at once", until(mirror, 12)); wait(1.5); picture("dial-8-broken-on")
quit_(app_)
app_ = start(); say("the next time the phone is there it opens by itself", until(mirror, 25)); wait(1); picture("dial-9-by-itself")
say("closed by the user", until(shut, 6)); wait(6); say("it stays closed", not mirror())
off("cable"); wait(5); on("cable"); wait(6); say("a short gap is no new visit", not mirror())
off("cable"); wait(23); on("cable"); say("gone for longer: it opens once more", until(mirror, 12))
say("still running", app_.poll() is None); quit_(app_)

# ---- The other look -------------------------------------------------------------------------------------------------------
app_ = start("CONDUIT_UI=mac"); until(lambda: has("Phone screen"), 25); wait(1.5); size(1120, 820)
open_sheet(); until(lambda: has("Ana Torres"), 5); wait(.4); picture("dial-16-mac-look-favourites"); fill("okaf", "Name or number"); say("the other look finds people too", until(lambda: has("Ben <b>Okafor</b>"), 5)); wait(.4); picture("dial-16-mac-look-people"); keys.key("esc"); until(lambda: not sheet(), 4)
say("the other look has the switch too, and it is on", find_row() and row()[1]); wait(.6); picture("dial-10-mac-look")
switch(TITLE); say("off again", until(lambda: row()[1] is False and has("Cracked, dark or without touch"), 5))
say("only ever this phone", all(c.startswith(f"-s {SERIAL} ") or c.startswith(("devices", "start-server", "version", "--version")) for c in calls("")))
quit_(app_)
with open(SETTINGS) as f: say("and nothing of it is kept", "brokenScreen" not in f.read())
print(f"{len(failed)} failed" + "".join("\n  " + f for f in failed)); sys.exit(bool(failed))
