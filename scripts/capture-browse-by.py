#!/usr/bin/env python3
"""Browse by captures, portrait: the Authors top level in Tiles and List, one
author with a series sub-folder, Search opened inside that author, the Genres
and Status top levels and the Browse by menu.

Builds original text-only EPUBs with messy genre tags; no third-party
content. Run `cargo build` first. Output and disposable state stay under
screenshots/browse-by.
"""
import shutil

import sim
from sim import library_card_center

OUT = sim.out_dir('browse-by')
SIZE = (1272, 1696)
DPI = 300

# Title, author, series, number, subjects.
BOOKS = [
    ('The Glass Orchard', 'Mara Ellison', 'Orchard Cycle', 1, ['Fiction / Fantasy / Epic']),
    ('Seeds of Winter', 'Mara Ellison', 'Orchard Cycle', 2, ['Fantasy', 'Retail']),
    ('The Last Harvest', 'Mara Ellison', 'Orchard Cycle', 3, ['fantasy']),
    ('Letters to the Lighthouse', 'Mara Ellison', None, None, ['Fiction - Literary']),
    ('A Map of Quiet Rivers', 'Tobias Wren', None, None, ['Travel', 'FIC019000']),
    ('Lanterns over the Salt Flats', 'Calloway, Ines', None, None, ['Science fiction']),
    ('The Cartographer’s Daughter', 'Ines Calloway', None, None, ['Sci-Fi', 'Epub3']),
    ('North of Nowhere', 'Ada Pell', 'Compass', 1, ['Thrillers']),
    ('South of Somewhere', 'Ada Pell', 'Compass', 2, ['Thriller', 'England--Fiction']),
    ('Paper Boats', 'Jun Okafor', None, None, ['Poetry']),
    ('Low Tide', 'Jun Okafor', None, None, ['poetry']),
    ('The Weight of Feathers', 'Lena Marsh', None, None, ['Horror tales']),
    ('Small Hours', 'Oskar Lind', None, None, ['Horror']),
    ('Tidewater', 'Priya Raman', None, None, ['Literary fiction']),
    ('Velvet and Iron', 'Ruth Abara', 'The Foundry', 1, ['Fiction / Science Fiction / Steampunk']),
    ('Untitled Notes', '', None, None, []),
]


def library(root):
    for title, author, series, index, subjects in BOOKS:
        sim.epub(root / f'{title}.epub', title, author, series, index, subjects)


def capture(name, navigation, steps=(), view='tiles'):
    root = OUT / 'Library'
    case = sim.state(OUT / 'state' / name, root, {'library_view': view},
                     {'library-navigation.json': navigation})
    sim.run(OUT / f'{name}.png', [*sim.tap(library_card_center(SIZE, DPI)), *steps], case, size=(SIZE, DPI),
            quiet=False)


def browse_center(size, dpi):
    """Browse by in the header of a one-page view of groups, where Sort
    takes New folder's place."""
    w, _ = size
    margin, target, icon = sim.mm(5.0, dpi), sim.mm(9.0, dpi), sim.mm(5.0, dpi)
    sort_x = w - margin - icon // 2 - target // 2
    return sort_x - sim.mm(1.5, dpi) - sim.mm(10.0, dpi), sim.mm(13.0, dpi) + sim.mm(2.2, dpi) + sim.mm(5.7, dpi)


if __name__ == '__main__':
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    library(OUT / 'Library')
    capture('authors', {'browse': 'authors'})
    capture('authors-list', {'browse': 'authors'}, view='list')
    capture('author-series', {'browse': 'authors', 'group': 'mara ellison'})
    capture('author-search', {'browse': 'authors', 'group': 'mara ellison'},
            sim.tap(sim.search_button_center(SIZE, DPI)))
    capture('genres', {'browse': 'genres'})
    capture('status', {'browse': 'status'})
    capture('browse-menu', {'browse': 'authors'}, sim.tap(browse_center(SIZE, DPI)))
    print('captured', sorted(p.name for p in OUT.glob('*.png')))
