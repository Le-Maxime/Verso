#!/usr/bin/env python3
"""Writes a huge plain-text Cyrillic FB2 (default 76 MB, 2,700 titled sections)
for measuring open, layout, contents and page-map cost (GitHub #40).

    scripts/gen-huge-fb2.py /tmp/huge.fb2 [size_mb] [sections]

The text is random words from a small Russian vocabulary: deterministic, no
copyright, and it hyphenates and wraps like real prose. Don't commit the output.
"""
import random
import sys

WORDS = """и в не на что он она они это как но по из к от за до для при без над под о об
время человек жизнь день рука работа слово место лицо друг глаз вопрос дом сторона страна
мир случай голова ребенок сила конец вид система часть город отношение женщина деньги земля
дело дверь история машина вода ночь книга дорога окно утро вечер солнце лес река небо ветер
говорил думал смотрел сказал пошел вернулся увидел услышал понял вспомнил остановился
большой старый новый первый последний долгий тихий светлый темный холодный теплый
медленно быстро снова иногда всегда никогда вдруг почти совсем только уже еще тогда потом""".split()


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else "/tmp/huge.fb2"
    size = int(float(sys.argv[2]) * 1024 * 1024) if len(sys.argv) > 2 else 76 * 1024 * 1024
    sections = int(sys.argv[3]) if len(sys.argv) > 3 else 2700
    rng = random.Random(40)
    per_section = size // sections

    def paragraph():
        n = rng.randint(30, 140)
        words = [rng.choice(WORDS) for _ in range(n)]
        words[0] = words[0].capitalize()
        return "<p>" + " ".join(words) + ".</p>\n"

    with open(out, "w", encoding="utf-8") as f:
        f.write('<?xml version="1.0" encoding="utf-8"?>\n'
                '<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0">\n'
                '<description><title-info><genre>prose</genre>'
                '<author><first-name>Тест</first-name><last-name>Книгин</last-name></author>'
                '<book-title>Огромная книга</book-title><lang>ru</lang></title-info></description>\n<body>\n')
        for s in range(1, sections + 1):
            f.write(f"<section><title><p>Глава {s}</p></title>\n")
            written = 0
            while written < per_section:
                p = paragraph()
                written += len(p.encode("utf-8"))
                f.write(p)
            f.write("</section>\n")
        f.write("</body>\n</FictionBook>\n")


main()
