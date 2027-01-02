"""What calls.py and callrecord.py share: a call's sound on this computer without a phone, a call or a sound card.
A pretend adb with a pretend helper on the phone (callphone.py), and a sound server of its own with pretend devices:
nothing is played or heard, and no real device or call is touched.

Needs pipewire, wireplumber, pipewire-pulse and GStreamer's PipeWire plugin besides what run.sh needs."""
import array, cmath, glob, math, random, signal
from desk import *
gi.require_version("Gst", "1.0")
from gi.repository import Gst
Gst.init(None)
HERE = os.path.dirname(os.path.abspath(__file__)); HOME, CONFIG, RUN = os.environ["HOME"], os.environ["XDG_CONFIG_HOME"], os.environ["XDG_RUNTIME_DIR"]
SETTINGS, SERIAL, RATE = f"{CONFIG}/conduit/settings.json", "PHONE0001", 48000

# ---- Two voices: harmonics of their own pitch, in syllables -------------------------------------------------------
def voice(pitch, seed, seconds=6):
    r, out, n = random.Random(seed), array.array("h"), RATE * seconds
    while len(out) < n:
        long, tone = int(RATE * r.uniform(.10, .28)), pitch * r.uniform(.985, 1.015)
        w = [2 * math.pi * tone * k / RATE for k in range(1, 9)]
        for i in range(long): out.append(int(9000 * math.sin(math.pi * i / long) * sum(math.sin(x * i) / (k + 1) for k, x in enumerate(w)) / 1.6))
        out.extend([0] * int(RATE * r.uniform(.03, .16)))
    return out[:n]
MINE, OTHER = 140, 225 # Hz
def loud(s): return 20 * math.log10(max(math.sqrt(sum(x * x for x in s) / max(len(s), 1)), .01) / 32768)
def share(s, pitch):
    """dB of what is at that pitch and its next two harmonics (every sixth sample is enough for them)."""
    s = s[::6]; n = max(len(s), 1); e = 0
    for block in range(0, n - 800, 800): # 0.1 s
        part = s[block:block + 800]
        for f in [pitch * k * d for k in (1, 2, 3) for d in (.99, 1, 1.01)]:
            z = sum(x * cmath.exp(-2j * math.pi * f * i * 6 / RATE) for i, x in enumerate(part)); e += (abs(z) / 800) ** 2
    return 10 * math.log10(max(e / max(n / 800, 1), 1e-4) / 32768 ** 2)
def read(path):
    a = array.array("h")
    with open(path, "rb") as f: b = f.read()
    a.frombytes(b[:len(b) // 2 * 2]); return a

# ---- A sound server of its own ------------------------------------------------------------------------------------
node = lambda n, d, c, p: f'{{ factory = adapter args = {{ factory.name = support.null-audio-sink node.name = "{n}" node.description = "{d}" media.class = "{c}" audio.position = [ {p} ] object.linger = true monitor.channel-volumes = true }} }}'
def put(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f: f.write(text)
put(f"{CONFIG}/pipewire/pipewire.conf.d/10-test.conf", "context.objects = [ " + node("room", "Room Speakers", "Audio/Sink", "FL FR") + node("kitchen", "Kitchen Speaker", "Audio/Sink", "FL FR") + " ]")
put(f"{CONFIG}/wireplumber/wireplumber.conf.d/10-test.conf", "wireplumber.profiles = { main = { monitor.alsa = disabled, monitor.bluez = disabled, monitor.libcamera = disabled, monitor.v4l2 = disabled } }")
# One that can be unplugged: a client of the server, which goes with it.
put(f"{BOX}/headset.conf", """context.properties = { log.level = 0 } context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert support.* = support/libspa-support }
context.modules = [ { name = libpipewire-module-protocol-native } { name = libpipewire-module-client-node } { name = libpipewire-module-adapter }
{ name = libpipewire-module-loopback args = { node.description = "Headset" capture.props = { node.name = "headset" node.description = "Headset" media.class = Audio/Sink audio.position = [ FL FR ] }
  playback.props = { node.name = "headset.out" node.passive = true node.target = "kitchen" audio.position = [ FL FR ] } } } ]""")
# A microphone that hears nothing but the room's loudspeaker, 40 ms later and half as loud. The sound server itself
# makes it: with a copy that slips by a sample now and then, no echo could be told from a voice.
put(f"{BOX}/echo.conf", """context.properties = { log.level = 0 } context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert support.* = support/libspa-support }
context.modules = [ { name = libpipewire-module-protocol-native } { name = libpipewire-module-client-node } { name = libpipewire-module-adapter }
{ name = libpipewire-module-filter-chain args = { node.description = "Echo" filter.graph = { inputs = [ "d:In" ] outputs = [ "g:Out" ] links = [ { output = "d:Out" input = "g:In" } ]
  nodes = [ { type = builtin name = d label = delay config = { "max-delay" = 1.0 } control = { "Delay (s)" = 0.04 } } { type = builtin name = g label = linear control = { "Mult" = 0.5 "Add" = 0.0 } } ] }
  capture.props = { node.name = "echo.in" stream.capture.sink = true target.object = "room" audio.position = [ MONO ] }
  playback.props = { node.name = "echo" node.description = "Echo Microphone" media.class = Audio/Source audio.position = [ MONO ] } } } ]""")
servers = []
def serve(*argv):
    servers.append(subprocess.Popen(argv, stdout=open(f"{OUT}/sound.log", "a"), stderr=subprocess.STDOUT)); return servers[-1]
serve("pipewire"); wait(.6); serve("wireplumber"); wait(.4); serve("pipewire-pulse"); wait(2)
def pipeline(line):
    p = Gst.parse_launch(line); p.set_state(Gst.State.PLAYING); return p
def microphone(id_, title, samples):
    """A pretend microphone that hears those samples over and over."""
    p = Gst.parse_launch(f"appsrc name=in is-live=true do-timestamp=true format=time max-bytes=20000 block=true caps=audio/x-raw,format=S16LE,layout=interleaved,channels=1,rate={RATE} ! audioconvert ! pipewiresink name=out mode=provide")
    facts = Gst.Structure.new_empty("props")
    for k, v in {"media.class": "Audio/Source", "node.name": id_, "node.description": title}.items(): facts.set_value(k, v)
    p.get_by_name("out").set_property("stream-properties", facts); p.set_state(Gst.State.PLAYING)
    source, sound = p.get_by_name("in"), samples.tobytes()
    def feed():
        begun, at = time.time(), 0
        while source.emit("push-buffer", Gst.Buffer.new_wrapped(sound[(i := at * 2 % (len(sound) - 1920)):i + 1920])) == Gst.FlowReturn.OK:
            at += 960; time.sleep(max(0, begun + at / RATE - time.time()))
    threading.Thread(target=feed, daemon=True).start(); return p
class Ear:
    """What a pretend loudspeaker plays."""
    def __init__(self, sink, of=".monitor"):
        self.path = f"{OUT}/{sink}.raw"
        self.p = pipeline(f"pulsesrc device={sink}{of} ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,channels=1,rate={RATE} ! filesink buffer-mode=2 location={self.path}")
    def hears(self, seconds=1.5): return since(self.path, seconds)
def since(path, seconds):
    """What comes into that file from now on, for so long."""
    at = os.path.getsize(path) if os.path.exists(path) else 0; wait(seconds)
    return read(path)[at // 2:] if os.path.exists(path) else array.array("h")
mine, other = voice(MINE, 1), voice(OTHER, 2)
with open(f"{BOX}/other.raw", "wb") as f: f.write(other.tobytes())
keys = Keys(); desk = microphone("desk", "Desk Microphone", mine); lap = microphone("lap", "Lap Microphone", array.array("h", [0] * RATE)); room, kitchen = Ear("room"), Ear("kitchen"); wait(1)

# ---- The phone's adb ----------------------------------------------------------------------------------------------
with open(f"{BOX}/bin/adb", "w") as f: f.write(f"""#!/bin/bash
cd '{BOX}'; on() {{ [ -e "on-$1" ]; }}
[ "$1" = track-devices ] || echo "$*" >>calls
list() {{ on cable && echo "{SERIAL} device usb:1-1 product:p model:Demo_Phone device:d transport_id:1"; }}
case "$*" in
  "track-devices -l") last=x; while :; do s=$(list); [ "$s" = "$last" ] || {{ last=$s; b=${{s:+$s$'\\n'}}; printf '%04x%s' "${{#b}}" "$b"; }}; sleep 0.2; done ;;
  "devices -l") echo "List of devices attached"; list; exit ;;
esac
on cable || exit 1
case "$*" in
  *"pm path"*) echo package:/data/app/base.apk ;;
  *"push "*conduit-call*) cp "$4" jar ;;
  *"sha256sum /data/local/tmp/conduit-call-"*) sha256sum <jar ;;
  *"call.Main can"*) on old && echo "conduit-call sdk=28 take=0 talk=0" || echo "conduit-call sdk=36 take=1 talk=1" ;;
  *"call.Main run id="*) exec python3 '{HERE}/callphone.py' '{BOX}' ;;
  *) exit 1 ;;
esac
exit 0
""")
def on(what): open(f"{BOX}/on-{what}", "w").close()
def off(what): os.remove(f"{BOX}/on-{what}")
def lines(path):
    if not os.path.exists(path): return []
    with open(path) as f: return [l.strip() for l in f]
def helper(word): return [l for l in lines(f"{BOX}/helper.log") if word in l]
def runs(): return bool(helper(" start")) and len(helper(" start")) > len(helper(" left"))
def recordings(): return sorted(glob.glob(f"{HOME}/**/Conduit-Call-*.ogg", recursive=True))
def decoded(path):
    raw = f"{BOX}/decoded.raw"
    p = Gst.parse_launch(f"filesrc location={path} ! oggdemux ! opusdec ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,channels=1,rate={RATE} ! filesink location={raw}")
    p.set_state(Gst.State.PLAYING); p.get_bus().timed_pop_filtered(10 * Gst.SECOND, Gst.MessageType.EOS | Gst.MessageType.ERROR); p.set_state(Gst.State.NULL)
    return read(raw)
def talking(): return next(((i, n) for i, n in notes.items() if any(k.startswith("call-") for k in n["actions"])), (0, {"actions": [], "body": "", "hints": []}))
def buttons(): return [name(n) for n, st in walk(app()) if n.get_role_name() in BUTTONS]
def menu(which): return next((n for n, st in walk(app()) if n.get_role_name() == "combo box" and name(n.get_parent().get_child_at_index(0)) == which), None)
def pick(which, what):
    """Opens that menu and takes that entry, with the mouse."""
    m = menu(which)
    if not m: return f"!! no menu {which}"
    x, y, w, h = place(m); keys.click(x + w / 2, y + h / 2)
    rows = until(lambda: [" ".join(name(x) for x, _ in walk(n, 2)) for n, st in walk(app()) if n.get_role_name() == "list item"], 4) or []; wait(.5); picture(f"calls-menu-{which.lower()}")
    if not any(what in r for r in rows): return f"!! no {what}: {rows}"
    keys.click(x + 60, y + h + 31 + 35 * next(i for i, r in enumerate(rows) if what in r))
    return until(lambda: what.startswith(name(menu(which))) or what.startswith("Same") and name(menu(which)).startswith("Desk"), 4) or f"!! it says {name(menu(which))}"
def db(what, got, low=None, high=None):
    good = (low is None or got >= low) and (high is None or got <= high)
    return say(what, f"{got:.0f} dB" if good else f"!! {got:.0f} dB")

def arrives(what):
    """One's own voice gets to the phone. Both talk without a pause here, and for that what removes the echo takes up
    to five seconds to tell them apart: from then on there has to be no more hole."""
    got = [share(since(f"{BOX}/heard.raw", 1), MINE) for _ in range(9)]; levels = " ".join(f"{x:.0f}" for x in got)
    return say(what, (min(got[6:]) > -40 and max(got[:3]) > -40) and f"each second: {levels} dB" or f"!! {levels} dB")

def settle(**what):
    with open(SETTINGS) as f: s = json.load(f)
    s["phones"][0].update(usb_serial=SERIAL); s.update(whats_new_seen="2999.01.01", **what)
    with open(SETTINGS, "w") as f: json.dump(s, f)
def begin(theme, *env):
    """The app with a call that is up."""
    settle(theme=theme); app_ = start(*env); say("connected", until(lambda: has("Quick Controls") or has("Phone screen"), 25)); wait(1.5); size(1120, 820); return app_
def leave():
    for p in (desk, lap, room.p, kitchen.p): p.set_state(Gst.State.NULL)
    for p in reversed(servers): p.kill()
    for f in glob.glob(f"{OUT}/*.raw"): os.remove(f)
    print(f"{len(failed)} failed" + "".join("\n  " + f for f in failed)); sys.exit(bool(failed))
on("cable")
