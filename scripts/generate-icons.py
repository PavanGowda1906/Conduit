#!/usr/bin/env python3
"""Generate every Conduit app icon from the Material Symbols Rounded "hub" glyph (U+E9F4).

The mark is the same glyph the apps already show (FILL 1, wght 500, opsz 48), white on a black
plate. Inputs: the font the Android app bundles. Outputs (all committed, so builds need no tools):

  branding/icon/*.svg                               editable sources
  android/app/src/main/res/drawable/ic_launcher_*.xml   adaptive icon layers (vector)
  macos/Conduit/Resources/Assets.xcassets/          AppIcon + MenuBar template images
  branding/icon/export/{macos,windows,linux,android}/   .icns, .ico, PNG sets, tray icons

Run from the repo root (needs uv and rsvg-convert; iconutil on macOS for the .icns):

  uv run --with fonttools python3 scripts/generate-icons.py
"""

from __future__ import annotations

import json
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.recordingPen import RecordingPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

ROOT = Path(__file__).resolve().parent.parent
FONT = ROOT / "android/app/src/main/res/font/material_symbols_rounded.ttf"
BRAND = ROOT / "branding/icon"
EXPORT = BRAND / "export"
ANDROID_RES = ROOT / "android/app/src/main/res"
XCASSETS = ROOT / "macos/Conduit/Resources/Assets.xcassets"

HUB = 0xE9F4
PLATE = "#000000"
MARK = "#FFFFFF"
GLYPH_SCALE = 0.72  # glyph em as a share of the icon edge (same as the Windows port's renderer)
CORNER = 0.28  # plate corner radius as a share of the edge (Windows/Linux/README plate)
CREDIT = 'Material Symbols Rounded "hub" (U+E9F4), Apache-2.0, Google.'


def glyph_outline(fill: int) -> tuple[RecordingPen, tuple[float, float, float, float], int]:
    """Instance the variable font and record the hub outline (font units, y up)."""
    font = TTFont(FONT)
    axes = {a.axisTag for a in font["fvar"].axes}
    loc = {k: v for k, v in {"FILL": fill, "wght": 500, "opsz": 48, "GRAD": 0}.items() if k in axes}
    inst = instancer.instantiateVariableFont(font, loc)
    glyphs = inst.getGlyphSet()
    glyph = glyphs[inst.getBestCmap()[HUB]]
    rec = RecordingPen()
    glyph.draw(rec)
    if fill:
        # The filled instance keeps each hole plus a plug disc that leaves a hairline seam; the outer
        # contour alone is the filled silhouette, so keep only the contour with the largest area.
        rec.value = largest_contour(rec.value)
    bounds = BoundsPen(glyphs)
    rec.replay(bounds)
    return rec, bounds.bounds, inst["head"].unitsPerEm


def largest_contour(ops):
    contours, cur = [], []
    for op in ops:
        cur.append(op)
        if op[0] in ("closePath", "endPath"):
            contours.append(cur)
            cur = []
    def area(c):
        pts = [p for _, args in c for p in args if p is not None]
        return abs(sum(x1 * y2 - x2 * y1 for (x1, y1), (x2, y2) in zip(pts, pts[1:] + pts[:1]))) / 2
    return max(contours, key=area)


def path_d(rec: RecordingPen, bounds, upm: int, edge: float, cx: float, cy: float, em: float) -> str:
    """SVG/Android path data with the glyph centred at (cx, cy), its em `em` units wide, y flipped."""
    k = em / upm
    gx, gy = (bounds[0] + bounds[2]) / 2, (bounds[1] + bounds[3]) / 2
    pen = SVGPathPen(None, ntos=lambda v: f"{v:.2f}".rstrip("0").rstrip("."))
    rec.replay(TransformPen(pen, (k, 0, 0, -k, cx - k * gx, cy + k * gy)))
    return pen.getCommands()


def svg(view: float, body: str, note: str, size: int | None = None) -> str:
    size = size or int(view)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {view:g} {view:g}" width="{size}" height="{size}">\n'
            f"  <!-- {note} Mark: {CREDIT} -->\n{body}</svg>\n")


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def render(src: Path, size: int, out: Path) -> None:
    out.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size), str(src), "-o", str(out)], check=True)


def ico(pngs: list[tuple[int, bytes]]) -> bytes:
    """Multi-size ICO with embedded PNG images (Windows Vista and later)."""
    head = struct.pack("<HHH", 0, 1, len(pngs))
    offset = 6 + 16 * len(pngs)
    entries, blobs = b"", b""
    for size, png in pngs:
        dim = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png), offset)
        offset += len(png)
        blobs += png
    return head + entries + blobs


def main() -> int:
    for tool in ("rsvg-convert",):
        if not shutil.which(tool):
            print(f"missing {tool}", file=sys.stderr)
            return 1
    filled, fb, upm = glyph_outline(1)
    outline, ob, _ = glyph_outline(0)

    # SVG sources ---------------------------------------------------------------------------------
    E = 1024.0
    sq = BRAND / "conduit-icon-square.svg"
    write(sq, svg(E, f'  <rect width="1024" height="1024" rx="{E * CORNER:g}" fill="{PLATE}"/>\n'
                     f'  <path fill="{MARK}" d="{path_d(filled, fb, upm, E, 512, 512, E * GLYPH_SCALE)}"/>\n',
                  "Master icon (Windows, Linux, README)."))
    sq_off = BRAND / "conduit-icon-square-outline.svg"
    write(sq_off, svg(E, f'  <rect width="1024" height="1024" rx="{E * CORNER:g}" fill="{PLATE}"/>\n'
                         f'  <path fill="{MARK}" d="{path_d(outline, ob, upm, E, 512, 512, E * GLYPH_SCALE)}"/>\n',
                      "Outlined variant: the desktop tray icon while disconnected."))
    # macOS: Apple's grid, an 824 px plate centred on 1024 with room for the system shadow.
    mac = BRAND / "conduit-icon-macos.svg"
    plate = 824.0
    write(mac, svg(E,
        '  <defs><filter id="s" x="-20%" y="-20%" width="140%" height="140%"><feDropShadow dx="0" dy="10" '
        'stdDeviation="12" flood-color="#000" flood-opacity="0.28"/></filter></defs>\n'
        f'  <rect x="100" y="100" width="824" height="824" rx="185" fill="{PLATE}" filter="url(#s)"/>\n'
        '  <rect x="101" y="101" width="822" height="822" rx="184" fill="none" stroke="#FFFFFF" '
        'stroke-opacity="0.14" stroke-width="2"/>\n'
        f'  <path fill="{MARK}" d="{path_d(filled, fb, upm, E, 512, 512, plate * GLYPH_SCALE)}"/>\n',
        "macOS app icon on Apple's 1024 grid."))
    # Android adaptive layers: 108 dp canvas; the mark (about 56 dp wide) stays in the 66 dp safe zone.
    A, a_em = 108.0, 56 * upm / (fb[2] - fb[0])
    fg_d = path_d(filled, fb, upm, A, 54, 54, a_em)
    write(BRAND / "android-adaptive-background.svg",
          svg(A, f'  <rect width="108" height="108" fill="{PLATE}"/>\n', "Android adaptive background.", 432))
    write(BRAND / "android-adaptive-foreground.svg",
          svg(A, f'  <path fill="{MARK}" d="{fg_d}"/>\n', "Android adaptive foreground (66 dp safe zone).", 432))
    write(BRAND / "android-monochrome.svg",
          svg(A, f'  <path fill="#000000" d="{fg_d}"/>\n', "Android 13+ themed icon layer.", 432))
    # macOS menu bar: template images (black on clear; macOS tints them).
    M = 1000.0
    mb_em = 0.94 * M * upm / (fb[2] - fb[0])  # glyph about 94% of the box wide, nothing clipped
    mb_on = BRAND / "menubar-template-connected.svg"
    mb_off = BRAND / "menubar-template-disconnected.svg"
    write(mb_on, svg(M, f'  <path fill="#000000" d="{path_d(filled, fb, upm, M, 500, 500, mb_em)}"/>\n',
                     "macOS menu-bar template, connected.", 18))
    write(mb_off, svg(M, f'  <path fill="#000000" d="{path_d(outline, ob, upm, M, 500, 500, mb_em)}"/>\n',
                      "macOS menu-bar template, disconnected.", 18))

    # Android vector drawables -------------------------------------------------------------------
    vec = ('<?xml version="1.0" encoding="utf-8"?>\n'
           f"<!-- Generated by scripts/generate-icons.py. {CREDIT} -->\n"
           '<vector xmlns:android="http://schemas.android.com/apk/res/android"\n'
           '    android:width="108dp" android:height="108dp"\n'
           '    android:viewportWidth="108" android:viewportHeight="108">\n'
           '    <path android:fillColor="{color}" android:pathData="{d}" />\n'
           "</vector>\n")
    write(ANDROID_RES / "drawable/ic_launcher_foreground.xml", vec.format(color=MARK, d=fg_d))
    write(ANDROID_RES / "drawable/ic_launcher_background.xml", vec.format(color=PLATE, d="M0,0h108v108h-108z"))
    adaptive = ('<?xml version="1.0" encoding="utf-8"?>\n'
                '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
                '    <background android:drawable="@drawable/ic_launcher_background" />\n'
                '    <foreground android:drawable="@drawable/ic_launcher_foreground" />\n'
                '    <monochrome android:drawable="@drawable/ic_launcher_foreground" />\n'
                "</adaptive-icon>\n")
    write(ANDROID_RES / "mipmap-anydpi-v26/ic_launcher.xml", adaptive)
    write(ANDROID_RES / "mipmap-anydpi-v26/ic_launcher_round.xml", adaptive)

    # macOS asset catalog ------------------------------------------------------------------------
    write(XCASSETS / "Contents.json", json.dumps({"info": {"author": "xcode", "version": 1}}, indent=2) + "\n")
    appicon = XCASSETS / "AppIcon.appiconset"
    images = []
    for pt in (16, 32, 128, 256, 512):
        for scale in (1, 2):
            px = pt * scale
            name = f"icon_{pt}x{pt}{'@2x' if scale == 2 else ''}.png"
            render(mac, px, appicon / name)
            images.append({"filename": name, "idiom": "mac", "scale": f"{scale}x", "size": f"{pt}x{pt}"})
    write(appicon / "Contents.json", json.dumps({"images": images, "info": {"author": "xcode", "version": 1}}, indent=2) + "\n")
    for name, src in (("MenuBarConnected", mb_on), ("MenuBarDisconnected", mb_off)):
        iset = XCASSETS / f"{name}.imageset"
        render(src, 18, iset / f"{name}.png")
        render(src, 36, iset / f"{name}@2x.png")
        write(iset / "Contents.json", json.dumps({
            "images": [{"filename": f"{name}.png", "idiom": "mac", "scale": "1x"},
                       {"filename": f"{name}@2x.png", "idiom": "mac", "scale": "2x"}],
            "info": {"author": "xcode", "version": 1},
            "properties": {"template-rendering-intent": "template"}}, indent=2) + "\n")

    # Exports for the other platforms and stores -------------------------------------------------
    if shutil.which("iconutil"):
        with tempfile.TemporaryDirectory() as tmp:
            iconset = Path(tmp) / "Conduit.iconset"
            iconset.mkdir()
            for f in appicon.glob("icon_*.png"):
                shutil.copy(f, iconset / f.name)
            (EXPORT / "macos").mkdir(parents=True, exist_ok=True)
            subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(EXPORT / "macos/Conduit.icns")], check=True)
    with tempfile.TemporaryDirectory() as tmp:
        def pngs(src: Path, sizes) -> list[tuple[int, bytes]]:
            out = []
            for s in sizes:
                p = Path(tmp) / f"{src.stem}-{s}.png"
                render(src, s, p)
                out.append((s, p.read_bytes()))
            return out
        win = EXPORT / "windows"
        win.mkdir(parents=True, exist_ok=True)
        (win / "app_icon.ico").write_bytes(ico(pngs(sq, (16, 20, 24, 32, 40, 48, 64, 256))))
        (win / "tray_connected.ico").write_bytes(ico(pngs(sq, (16, 20, 24, 32, 48))))
        (win / "tray_disconnected.ico").write_bytes(ico(pngs(sq_off, (16, 20, 24, 32, 48))))
    render(sq, 44, EXPORT / "windows/tray_connected.png")
    render(sq_off, 44, EXPORT / "windows/tray_disconnected.png")
    render(sq, 1024, EXPORT / "windows/app_icon_1024.png")
    for s in (16, 24, 32, 48, 64, 128, 256, 512):
        render(sq, s, EXPORT / f"linux/hicolor/{s}x{s}/apps/conduit.png")
    (EXPORT / "linux/hicolor/scalable/apps").mkdir(parents=True, exist_ok=True)
    shutil.copy(sq, EXPORT / "linux/hicolor/scalable/apps/conduit.svg")
    render(sq, 512, EXPORT / "android/play-store-512.png")
    print("icons generated")
    return 0


if __name__ == "__main__":
    sys.exit(main())
