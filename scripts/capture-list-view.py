#!/usr/bin/env python3
"""List view captures: a folder with subfolders and books in List, portrait
and landscape (two columns of rows), and a root holding only folders
(one-line rows), Select ticks, a pressed row and the sort menu with its View row.

Builds original text-only EPUBs; no third-party content. Run `cargo build`
first. Output and disposable state stay under screenshots/list-view.
"""
import shutil

import sim
from sim import library_card_center, library_sort_center, menu_point

OUT = sim.out_dir('list-view')
SIZE = (1272, 1696)
DPI = 300

BOOKS = [
    ('The Glass Orchard', 'Mara Ellison', 'Orchard Cycle', 1),
    ('Seeds of Winter', 'Mara Ellison', 'Orchard Cycle', 2),
    ('The Last Harvest', 'Mara Ellison', 'Orchard Cycle', 3),
    ('A Map of Quiet Rivers', 'Tobias Wren', None, None),
    ('Lanterns over the Salt Flats', 'Ines Calloway', None, None),
    ('The Cartographer’s Daughter and the Very Long Road Home', 'Ines Calloway', None, None),
    ('North of Nowhere', 'Ada Pell', 'Compass', 1),
    ('South of Somewhere', 'Ada Pell', 'Compass', 2),
    ('Paper Boats', 'Jun Okafor', None, None),
    ('The Weight of Feathers', 'Lena Marsh', None, None),
    ('Small Hours', 'Oskar Lind', None, None),
    ('Tidewater', 'Priya Raman', None, None),
    ('Under the Linden Tree', 'Hana Novak', None, None),
    ('Velvet and Iron', 'Ruth Abara', 'The Foundry', 1),
]


def library(root):
    shelf = root / 'Novels'
    for title, author, series, index in BOOKS:
        sim.epub(shelf / f'{title}.epub', title, author, series, index)
    sim.epub(shelf / 'Short stories/Morning Glass.epub', 'Morning Glass', 'Tobias Wren')
    sim.epub(shelf / 'Short stories/Evening Salt.epub', 'Evening Salt', 'Ines Calloway')
    sim.epub(shelf / 'Novellas/The Thin Bridge.epub', 'The Thin Bridge', 'Ada Pell')
    for name, title in [('Essays', 'On Walking'), ('Poetry', 'Low Tide'), ('Travel', 'Six Harbours'),
                        ('History', 'The Salt Roads'), ('Science', 'Small Worlds')]:
        sim.epub(root / name / f'{title}.epub', title, 'Verso')


def capture(name, orientation, folder, steps=(), size=SIZE, dpi=DPI):
    root = OUT / 'Library'
    case = sim.state(OUT / 'state' / name, root, {'orientation': orientation, 'library_view': 'list'},
                     {'library-navigation.json': {'folder': str(folder)}})
    eff = (size[1], size[0]) if orientation == 'landscape' else size
    sim.run(OUT / f'{name}.png', [*sim.tap(library_card_center(eff, dpi)), *steps], case, size=(size, dpi),
            quiet=False)


if __name__ == '__main__':
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    library(OUT / 'Library')
    novels = OUT / 'Library/Novels'
    capture('portrait-folder', 'portrait', novels)
    capture('landscape-folder', 'landscape', novels)
    capture('portrait-root', 'portrait', OUT / 'Library')
    # Select from the first row's (Novellas') menu, and a pressed row.
    row = (SIZE[0] // 2, sim.mm(13.0, DPI) + sim.mm(16.1, DPI) + sim.mm(11.0, DPI) // 2)
    select = menu_point(SIZE, DPI, row, 9, 4)
    capture('portrait-selected', 'portrait', novels, [*sim.hold(row), *sim.tap(select)])
    capture('portrait-pressed', 'portrait', novels, ['--press', f'{row[0]},{row[1] + sim.mm(22.0, DPI)}'])
    # The sort menu, with View at the bottom.
    capture('portrait-sort-menu', 'portrait', OUT / 'Library', sim.tap(library_sort_center(SIZE, DPI)))
    capture('small-sort-menu', 'portrait', OUT / 'Library', sim.tap(library_sort_center((600, 800), 167)),
            size=(600, 800), dpi=167)
    print('captured', sorted(p.name for p in OUT.glob('*.png')))
