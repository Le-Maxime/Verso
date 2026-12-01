#!/usr/bin/env python3
"""Reading statistics: the Finished sheet's reading-time line and Book
Details' Reading stats block (portrait, PW6 and a 6" screen), then Home's
Reading stats card and the Reading Stats Overview (Week and Year, portrait
and landscape) over a seeded year and a half of sessions.

A first run opens the book so the library knows its id; its saved state then
gets recorded statistics. The Finished sheet comes first, so Book Details
shows the book finished.

    cargo build && python3 scripts/capture-reading-stats.py
"""
import datetime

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


def seed_history(state, book_id):
    """Sessions most days for the last 500 days, a goal of 30 min, and the
    summary Home reads."""
    today = datetime.date.today()
    years, ids = {}, {}
    week = today_secs = week_secs = 0
    for back in range(500, -1, -1):
        day = today - datetime.timedelta(days=back)
        if back % 7 == 4 or (back * 7) % 11 == 3:
            continue
        mins = 12 + (back * 37) % 61
        start = int(datetime.datetime(day.year, day.month, day.day, 21, 0, tzinfo=datetime.timezone.utc).timestamp())
        ids[day.year] = ids.get(day.year, 0) + 1
        years.setdefault(day.year, []).append(
            {'id': ids[day.year], 'book_id': book_id, 'date': day.isoformat(), 'start': start,
             'end': start + mins * 60, 'tz_offset_mins': 0, 'secs': mins * 60, 'pages': mins * 2 // 3,
             'chars': mins * 1300, 'timed_secs': mins * 60})
        if day >= today - datetime.timedelta(days=today.weekday()):
            week_secs += mins * 60
        if back == 0:
            today_secs = mins * 60
    for year, sessions in years.items():
        sim.write_json(state / 'stats' / f'{year}.json', {'version': 1, 'sessions': sessions})
    finished = (today - datetime.timedelta(days=40)).isoformat()
    sim.write_json(state / 'stats' / 'books.json', {'version': 1, 'seeded': True, 'books': {
        book_id: {'title': 'The Quiet Harbour', 'authors': 'A. Verso', 'finished': True, 'finished_dates': [finished]}}})
    monday = today - datetime.timedelta(days=today.weekday())
    sim.write_json(state / 'stats' / 'summary.json', {'version': 1, 'date': today.isoformat(), 'today_secs': today_secs,
                                                     'week_start': monday.isoformat(), 'week_secs': week_secs})
    settings = sim.read_json(state / 'settings.json')
    sim.write_json(state / 'settings.json', {**settings, 'daily_reading_goal_mins': 30})


def span_center(s, index):
    """The Overview's Week / Month / Year / All-time selector."""
    compact = s.w < s.mm(100) or s.h < s.mm(100)
    tabs_y = s.mm(13) + s.mm(2.0 if compact else 2.6)
    y = tabs_y + s.mm(7.8 if compact else 8.5) + s.mm(1.8 if compact else 2.6)
    width = s.w - 2 * s.mm(5)
    if s.w > s.h:
        width = width * (53 if compact else 47) // 100
    return s.mm(5) + width * (2 * index + 1) // 8, y + s.mm(7.2 if compact else 7.8) // 2


def overview(books):
    """Home and the Overview, seeded with a history."""
    for device, orientation, s in sim.device_screens():
        name = f'{device}-{orientation}'
        state = sim.state(OUT / 'state' / f'overview-{name}', books)
        sim.run(OUT / f'overview-{name}-opened.png', s.open_book(), state, books, size=(s.size, s.dpi))
        seed_history(state, sim.read_json(state / 'library.json')['books'][0]['id'])
        stats = sim.tap(sim.stats_card_center(s.size, s.dpi))
        sim.run(OUT / f'home-{name}.png', [], state, books, size=(s.size, s.dpi))
        sim.run(OUT / f'overview-week-{name}.png', stats, state, books, size=(s.size, s.dpi))
        sim.run(OUT / f'overview-year-{name}.png', [*stats, *sim.tap(span_center(s, 2))], state, books,
                size=(s.size, s.dpi))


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
    overview(books)
    print(OUT)


if __name__ == '__main__':
    main()
