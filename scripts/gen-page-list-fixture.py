#!/usr/bin/env python3
"""Original, redistributable EPUB 3 with an unnumbered title page, roman-numbered
front matter and a publisher page-list across three chapters."""
from pathlib import Path
from zipfile import ZipFile, ZIP_STORED

out = Path(__file__).resolve().parents[1] / "crates/verso/tests/fixtures/page-list.epub"
HEAD = (
    '<?xml version="1.0" encoding="utf-8"?>'
    '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">'
    '<head><title>{title}</title></head><body>'
)
FILLER = (
    "Light moved slowly across the reading desk while the kettle hummed in the next room. "
    "Notes in the margin marked where a chapter turned, and every printed leaf kept its place "
    "regardless of how wide the lines were set."
)


def page_block(marker_id: str, label: str, extra: int = 3) -> str:
    paras = [f'<p><span id="{marker_id}" epub:type="pagebreak" title="{label}"></span>{FILLER}</p>']
    paras.extend(f"<p>{FILLER}</p>" for _ in range(extra))
    return "\n".join(paras)


chapters = [
    ("ch1.xhtml", "Chapter 1: Morning", ["1", "2", "3", "4"]),
    ("ch2.xhtml", "Chapter 2: Afternoon", ["5", "6", "7", "8"]),
    ("ch3.xhtml", "Chapter 3: Evening", ["9", "10", "11", "12"]),
]

page_list_items = [
    '<li><a href="preface.xhtml#p-iv">iv</a></li>',
    '<li><a href="preface.xhtml#p-v">v</a></li>',
]
for href, _, labels in chapters:
    for label in labels:
        page_list_items.append(f'<li><a href="{href}#p-{label}">{label}</a></li>')

with ZipFile(out, "w", ZIP_STORED) as epub:
    epub.writestr("mimetype", "application/epub+zip")
    epub.writestr(
        "META-INF/container.xml",
        """<?xml version="1.0"?>
<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0">
<rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>""",
    )
    epub.writestr(
        "book.opf",
        """<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="id">verso-page-list</dc:identifier>
<dc:title>Page List Fixture</dc:title>
<dc:creator>Verso Test</dc:creator>
<dc:language>en</dc:language>
</metadata>
<manifest>
<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
<item id="title" href="title.xhtml" media-type="application/xhtml+xml"/>
<item id="preface" href="preface.xhtml" media-type="application/xhtml+xml"/>
<item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
<item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
<item id="ch3" href="ch3.xhtml" media-type="application/xhtml+xml"/>
</manifest>
<spine>
<itemref idref="title"/>
<itemref idref="preface"/>
<itemref idref="ch1"/>
<itemref idref="ch2"/>
<itemref idref="ch3"/>
</spine>
</package>""",
    )
    epub.writestr(
        "nav.xhtml",
        HEAD.format(title="Navigation")
        + """
<nav epub:type="toc">
<ol>
<li><a href="title.xhtml">Title Page</a></li>
<li><a href="preface.xhtml">Preface</a></li>
<li><a href="ch1.xhtml">Chapter 1: Morning</a></li>
<li><a href="ch2.xhtml">Chapter 2: Afternoon</a></li>
<li><a href="ch3.xhtml">Chapter 3: Evening</a></li>
</ol>
</nav>
<nav epub:type="page-list">
<ol>
"""
        + "\n".join(page_list_items)
        + """
</ol>
</nav>
</body></html>""",
    )
    epub.writestr(
        "title.xhtml",
        HEAD.format(title="Title Page")
        + "<h1>Page List Fixture</h1><p>An unnumbered title page before the first page marker.</p></body></html>",
    )
    epub.writestr(
        "preface.xhtml",
        HEAD.format(title="Preface")
        + "<h1>Preface</h1>"
        + page_block("p-iv", "iv", extra=2)
        + page_block("p-v", "v", extra=2)
        + "</body></html>",
    )
    for href, title, labels in chapters:
        body = f"<h1>{title}</h1>" + "".join(page_block(f"p-{l}", l) for l in labels)
        epub.writestr(href, HEAD.format(title=title) + body + "</body></html>")
