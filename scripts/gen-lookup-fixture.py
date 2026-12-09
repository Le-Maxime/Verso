#!/usr/bin/env python3
"""Original, redistributable EPUB for the long-press lookup context: Chinese,
Thai with combining marks, Khmer with a subscript consonant, Japanese with ruby furigana, and English clauses."""
from pathlib import Path
from zipfile import ZipFile, ZIP_STORED

out = Path(__file__).resolve().parents[1] / "crates/verso/tests/fixtures/lookup.epub"
with ZipFile(out, "w", ZIP_STORED) as epub:
    epub.writestr("mimetype", "application/epub+zip")
    epub.writestr("META-INF/container.xml", '''<?xml version="1.0"?>
<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0">
<rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>''')
    epub.writestr("book.opf", '''<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">verso-lookup</dc:identifier>
<dc:title>Lookup fixture</dc:title><dc:language>en</dc:language></metadata>
<manifest><item id="text" href="text.xhtml" media-type="application/xhtml+xml"/></manifest>
<spine><itemref idref="text"/></spine></package>''')
    epub.writestr("text.xhtml", '''<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Lookup</title></head><body>
<p lang="zh">我们今天学习中文。他是好人。</p>
<p lang="th">ฉันดื่มน้ำเย็น</p>
<p lang="km">ភាសាខ្មែរ</p>
<p lang="ja"><ruby>漢<rt>かん</rt></ruby><ruby>字<rt>じ</rt></ruby>を書く。</p>
<p>They chose to give up on the plan, in spite of everything.</p>
</body></html>''')
