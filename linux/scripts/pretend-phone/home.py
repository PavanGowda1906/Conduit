"""Home as people use it, with a real keyboard: Tab reaches everything, what waits says why, and what it says when the phone goes."""
from desk import *

SETTINGS = f"{os.environ['XDG_CONFIG_HOME']}/conduit/settings.json"
def choose_look(scheme):
    with open(SETTINGS) as f: s = json.load(f)
    s.update(theme=scheme, whats_new_seen="2999.01.01")
    with open(SETTINGS, "w") as f: json.dump(s, f)
def button(want): return next((n for n, st in walk(app()) if n.get_role_name() in BUTTONS and name(n).startswith(want)), None)
def missing(names, *wanted): return [w for w in wanted if not any(n.startswith(w) for n in names)]
def whole(what, r): return say(what, not r or f"!! missing or wrong: {r}")
TILES = ("Phone screen", "PC Mode", "Phone camera", "Send to phone", "Show in Files", "Ring phone", "More")
CONNECTED = "Connected over your network" # the pretend one is neither Wi-Fi nor a cable
PAGES = ("Home", "Files", "Apps", "Alerts", "Mirror", "Activity")
def bar(): return [place(button(p)) for p in PAGES]

choose_look("dark"); app_ = start()
say("connected, in words", until(lambda: has(CONNECTED), 25)); wait(1.5); size(1120, 780); picture("home-dark")
keys = Keys()
there = round_with(keys, "tab"); whole("Tab reaches everything on Home and comes round", missing(there, "Pretend Phone", *TILES, *PAGES) + [n for n in there if n.startswith("!!")])
back = round_with(keys, "shift+tab"); whole("and the other way", missing(back, *TILES) + [n for n in back if n.startswith("!!")])
whole("everything has a name", [n.get_role_name() for n, st in walk(app()) if st.contains(Atspi.StateType.FOCUSABLE) and n.get_role_name() in BUTTONS and not name(n)])

def go_to(want):
    """Tab until the focus is on it."""
    return until(lambda: name(focused() or app()).startswith(want) or keys.key("tab"), 30, 0)
WHY = "Conduit on the phone is too old" # to do this without the cable
say("PC Mode waits and says for what", has("Update Conduit on the phone")); go_to("PC Mode"); keys.key("enter")
say("Enter on it explains, and starts nothing", until(lambda: has(WHY), 4)); wait(0.5); picture("home-explains"); keys.key("esc")
say("and closes again", until(lambda: not has(WHY), 4)); wait(0.4)
click("More"); say("More has the rest", until(lambda: has("Screenshot") and has("Do Not Disturb"), 4)); wait(0.5); picture("home-more"); click("Less"); wait(0.5)

pill = [n for n, st in walk(app()) if n.get_role_name() in BUTTONS and name(n).endswith("Phones and connection")][-1] # the first is the name on Home
pill.get_action_iface().do_action(0); say("the status opens the phone's panel", until(lambda: button("Disconnect") and has("Pair a phone"), 4)); picture("home-panel")
say("and disconnects nothing by itself", "sessions 1" in phone("state")); keys.key("esc"); wait(0.4)

keys.key("ctrl+k"); until(lambda: has("Search Everything"), 4)
for query, first in (("photos", "Files"), ("find my phone", "Ring phone"), ("dark mode", "Theme and look")):
    fill(query); wait(0.4); say(f"search: {query}", any(n.get_role_name() == "list item" and name(n) == first for n, st in walk(app())))
fill("camra"); say("a slip of the finger still finds it", until(lambda: has("Maybe one of these") and has("Phone camera") and has("Help"), 4)); picture("home-search")
fill("help"); wait(0.4); keys.key("enter"); say("Help opens", until(lambda: has("The phone doesn't connect"), 4)); wait(0.5); picture("home-help"); keys.key("esc"); wait(0.5)

before = bar(); click("Files"); wait(0.8); say("the bar stands still when the page changes", bar() == before or f"!! {before} {bar()}")
click("Home"); wait(0.8)
for w in (860, 859, 740, 500, 360):
    size(w, 780 if w > 360 else 480); picture(f"home-{w}")
    r = [p[0] + p[2] for p in bar()]; say(f"the bar fits at {w}", r == sorted(r) and r[-1] <= w or f"!! {r}")
size(1120, 780)

phone("drop"); say("back after a drop", until(lambda: "sessions 2" in phone("state") and has(CONNECTED), 25))
threading.Thread(target=phone, args=("gone 2",)).start()
say("a short loss changes nothing", not until(lambda: has("Not connected") or not has("Phone screen"), 2)); wait(3)
say("and it is back", until(lambda: "sessions 1" in phone("state") and has(CONNECTED), 25))
threading.Thread(target=phone, args=("gone 25",)).start()
say("gone: one card says what to do", until(lambda: has("Not connected") and not has("Phone screen"), 20)); wait(1); picture("home-away")
away = round_with(keys, "tab"); whole("Tab comes round there too", missing(away, "Pretend Phone", "Recent clips", "Activity") + [n for n in away if n.startswith("!!")])
size(360, 480); picture("home-away-small"); size(1120, 780)
say("back by itself", until(lambda: has(CONNECTED) and has("Phone screen"), 60))
click("Pretend Phone"); until(lambda: button("Pair a phone"), 4); wait(0.4); click("Pair a phone")
say("the QR window", until(lambda: button("Copy code"), 8)); wait(1); picture("home-qr")
low = lambda: max(sum(place(button(b))[1::2]) for b in ("Copy code", "Cancel", "Pair with a code"))
say("its buttons are in sight", low() <= 780 or f"!! {low()}"); size(360, 480); picture("home-qr-small"); say("in the smallest window too", low() <= 480 or f"!! {low()}"); keys.key("esc"); wait(0.5)
say("still running", app_.poll() is None); app_.terminate(); app_.wait()

choose_look("light"); app_ = start(); until(lambda: has(CONNECTED), 25); wait(1.5); size(1120, 780); picture("home-light"); size(360, 480); picture("home-light-small")
say("still running in light", app_.poll() is None); app_.terminate(); app_.wait()
print(f"{len(failed)} failed" + "".join("\n  " + f for f in failed)); sys.exit(bool(failed))
