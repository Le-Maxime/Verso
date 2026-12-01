#!/usr/bin/env python3
"""Original, redistributable EPUB for the image viewer: a wide diagram with
broad blank margins baked into its PNG (trimmed on open), an inline SVG
diagram, a small inline icon in running text (a hold selects the text there),
and a linked picture (a tap follows the link)."""
from pathlib import Path
import struct
import zlib
from zipfile import ZipFile, ZIP_STORED

out = Path(__file__).resolve().parents[1] / "crates/verso/tests/fixtures/images.epub"


def png(w, h, paint):
    """A grayscale PNG; `paint(px)` sets px[y][x] (0 black, 255 white)."""
    px = [[255] * w for _ in range(h)]
    paint(px)
    raw = b"".join(b"\0" + bytes(row) for row in px)
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 0, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def box(px, x, y, w, h, gray=0, stroke=None):
    for yy in range(y, y + h):
        for xx in range(x, x + w):
            if stroke is None or min(xx - x, yy - y, x + w - 1 - xx, y + h - 1 - yy) < stroke:
                px[yy][xx] = gray


def diagram(px):
    """Three stages joined by arrows, with label bars, in the middle of a
    wide white sheet."""
    for i, x in enumerate((220, 520, 820)):
        box(px, x, 250, 200, 140, stroke=5)
        box(px, x + 30, 290, 140, 14, gray=90)
        box(px, x + 30, 320, 100 - 20 * i, 10, gray=150)
        box(px, x + 30, 342, 120, 10, gray=150)
        if i < 2:
            box(px, x + 200, 317, 100, 6)
            for d in range(14):
                box(px, x + 286 + d, 320 - 14 + d, 1, 2 * (14 - d))
    box(px, 220, 430, 800, 6, gray=60)
    for x in (320, 620, 920):
        box(px, x - 3, 390, 6, 40, gray=60)


def icon(px):
    box(px, 2, 2, 20, 20, stroke=3)
    box(px, 8, 8, 8, 8)


def photo(px):
    """A soft gradient with a dark disc, like a photograph."""
    for y in range(240):
        for x in range(360):
            d = ((x - 200) ** 2 + (y - 110) ** 2) ** 0.5
            px[y][x] = 40 if d < 50 else 120 + (x + y) * 120 // 600


svg = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 160" width="400" height="160">'
       '<rect x="10" y="40" width="110" height="80" fill="none" stroke="black" stroke-width="4"/>'
       '<rect x="280" y="40" width="110" height="80" fill="none" stroke="black" stroke-width="4"/>'
       '<path d="M120 80 H270" stroke="black" stroke-width="4"/><path d="M262 70 L280 80 L262 90 Z"/>'
       '<circle cx="200" cy="80" r="18" fill="#888"/></svg>')
head = ('<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Pictures</title></head><body>')
text = head + f'''
<h2>Pictures</h2>
<p>The diagram below sits in wide blank margins.</p>
<div><img src="diagram.png" alt="A three-stage diagram" style="width: 100%"/></div>
<p>A line with a small <img src="icon.png" alt="icon" style="height: 1em"/> icon inside the words, which a hold selects like any other word.</p>
<p>An inline drawing:</p>
<div>{svg}</div>
<p><a href="#photo">A linked photograph</a> follows.</p>
<div id="photo"><a href="#top"><img src="photo.png" alt="A soft photograph"/></a></div>
</body></html>'''

with ZipFile(out, "w", ZIP_STORED) as epub:
    epub.writestr("mimetype", "application/epub+zip")
    epub.writestr("META-INF/container.xml", '''<?xml version="1.0"?>
<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0">
<rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>''')
    epub.writestr("book.opf", '''<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">verso-images</dc:identifier>
<dc:title>Images fixture</dc:title><dc:language>en</dc:language></metadata>
<manifest><item id="text" href="text.xhtml" media-type="application/xhtml+xml"/>
<item id="diagram" href="diagram.png" media-type="image/png"/>
<item id="icon" href="icon.png" media-type="image/png"/>
<item id="photo" href="photo.png" media-type="image/png"/></manifest>
<spine><itemref idref="text"/></spine></package>''')
    epub.writestr("text.xhtml", text)
    epub.writestr("diagram.png", png(1240, 680, diagram))
    epub.writestr("icon.png", png(24, 24, icon))
    epub.writestr("photo.png", png(360, 240, photo))
