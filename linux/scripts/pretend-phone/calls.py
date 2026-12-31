"""A call's sound on this computer: talking here, muting, other devices, the switch in Settings, an old phone and the
other look. Recording is in callrecord.py; both can run at once, with a PICTURES folder each."""
from callroom import *
app_ = begin("dark")
phone("caller Ana Torres"); phone("call"); say("it rings, and nothing about sound is offered yet", until(lambda: has("Answer"), 10) and not has("Talk on this computer"))
phone("answered two"); say("in the call both are offered", until(lambda: has("Talk on this computer") and "Record" in buttons(), 15)); wait(.5); picture("calls-1-offered")
say("the notification offers it too", "Talk on this computer" in talking()[1]["actions"])
say("nothing runs on the phone until a click", not helper("start") and not has("Microphone"))

click("Talk on this computer")
if not say("the call is here", until(lambda: has("Back to phone") and has("On this computer"), 12)): sys.exit(1) # nothing below can work
wait(1.2); picture("calls-2-here")
say("the phone's microphone is off", helper("microphone off") and not helper("microphone on"))
arrives("the other person hears this computer's microphone")
got = room.hears(2); db("and is heard on this computer", share(got, OTHER), low=-40); db("which doesn't play one's own voice", share(got, MINE) - share(got, OTHER), high=-15)
say("the notification says so, stays, and has the way back", until(lambda: "On this computer" in talking()[1]["body"] and "Back to phone" in talking()[1]["actions"], 4))
say("where the phone would play doesn't matter now", "Speaker" not in buttons())
n = talking()[0]; closed_ = lambda: emit("NotificationClosed", GLib.Variant("(uu)", (n, 2))); notes.pop(n, None); wait(2.5); closed_()
say("closed by hand it comes back, for a microphone is on", until(lambda: talking()[0], 4))

click("Mute"); wait(.6); heard = since(f"{BOX}/heard.raw", 1); say("muted: nothing but silence goes out", len(heard) > RATE // 2 and not any(heard) or f"!! {len(heard)} samples, {loud(heard):.0f} dB")
say("and the phone is told, so that it stays so", helper("quiet 1")); say("its own mute button is left alone", "Mute" not in phone("state") or phone("state"))
say("which the page shows", until(lambda: has("Mute, on"), 4)); click("Mute, on"); arrives("heard again")

say("another loudspeaker in the middle of the call", pick("Speaker", "Kitchen Speaker")); wait(1.5)
db("plays there", share(kitchen.hears(), OTHER), low=-40); db("and no longer here", loud(room.hears(1)), high=-70)
say("another microphone", pick("Microphone", "Lap Microphone")); wait(1.5); db("is the one that is heard", loud(since(f"{BOX}/heard.raw", 1)), high=-60)
say("and back", pick("Microphone", "Same as the system")); arrives("with a voice")
headset = serve("pipewire", "-c", f"{BOX}/headset.conf"); wait(1.5); say("plugged in, it is there to choose", pick("Speaker", "Headset")); wait(1.5)
headset.kill(); say("unplugged, the call says what it uses now", until(lambda: has("Headset is not connected, so the call plays on"), 5)); picture("calls-3-unplugged"); wait(1.5)
db("and goes on there", share(room.hears(), OTHER), low=-40); say("the phone's microphone never came on meanwhile", not helper("microphone on"))
headset = serve("pipewire", "-c", f"{BOX}/headset.conf"); say("plugged in again, it is used again", until(lambda: name(menu("Speaker")) == "Headset", 6)); wait(1.5); db("and heard", share(kitchen.hears(), OTHER), low=-40)

# ---- The switch, in the middle of the call ---------------------------------------------------------------------------
TITLE = "Record calls, talk through this computer"
def row(): return next((n for n, st in walk(app()) if n.get_role_name() == "switch" and name(n) == TITLE), None)
click("Settings (Ctrl+,)"); wait(1); say("the search in Settings", fill("record call", "Search settings")); wait(.8); picture("calls-5-search"); keys.key("enter"); wait(1.2)
if say("Settings has one switch for it", until(row, 6)):
    until(lambda: has("While you are in a call"), 6); say("and says what this phone allows", has("While you are in a call: Record, and Talk on this computer"))
    wait(.5); picture("calls-6-settings")
    say("with the devices below it", has("Sound of calls on this computer") and menu("Microphone"))
    switch(TITLE); say("off in the middle of a call: at once nothing runs", until(lambda: not runs(), 5)); say("and it says what off means", until(lambda: has("The buttons for it don't show during a call") and not has("Sound of calls on this computer"), 4)); picture("calls-7-off")
    switch(TITLE); say("on again: offered again in the same call", until(lambda: has("While you are in a call"), 6))
    keys.key("esc"); wait(.6)
say("only ever this phone", all(c.startswith(f"-s {SERIAL} ") or c.startswith(("devices", "start-server", "version", "--version")) for c in lines(f"{BOX}/calls")))
app_.terminate(); app_.wait()

# ---- A phone that allows neither ------------------------------------------------------------------------------------
phone("hang-up"); on("old"); app_ = start(); until(lambda: has("Phone screen"), 25); wait(1.5); phone("answered two"); until(lambda: has("Hold"), 10); wait(2)
say("an old phone: no buttons that can't work", not has("Talk on this computer") and "Record" not in buttons()); app_.terminate(); app_.wait()

# ---- The other look, in light ---------------------------------------------------------------------------------------
phone("hang-up"); off("old"); settle(theme="light"); app_ = start("CONDUIT_UI=mac"); until(lambda: has("Phone screen"), 25); wait(1.5); size(1120, 820)
phone("caller Ana Torres"); phone("answered two"); say("the Mac-like look has the same buttons", until(lambda: has("Talk on this computer") and "Record" in buttons(), 15)); click("Talk on this computer")
say("and does the same", until(lambda: has("On this computer") and menu("Speaker"), 12)); click("Record"); until(lambda: has("Recording · 0:0"), 6); wait(1); picture("calls-8-mac-look"); size(480, 820); picture("calls-9-mac-look-narrow"); size(1120, 820)
click("Settings"); wait(1); click("All settings"); wait(.6); say("and in the other look", fill("record call", "Search settings")); wait(.8); picture("calls-9-search"); keys.key("enter"); wait(1.2)
say("its Settings have the switch", until(row, 6)); picture("calls-10-mac-settings")
app_.terminate(); app_.wait(); say("left clean", until(lambda: not runs(), 5))
leave()
