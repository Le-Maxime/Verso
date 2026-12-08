#!/usr/bin/env python3
"""Original, redistributable EPUB exercising RTL layout, bidi, shaping, selection, and search."""
from pathlib import Path
from zipfile import ZipFile, ZIP_STORED

out = Path(__file__).resolve().parents[1] / "crates/verso/tests/fixtures/rtl.epub"

ch1_body = """\
<p>مرحبا بكم في عالم الكتب العربية الجميلة والقراءة الممتعة.</p>
<p>اختبار الأقواس (سلام) في النص العربي.</p>
<p>بداية Hello نهاية</p>
<p>كلمة مُشَكَّلَة: كَتَبَ الطالبُ الدرسَ.</p>
<p lang="he">מִלָּה מְנֻקֶּדֶת: שָׁלוֹם עוֹלָם.</p>
<p lang="fa">من می\u200cخواهم کتاب بخوانم.</p>
<p class="right">بدايةيمين كلمة أولى ثانية ثالثة مستحيلانتجتمعفيسطرواحدأبدا تكملة السطر الثاني.</p>
<p class="just">بدايةضبط كلمة أولى ثانية ثالثة مستحيلانتجتمعفيسطرواحدأبدا تكملة السطر الثاني.</p>
<p class="left">توقيعيسار المؤلف</p>
<p dir="ltr" class="right">EpigraphStart alpha beta 123456789012345678901234567890 words follow on the next line.</p>
"""

ch1 = f"""<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" dir="rtl" lang="ar">
<head>
<title>الفصل الأول</title>
<style>
.right {{ text-align: right; text-indent: 0; }}
.just {{ text-align: justify; text-indent: 0; }}
.left {{ text-align: left; text-indent: 0; }}
</style>
</head>
<body>
{ch1_body}</body>
</html>
"""

# Over 30 KB uncompressed so crengine creates a .cr3 cache file.
filler = "\n".join(
    f"<p>فقرة رقم {i}: في هذه الصفحة نقرأ نصا عربيا متصلا لاختبار تقسيم الصفحات والذاكرة المخبئية.</p>"
    for i in range(1, 220)
)
ch2 = f"""<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" dir="rtl" lang="ar">
<head><title>الفصل الثاني</title></head>
<body>
<h1>الفصل الثاني</h1>
{filler}
</body>
</html>
"""

with ZipFile(out, "w", ZIP_STORED) as epub:
    epub.writestr("mimetype", "application/epub+zip")
    epub.writestr(
        "META-INF/container.xml",
        """<?xml version="1.0"?>
<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0">
<rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>""",
    )
    epub.writestr(
        "book.opf",
        """<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="id">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="id">verso-rtl</dc:identifier>
<dc:title>كتاب اختبار الاتجاه</dc:title>
<dc:language>ar</dc:language>
</metadata>
<manifest>
<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
<item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
<item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
</manifest>
<spine toc="ncx" page-progression-direction="rtl">
<itemref idref="ch1"/>
<itemref idref="ch2"/>
</spine>
</package>""",
    )
    epub.writestr(
        "toc.ncx",
        """<?xml version="1.0"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
<head><meta name="dtb:uid" content="verso-rtl"/></head>
<docTitle><text>كتاب اختبار الاتجاه</text></docTitle>
<navMap>
<navPoint id="ch1" playOrder="1"><navLabel><text>الفصل الأول</text></navLabel><content src="ch1.xhtml"/></navPoint>
<navPoint id="ch2" playOrder="2"><navLabel><text>الفصل الثاني</text></navLabel><content src="ch2.xhtml"/></navPoint>
</navMap>
</ncx>""",
    )
    epub.writestr("ch1.xhtml", ch1)
    epub.writestr("ch2.xhtml", ch2)
