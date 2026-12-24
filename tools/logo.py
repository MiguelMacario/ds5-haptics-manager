#!/usr/bin/env python3
"""Draws the app's logo and writes every file made from it.

    python3 tools/logo.py

"Som vira toque": bars of sound that close into a solid D. Needs
`rsvg-convert` (librsvg), fontTools and Open Sans (only for the lockups,
which are written as outlines). Writes:

- assets/icons/hicolor/*/apps/ds5-haptics-manager.{png,svg}
- assets/icons/tray/ds5-tray-symbolic.png
- docs/logo/kit/
"""
import subprocess
from math import sqrt
from pathlib import Path

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parent.parent
ICONS, KIT = ROOT / "assets/icons", ROOT / "docs/logo/kit"
VIOLET, NIGHT, LILAC, WHITE, BLACK = "#5A2FE0", "#1B1030", "#B9A3FF", "#FFFFFF", "#111111"
NAME = "DS5 Haptics Manager"


def n(v):
    return f"{v:.2f}".rstrip("0").rstrip(".")


def symbol(x, bars, gap, r, cx, cy, corner):
    """Bars from `x`, then the rest of the circle (cx, cy, r) as a solid D.
    Bar heights follow the same circle."""
    d = ""
    for w in bars:
        half, c = sqrt(r * r - (cx - x - w / 2) ** 2), w / 2
        d += (f"M{n(x)} {n(cy - half + c)}A{n(c)} {n(c)} 0 0 1 {n(x + w)} {n(cy - half + c)}V{n(cy + half - c)}"
              f"A{n(c)} {n(c)} 0 0 1 {n(x)} {n(cy + half - c)}Z")
        x += w + gap
    e = sqrt((r - corner) ** 2 - (x + corner - cx) ** 2)
    k = r / (r - corner)
    px, py = cx + (x + corner - cx) * k, e * k
    return d + (f"M{n(x)} {n(cy - e)}A{n(corner)} {n(corner)} 0 0 1 {n(px)} {n(cy - py)}"
                f"A{n(r)} {n(r)} 0 {int(px < cx)} 1 {n(px)} {n(cy + py)}A{n(corner)} {n(corner)} 0 0 1 {n(x)} {n(cy + e)}Z")


# On a 256 canvas everything sits on a 16 unit grid.
MASTER = symbol(16, [16, 32], 16, 112, 128, 128, 20)
# Small sizes are drawn on whole pixels instead of being scaled down.
SMALL = {
    16: symbol(3, [1, 2], 1, 5, 8, 8, 1),
    22: symbol(4, [1, 2], 1, 7, 11, 11, 1.25),
    24: symbol(4, [1, 2], 1, 8, 12, 12, 1.5),
    32: symbol(5, [2, 3], 2, 11, 16, 16, 2),
    48: symbol(8, [2, 4], 2, 16, 24, 24, 3),
}


def svg(w, h, body, title=NAME):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {n(w)} {n(h)}" width="{n(w)}" height="{n(h)}" '
            f'role="img" aria-labelledby="title">\n  <title id="title">{title}</title>\n  {body}\n</svg>\n')


def path(d, fill, at=None):
    move = f' transform="{at}"' if at else ""
    return f'<path fill="{fill}"{move} d="{d}"/>'


def png(source, out, w, h=None):
    out.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["rsvg-convert", "-w", str(w), "-h", str(h or w), str(source), "-o", str(out)], check=True)


def write(p, text):
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text)
    return p


def tile(size=256):
    """The app icon. The D weighs more than the bars, so the symbol sits a
    little to the left of the middle."""
    if size in SMALL:
        m = {16: 0, 22: 1, 24: 1, 32: 1, 48: 2}[size]
        box = f'<rect x="{m}" y="{m}" width="{size - 2 * m}" height="{size - 2 * m}" rx="{n((size - 2 * m) * .23)}" fill="{VIOLET}"/>'
        return svg(size, size, box + path(SMALL[size], WHITE))
    box = f'<rect x="8" y="8" width="240" height="240" rx="56" fill="{VIOLET}"/>'
    return svg(256, 256, box + path(MASTER, WHITE, "translate(35 38.4) scale(.7)"))


def text(s, x, y, size, weight, track):
    font = TTFont(f"/usr/share/fonts/TTF/OpenSans-{weight}.ttf")
    glyphs, names, k, d = font.getGlyphSet(), font.getBestCmap(), size / font["head"].unitsPerEm, ""
    for ch in s:
        pen = SVGPathPen(glyphs, ntos=n)
        glyphs[names[ord(ch)]].draw(TransformPen(pen, (k, 0, 0, -k, x, y)))
        d += pen.getCommands()
        x += glyphs[names[ord(ch)]].width * k + track
    return d, x - track


def lockups():
    big, x1 = text("DS5", 292, 150, 150, "ExtraBold", -2)
    small, x2 = text("HAPTICS MANAGER", 296, 208, 38, "SemiBold", 4.2)
    wide = int(max(x1, x2)) + 16
    _, w1 = text("DS5", 0, 0, 120, "ExtraBold", -1.6)
    _, w2 = text("HAPTICS MANAGER", 0, 0, 36, "SemiBold", 4)
    total = int(w2) + 32
    b, _ = text("DS5", (total - w1) / 2, 372, 120, "ExtraBold", -1.6)
    s, _ = text("HAPTICS MANAGER", 16, 424, 36, "SemiBold", 4)
    return {
        "horizontal": (wide, 256, MASTER, None, big + small),
        "empilhado": (total, 440, MASTER, f"translate({n((total - 256) / 2 - 4)} 0)", b + s),
    }


def main():
    for size in (16, 22, 24, 32, 48, 64, 128, 256, 512):
        folder = ICONS / f"hicolor/{size}x{size}/apps"
        source = write(KIT / f"icone/icone-{size}.svg", tile(size)) if size in SMALL else write(KIT / "icone/icone.svg", tile())
        png(source, folder / "ds5-haptics-manager.png", size)
    write(ICONS / "hicolor/scalable/apps/ds5-haptics-manager.svg", tile())
    # Twice the panel's 22 px, so it lands on whole pixels when halved.
    tray = symbol(2, [1, 3], 1, 9, 11, 11, 1.75)
    png(write(KIT / "icone/bandeja.svg", svg(22, 22, path(tray, WHITE))), ICONS / "tray/ds5-tray-symbolic.png", 44)

    looks = {"cor": (VIOLET, BLACK), "preto": (BLACK, BLACK), "branco": (WHITE, WHITE), "reverso": (LILAC, WHITE)}
    for look, (mark, letters) in looks.items():
        png(write(KIT / f"simbolo/simbolo-{look}.svg", svg(256, 256, path(MASTER, mark))), KIT / f"simbolo/simbolo-{look}.png", 1024)
        for kind, (w, h, d, at, words) in lockups().items():
            source = write(KIT / f"assinatura/{kind}-{look}.svg", svg(w, h, path(d, mark, at) + path(words, letters)))
            png(source, KIT / f"assinatura/{kind}-{look}.png", w * 2, h * 2)


if __name__ == "__main__":
    main()
