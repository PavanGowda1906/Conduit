"""The guide until a phone is paired, with a pretend adb: it asks for one thing at a time, and one click installs once."""
import re
from desk import *

REPO = os.path.realpath(__file__).split("/linux/scripts/")[0]

ADB, CABLE, CALLS, APK = f"{BOX}/bin/adb", f"{BOX}/cable", f"{BOX}/calls", f"{BOX}/Conduit-Companion.apk"
PHONE1 = "PHONE0001 device usb:1-1 product:p model:Demo_Phone device:d transport_id:1"
SAYS = {
    "nothing": "",
    "kept": "???????????? no permissions (missing udev rules? user is in the plugdev group); see [http://x.y/z] usb:1-1 transport_id:1",
    "asks": "PHONE0001 unauthorized usb:1-1 transport_id:1",
    "two": PHONE1 + "\n" + PHONE1.replace("PHONE0001", "PHONE0002").replace("1-1", "1-2"),
    "refuses": PHONE1, "new": PHONE1, "installed": PHONE1, "locked": PHONE1, "opened": PHONE1,
}
for s, lines in SAYS.items():
    with open(f"{BOX}/list-{s}", "w") as f: f.write(lines + "\n" if lines else "")
with open(ADB, "w") as f: f.write(f"""#!/bin/bash
st() {{ cat '{CABLE}'; }}
echo "$*" >>'{CALLS}'
case "$*" in
  "track-devices -l") last=; while :; do s=$(st); [ "$s" = "$last" ] || {{ last=$s; b=$(cat "{BOX}/list-$s"; echo .); b=${{b%.}}; printf '%04x%s' "${{#b}}" "$b"; }}; sleep 0.2; done ;;
  "devices -l") echo "List of devices attached"; cat "{BOX}/list-$(st)" ;;
  *"pm path"*) case "$(st)" in installed|locked|opened) echo package:/data/app/base.apk; exit 0;; esac; exit 1 ;;
  *get-started-user-state*) [ "$(st)" = locked ] && echo RUNNING_LOCKED || echo RUNNING_UNLOCKED ;;
  *usb_pair*) [ "$(st)" = locked ] && {{ echo "Error while accessing provider:com.conduit.companion.state"; echo "java.lang.IllegalStateException: Could not find provider: com.conduit.companion.state"; exit 0; }}; exit 1 ;;
  *getprop*) exit 1 ;;
  *install*) sleep 2; [ "$(st)" = refuses ] && {{ echo "adb: failed to install: Failure [INSTALL_FAILED_USER_RESTRICTED: Install canceled by user]"; exit 1; }}
    echo installed >'{CABLE}'; echo "Performing Streamed Install"; echo Success ;;
  *) exit 1 ;;
esac
""")
with open(APK, "w") as f: f.write("x")
def cable(s):
    with open(CABLE + ".new", "w") as f: f.write(s)
    os.replace(CABLE + ".new", CABLE)
def calls(word):
    with open(CALLS) as f: return [l.strip() for l in f if word in l]
def new_user(look, *env):
    """The app as somebody has it who never paired a phone."""
    dirs = [f"XDG_{k}_HOME={BOX}/new-{look}/{k.lower()}" for k in ("CONFIG", "DATA", "STATE", "CACHE")]
    for d in dirs: os.makedirs(d.split("=", 1)[1], exist_ok=True)
    return start(*dirs, *([f"CONDUIT_UI={look}"] if look == "mac" else []), *env)
def with_scrcpy(look):
    """As the packages put it there; what is in it only matters to a real phone."""
    with open(f"{REPO}/linux/crates/conduit-mirror/src/install.rs") as f: version = re.search(r'const OWN: &str = "(.+)"', f.read())[1]
    os.makedirs(f"{BOX}/new-{look}/data/conduit", exist_ok=True)
    with open(f"{BOX}/new-{look}/data/conduit/scrcpy-server-{version}", "w") as f: f.write("x")
def quit_(p): p.terminate(); p.wait()

cable("nothing")
app_ = new_user("first", f"CONDUIT_PHONE_APP={APK}")
say("a new user is welcomed", until(lambda: has("Welcome to Conduit"), 25)); wait(1)
say("and led, not shown an empty dashboard", has("Set up your phone") and not has("Quick Controls"))
say("first the cable", until(lambda: has("USB cable that can carry data") or has("Switch on USB debugging"), 5)); picture("guide-1-cable")
cable("kept"); say("the computer is in the way: says so", until(lambda: has("keeps adb from the phone"), 6)); picture("guide-2-kept")
cable("asks"); say("the phone asks", until(lambda: has("Look at the phone"), 6)); picture("guide-3-asks")
cable("two"); say("two phones: neither is touched", until(lambda: has("More than one phone"), 6) and str(click("Install on")).startswith("!!")); picture("guide-4-two")
cable("refuses"); say("a phone without Conduit, by its name", until(lambda: has("Install on Demo Phone"), 10)); picture("guide-5-app")
say("nothing was installed without a click", not calls(" install "))
click("Install on Demo Phone"); say("says that it installs", until(lambda: has("Installing on"), 3)); picture("guide-6-installing")
say("a no on the phone is explained", until(lambda: has("did not allow it"), 8)); picture("guide-7-refused")
cable("new"); wait(0.5); click("Try again")
say("then it pairs with no further click", until(lambda: calls("usb_pair"), 15)); picture("guide-8-pairs")
say("one install per click, on that phone only", len(calls(" install ")) == 2 and all(c.startswith("-s PHONE0001 install --streaming -r ") for c in calls(" install ")) or f"!! {calls('install')}")
say("looked once more right before each", len(calls("devices -l")) >= 2)
say("a phone that never answers: says so, and offers to try", until(lambda: has("Pair now"), 45)); picture("guide-9-gave-up")
n = len(calls("usb_pair")); click("Pair now"); say("tries again when asked", until(lambda: len(calls("usb_pair")) > n, 8))
click("Get the phone app"); say("without a cable: the download page", until(lambda: has("releases/latest"), 4)); picture("guide-10-no-cable")
# Restarted and never opened since: Android hides the phone app, which must not look like one that is too old.
cable("nothing"); until(lambda: has("USB cable that can carry data") or has("Switch on USB debugging"), 6); cable("locked")
say("a phone that waits for its PIN: says so", until(lambda: has("The phone wants its PIN"), 15) and not has("too old")); picture("guide-13-pin")
with_scrcpy("first"); n = len(calls("")); click("Show its screen")
say("its screen is asked for, on that phone only", until(lambda: any("app_process" in c or " push " in c for c in calls("")[n:]), 12)
    and all(c.startswith("-s PHONE0001 ") or c in ("devices -l", "track-devices -l") for c in calls("")[n:]) or f"!! {calls('')[n:]}"); picture("guide-14-screen")
n = len(calls("usb_pair")); cable("opened"); say("once it is open it is paired with no click", until(lambda: len(calls("usb_pair")) > n, 12))
click("Is the phone's screen broken?"); say("what is possible with a broken screen", until(lambda: has("OTG adapter"), 4)); picture("guide-15-broken")
say("still running", app_.poll() is None); quit_(app_)

cable("new")
app_ = new_user("mac", f"CONDUIT_PHONE_APP={BOX}/none.apk"); say("the other look has it too", until(lambda: has("Put Conduit on Demo Phone"), 25)); wait(1)
say("a copy without the phone app offers no install", has("Show the code to scan") and not has("Install on")); picture("guide-11-other-look")
click("Show the code to scan"); say("but where to get it", until(lambda: has("releases/latest"), 4)); picture("guide-12-code")
say("still running", app_.poll() is None); quit_(app_)
print(f"{len(failed)} failed" + "".join("\n  " + f for f in failed)); sys.exit(bool(failed))
