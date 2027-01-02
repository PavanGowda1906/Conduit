"""What runs on the phone: a line each on Home that follows it, its buttons, its clock, and nothing left when it ends."""
import re
from desk import *

def labels(): return [name(n) for n, st in walk(app()) if n.get_role_name() == "label" and st.contains(Atspi.StateType.SHOWING)]
def clock(): return next((t for t in labels() if re.fullmatch(r"\d+:\d\d", t)), None) # "13:53" is an alert's time, and there is none
def under(a, b): l = labels(); return a in l and b in l and l.index(a) < l.index(b)
HEAD, SETTINGS = "Running on your phone", f"{os.environ['XDG_CONFIG_HOME']}/conduit/settings.json"
with open(SETTINGS) as f: s = json.load(f)
s["whats_new_seen"] = "2999.01.01"
with open(SETTINGS, "w") as f: json.dump(s, f)

app_ = start(); say("connected", until(lambda: has("Connected over your network"), 25)); wait(1.5); size(1120, 780)
say("nothing runs, nothing is said", not has(HEAD))
seen = len(notes); phone("running 1 big.zip|340"); say("a download has its line", until(lambda: has(HEAD) and "big.zip" in labels() and "34%" in labels(), 6))
say("and no alert pops up", len(notes) == seen or f"!! {len(notes)} {seen}")
keys = Keys(); say("Tab reaches its button", until(lambda: name(focused() or app()).startswith("Cancel") or keys.key("tab"), 30, 0))
for far in range(350, 700, 25): phone(f"running 1 big.zip|{far}")
say("it follows", until(lambda: "67%" in labels(), 3)); say("and the button kept the focus", name(focused() or app()).startswith("Cancel"))
phone("running 2 Tea|125s"); say("a timer counts by itself", until(clock, 5)); first = clock(); wait(2.2); say("second by second", clock() not in (None, first) or f"!! {first} {clock()}")
say("the timer stands first", under("Tea", "big.zip")); wait(0.5); picture("running-wide")
say("and took the focus from nobody", name(focused() or app()) == "Cancel, big.zip" or f"!! {name(focused() or app())}")
keys.key("enter"); say("Cancel reaches the phone", until(lambda: "actions 1" in phone("state"), 5))
phone("running 3 c.zip|10"); phone("running 4 d.zip|999"); say("three lines, and how many more", until(lambda: has("1 more") and "d.zip" not in labels(), 5))
for w in (740, 500, 360): size(w, 780); picture(f"running-{w}")
size(1120, 780); click("1 more"); say("one click shows the rest", until(lambda: "d.zip" in labels() and "99%" in labels() and has("Less"), 5)); wait(0.5); picture("running-open")
click("Less"); say("and another puts it away", until(lambda: "d.zip" not in labels() and has("1 more"), 5))
for n in (1, 3, 4): phone(f"ended {n}")
say("what ended is gone", until(lambda: "Tea" in labels() and "big.zip" not in labels(), 5))
phone("ended 2"); say("and with the last the heading", until(lambda: not has(HEAD), 5)); wait(0.5)
phone("running 5 e.zip|100"); until(lambda: has(HEAD), 5); threading.Thread(target=phone, args=("gone 22",)).start()
say("nothing runs on a phone that is away", until(lambda: has("Not connected") and not has(HEAD), 25))
say("still running", app_.poll() is None); app_.terminate(); app_.wait()
print(f"{len(failed)} failed" + "".join("\n  " + f for f in failed)); sys.exit(bool(failed))
