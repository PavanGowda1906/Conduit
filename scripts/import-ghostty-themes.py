#!/usr/bin/env python3
"""Bundles Ghostty's built-in terminal themes as one compact JSON catalog for the macOS app.

Usage: scripts/import-ghostty-themes.py [THEMES_DIR]
  THEMES_DIR defaults to /Applications/Ghostty.app/Contents/Resources/ghostty/themes

Writes macos/Conduit/Resources/Themes/terminal-themes.json. Ghostty ships these themes from
the iTerm2-Color-Schemes collection (MIT); see THIRD_PARTY_NOTICES.md next to the JSON.
"""
import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DEFAULT_DIR = "/Applications/Ghostty.app/Contents/Resources/ghostty/themes"
OUT = os.path.join(ROOT, "macos", "Conduit", "Resources", "Themes", "terminal-themes.json")
HEX = re.compile(r"^#?([0-9a-fA-F]{6})$")


def color(value):
    m = HEX.match(value.strip())
    return m.group(1).lower() if m else None


def parse(path):
    theme = {"p": [None] * 16}
    with open(path, encoding="utf-8") as f:
        for raw in f:
            line = raw.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            key, value = (part.strip() for part in line.split("=", 1))
            if key == "palette" and "=" in value:
                index, hexval = value.split("=", 1)
                if index.strip().isdigit() and int(index) < 16:
                    theme["p"][int(index)] = color(hexval)
            elif key == "background":
                theme["bg"] = color(value)
            elif key == "foreground":
                theme["fg"] = color(value)
            elif key == "cursor-color":
                theme["c"] = color(value)
            elif key == "selection-background":
                theme["sb"] = color(value)
    if not theme.get("bg") or not theme.get("fg") or None in theme["p"]:
        return None
    return {k: v for k, v in theme.items() if v is not None}


def main():
    src = sys.argv[1] if len(sys.argv) > 1 else DEFAULT_DIR
    themes, skipped = [], []
    for name in sorted(os.listdir(src), key=str.casefold):
        path = os.path.join(src, name)
        if not os.path.isfile(path):
            continue
        parsed = parse(path)
        if parsed is None:
            skipped.append(name)
            continue
        themes.append({"n": name, **parsed})
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "w", encoding="utf-8") as f:
        json.dump({"version": 1, "source": "Ghostty (iTerm2-Color-Schemes, MIT)", "themes": themes},
                  f, separators=(",", ":"), ensure_ascii=False)
        f.write("\n")
    print(f"wrote {len(themes)} themes to {OUT}")
    if skipped:
        print(f"skipped {len(skipped)} incomplete themes: {', '.join(skipped)}")


if __name__ == "__main__":
    main()
