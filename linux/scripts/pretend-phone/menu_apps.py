"""Phone apps in the computer's app menu: added on the Apps page, and clicked with Conduit running, closed and without the phone."""
import shlex
from desk import *

DATA, SETTINGS, SERIAL = os.environ["XDG_DATA_HOME"], f"{os.environ['XDG_CONFIG_HOME']}/conduit/settings.json", "PHONE0001"
APP = "com.example.chat"
ENTRY, ICON = f"{DATA}/applications/io.conduit.Conduit.phone.{APP}.desktop", f"{DATA}/conduit/phone-apps/{APP}.png"
# Conduit is started the way a desktop does it, by the line in the entry.
with open(f"{BOX}/bin/adb", "w") as f: f.write(f"""#!/bin/bash
cd '{BOX}'; on() {{ [ -e "on-$1" ]; }}
list() {{ on cable && echo "{SERIAL} device usb:1-1 product:p model:Demo_Phone device:d transport_id:1"; }}
case "$*" in
  "track-devices -l") last=x; while :; do s=$(list); [ "$s" = "$last" ] || {{ last=$s; b=${{s:+$s$'\\n'}}; printf '%04x%s' "${{#b}}" "$b"; }}; sleep 0.2; done ;;
  "devices -l") echo "List of devices attached"; list; exit ;;
esac
on cable || exit 1
case "$*" in
  *"pm path"*) echo package:/data/app/base.apk ;;
  *"wm size"*) echo "Physical size: 1080x2340" ;;
  *) exit 1 ;;
esac
""")
with open(f"{BOX}/bin/scrcpy", "w") as f: f.write(f"""#!/bin/bash
cd '{BOX}'; [ "$1" = --version ] && {{ echo "scrcpy 5.0.1 <https://github.com/Genymobile/scrcpy>"; exit; }}
echo "$*" >>windows; rm -f on-shut; : >on-open
end() {{ rm -f on-open; exit 0; }}; trap end INT TERM
echo "[server] INFO: New display: 1080x2340/440 (id=4)"
while [ ! -e on-shut ]; do sleep 0.1; done; end
""")
def on(what): open(f"{BOX}/on-{what}", "w").close()
def off(what):
    if os.path.exists(f"{BOX}/on-{what}"): os.remove(f"{BOX}/on-{what}")
def is_on(what): return os.path.exists(f"{BOX}/on-{what}")
def windows():
    if not os.path.exists(f"{BOX}/windows"): return []
    with open(f"{BOX}/windows") as f: return [l.strip() for l in f if "--new-display" in l]
def told(text): return any(text in n["body"] for n in notes.values()) or bool(app()) and has(text)
def frames(): return [n for n, _ in walk(app()) if n.get_role_name() in ("frame", "window")] if app() else []
def quit_(p): p.terminate(); p.wait()
def clicked():
    """A click on the entry in the app menu."""
    with open(ENTRY) as f: line = next(l for l in f if l.startswith("Exec="))[5:].strip()
    words = shlex.split(line); words[0] = os.environ["BIN"] if os.path.basename(os.environ["BIN"]).startswith(os.path.basename(words[0])) else words[0]
    with open(f"{OUT}/app.log", "a") as log: return subprocess.Popen(words, stdout=log, stderr=log)
def menu(what):
    click("More for Chat"); wait(.8); picture(f"menu-apps-{len(pictures)}"); pictures.append(what); return click(what)
pictures = []

on("cable")
with open(SETTINGS) as f: s = json.load(f)
s["phones"][0].update(usb_serial=SERIAL); s.update(whats_new_seen="2999.01.01", theme="dark")
with open(SETTINGS, "w") as f: json.dump(s, f)
app_ = start()
say("connected", until(lambda: has("Phone screen"), 25)); wait(1.5); size(1120, 820); click("Apps"); until(lambda: has("Chat") and has("Race"), 8); wait(1)
say("the app's menu has it", menu("Add to this computer's apps"))
say("and it says so", until(lambda: has("Chat is now one of this computer's apps"), 6)); picture("menu-apps-added")
say("an entry for the app menu", until(lambda: os.path.isfile(ENTRY), 4))
with open(ENTRY) as f: text = f.read()
print("    " + text.replace("\n", "\n    ").rstrip())
say("with the app's name", "\nName=Chat\n" in text)
check = subprocess.run(["desktop-file-validate", ENTRY], capture_output=True, text=True) if os.path.exists("/usr/bin/desktop-file-validate") else None
say("the desktop's own check finds no mistake", "!! no desktop-file-validate here" if check is None else check.returncode == 0 and not check.stdout or f"!! {check.stdout}")
try:
    gi.require_version("GioUnix", "2.0")
    from gi.repository import GioUnix
    info = GioUnix.DesktopAppInfo.new_from_filename(ENTRY)
except (ValueError, ImportError): info = Gio.DesktopAppInfo.new_from_filename(ENTRY)
say("and the desktop can read it", info and info.get_name() == "Chat" and info.should_show())

p = clicked(); say("a click with Conduit running opens the app's window", until(lambda: len(windows()) == 1 and is_on("open"), 12))
say("for this app, with its name", f"--start-app" in windows()[0] and APP in windows()[0] and "Chat" in windows()[0] or f"!! {windows()}")
say("the click's own process is gone again", until(lambda: p.poll() is not None, 5) and p.returncode == 0)
wait(1.5); p = clicked(); wait(1.5); say("a second click opens no second window", len(windows()) == 1); p.wait()
on("shut"); until(lambda: not is_on("open"), 6); wait(1)
say("Conduit goes on after the app's window is closed", app_.poll() is None)
quit_(app_); wait(1); notes.clear()

p = clicked(); say("a click with Conduit closed starts it and opens the app", until(lambda: len(windows()) == 2 and is_on("open"), 25))
print("    said: " + str([n["body"] for n in notes.values()]))
say("without Conduit's own window", not frames() or f"!! {[name(n) for n in frames()]}"); picture("menu-apps-alone")
wait(2); on("shut"); say("no tray here: Conduit ends with the app's window", until(lambda: p.poll() is not None, 10)); wait(1)
if p.poll() is None: quit_(p)

off("cable"); notes.clear()
n = len(windows()); p = clicked()
say("no cable: it says what is missing", until(lambda: told("Waiting for your phone") or told("didn't open"), 15)); print("    " + str([n["body"] for n in notes.values()]))
say("and when that is settled Conduit shows its window", until(lambda: frames(), 40)); wait(1); picture("menu-apps-no-phone"); say("no window of the app", len(windows()) == n)
on("cable"); wait(3); q = clicked(); say("plugged in again: the same click works", until(lambda: len(windows()) == n + 1, 25)); q.wait(); on("shut"); wait(2)

click("Apps"); until(lambda: has("Chat") and has("Race"), 15); wait(1)
say("the menu takes it away again", menu("Remove from this computer's apps")); say("the entry and its picture are gone", until(lambda: not os.path.exists(ENTRY) and not os.path.exists(ICON), 5))
say("still running", p.poll() is None); quit_(p)
with open(f"{OUT}/app.log") as f: log = f.read()
say("no log line names the app", APP not in log and "Chat" not in log)
print(f"{len(failed)} failed" + "".join("\n  " + f for f in failed)); sys.exit(bool(failed))
