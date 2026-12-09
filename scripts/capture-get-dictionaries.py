#!/usr/bin/env python3
"""Simulator screenshots of Get dictionaries (portrait, Paperwhite): the page
for a library of German and French books, with one pack installed and one
with an update; a search by native name; the sheet of a large pack (English
Wiktionary, for a library of English books); and a row installing, its
download stopped at 40%. Lookup cards: Arabic, Japanese and a German
compound split into its parts.

A local server offers the packs of dist/dictionaries/packs.toml in a catalog
signed with a throwaway key (VERSO_DICTIONARY_URL, trusted through
VERSO_DICTIONARY_KEY). Each scene first opens the library once so the books
are indexed. Run cargo build first; needs minisign. Outputs live in
gitignored screenshots/get-dictionaries/.
"""
import shutil

import sim

OUT = sim.out_dir('get-dictionaries', clean=True)
DEVICE = 'pw6'
W, H, DPI = sim.DEVICES[DEVICE]
LARGE = {'en-wiktionary': 182_400_000, 'en-wiktionary-compact': 61_300_000, 'de-wiktionary': 74_800_000}


def mm(v):
    return sim.mm(v, DPI)


def row(k):
    """List row `k` (headings count): below the top bar and the search field."""
    return sim.tap((W // 2, mm(13) + mm(2) + mm(9) + mm(2) + k * mm(15) + mm(15) // 2))


FIELD = sim.tap((W // 2, mm(13) + mm(2) + mm(9) // 2))
# The sheet's right button: Install, Update or Remove.
SHEET_RIGHT = sim.tap((W - mm(5) - (W - 2 * mm(5) - mm(3)) // 4, H - mm(10)))


def scene(name, steps=(), books=(('de', 2), ('fr', 1)), installed=()):
    """Get dictionaries over a library of `books` ((language, count) pairs);
    `installed` lists (id, current) packs, current False for an older version."""
    folder = OUT / 'state' / name
    shutil.rmtree(folder, ignore_errors=True)
    catalog, key = sim.dictionary_catalog(folder / 'server', LARGE)
    library = folder / 'books'
    for language, count in books:
        for n in range(count):
            sim.epub(library / f'{language}-{n}.epub', f'A {language} book {n + 1}', language=language)
    data = sim.state(folder / 'data', library)
    downloads = data.parent / 'dictionaries'
    downloads.mkdir()
    packs = {p['id']: p for p in catalog['packs']}
    records = []
    for pack_id, current in installed:
        pack = dict(packs[pack_id], **({} if current else {'version': 'older'}))
        records.append(pack)
        (downloads / pack_id).mkdir(parents=True)
        sim.write_json(downloads / pack_id / 'pack.json', {'id': pack_id, 'version': pack['version']})
    sim.write_json(downloads / 'installed.json', {'format': 1, 'packs': records})
    stall = 'de-en-wiktionary' if name == 'portrait-installing' else None
    env = {'VERSO_DICTIONARY_URL': sim.serve_dictionaries(folder / 'server', catalog, stall),
           'VERSO_DICTIONARY_KEY': str(key)}
    sim.run(OUT / f'{name}-library.png', ['--settle'], data, library, device=DEVICE, screen='library', env=env)
    sim.run(OUT / f'{name}.png', steps, data, library, device=DEVICE, screen='get-dictionaries', env=env)


def lookup_scene(name, language, title, body, dict_name, words, press):
    """Opens a one-book library, long-presses a word, and captures the lookup card."""
    folder = OUT / 'state' / name
    shutil.rmtree(folder, ignore_errors=True)
    library = folder / 'books'
    sim.epub(library / f'{name}.epub', title, language=language, body=body)
    files = {
        'dictionaries.json': {'sets': [
            {'id': 'default', 'name': 'Default', 'languages': [],
             'dictionaries': [{'id': f'{dict_name}/test.ifo', 'disabled': False}]}]},
        'dictionary-folders.json': {'version': 1, 'folders': []},
    }
    data = sim.state(folder / 'data', library, {'footer': False}, files)
    sim.dictionary(data, dict_name, words)
    s = sim.Screen(*sim.DEVICES[DEVICE])
    steps = [*s.open_book(), *s.long_press(*press), '--settle']
    sim.run(OUT / f'{name}.png', steps, data, library, device=DEVICE, screen='home')


def mixed_library_scene():
    """Library in List view with titles across Latin, Arabic, CJK, Hebrew, Indic and Scripts pack."""
    folder = OUT / 'state' / 'mixed-library'
    shutil.rmtree(folder, ignore_errors=True)
    library = folder / 'books'
    titles = [
        ('en', 'A Map of Quiet Rivers', 'Tobias Wren'),
        ('ar', 'كتاب القراءة واللغة', 'كاتب عربي'),
        ('ja', '日本語の読書と文学', '夏目漱石'),
        ('ko', '한국어 문학과 독서', '윤동주'),
        ('zh', '中文小说与阅读', '鲁迅'),
        ('he', 'ספר קריאה ושפה', 'סופר עברי'),
        ('hi', 'हिन्दी साहित्य और भाषा', 'लेखक'),
        ('th', 'หนังสือภาษาไทย', 'นักเขียน'),
        ('hy', 'Հայերեն գրականություն', 'Հեղինակ'),
        ('ka', 'ქართული ლიტერატურა', 'ავტორი'),
    ]
    for i, (lang, title, author) in enumerate(titles):
        sim.epub(library / f'{i:02d}-{lang}.epub', title, author, language=lang)
    data = sim.state(folder / 'data', library, {'library_view': 'list'})
    steps = [*sim.tap(sim.library_card_center((W, H), DPI)), '--settle']
    sim.run(OUT / 'portrait-library-mixed-scripts.png', steps, data, library, device=DEVICE, screen='home')


def main():
    mine = [('fr-en-wiktionary', True), ('en-wordnet', False)]
    scene('portrait-page', installed=mine)
    scene('portrait-search', [*FIELD, '--text', 'deutsch', '--edit', 'submit'], installed=mine)
    scene('portrait-large-sheet', row(1), books=(('en', 3),))
    scene('portrait-installing', [*row(2), *SHEET_RIGHT, '--settle', '--settle'], installed=mine)
    lookup_scene(
        'portrait-lookup-arabic',
        'ar',
        'كتاب القراءة',
        '<p>كتاب القراءة واللغة العربية في المكتبة.</p>',
        'Arabic-English',
        [('كتاب', '<ar><k>كتاب</k><def><i>noun</i> — كِتَاب (kitāb)\n1. book; written work, volume.\n2. letter, document.\n<ex>قرأتُ كتاباً جميلاً في المساء.</ex></def></ar>')],
        (mm(11), mm(6)),
    )
    lookup_scene(
        'portrait-lookup-japanese',
        'ja',
        '日本語の読書',
        '<p>辞書 読書 日本語 文学</p>',
        'Japanese-English',
        [('辞書', '<ar><k>辞書</k><def><i>noun</i> — じしょ (jisho)\n1. dictionary; lexicon.\n2. reference book listing words and their meanings.\n<ex>日本語の辞書で言葉の意味を調べる。</ex></def></ar>')],
        (mm(11), mm(6)),
    )
    lookup_scene(
        'portrait-lookup-german-compound',
        'de',
        'Ein deutsches Buch',
        '<p>Lebensversicherung ist teuer.</p>',
        'German-English',
        [('Leben', '<ar><k>Leben</k><def><i>noun, neuter</i>\n1. life.\n2. living, existence.</def></ar>'),
         ('Versicherung', '<ar><k>Versicherung</k><def><i>noun, feminine</i> (plural Versicherungen)\n'
          '1. insurance.\n2. assurance, affirmation.</def></ar>')],
        (mm(11), mm(6)),
    )
    mixed_library_scene()
    for extra in OUT.glob('*-library.png'):
        extra.unlink()
    print(OUT)


if __name__ == '__main__':
    main()
