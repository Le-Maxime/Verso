#!/usr/bin/env python3
"""Simulator screenshots of Get dictionaries (portrait, Paperwhite): the page
for a library of German and French books, with one pack installed and one
with an update; a search by native name; the sheet of a large pack (English
Wiktionary, for a library of English books); and a row installing, its
download stopped at 40%.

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


def main():
    mine = [('fr-en-wiktionary', True), ('en-wordnet', False)]
    scene('portrait-page', installed=mine)
    scene('portrait-search', [*FIELD, '--text', 'deutsch', '--edit', 'submit'], installed=mine)
    scene('portrait-large-sheet', row(1), books=(('en', 3),))
    scene('portrait-installing', [*row(2), *SHEET_RIGHT, '--settle', '--settle'], installed=mine)
    for extra in OUT.glob('*-library.png'):
        extra.unlink()
    print(OUT)


if __name__ == '__main__':
    main()
