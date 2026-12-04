#!/usr/bin/env python3
"""Original, redistributable FB2 and TXT fixtures: tale.fb2 (windows-1251,
two authors, a sequence, nested sections, a notes body and a base64 PNG cover),
the same zipped as tale.fbz, a UTF-8 English prose.txt and a windows-1251
Russian russian.txt. The unzipped files are over 30 KB, the smallest crengine
caches."""
import base64
import struct
import zlib
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED

out = Path(__file__).resolve().parents[1] / "crates/verso/tests/fixtures"


def png(width, height, rgb):
    """A plain-colour PNG, without Pillow."""
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)
    row = b"\0" + bytes(rgb) * width
    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(row * height, 9))
            + chunk(b"IEND", b""))


def paragraphs(stem, count):
    return "\n".join(
        f"<p>{stem} Абзац {n}: рассказчик неторопливо описывает достопримечательности "
        f"старого города, его мосты, площади и набережные.</p>"
        for n in range(1, count + 1)
    )


cover = base64.encodebytes(png(60, 90, (40, 90, 160))).decode("ascii")
fb2 = f"""<?xml version="1.0" encoding="windows-1251"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
<description>
<title-info>
<genre>sf_fantasy</genre>
<author><first-name>Анна</first-name><middle-name>Петровна</middle-name><last-name>Морозова</last-name></author>
<author><nickname>Странник</nickname></author>
<book-title>Сказка о мостах</book-title>
<annotation><p>Короткая повесть для проверки читалки.</p></annotation>
<coverpage><image l:href="#cover.png"/></coverpage>
<lang>ru</lang>
<sequence name="Городские сказки" number="2"/>
</title-info>
<document-info><id>verso-fb2-fixture</id></document-info>
</description>
<body>
<title><p>Сказка о мостах</p></title>
<section>
<title><p>Глава первая</p></title>
<p>Первая глава начинается со сноски<a l:href="#n1" type="note">[1]</a> о старом мосте.</p>
{paragraphs("Первая глава.", 120)}
</section>
<section>
<title><p>Глава вторая</p></title>
<section>
<title><p>Часть первая</p></title>
{paragraphs("Вторая глава.", 60)}
</section>
<section>
<title><p>Часть вторая</p></title>
{paragraphs("Вторая часть.", 60)}
<p>Последний абзац книги.</p>
</section>
</section>
</body>
<body name="notes">
<title><p>Примечания</p></title>
<section id="n1"><title><p>1</p></title><p>Первое примечание: мост построили из дуба.</p></section>
</body>
<binary id="cover.png" content-type="image/png">{cover}</binary>
</FictionBook>
"""
(out / "tale.fb2").write_bytes(fb2.encode("windows-1251"))
with ZipFile(out / "tale.fbz", "w", ZIP_DEFLATED) as z:
    z.writestr("tale.fb2", fb2.encode("windows-1251"))

prose = "\n\n".join(
    f"Paragraph {n}. The keeper of the lighthouse wrote a long letter about the "
    f"extraordinary weather, the passing ships and the gulls on the rocks."
    for n in range(1, 241)
)
(out / "prose.txt").write_text("A Lighthouse Letter\n\n" + prose + "\n", encoding="utf-8")

russian = "\n\n".join(
    f"Абзац {n}. Смотритель маяка писал длинное письмо о необыкновенной погоде, "
    f"проходящих кораблях и достопримечательностях побережья."
    for n in range(1, 241)
)
(out / "russian.txt").write_bytes(("Письмо смотрителя\n\n" + russian + "\n").encode("windows-1251"))
