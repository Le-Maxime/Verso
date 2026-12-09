#!/usr/bin/env python3
"""List view captures: a folder with subfolders and books in List, portrait
and landscape (two columns of rows), and a root holding only folders
(one-line rows), Select ticks, a pressed row and the sort menu with its View row.
Then progress bars: books of clearly different lengths, unread, being read and
finished, in Tiles and List, Solid and Dotted, same width and by length, on a
Paperwhite and a 167 dpi Kindle, with Settings → Library and its Progress bars page.

Builds original text-only EPUBs; no third-party content. Run `cargo build`
first. Output and disposable state stay under screenshots/list-view.
"""
import json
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


# Title, length in characters, and reading state: None unread, a percent,
# or 'done'. Titles sort in this order.
LENGTHS = [
    ('A Pocket of Rain', 30_000, 'done'),
    ('Brief Lanterns', 80_000, 2),
    ('Harbour Lights', 250_000, None),
    ('Long Thaw', 450_000, 40),
    ('Northern Road', 1_200_000, 75),
    ('Quiet Orchard', 700_000, None),
    ('The Salt Year', 150_000, 'done'),
]


def progress_state(device):
    """A scanned library of LENGTHS with their reading states."""
    root = OUT / 'Lengths'
    if not root.exists():
        for title, chars, _ in LENGTHS:
            sim.epub(root / f'{title}.epub', title, 'Verso', chars=chars)
    base = sim.state(OUT / 'state' / f'progress-{device}', root)
    sim.run(OUT / f'scan-{device}.png', [], base, device=device)
    books = {b['metadata']['title']: b for b in json.loads((base / 'library.json').read_text())['books']}
    (base / 'books').mkdir(exist_ok=True)
    for title, chars, read in LENGTHS:
        book = books[title]
        assert book['metadata'].get('length', 0) > chars * 0.9, (title, book['metadata'].get('length'))
        if read is not None:
            done = read == 'done'
            sim.write_json(base / 'books' / f"{book['id']}.json",
                           {'position': 'p', 'progress': 10000 if done else read * 100, 'finished': done,
                            'last_opened': 1})
    (OUT / f'scan-{device}.png').unlink()
    return base


def progress_capture(base, device, view, style, by_length, press=None):
    name = f'progress-{view}-{style}{"-by-length" if by_length else ""}{"-pressed" if press else ""}-{device}'
    case = OUT / 'state' / name
    shutil.rmtree(case, ignore_errors=True)
    shutil.copytree(base, case)
    settings = sim.read_json(case / 'settings.json')
    settings.update(library_view=view, library_progress_style=style, library_progress_by_length=by_length)
    sim.write_json(case / 'settings.json', sim.with_language(settings))
    w, h, dpi = sim.DEVICES[device]
    press = ['--press', f'{press[0]},{press[1]}'] if press else []
    sim.run(OUT / f'{name}.png', [*sim.tap(library_card_center((w, h), dpi)), *press], case, device=device)


def progress_captures():
    for device in ('pw6', 'basic-167'):
        base = progress_state(device)
        for view in ('tiles', 'list'):
            for style in ('solid', 'dotted'):
                for by_length in (False, True):
                    progress_capture(base, device, view, style, by_length)
        # A pressed row (Long Thaw, the fourth): paper dots, Solid's read part alone.
        w, h, dpi = sim.DEVICES[device]
        row = (w // 2, sim.mm(13.0, dpi) + sim.mm(16.1, dpi) + sim.mm(11.0, dpi) * 3 + sim.mm(11.0, dpi) // 2)
        for style in ('solid', 'dotted'):
            progress_capture(base, device, 'list', style, True, row)
        for page in ('library', 'progress-bars'):
            sim.run(OUT / f'settings-{page}-{device}.png', [], base, device=device, screen=f'settings/{page}')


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
    progress_captures()
    print('captured', sorted(p.name for p in OUT.glob('*.png')))
