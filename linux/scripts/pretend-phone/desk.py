"""The desktop around the app: its notifications, its accessibility tree, and orders for the pretend phone."""
import json, os, socket, struct, subprocess, sys, threading, time, zlib
from urllib.parse import quote
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, Gio, GLib
OUT, BOX = os.environ["OUT"], os.environ["BOX"]
# A desktop's notifications, as far as Conduit can tell.
XML = """<node><interface name="org.freedesktop.Notifications">
<method name="GetCapabilities"><arg type="as" direction="out"/></method>
<method name="Notify"><arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="as" direction="in"/><arg type="a{sv}" direction="in"/><arg type="i" direction="in"/><arg type="u" direction="out"/></method>
<method name="CloseNotification"><arg type="u" direction="in"/></method>
<method name="GetServerInformation"><arg type="s" direction="out"/><arg type="s" direction="out"/><arg type="s" direction="out"/><arg type="s" direction="out"/></method>
<signal name="ActionInvoked"><arg type="u"/><arg type="s"/></signal>
<signal name="NotificationReplied"><arg type="u"/><arg type="s"/></signal>
<signal name="NotificationClosed"><arg type="u"/><arg type="u"/></signal>
</interface></node>"""
notes, closed, count = {}, [], [0]
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
PATH, IFACE = "/org/freedesktop/Notifications", "org.freedesktop.Notifications"
def call(c, sender, path, iface, method, args, inv):
    if method == "GetCapabilities": inv.return_value(GLib.Variant("(as)", (["body", "actions", "inline-reply", "persistence", "body-markup"],)))
    elif method == "GetServerInformation": inv.return_value(GLib.Variant("(ssss)", ("Plasma", "KDE", "6.4", "1.2")))
    elif method == "Notify":
        app, rid, icon, title, body, actions, hints, timeout = args.unpack()
        if not rid: count[0] += 1; rid = count[0]
        notes[rid] = dict(title=title, body=body, actions=actions, hints=sorted(hints), image=hints.get("image-data")); inv.return_value(GLib.Variant("(u)", (rid,)))
    elif method == "CloseNotification":
        n = args.unpack()[0]; closed.append(n); notes.pop(n, None); inv.return_value(None)
        emit("NotificationClosed", GLib.Variant("(uu)", (n, 3)))
def emit(name, v): bus.emit_signal(None, PATH, IFACE, name, v)
bus.register_object(PATH, Gio.DBusNodeInfo.new_for_xml(XML).interfaces[0], call, None, None)
Gio.bus_own_name_on_connection(bus, IFACE, Gio.BusNameOwnerFlags.NONE, None, None)
def wait(s):
    end = time.time() + s; m = GLib.MainContext.default()
    while time.time() < end:
        while m.iteration(False): pass
        time.sleep(0.02)
def until(what, s=10, every=0.15):
    t = time.time()
    while time.time() - t < s:
        try: r = what()
        except GLib.Error: r = None # gone while it was read: look again
        if r: return r
        wait(every)
    return None
wait(0.5)
def phone(order):
    log = f"{OUT}/phone.log"; before = os.path.getsize(log)
    with open(f"{BOX}/orders", "w") as f: f.write(order + "\n")
    def said():
        with open(log) as f: f.seek(before); t = f.read()
        return t if t.endswith("ok\n") or t.endswith("back\n") else None
    return (until(said, 20) or "?? no answer").removesuffix("ok\n").strip()
def start(*env):
    e = dict(os.environ, **dict(x.split("=", 1) for x in env))
    """The app; every line of its log with the seconds since its start."""
    p = subprocess.Popen([os.environ["BIN"]], env=e, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    t = time.time()
    def copy():
        with open(f"{OUT}/app.log", "a", buffering=1) as f:
            for line in p.stdout: f.write(f"{time.time()-t:6.2f} {line}")
    threading.Thread(target=copy, daemon=True).start()
    return p
Atspi.init()
def app():
    d = Atspi.get_desktop(0)
    for i in range(d.get_child_count()):
        a = d.get_child_at_index(i)
        if a and (a.get_name() or "").lower() in ("conduit", "io.conduit.conduit"): return a
def walk(n, depth=0):
    if n is None or depth > 60: return
    try: st = n.get_state_set()
    except Exception: return
    if depth > 1 and not st.contains(Atspi.StateType.SHOWING): return
    yield n, st
    # All windows at once: asked for a window that closed meanwhile, GTK 4.22 answers with a hidden one and crashes.
    try: below = (list if depth == 0 else iter)(n.get_child_at_index(i) for i in range(min(n.get_child_count(), 400)))
    except Exception: return
    for child in below: yield from walk(child, depth + 1)
def name(n):
    try:
        t = n.get_name() or ""
        if not t and n.get_text_iface(): t = Atspi.Text.get_text(n.get_text_iface(), 0, 600)
    except Exception: t = ""
    return t.replace("\n", " ")[:600]
BUTTONS = {"button", "push button", "toggle button", "check box", "switch", "radio button", "menu item", "list item", "link", "check menu item", "tab", "page tab"}
def texts():
    out = []
    for n, st in walk(app()):
        t = name(n)
        if t and (not out or out[-1] != t): out.append(t)
    return out
def has(t): return any(t.lower() in x.lower() for x in texts())
def click(want):
    hit = [n for n, st in walk(app()) if n.get_role_name() in BUTTONS and name(n) == want] or \
          [n for n, st in walk(app()) if n.get_role_name() in BUTTONS and want.lower() in name(n).lower()]
    if not hit: return f"!! no button {want!r}"
    # A menu's button is two: the outer one can't be pressed.
    a = next((n.get_action_iface() for n in hit if n.get_n_actions()), None)
    if not a: return f"!! {want!r} has no action"
    return "ok" if a.do_action(0) else "!! failed"
def switch(want):
    """Flips the switch of that name."""
    def flip():
        try: hit = [n for n, st in walk(app()) if n.get_role_name() == "switch" and name(n) == want]
        except GLib.GError: return False # something went away while it was looked at
        return bool(hit) and hit[0].get_action_iface().do_action(0)
    return "ok" if until(flip, 4) else f"!! no switch {want!r}"
def entry(text, nth=0):
    e = [n for n, st in walk(app()) if st.contains(Atspi.StateType.EDITABLE)]
    if len(e) <= nth: return f"!! {len(e)} text fields"
    return "ok" if Atspi.EditableText.set_text_contents(e[nth].get_editable_text_iface(), text) else "!! failed"
def answer(want):
    """The last button of that name: the one of a dialog, not of the page below it."""
    b = [n for n, st in walk(app()) if n.get_role_name() in BUTTONS and name(n) == want]
    return "ok" if b and b[-1].get_action_iface().do_action(0) else f"!! no button {want!r}"
def fill(text, field=""):
    """The text field of a dialog, or the one with that name."""
    e = [n for n, st in walk(app()) if st.contains(Atspi.StateType.EDITABLE) and field in name(n)]
    return "ok" if e and Atspi.EditableText.set_text_contents(e[-1].get_editable_text_iface(), text) else "!! no text field"
def selected():
    """What a dialog's text field has selected."""
    e = [n for n, st in walk(app()) if st.contains(Atspi.StateType.EDITABLE)][-1].get_text_iface()
    if not Atspi.Text.get_n_selections(e): return ""
    r = Atspi.Text.get_selection(e, 0)
    return Atspi.Text.get_text(e, r.start_offset, r.end_offset)
def recent(*paths):
    """Files the desktop's chooser offers at once."""
    d = (os.environ.get("XDG_DATA_HOME") or os.environ["HOME"] + "/.local/share"); os.makedirs(d, exist_ok=True)
    now = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    one = lambda p: (f'<bookmark href="file://{quote(p)}" added="{now}" modified="{now}" visited="{now}"><info><metadata owner="http://freedesktop.org">'
        f'<mime:mime-type type="text/plain"/><bookmark:applications><bookmark:application name="test" exec="test" modified="{now}" count="1"/>'
        '</bookmark:applications></metadata></info></bookmark>')
    with open(d + "/recently-used.xbel", "w") as f:
        f.write('<?xml version="1.0" encoding="UTF-8"?><xbel version="1.0" xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks" '
            'xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info">' + "".join(map(one, paths)) + "</xbel>")
def choose(dialog, *files):
    """Selects files in GTK's own chooser; how many it found."""
    inside, found = False, set()
    for n, st in walk(app()):
        inside = inside or name(n) == dialog
        if not inside or name(n) not in files: continue
        row = n
        while (up := row.get_parent()) and not up.get_selection_iface(): row = up
        if up and up.get_selection_iface().select_child(row.get_index_in_parent()): found.add(name(n))
    return len(found)
def picture(name):
    """KWin's picture of the whole virtual screen, as OUT/name.png."""
    r, w = os.pipe()
    fds = Gio.UnixFDList.new(); at = fds.append(w); os.close(w)
    chunks = []
    def read():
        while b := os.read(r, 1 << 20): chunks.append(b)
    t = threading.Thread(target=read); t.start()
    try:
        v, _ = bus.call_with_unix_fd_list_sync("org.kde.KWin", "/org/kde/KWin/ScreenShot2", "org.kde.KWin.ScreenShot2",
            "CaptureActiveScreen", GLib.Variant("(a{sv}h)", ({}, at)), None, 0, 8000, fds, None)
    except GLib.Error as e: return print("no picture:", e.message[:160])
    finally: del fds
    t.join(5)
    i = v.unpack()[0]; b = b"".join(chunks); rows = bytearray()
    for y in range(i["height"]):
        line = b[y * i["stride"]:][:i["width"] * 4]; row = bytearray(i["width"] * 3)
        for c in range(3): row[c::3] = line[c::4]
        rows += b"\0" + row
    part = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    with open(f"{OUT}/{name}.png", "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", i["width"], i["height"], 8, 2, 0, 0, 0))
                + part(b"IDAT", zlib.compress(bytes(rows), 3)) + part(b"IEND", b""))
class Keys:
    """A keyboard and a mouse for KWin (org_kde_kwin_fake_input, spoken directly): what the accessibility tree can't tell."""
    CODES = dict(esc=1, tab=15, enter=28, ctrl=29, shift=42, space=57, up=103, down=108, k=37)
    def __init__(self):
        self.s = socket.socket(socket.AF_UNIX); self.s.connect(f"{os.environ['XDG_RUNTIME_DIR']}/{os.environ['WAYLAND_DISPLAY']}"); self.s.settimeout(3)
        text = lambda t: struct.pack("=I", len(t) + 1) + t + b"\0" * (4 - len(t) % 4)
        self.send(1, 1, struct.pack("=I", 2)); self.send(1, 0, struct.pack("=I", 3)) # the registry, and an answer when all is listed
        found, ready, buf = None, False, b""
        while not ready:
            buf += self.s.recv(65536)
            while len(buf) >= 8 and len(buf) >= (size := struct.unpack("=I", buf[4:8])[0] >> 16):
                who, body, buf = struct.unpack("=I", buf[:4])[0], buf[8:size], buf[size:]
                if who == 2 and b"org_kde_kwin_fake_input\0" in body: found = body[:4]
                ready = ready or who == 3
        if not found: raise SystemExit("KWin offers no fake input: run.sh starts it with KWIN_WAYLAND_NO_PERMISSION_CHECKS=1")
        self.send(2, 0, found + text(b"org_kde_kwin_fake_input") + struct.pack("=II", 4, 4)); self.send(4, 0, text(b"test") + text(b"test"))
    def send(self, who, what, body): self.s.sendall(struct.pack("=II", who, (8 + len(body)) << 16 | what) + body)
    def key(self, combo):
        codes = [self.CODES[k] for k in combo.split("+")]
        for c, down in [(c, 1) for c in codes] + [(c, 0) for c in reversed(codes)]: self.send(4, 10, struct.pack("=II", c, down)); wait(0.02)
        wait(0.1)
    def click(self, x, y):
        """The left button there on the screen."""
        self.send(4, 9, struct.pack("=ii", int(x * 256), int(y * 256))); wait(0.1)
        for down in (1, 0): self.send(4, 2, struct.pack("=II", 0x110, down)); wait(0.05)
        wait(0.1)
def focused(): return next((n for n, st in reversed(list(walk(app()))) if st.contains(Atspi.StateType.FOCUSED)), None)
def place(n):
    """x, y, width, height in its window."""
    e = n.get_component_iface().get_extents(Atspi.CoordType.WINDOW); return e.x, e.y, e.width, e.height
def round_with(keys, combo, most=80):
    """Names of what the focus lands on until it is back at the first; ends with "!! stuck" when it stays somewhere."""
    names, first = [], None
    for _ in range(most):
        keys.key(combo); n = focused(); at = (name(n), place(n)) if n else None
        if at == first and first: return names
        if names and at == last: return names + ["!! stuck"]
        first, last = first or at, at; names.append(at[0] if at else "")
    return names + ["!! no end"]
def size(w, h):
    """The app's window at that size, in the corner."""
    f = f"{BOX}/size.js"
    with open(f, "w") as o: o.write("for (const c of workspace.windowList()) if (c.normalWindow) { c.setMaximize(false, false); c.frameGeometry = {x: 0, y: 0, width: %d, height: %d}; }" % (w, h))
    kwin = lambda path, i, what, args: bus.call_sync("org.kde.KWin", path, i, what, args, None, 0, 4000, None)
    n = kwin("/Scripting", "org.kde.kwin.Scripting", "loadScript", GLib.Variant("(ss)", (f, f"size{time.time()}"))).unpack()[0]
    kwin(f"/Scripting/Script{n}", "org.kde.kwin.Script", "run", None); wait(1)
failed = []
def say(what, r):
    good = bool(r) and not str(r).startswith("!!")
    if not good: failed.append(what)
    print(("ok   " if good else "FAIL ") + what + ("" if r in (True, "ok") else f"  [{str(r)[:200]}]"), flush=True)
    return r
