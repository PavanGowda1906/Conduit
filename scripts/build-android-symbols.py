#!/usr/bin/env python3
"""Subsets Material Symbols Rounded for the Android companion and generates its icon table.

The macOS app bundles the full variable font (15 MB). Android only needs the glyphs its UI
uses, so this keeps those code points (with the FILL / wght / opsz / GRAD variation axes) and
writes:
  android/app/src/main/res/font/material_symbols_rounded.ttf
  android/app/src/main/java/com/conduit/companion/ui/PixelIconCodepoints.kt

Icon names are found automatically (HANDOFF A4): the script scans the companion's Kotlin
sources for icon arguments (the `icon` parameter of any function, class or enum that declares
one, and the `name` of PixelIcon / PixelMorphIcon) and unions what it finds with ICONS. ICONS
keeps names the scanner cannot see (icons chosen through a variable, e.g. a `when` mapping).
The script fails if a referenced icon is not in the font.

  python3 scripts/build-android-symbols.py           regenerate the subset font and the table
  python3 scripts/build-android-symbols.py --check   no fontTools needed: fail if a referenced
                                                      icon is missing from the bundled table or font

Regenerating requires fontTools (`python3 -m venv /tmp/ft && /tmp/ft/bin/pip install fonttools`).
"""
import os
import re
import struct
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SOURCE = os.path.join(ROOT, "macos", "Conduit", "Resources", "Fonts", "MaterialSymbolsRounded.ttf")
FONT_OUT = os.path.join(ROOT, "android", "app", "src", "main", "res", "font", "material_symbols_rounded.ttf")
KOTLIN_SRC = os.path.join(ROOT, "android", "app", "src", "main", "java")
KOTLIN_OUT = os.path.join(KOTLIN_SRC, "com", "conduit", "companion", "ui", "PixelIconCodepoints.kt")

ICONS = sorted({
    "accessibility_new", "apps", "arrow_forward", "auto_awesome", "battery_charging_full", "battery_full",
    "battery_saver", "brightness_auto", "call", "camera", "cast", "check", "check_circle", "chevron_right",
    "close", "contrast", "content_copy", "content_paste", "dark_mode", "desktop_windows", "devices",
    "encrypted", "error", "flashlight_off", "flashlight_on", "folder", "folder_open", "folder_shared",
    "home", "hub", "info", "key", "laptop_mac", "light_mode", "more_vert", "link", "link_off", "lock",
    "notifications", "notifications_active", "notifications_off", "open_in_new", "palette", "pause", "play_arrow",
    "phone_in_talk", "photo_camera", "power_settings_new", "qr_code_2", "qr_code_scanner", "refresh",
    "schedule", "screen_share", "search", "send", "settings", "shield", "shield_lock", "smartphone",
    "sync", "sync_alt", "touch_app", "upload_file", "usb", "verified", "wallpaper", "warning", "wifi",
    "wifi_tethering",
})


# Composables whose `name` parameter (rather than `icon`) is the icon.
NAME_PARAM_FUNCS = {"PixelIcon", "PixelMorphIcon", "SymbolGlyph"}
ICON_NAME_RE = re.compile(r"^[a-z0-9_]+$")


def _skip_string(src, i):
    """Index just past the Kotlin string or char literal starting at src[i]."""
    if src.startswith('"""', i):
        end = src.find('"""', i + 3)
        return len(src) if end < 0 else end + 3
    quote = src[i]
    i += 1
    while i < len(src):
        c = src[i]
        if c == "\\":
            i += 2
            continue
        if c == quote or c == "\n":
            return i + 1
        i += 1
    return i


def strip_comments(src):
    """Blanks // and /* */ comments, keeping string literals and offsets intact."""
    out = []
    i = 0
    while i < len(src):
        if src.startswith("//", i):
            end = src.find("\n", i)
            end = len(src) if end < 0 else end
            out.append(" " * (end - i))
            i = end
        elif src.startswith("/*", i):
            end = src.find("*/", i + 2)
            end = len(src) if end < 0 else end + 2
            out.append(re.sub(r"[^\n]", " ", src[i:end]))
            i = end
        elif src[i] in "\"'":
            end = _skip_string(src, i)
            out.append(src[i:end])
            i = end
        else:
            out.append(src[i])
            i += 1
    return "".join(out)


def split_args(src, open_paren):
    """Top-level arguments of the call whose `(` is at src[open_paren]; returns (args, end)."""
    depth = 0
    i = open_paren
    args = []
    start = open_paren + 1
    while i < len(src):
        c = src[i]
        if c in "\"'":
            i = _skip_string(src, i)
            continue
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth == 0:
                tail = src[start:i].strip()
                if tail:
                    args.append(tail)
                return args, i
        elif c == "," and depth == 1:
            args.append(src[start:i].strip())
            start = i + 1
        i += 1
    return args, i


def string_literals(expr):
    """Plain string literals in an expression (both branches of `if`/`when` count)."""
    out = []
    i = 0
    while i < len(expr):
        if expr[i] == '"' and not expr.startswith('"""', i):
            end = _skip_string(expr, i)
            body = expr[i + 1:end - 1]
            if "$" not in body and "\\" not in body:
                out.append(body)
            i = end
        elif expr[i] == "'":
            i = _skip_string(expr, i)
        else:
            i += 1
    return out


def _param_name(param):
    p = re.sub(r"@\w+(\([^)]*\))?\s*", "", param).strip()
    p = re.sub(r"^(?:(?:private|internal|public|protected|override|vararg|noinline|crossinline)\s+)*", "", p)
    p = re.sub(r"^(?:val|var)\s+", "", p)
    m = re.match(r"(\w+)\s*:", p)
    return m.group(1) if m else None


DECL_RE = re.compile(
    r"\b(?:fun\s+(?:<[^>]*>\s*)?(?:[\w.]+\.)?(?P<fun>\w+)|(?P<enum>enum\s+)?class\s+(?P<cls>\w+)(?:\s*<[^>]*>)?"
    r"(?:\s+(?:private|internal|public|protected))?(?:\s*constructor)?)\s*\("
)


def icon_callables(sources):
    """{callable: (positional index, parameter name)} for every declaration with an icon parameter.

    Returns also the enum classes, whose entries are constructor calls without the class name.
    """
    callables, enums = {}, {}
    for src in sources.values():
        for m in DECL_RE.finditer(src):
            name = m.group("fun") or m.group("cls")
            params, _ = split_args(src, m.end() - 1)
            names = [_param_name(p) for p in params]
            want = "name" if name in NAME_PARAM_FUNCS else "icon"
            if want in names:
                callables[name] = (names.index(want), want)
                if m.group("enum"):
                    enums[name] = (names.index(want), want, m.end())
    return callables, enums


def _icon_arg(args, index, pname):
    for a in args:
        m = re.match(r"(\w+)\s*=(?!=)\s*(.*)$", a, re.S)
        if m and m.group(1) == pname:
            return m.group(2)
    positional = [a for a in args if not re.match(r"\w+\s*=(?!=)", a)]
    return positional[index] if index < len(positional) else None


def scan_kotlin_icons(root=KOTLIN_SRC):
    """{icon name: [file:line, ...]} for every literal icon argument in the Kotlin sources."""
    sources = {}
    for d, _, files in os.walk(root):
        for f in files:
            if f.endswith(".kt") and os.path.join(d, f) != KOTLIN_OUT:
                path = os.path.join(d, f)
                with open(path, encoding="utf-8") as fh:
                    sources[path] = strip_comments(fh.read())
    return scan_sources(sources)


def scan_sources(sources):
    """Like scan_kotlin_icons, over {path: source text}."""
    callables, enums = icon_callables(sources)
    found = {}

    def add(expr, path, src, pos):
        if expr is None:
            return
        for lit in string_literals(expr):
            if ICON_NAME_RE.match(lit):
                line = src.count("\n", 0, pos) + 1
                found.setdefault(lit, []).append(f"{os.path.basename(path)}:{line}")

    call_re = re.compile(r"(?<![\w.])(" + "|".join(map(re.escape, callables)) + r")\s*\(") if callables else None
    for path, src in sources.items():
        if call_re:
            for m in call_re.finditer(src):
                before = src[max(0, m.start() - 40):m.start()]
                if re.search(r"\b(fun|class)\s+(?:<[^>]*>\s*)?(?:[\w.]+\.)?$", before):
                    continue  # the declaration itself
                index, pname = callables[m.group(1)]
                args, _ = split_args(src, m.end() - 1)
                add(_icon_arg(args, index, pname), path, src, m.start())
        for enum, (index, pname, body_from) in enums.items():
            decl = re.search(r"enum\s+class\s+" + re.escape(enum) + r"\b", src)
            if not decl:
                continue
            _, ctor_end = split_args(src, src.index("(", decl.end()))
            brace = src.find("{", ctor_end)
            if brace < 0:
                continue
            body_end = split_args(src, brace)[1]
            body = src[brace + 1:body_end]
            entries = body.split(";", 1)[0]
            for e in re.finditer(r"(?<![\w.])([A-Z]\w*)\s*\(", entries):
                args, _ = split_args(entries, e.end() - 1)
                add(_icon_arg(args, index, pname), path, src, brace + 1 + e.start())
    return found


def font_codepoints(path=FONT_OUT):
    """The code points a TrueType font has a character for (its cmap table, formats 4 and 12)."""
    with open(path, "rb") as f:
        data = f.read()
    tables = struct.unpack_from(">H", data, 4)[0]
    entries = (struct.unpack_from(">4s4xII", data, 12 + 16 * i) for i in range(tables))
    cmap = next(offset for tag, offset, _ in entries if tag == b"cmap")
    found = set()
    for i in range(struct.unpack_from(">H", data, cmap + 2)[0]):
        sub = cmap + struct.unpack_from(">I", data, cmap + 8 + 8 * i)[0]
        kind = struct.unpack_from(">H", data, sub)[0]
        if kind == 4:
            count = struct.unpack_from(">H", data, sub + 6)[0] // 2
            ends = struct.unpack_from(f">{count}H", data, sub + 14)
            starts = struct.unpack_from(f">{count}H", data, sub + 16 + 2 * count)
            for first, last in zip(starts, ends):
                found.update(range(first, last + 1))
        elif kind == 12:
            for g in range(struct.unpack_from(">I", data, sub + 12)[0]):
                first, last = struct.unpack_from(">II", data, sub + 16 + 12 * g)
                found.update(range(first, last + 1))
    return found


def bundled_codepoints(path=KOTLIN_OUT, font=FONT_OUT):
    """Icon names in the generated table that the bundled subset font can draw."""
    with open(path, encoding="utf-8") as f:
        table = re.findall(r'^\s*"([a-z0-9_]+)" to \'\\u([0-9a-f]{4})\'', f.read(), re.M)
    drawn = font_codepoints(font)
    return {name for name, cp in table if int(cp, 16) in drawn}


def missing_report(referenced, available):
    """Lines describing referenced icons that `available` lacks (empty when none)."""
    return [f"  {name} (used at {', '.join(sorted(set(where))[:4])})"
            for name, where in sorted(referenced.items()) if name not in available]


def wanted_icons(scanned):
    return sorted(set(ICONS) | set(scanned))


def ligature_codepoints(font):
    """Icon name -> code point, read from the font's own ligature table."""
    cmap = font.getBestCmap()
    glyph_to_cp = {}
    for cp, glyph in sorted(cmap.items()):
        glyph_to_cp.setdefault(glyph, cp)
    letters = {glyph: chr(cp) for cp, glyph in cmap.items() if cp < 128}
    names = {}
    for lookup in font["GSUB"].table.LookupList.Lookup:
        for table in lookup.SubTable:
            if table.LookupType == 7:
                table = table.ExtSubTable
            if getattr(table, "LookupType", None) != 4:
                continue
            for first, ligatures in table.ligatures.items():
                for lig in ligatures:
                    try:
                        name = "".join(letters[g] for g in [first] + lig.Component)
                    except KeyError:
                        continue
                    if lig.LigGlyph in glyph_to_cp:
                        names.setdefault(name, glyph_to_cp[lig.LigGlyph])
    return names


def check():
    """Fails if a referenced icon is missing from the bundled subset (no fontTools needed)."""
    scanned = scan_kotlin_icons()
    referenced = {n: scanned.get(n, ["ICONS"]) for n in wanted_icons(scanned)}
    missing = missing_report(referenced, bundled_codepoints())
    if missing:
        sys.exit("icons missing from the bundled font; re-run scripts/build-android-symbols.py:\n"
                 + "\n".join(missing))
    print(f"ok: {len(scanned)} icons referenced in Kotlin, {len(referenced)} wanted, all bundled")


def main():
    if "--check" in sys.argv[1:]:
        check()
        return
    from fontTools import subset
    from fontTools.ttLib import TTFont

    scanned = scan_kotlin_icons()
    icons = wanted_icons(scanned)
    font = TTFont(SOURCE)
    table = ligature_codepoints(font)
    referenced = {n: scanned.get(n, ["ICONS"]) for n in icons}
    missing = missing_report(referenced, table)
    if missing:
        sys.exit("unknown icon names (not in MaterialSymbolsRounded.ttf):\n" + "\n".join(missing))
    codepoints = {n: table[n] for n in icons}

    options = subset.Options()
    options.layout_features = []  # code points only, no ligatures
    options.name_IDs = ["*"]
    options.notdef_outline = True
    options.drop_tables += ["DSIG"]
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=sorted(set(codepoints.values())))
    subsetter.subset(font)
    os.makedirs(os.path.dirname(FONT_OUT), exist_ok=True)
    font.save(FONT_OUT)

    lines = [
        "package com.conduit.companion.ui",
        "",
        "// Generated by scripts/build-android-symbols.py from MaterialSymbolsRounded.ttf. Do not edit.",
        "",
        "/** Material Symbols Rounded code points bundled in `res/font/material_symbols_rounded.ttf`. */",
        "internal val PixelIconCodepoints: Map<String, Char> = mapOf(",
    ]
    for name in icons:
        lines.append(f'    "{name}" to \'\\u{codepoints[name]:04x}\',')
    lines += [")", ""]
    os.makedirs(os.path.dirname(KOTLIN_OUT), exist_ok=True)
    with open(KOTLIN_OUT, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))
    print(f"{len(icons)} icons, {os.path.getsize(FONT_OUT) // 1024} KB -> {FONT_OUT}")


if __name__ == "__main__":
    main()
