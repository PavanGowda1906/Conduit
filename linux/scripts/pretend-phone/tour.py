"""Every page and the things that go between the app and a phone."""
import json
from desk import *

CONFIG, DATA, HOME = (os.environ[k] for k in ("XDG_CONFIG_HOME", "XDG_DATA_HOME", "HOME"))
def state(key):
    w = phone("state").replace("wrong keys", "wrong").split()
    return w[w.index(key) + 1]
def becomes(key, value, s=6): return until(lambda: state(key) == value, s)
def saved(size): return any(os.path.getsize(f"{HOME}/Downloads/{f}") == size for f in os.listdir(f"{HOME}/Downloads"))
def clipboard(): return subprocess.run(["wl-paste", "-n"], capture_output=True, text=True, timeout=5).stdout

app_ = start()
say("connects", becomes("sessions", "1", 25)); wait(1.5)
say("the phone's battery, song and alerts", all(has(t) for t in ("64%", "Sample Song", "First sample"))); picture("home")

phone("notify 7 New sender|Something new"); say("a new alert reaches the desktop", bool(until(lambda: notes, 6)))
emit("NotificationReplied", GLib.Variant("(us)", (max(notes, default=0), "hello")))
say("the reply reaches the phone", until(lambda: "replies [5]" in phone("state"), 6))
n = len(notes); phone("call"); say("a call shows, with its buttons", until(lambda: has("Answer") and len(notes) > n, 6)); picture("call")
phone("hang-up"); say("and goes", until(lambda: not has("Answer"), 5))
phone("battery 9"); say("a low battery", until(lambda: has("9%"), 5))

click("Pause"); say("the phone pauses", becomes("playing", "false"))
say("no heart beside the player's own buttons", not has("Like")); phone("plain-player")
say("one without them", until(lambda: "Like" in texts(), 5)); click("Like"); say("and it reaches the phone", becomes("rating", "Up"))
click("Ring Phone"); say("the phone rings", becomes("ringing", "true"))
click("Ringing Phone"); say("and is quiet", becomes("ringing", "false"))
subprocess.run(["wl-copy", "abc"], timeout=5); click("Push:"); say("the clipboard to the phone", becomes("clipboard", "3"))
phone("copy a longer text"); click("Pull:"); say("and from it", until(lambda: clipboard() == "a longer text", 6))

click("Files"); wait(1.5); click("Open Download"); wait(1.2); picture("files")
for file, size in (("notes.txt", 15), ("big.bin", 30 << 20)):
    click(f"Download {file}"); wait(1.2); click("Save"); say(f"download {file}", until(lambda: saved(size), 30)); wait(0.8)
click("Transfer History"); say("both in the history", until(lambda: has("To this computer"), 5)); picture("history"); click("Done"); wait(0.5)
click("Apps"); say("apps", until(lambda: has("com.example.race"), 5)); picture("apps")
click("Alerts"); wait(1); picture("alerts"); click("Mark as read"); say("a button of an alert", becomes("actions", "1"))
click("Dismiss"); say("dismissed on the phone too", becomes("notifications", "2"))
click("Clear all"); say("all cleared", becomes("notifications", "0"))
click("Mirror & Camera"); wait(1.2); picture("mirror"); click("Activity"); wait(1); picture("activity"); click("Home"); wait(0.8)

phone("drop"); say("back after a drop", becomes("sessions", "2", 20)); wait(1)
click("Disconnect"); say("disconnected", until(lambda: has("is not connected"), 5)); click("Connect"); say("connected again", becomes("sessions", "3", 15)); wait(1)
click("Files"); wait(1); phone("slow 40"); click("Download big.bin"); wait(1.2)
Atspi.EditableText.set_text_contents([n for n, st in walk(app()) if st.contains(Atspi.StateType.EDITABLE)][-1].get_editable_text_iface(), "half.bin")
click("Save"); say("a slow download shows how far it is", until(lambda: has("s left"), 5)); picture("transfer")
with open(f"{BOX}/orders", "w") as f: f.write("gone 5\n")
say("says that it was cut off", until(lambda: has("Not saved"), 6)); say("and leaves no half file", not [f for f in os.listdir(f"{HOME}/Downloads") if "half" in f])
click("Home"); say("says that the phone is away", until(lambda: has("Not answering"), 6)); picture("away")
say("back once it is there", until(lambda: "sessions 1" in phone("state"), 60)); wait(1)
phone("forget"); say("a phone that forgot the pairing: pair again", until(lambda: has("Pair again"), 20)); picture("forgot")
wait(3); say("asked once, or the phone would lock this computer out", state("wrong") == "1")

click("Settings (Ctrl+,)"); wait(1.8); picture("settings"); say("settings know where the key is", has("private file only you can read"))
click("Unpair"); wait(1.2); picture("unpair")
[b for b, _ in walk(app()) if b.get_role_name() in BUTTONS and name(b) == "Unpair"][-1].get_action_iface().do_action(0)
say("unpaired", until(lambda: has("No Device Connected"), 8)); picture("unpaired")
left = [f for _, _, fs in os.walk(DATA + "/conduit") for f in fs]
say("nothing left of the phone", not left and not json.load(open(CONFIG + "/conduit/settings.json"))["phones"])
say("still running", app_.poll() is None); app_.terminate(); app_.wait()
print(f"{len(failed)} failed: {failed}" if failed else "all passed"); sys.exit(bool(failed))
