#!/usr/bin/env python3
"""Reading statistics, Phase 4: the Finished sheet's reading-time line and
Book Details' Reading stats block, in portrait on the PW6 and a 6" screen.

A first run opens the book so the library knows its id; its saved state then
gets recorded statistics. The Finished sheet comes first, so Book Details
shows the book finished.

    cargo build && python3 scripts/capture-reading-stats.py
"""
import sim

OUT = sim.out_dir('reading-stats')
# More than the book's pages on any screen, then one past the end.
TO_THE_END = ['--key', 'next'] * 40
# 6 h 12 min over 8 days, 242 words/min.
STATS = {'read_secs': 6 * 3600 + 12 * 60, 'read_pages': 248, 'read_chars': 72_600, 'timed_secs': 3600,
         'sessions': 11, 'first_read': 1_795_000_000, 'days_read': 8, 'last_read_day': '2026-11-29'}


def seeded(name, books, device):
    """A data folder whose one book has recorded statistics."""
    s = sim.Screen(*sim.DEVICES[device])
    state = sim.run(OUT / f'{name}-opened.png', s.open_book(), sim.state(OUT / 'state' / name, books), books,
                    device=device)
    book_id = sim.read_json(state / 'library.json')['books'][0]['id']
    path = state / 'books' / f'{book_id}.json'
    saved = sim.read_json(path) if path.exists() else {}
    sim.write_json(path, {**saved, 'stats': STATS})
    return state


def main():
    books = OUT / 'books'
    sim.epub(books / 'harbour.epub', 'The Quiet Harbour', 'A. Verso', chars=6000)
    for device in ('pw6', 'basic-167'):
        s = sim.Screen(*sim.DEVICES[device])
        state = seeded(device, books, device)
        sim.run(OUT / f'finished-{device}.png', [*s.open_book(), *TO_THE_END], state, books, device=device)
        library = sim.tap(sim.library_card_center(s.size, s.dpi))
        cell = sim.grid_cell_center(s.size, s.dpi, 0, 0)
        # Open, Details, Mark unfinished, Select, Move, Delete.
        details = sim.menu_point(s.size, s.dpi, cell, 6, 1)
        sim.run(OUT / f'details-{device}.png', [*library, *sim.hold(cell), *sim.tap(details)], state, books,
                device=device)
    print(OUT)


if __name__ == '__main__':
    main()
