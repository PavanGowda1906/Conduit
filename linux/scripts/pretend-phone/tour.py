"""Every page and the things that go between the app and a phone."""
import json
from desk import *
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf

CONFIG, DATA, HOME = (os.environ[k] for k in ("XDG_CONFIG_HOME", "XDG_DATA_HOME", "HOME"))
def state(key):
    w = phone("state").replace("wrong keys", "wrong").split()
    return w[w.index(key) + 1]
def becomes(key, value, s=6): return until(lambda: state(key) == value, s)
def saved(size): return any(os.path.getsize(f"{HOME}/Downloads/{f}") == size for f in os.listdir(f"{HOME}/Downloads"))
landed = []
keys = Keys()
def on_focus(e):
    if e.detail1: landed.append(e.source)
def tab(back=False):
    """What the next Tab lands on: (role, name); None when nothing takes the keyboard."""
    n = len(landed); keys.key("shift+tab" if back else "tab")
    if not until(lambda: len(landed) > n, 1.5, 0.01): return None
    wait(0.02); return landed[-1].get_role_name(), name(landed[-1])
def tab_round(back=False, most=400):
    """Everything Tab reaches until it is back at the first, or [..., None] where it sticks."""
    out = [tab(back)]; first = landed[-1] if landed else None
    while out[-1] and len(out) < most:
        out.append(tab(back))
        if landed[-1] == first: return out
    return out + [None]
def choice(want):
    """An entry of the open menu: GTK names it only by its label."""
    for n, _ in walk(app()):
        if n.get_role_name() == "menu item" and any(name(r.get_target(0)) == want for r in n.get_relation_set()):
            return "ok" if n.get_action_iface().do_action(0) else "!! failed"
    return f"!! no entry {want!r}"
def clipboard(): return subprocess.run(["wl-paste", "-n"], capture_output=True, text=True, timeout=5).stdout

for file in ("letter one.txt", "table.csv"):
    with open(f"{HOME}/{file}", "w") as f: f.write("x" * 70)
recent(f"{HOME}/letter one.txt", f"{HOME}/table.csv")
app_ = start()
say("connects", becomes("sessions", "1", 25)); wait(1.5); click("Got it"); wait(0.5)
say("the phone's battery, song and alerts", all(has(t) for t in ("64%", "Sample Song", "First sample"))); picture("home")

phone("notify 7 New sender|Something new"); say("a new alert reaches the desktop", bool(until(lambda: notes, 6)))
def drawn():
    w, h, stride, alpha, bits, _, pixels = notes[max(notes)]["image"] or (0, 0, 0, False, 8, 0, b"")
    if w: GdkPixbuf.Pixbuf.new_from_bytes(GLib.Bytes.new(bytes(pixels)), GdkPixbuf.Colorspace.RGB, alpha, bits, w, h, stride).savev(f"{OUT}/alert-picture.png", "png", [], [])
    return w
say("with the sender's picture", drawn() == 128)
emit("ActionInvoked", GLib.Variant("(us)", (max(notes), "default"))); say("a click on it opens it on the phone", becomes("opened", "1"))
emit("NotificationReplied", GLib.Variant("(us)", (max(notes, default=0), "hello")))
say("the reply reaches the phone", until(lambda: "replies [5]" in phone("state"), 6))
n = len(notes); phone("call"); say("a call shows, with its buttons", until(lambda: "Answer" in texts() and len(notes) > n, 6)); picture("call")
phone("caller Ana Torres"); say("and who is calling, once the phone's alert says so", until(lambda: "Ana Torres" in texts(), 6)); picture("caller")
named = lambda: [v["title"] for v in notes.values() if "Ana Torres" in str(v)]
say("in one notice, not two", until(lambda: len(named()) == 1, 3) or f"!! {len(named())} of {len(notes)}")
n = len(notes); phone("answered old"); say("answered, it stays with a clock and an end", until(lambda: "End call" in texts() and has("0:0"), 6) and len(notes) >= n)
say("with only what this phone can do", all(has(t) for t in ("Mute", "More call buttons")) and not has("Keypad"))
click("Mute"); say("muted, and it says so", until(lambda: "call [Mute(true)]" in phone("state") and has("Mute, on") and has("Muted"), 5)); picture("call-muted")
click("More call buttons"); say("more buttons: first what that means", until(lambda: has("with their numbers") and has("take it back") and "Allow" in texts(), 5)); picture("call-more")
click("Allow"); say("without a way to allow it, it says what to do", until(lambda: has("Connect the phone with a cable once") and not has("with their numbers"), 5))
phone("answered three"); say("a phone that allows it has them all", until(lambda: all(has(t) for t in ("Keypad", "Hold", "Bluetooth", "Speaker")) and not has("with a cable once"), 5))
click("Keypad"); wait(0.6); click("5"); click("#"); click("Bluetooth"); click("Hold")
say("each reaches the phone", until(lambda: "Key('5'), Key('#'), Route(Bluetooth), Hold(true)]" in phone("state") and has("On hold"), 5) or f"!! {phone('state')}"); picture("call-keypad")
emit("ActionInvoked", GLib.Variant("(us)", (max(notes), "call-mute"))); say("the notice mutes too", until(lambda: "Hold(true), Mute(true)]" in phone("state"), 5))
phone("answered"); say("two places: one button", until(lambda: not has("Bluetooth") and has("Speaker"), 5)); size(400, 700); picture("call-narrow"); size(1120, 780)
phone("hang-up"); say("and goes", until(lambda: "Answer" not in texts() and "End call" not in texts() and not has("Keypad"), 5))
def kept(): return sorted((f, os.path.getsize(f"{HOME}/Pictures/Conduit/{f}")) for f in os.listdir(f"{HOME}/Pictures/Conduit") if not f.startswith(".")) if os.path.isdir(f"{HOME}/Pictures/Conduit") else []
phone("photo IMG_0.jpg 900"); wait(1.5); say("a new photo is not saved unasked", kept() == [])
click("Settings (Ctrl+,)"); wait(1.2)
for other in ("Photos and screenshots", "Copy photos and screenshots by itself"): switch(other); wait(0.3)
say("the phone is told to keep its photos to itself", becomes("pictures", "false"))
switch("Save new photos and screenshots by itself"); say("saving them alone is reason enough", becomes("pictures", "true")); picture("settings-save-photos")
for order in ("IMG_1.jpg 5000", "IMG_1.jpg 5000", "IMG_1.jpg 7000", "IMG_2.jpg 9000"): phone(f"photo {order}"); wait(0.4)
want = [("IMG_1 (2).jpg", 7000), ("IMG_1.jpg", 5000), ("IMG_2.jpg", 9000)]
say("saved by itself once that is on, none twice and none replaced", until(lambda: kept() == want, 8) or f"!! {kept()}")
# Closed, or its search field would be the one the next steps type into.
def settings(): return next((n for n, _ in walk(app()) if n.get_role_name() == "frame" and "Settings" in name(n)), None)
next(n for n, _ in walk(settings(), 1) if n.get_role_name() in BUTTONS and name(n) == "Close" and n.get_n_actions()).get_action_iface().do_action(0)
say("Settings close", until(lambda: not settings(), 4))
phone("battery 9"); say("a low battery", until(lambda: has("9%"), 5))

click("Pause"); say("the phone pauses", becomes("playing", "false"))
say("no heart beside the player's own buttons", not has("Like")); phone("plain-player")
say("one without them", until(lambda: "Like" in texts(), 5)); click("Like"); say("and it reaches the phone", becomes("rating", "Up"))
click("Ring phone"); say("the phone rings", becomes("ringing", "true"))
click("Stop ringing" if has("Stop ringing") else "Ringing Phone"); say("and is quiet", becomes("ringing", "false"))
subprocess.run(["wl-copy", "abc"], timeout=5); click("Send this computer's clipboard"); say("the clipboard to the phone", becomes("clipboard", "3"))
phone("copy a longer text"); click("Get the phone's clipboard"); say("and from it", until(lambda: clipboard() == "a longer text", 6))

click("Files"); wait(1.5); click("Open Download"); wait(1.2); picture("files")
for file, size in (("notes.txt", 15), ("big.bin", 30 << 20)):
    click(f"Download {file}"); wait(1.2); click("Save"); say(f"download {file}", until(lambda: saved(size), 30)); wait(0.8)
files = lambda: [name(n) for n, st in walk(app()) if n.get_role_name() == "list item"]
def named(button, text, done): click(button); wait(1); fill(text); wait(0.3); answer(done); wait(1.2)
choose("Files", "notes.txt"); wait(0.6); click("Rename"); wait(1.2); say("renaming keeps the ending", selected() == "notes"); picture("rename"); answer("Cancel"); wait(0.6)
named("New Folder", "Trip", "Create"); say("a new folder", until(lambda: "Trip" in files(), 4))
named("Rename", "notes.txt", "Rename"); say("no second one of a name", "Trip" in files() and has("already exists"))
named("Rename", "Journey", "Rename"); say("renamed", "Journey" in files() and "Trip" not in files())
click("Delete"); wait(1); say("asks before it deletes", has("can't be brought back")); picture("delete"); answer("Delete")
say("and deletes", until(lambda: "Journey" not in files(), 5))
click("Upload files"); wait(2); say("two files to send", choose("Upload to Download", "letter one.txt", "table.csv") == 2); wait(0.5); answer("Upload")
say("asks about the name that is taken", until(lambda: has("is already there"), 8)); picture("taken"); answer("Keep both")
say("both on the phone, and the old one", until(lambda: {"letter one.txt", "table.csv", "table (2).csv"} <= set(files()), 10)); wait(1); picture("uploaded")
click("More"); wait(0.6); picture("files-menu"); choice("Transfer history"); say("all in Activity, the newest on top", until(lambda: has("since Conduit started") and (t := " ".join(texts())).find("letter one.txt") < t.find("big.bin") > 0, 5)); picture("history")
click("Apps"); say("apps by their names", until(lambda: has("Race"), 5) and not has("com.example.")); picture("apps")
click("Alerts"); wait(1); picture("alerts"); click("Mark as read"); say("a button of an alert", becomes("actions", "1"))
click("Dismiss"); say("dismissed on the phone too", becomes("notifications", "2"))
click("Clear all"); say("cleared here, and the phone not told yet", until(lambda: has("No alerts") or not has("First sample"), 3) and state("notifications") == "2")
click("Undo"); say("undone", until(lambda: "Clear all" in texts(), 3)); wait(6); say("and the phone still has them", state("notifications") == "2")
click("Clear all"); say("without Undo the phone clears them too", becomes("notifications", "0", 10)); picture("alerts-cleared")
click("Mirror"); wait(1.2); picture("mirror")
click("Phone screen options"); wait(0.6); say("the options open", has("Picture quality")); picture("mirror-options"); click("Activity"); wait(1); picture("activity"); click("Home"); wait(0.8)

phone("drop"); say("back after a drop", becomes("sessions", "2", 20)); wait(1)
click("Phones and connection"); until(lambda: has("Pair a phone"), 4); click("Disconnect"); say("disconnected", until(lambda: has("Not connected"), 5)); click("Connect"); say("connected again", becomes("sessions", "3", 15)); wait(1)
click("Files"); wait(1); phone("slow 40"); click("Download big.bin"); wait(1.2)
fill("half.bin")
click("Save"); say("a slow download shows how far it is", until(lambda: has("s left"), 5)); picture("transfer")
with open(f"{BOX}/orders", "w") as f: f.write("gone 9\n")
# The button above the list, word for word: the small card at the bottom says it with "…", and a moment earlier.
say("a copy that is cut off waits", until(lambda: "Waiting for the phone" in texts(), 6)); picture("transfer-waits")
upload = lambda: next((place(n) for n, _ in walk(app()) if name(n) == "Upload files"), None)
# Measured before the picture is taken: a little later the page says that the phone doesn't answer, without the button.
was = upload(); click("Waiting for the phone"); listed = until(lambda: any(t.startswith("Cancel ") for t in texts()), 4); now = upload()
say("each copy with Cancel", listed); picture("transfer-list"); say("and nothing moved", was is not None and was == now)
say("it has not failed", not has("Transfer failed"))
keys.key("esc"); wait(0.4); click("Home"); say("says that the phone is away", until(lambda: has("Looking for Pretend Phone"), 8)); picture("away")
say("back once it is there", until(lambda: "sessions 1" in phone("state"), 60)); wait(1)
half = f"{HOME}/Downloads/half.bin"
say("and the copy goes on by itself", until(lambda: os.path.exists(half) and os.path.getsize(half) == 30 << 20, 60))
phone("forget"); say("a phone that forgot the pairing: pair again", until(lambda: has("Pair again"), 20)); picture("forgot")
wait(3); say("asked once, or the phone would lock this computer out", state("wrong") == "1")

click("Settings (Ctrl+,)"); wait(1.8); picture("settings")
listener = Atspi.EventListener.new(on_focus); listener.register("object:state-changed:focused")
page = next(n for n, _ in walk(app()) if n.get_role_name() == "frame" and "Settings" in name(n))
can = [name(n) for n, st in walk(page, 1) if n.get_role_name() == "switch" and st.contains(Atspi.StateType.SENSITIVE)]
for back in (False, True):
    got = tab_round(back); lost = [s for s in can if ("switch", s) not in got]
    say(f"Tab {'back ' if back else ''}reaches all {len(can)} switches and comes round", can and got[-1] and not lost or f"!! {lost} {got[-3:]}")
listener.deregister("object:state-changed:focused")
click("Details of the connection"); wait(0.8); say("settings know where the key is", has("private file only you can read"))
click("Unpair"); wait(1.2); picture("unpair")
[b for b, _ in walk(app()) if b.get_role_name() in BUTTONS and name(b) == "Unpair"][-1].get_action_iface().do_action(0)
say("unpaired", until(lambda: has("Welcome to Conduit"), 8)); picture("unpaired")
left = [f for _, _, fs in os.walk(DATA + "/conduit") for f in fs]
say("nothing left of the phone", not left and not json.load(open(CONFIG + "/conduit/settings.json"))["phones"])
say("still running", app_.poll() is None); app_.terminate(); app_.wait()
print(f"{len(failed)} failed: {failed}" if failed else "all passed"); sys.exit(bool(failed))
