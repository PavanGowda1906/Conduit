"""The card after a pairing, with a pretend adb: no cable, plugged in, a refusal, the yes, and the next start."""
import json
from desk import *

ADB, CALLS, SETTINGS = f"{BOX}/bin/adb", f"{BOX}/calls", f"{os.environ['XDG_CONFIG_HOME']}/conduit/settings.json"
SERIAL, C = "PHONE0001", "com.conduit.companion"
# A Xiaomi phone with Android 12, as it answered: starting by itself is allowed by default there, so an entry that goes
# back to that is deleted and reads as "No operations.". `refuses` keeps notification access off.
with open(ADB, "w") as f: f.write(f"""#!/bin/bash
cd '{BOX}'; on() {{ [ -e "on-$1" ]; }}
[ "$1" = track-devices ] || echo "$*" >>'{CALLS}'
list() {{ on cable && echo "{SERIAL} device usb:1-1 product:p model:Demo_Phone device:d transport_id:1"; }}
case "$*" in
  "track-devices -l") last=x; while :; do s=$(list); [ "$s" = "$last" ] || {{ last=$s; b=${{s:+$s$'\\n'}}; printf '%04x%s' "${{#b}}" "$b"; }}; sleep 0.2; done ;;
  "devices -l") echo "List of devices attached"; list; exit ;;
esac
on cable || exit 1
auto() {{ if [ "$(cat auto 2>/dev/null)" = ignore ]; then rm auto; else echo allow >auto; fi; }}
case "$*" in
  *"getprop ro.product.manufacturer"*) printf 'Xiaomi\nV140\n\n1\n\n' ;;
  *"pm path"*) echo package:/data/app/base.apk ;;
  *"settings get global adb_allowed_connection_time"*) echo 31; on stays && echo 0 || echo null ;;
  *"getprop ro.build.version.sdk"*) printf '31\\nV140\\n\\n' ;;
  *"appops set {C} 10008 allow; appops set {C} 10008 allow"*) auto; auto ;;
  *"appops set {C} 10008"*) auto ;;
  *"appops get {C} 10008"*) [ -e auto ] && echo "MIUIOP(10008): $(cat auto)" || echo "No operations." ;;
  *"allow_listener"*) on refuses || touch on-alerts ;;
  *"get secure enabled_notification_listeners"*) on alerts && echo "{C}/.NotificationRelayService" || echo null ;;
  *"appops set --uid"*) touch on-files ;;
  *"appops get --uid"*) on files && echo "Uid mode: MANAGE_EXTERNAL_STORAGE: allow" || echo "No operations." ;;
  *"whitelist +"*) touch on-battery ;;
  *"deviceidle whitelist"*) on battery && echo "user,{C},10259" ;;
  *TURN_SCREEN_ON*) echo "Error: Unknown operation string: TURN_SCREEN_ON" >&2; exit 255 ;;
  *"PROJECT_MEDIA allow"*) touch on-capture ;;
  *PROJECT_MEDIA*) on capture && echo "PROJECT_MEDIA: allow" || echo "No operations." ;;
  *"settings put secure enabled_accessibility_services"*) touch on-input ;;
  *"get secure enabled_accessibility_services"*) on input && echo "{C}/.ConduitInputAccessibilityService" || echo null ;;
  *"settings put global adb_allowed_connection_time 0"*) on keeps-no || touch on-stays ;;
  *"pm grant"*WRITE_SECURE_SETTINGS*) touch on-keeper ;;
  *"pm grant"*CAMERA*) touch on-camera ;;
  *"pm grant"*) touch on-nearby ;;
  *"dumpsys package"*) for p in BLUETOOTH_ADVERTISE BLUETOOTH_CONNECT; do on nearby && echo "android.permission.$p: granted=true" || echo "android.permission.$p: granted=false"; done
    on camera && echo "android.permission.CAMERA: granted=true" || echo "android.permission.CAMERA: granted=false"
    on keeper && echo "android.permission.WRITE_SECURE_SETTINGS: granted=true" ;;
  *) exit 1 ;;
esac
exit 0
""")
def on(what): open(f"{BOX}/on-{what}", "w").close()
def off(what): os.remove(f"{BOX}/on-{what}")
def calls(word):
    if not os.path.exists(CALLS): return []
    with open(CALLS) as f: return [l.strip() for l in f if word in l]
def saved():
    with open(SETTINGS) as f: return json.load(f)["phones"][0].get("setup")
def quit_(p): p.terminate(); p.wait()

with open(f"{BOX}/auto", "w") as f: f.write("ignore\n")
with open(SETTINGS) as f: s = json.load(f)
s["phones"][0].update(setup="waits", usb_serial=SERIAL)
s["whats_new_seen"] = "2999.01.01"  # somebody new never gets those notes
with open(SETTINGS, "w") as f: json.dump(s, f)
on("refuses")

app_ = start()
say("paired without a cable: says what the cable is for", until(lambda: has("Plug it in once with a USB cable"), 25)); wait(1); picture("ready-1-no-cable")
say("and how to let the computer in", has("seven times") and has("switch on USB debugging"))
on("cable")
say("plugged in: sets the phone up by itself", until(lambda: has("One thing is left"), 25)); picture("ready-2-refused")
say("what the phone refused, and where to tap", has("open Conduit › Setup and allow Notification access"))
say("and that a switch of the phone is off", has("USB debugging (Security settings) is off"))
say("the deleted entry is not taken for a no", not has("switch on Autostart") and has("comes back by itself"))
say("nothing about the screen or the camera without a yes", not any(calls(c) for c in ("PROJECT_MEDIA allow", "put secure", "permission.CAMERA")) and has("May this computer show") and has("May this computer use the phone's camera"))
say("says what each thing is good for", all(has(t) for t in ("Files and photos", "Stays connected", "Without the cable", "Phone nearby")))
off("refuses"); quit_(app_)
app_ = start(); say("still there after a restart", until(lambda: has("One thing is left"), 25))
n = len(calls("allow_listener")); wait(1); say("and nothing is allowed a second time by itself", len(calls("allow_listener")) == n)
click("Allow both"); say("one click, and all is ready", until(lambda: has("You can unplug it"), 15)); picture("ready-3-done")
say("both were allowed by that click", len(calls("PROJECT_MEDIA allow")) == 1 and len(calls("permission.CAMERA")) == 1 and len(calls("put secure enabled_accessibility")) == 1)
say("only ever this phone", all(c.startswith(f"-s {SERIAL} ") or c.startswith(("devices", "start-server", "version", "--version")) for c in calls("")))
say("staying allowed is no part of that click, only an offer", not calls("put global") and has("Keep this computer allowed") and has("every computer this phone has allowed"))
on("keeps-no"); click("Keep allowed"); say("a phone that refuses that is said, with the way by hand", until(lambda: has("Disable adb authorization timeout"), 15)); picture("ready-3b-refused")
off("keeps-no"); click("Try again"); say("and a click of its own does it", until(lambda: has("no longer asks again after 7 days"), 15) and len(calls("put global adb_allowed_connection_time 0")) == 2); picture("ready-3c-stays")
click("Done"); say("closed for good", until(lambda: not has("You can unplug it"), 4) and until(lambda: saved() is None, 4)); quit_(app_)
app_ = start(); until(lambda: has("Quick Controls"), 25); wait(2); say("also after a restart", not has("is ready") and not has("Plug it in once")); picture("ready-4-closed")
say("still running", app_.poll() is None); quit_(app_)
print(f"{len(failed)} failed" + "".join("\n  " + f for f in failed)); sys.exit(bool(failed))
