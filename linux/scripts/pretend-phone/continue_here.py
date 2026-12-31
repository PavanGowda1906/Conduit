"""The app that is open on the phone moves to this computer and back: with a pretend adb and a pretend scrcpy."""
from desk import *

CALLS, SETTINGS, SERIAL = f"{BOX}/calls", f"{os.environ['XDG_CONFIG_HOME']}/conduit/settings.json", "PHONE0001"
APP = "com.example.chat"
# `on-here`: the app is on the window's display. `on-gone`: Android ended it on the way. `on-twin`: the helper that gives
# the window's screen a touch panel runs. `on-refused`: a phone
# that does not let it. `on-unsure`: it did not work once.
with open(f"{BOX}/bin/adb", "w") as f: f.write(f"""#!/bin/bash
cd '{BOX}'; on() {{ [ -e "on-$1" ]; }}
[ "$1" = track-devices ] || echo "$*" >>'{CALLS}'
list() {{ on cable && echo "{SERIAL} device usb:1-1 product:p model:Demo_Phone device:d transport_id:1"; }}
root() {{ printf 'RootTask id=%s bounds=[0,0][1080,2340] displayId=%s userId=0\\nmWindowingMode=fullscreen\\nmActivityType=%s\\n  taskId=%s: %s\\n' "$@"; }}
apps() {{ on gone || root 199 "$(on here && echo 4 || echo 0)" standard 199 "$(cat app)/.Main"; root 1 0 home 7 com.example.launcher/.Launcher; }}
case "$*" in
  "track-devices -l") last=x; while :; do s=$(list); [ "$s" = "$last" ] || {{ last=$s; b=${{s:+$s$'\\n'}}; printf '%04x%s' "${{#b}}" "$b"; }}; sleep 0.2; done ;;
  "devices -l") echo "List of devices attached"; list; exit ;;
esac
on cable || exit 1
case "$*" in
  *"pm path"*) echo package:/data/app/base.apk ;;
  *@@CONDUIT-LOCK@@*) cat front; echo @@CONDUIT-LOCK@@; cat lock; echo @@CONDUIT-APPS@@; apps ;;
  *"stack list"*) apps ;;
  *"move-stack 199 4"*) on refuses || {{ on ends && : >on-gone || : >on-here; }} ;;
  *set-display-windowing-mode*) ;;
  *get-display-windowing-mode*) echo "display windowing mode=fullscreen for displayId=4" ;;
  *" push "*) cp "$4" sent ;;
  *"sha256sum "*) sha256sum sent ;;
  *"mouse.Twin scid="*" display=4") on refused && {{ echo refused; exit 6; }}; on unsure && {{ echo unsure; exit 7; }}; : >on-twin; echo ready; cat >/dev/null; rm -f on-twin ;;
  *"rm -f /data/local/tmp/conduit-mouse-"*|*"find /data/local/tmp"*) ;;
  *"wm size"*) echo "Physical size: 1080x2340" ;;
  *resolve-activity*) echo "priority=0"; echo "$(cat app)/.Main" ;;
  *start-activity*"--display 4"*) rm -f on-gone; : >on-here; echo "Starting: Intent" ;;
  *) exit 1 ;;
esac
exit 0
""")
# Its window closed by the user: it ends well, and the app is on the phone again.
with open(f"{BOX}/bin/scrcpy", "w") as f: f.write(f"""#!/bin/bash
cd '{BOX}'; [ "$1" = --version ] && {{ echo "scrcpy 5.0.1 <https://github.com/Genymobile/scrcpy>"; exit; }}
echo "$*" >>windows; rm -f on-shut
end() {{ rm -f on-here; : >on-closed; exit 0; }}; trap end INT TERM
echo "[server] INFO: New display: 1080x2340/440 (id=4)"
while [ ! -e on-shut ]; do sleep 0.1; done; end
""")
def on(what): open(f"{BOX}/on-{what}", "w").close()
def off(*what):
    for w in what:
        if os.path.exists(f"{BOX}/on-{w}"): os.remove(f"{BOX}/on-{w}")
def is_on(what): return os.path.exists(f"{BOX}/on-{what}")
def put(what, text):
    with open(f"{BOX}/{what}", "w") as f: f.write(text + "\n")
def lines(path, word=""):
    if not os.path.exists(path): return []
    with open(path) as f: return [l.strip() for l in f if word in l]
def moves(): return lines(CALLS, "move-stack")
def windows(): return lines(f"{BOX}/windows", "--new-display")
def press():
    keys.key("ctrl+k"); wait(.7); fill("continue here"); wait(.7); keys.key("enter"); wait(.3)
def quit_(p): p.terminate(); p.wait()

put("front", "AWAY"); put("lock", "deviceLocked=0"); put("app", APP); on("cable")
with open(SETTINGS) as f: s = json.load(f)
s["phones"][0].update(usb_serial=SERIAL); s.update(whats_new_seen="2999.01.01", theme="dark")
with open(SETTINGS, "w") as f: json.dump(s, f)
keys = Keys(); app_ = start()
say("connected", until(lambda: has("Phone screen"), 25)); wait(1.5); size(1120, 820); phone("hang-up")

click("More"); wait(.8); say("Home has it behind More", has("Continue here") and has("The app open on the phone")); picture("continue-1-home")
press(); say("the app moves here", until(lambda: has("Chat is on this computer now"), 12)); wait(.3); picture("continue-2-here")
say("asked for once, and only by its number", len(moves()) == 1 and moves()[0].endswith("cmd activity display move-stack 199 4") or f"!! {moves()}")
say("its screen has the phone's touch panel before anything moves", is_on("twin") and [i for i, l in enumerate(lines(CALLS)) if "mouse.Twin" in l] < [i for i, l in enumerate(lines(CALLS)) if "move-stack" in l])
w = windows(); say("one window of the phone's own size, that starts nothing and closes nothing",
                   len(w) == 1 and "--new-display " in w[0] and "--no-vd-destroy-content" in w[0] and "start-app" not in w[0] and "--keyboard=sdk" in w[0] or f"!! {w}")
wait(4); press(); say("a second click: the phone shows its home screen by now", until(lambda: has("No app is open on the phone"), 6) and len(windows()) == 1); wait(4)

off("here"); press(); say("opened on the phone again: it comes into the same window", until(lambda: len(moves()) == 2 and is_on("here"), 8) and until(lambda: has("Chat is on this computer now"), 6) and len(windows()) == 1); wait(4)
off("here"); on("refuses"); press(); say("one the phone keeps this time: said, and the window stays", until(lambda: has("Chat stays on the phone"), 12) and not is_on("closed")); off("refuses"); wait(4)
click("Apps"); say("the app in the list", until(lambda: has("Chat") and has("Race"), 8)); wait(1); picture("continue-3-apps")
click("Home"); wait(.8)
on("shut"); say("its window closed: the app is on the phone again", until(lambda: is_on("closed") and not is_on("here"), 6)); wait(1)
say("and the touch panel goes with it", until(lambda: not is_on("twin"), 6))
say("and nothing is said about it", not has("Chat closed") and not has("stays on the phone"))

for front, lock, app_there, why in (("ASLEEP", 1, APP, "The phone is locked"), ("HOME", 0, APP, "No app is open on the phone"),
                                    ("HIDDEN", 0, APP, "This app stays on the phone"), ("AWAY", 0, "com.conduit.companion", "That is Conduit itself")):
    put("front", front); put("lock", f"deviceLocked={lock}"); put("app", app_there)
    press(); say(why, until(lambda: has(why), 6)); wait(4.2)
say("none of these moved anything", len(moves()) == 3 and len(windows()) == 1)

put("front", "AWAY"); put("lock", "deviceLocked=0"); put("app", APP); off("closed"); on("refuses")
press(); say("a phone that does not move it: said", until(lambda: has("Chat stays on the phone"), 12)); picture("continue-4-stays")
say("and the empty window is gone", until(lambda: is_on("closed"), 6)); off("refuses", "closed"); wait(4)
on("ends"); press(); say("one that ended on the way starts again in the window", until(lambda: has("Chat had to start again"), 12) and lines(CALLS, "start-activity")[-1].endswith(f"-n {APP}/.Main")); off("ends")
# A phone where the app would start over: its whole screen instead, and from then on at once.
wait(4); on("shut"); until(lambda: is_on("closed"), 6); off("here", "closed"); on("unsure"); wait(1); m, n = len(moves()), len(windows())
press(); say("it did not work once: the whole screen, and it says so", until(lambda: has("Moving the app alone did not work this time"), 12) and len(moves()) == m and until(lambda: is_on("closed"), 6)); off("unsure", "closed"); wait(4.5)
on("refused"); press(); say("a phone that would start the app over shows its whole screen", until(lambda: has("The phone's whole screen is on this computer"), 12) and len(moves()) == m); wait(.5); picture("continue-7-whole-screen")
say("and the empty window is gone again", until(lambda: is_on("closed"), 6) and len(windows()) == n + 2); wait(4.5)
press(); say("the next time without a window in between", until(lambda: has("The phone's whole screen is on this computer"), 6) and len(windows()) == n + 2 and len(moves()) == m); off("refused")
wait(4); click("Home"); off("cable"); wait(3); picture("continue-5-no-cable")
say("without the cable Home says what is missing", not has("The app open on the phone"))
say("still running", app_.poll() is None); quit_(app_)
with open(f"{OUT}/app.log") as f: log = f.read()
say("no log line names the app", APP not in log and "Chat" not in log)
say("only ever this phone", all(c.startswith(f"-s {SERIAL} ") or c.startswith(("devices", "start-server", "version", "--version")) for c in lines(CALLS)))

# The other look has it in the search too.
on("cable"); off("here", "gone", "shut"); app_ = start("CONDUIT_UI=mac"); until(lambda: has("Phone screen"), 25); wait(1.5); size(1120, 820)
n = len(windows()); press(); say("the other look does it too", until(lambda: has("Chat is on this computer now"), 12) and len(windows()) == n + 1); wait(.3); picture("continue-6-mac-look")
quit_(app_); say("Conduit quits: its window goes too, and the app is on the phone", until(lambda: not is_on("here"), 8))
print(f"{len(failed)} failed" + "".join("\n  " + f for f in failed)); sys.exit(bool(failed))
