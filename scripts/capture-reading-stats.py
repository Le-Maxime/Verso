#!/usr/bin/env python3
"""Reading statistics: the Finished sheet's reading-time line and Book
Details' Reading stats block (portrait, PW6 and a 6" screen), then Home's
Reading stats card and the Reading Stats tabs over a seeded year and a half
of sessions, in portrait and landscape: Overview (Week and Year), Calendar
(November 2026, six rows, with a day's sessions: its sheet in portrait, the
panel in landscape) and Books (the list and a Book Stats sheet).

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
    summary Home reads. Mornings of the last 60 days also read a book since
    deleted, and one book was finished before statistics."""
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
        if back < 60 and back % 3 != 1:
            ids[day.year] += 1
            morning = start - 12 * 3600
            years[day.year].append(
                {'id': ids[day.year], 'book_id': 'gone', 'date': day.isoformat(), 'start': morning,
                 'end': morning + 1500, 'tz_offset_mins': 0, 'secs': 1500, 'pages': 17, 'chars': 30000,
                 'timed_secs': 1500})
            mins += 25
        if day >= today - datetime.timedelta(days=today.weekday()):
            week_secs += mins * 60
        if back == 0:
            today_secs = mins * 60
    for year, sessions in years.items():
        sim.write_json(state / 'stats' / f'{year}.json', {'version': 1, 'sessions': sessions})
    finished = (today - datetime.timedelta(days=40)).isoformat()
    sim.write_json(state / 'stats' / 'books.json', {'version': 1, 'seeded': True, 'books': {
        book_id: {'title': 'The Quiet Harbour', 'authors': 'A. Verso', 'finished': True, 'finished_dates': [finished]},
        'gone': {'title': 'Letters from the Lighthouse', 'authors': 'M. Keeper', 'finished': False, 'finished_dates': []},
        'before': {'title': 'An Atlas of Small Islands', 'authors': 'R. Cartographer', 'finished': True,
                   'finished_dates': ['2025-03-02']}}})
    # Finished before statistics: still in the library, so it has a state.
    sim.write_json(state / 'books' / 'before.json', {'finished': True})
    monday = today - datetime.timedelta(days=today.weekday())
    sim.write_json(state / 'stats' / 'summary.json', {'version': 1, 'date': today.isoformat(), 'today_secs': today_secs,
                                                     'week_start': monday.isoformat(), 'week_secs': week_secs})
    settings = sim.read_json(state / 'settings.json')
    sim.write_json(state / 'settings.json', sim.with_language({**settings, 'daily_reading_goal_mins': 30}))


def span_center(s, index):
    """The Overview's Week / Month / Year / All-time selector."""
    compact = s.w < s.mm(100) or s.h < s.mm(100)
    tabs_y = s.mm(13) + s.mm(2.0 if compact else 2.6)
    y = tabs_y + s.mm(7.8 if compact else 8.5) + s.mm(1.8 if compact else 2.6)
    width = s.w - 2 * s.mm(5)
    if s.w > s.h:
        width = width * (53 if compact else 47) // 100
    return s.mm(5) + width * (2 * index + 1) // 8, y + s.mm(7.2 if compact else 7.8) // 2


def body(s):
    """Reading Stats' tabs and the area under them: (tabs y, tabs h, body y,
    body bottom), and whether the screen is a 6" one."""
    compact = s.w < s.mm(100) or s.h < s.mm(100)
    tabs_y = s.mm(13) + s.mm(2.0 if compact else 2.6)
    tabs_h = s.mm(7.8 if compact else 8.5)
    body_y = tabs_y + tabs_h + s.mm(1.8 if compact else 2.6)
    return tabs_y, tabs_h, body_y, s.h - s.mm(3.2), compact


def tab_center(s, index):
    """Overview, Calendar or Books."""
    tabs_y, tabs_h, _, _, _ = body(s)
    return s.mm(5) + (s.w - 2 * s.mm(5)) * (2 * index + 1) // 6, tabs_y + tabs_h // 2


def line_h(s, points):
    return round(round(points * s.dpi / 72) * 1.2)


def day_center(s, year, month, day):
    """A day of the Calendar showing that month."""
    _, _, y, bottom, compact = body(s)
    width = s.w - 2 * s.mm(5)
    landscape = s.w > s.h
    if landscape:
        width = width * 54 // 100
    y += s.mm(7.6 if compact else 8.8)
    if not landscape:
        y += line_h(s, 7.5) + s.mm(1.8)
    y += line_h(s, 6.5) + s.mm(1.0)
    area_h = bottom - y - max(line_h(s, 6.5), s.mm(2.5)) - s.mm(2.0)
    gap = max(s.mm(0.8), 1) if landscape else s.mm(1.2)
    lead = datetime.date(year, month, 1).weekday()
    last = (datetime.date(year + month // 12, month % 12 + 1, 1) - datetime.timedelta(days=1)).day
    rows = (lead + last + 6) // 7
    col_w = (width - 6 * gap) // 7
    row_h = min((area_h - (rows - 1) * gap) // rows, col_w * 6 // 5)
    i = lead + day - 1
    return s.mm(5) + (i % 7) * (col_w + gap) + col_w // 2, y + (i // 7) * (row_h + gap) + row_h // 2


def goal_points(s):
    """The Overview's Goal button, and the picker's + side once it opens."""
    _, _, y, _, compact = body(s)
    pick = (lambda small, large: s.mm(small if compact else large))
    gap, seg_h = pick(1.6, 2.4), pick(7.2, 7.8)
    kpi_cell = 2 * pick(1.5, 2.1) + line_h(s, 9.8 if compact else 11.0) + s.mm(0.45) + line_h(s, 6.5)
    y += seg_h + gap + pick(7.6, 8.8) + gap + 2 * kpi_cell + gap + line_h(s, 7.5) + s.mm(1.5)
    width = s.w - 2 * s.mm(5)
    if s.w > s.h:
        width = width * (53 if compact else 47) // 100
    right = s.mm(5) + width
    picker_h = s.mm(6.8) + s.mm(1.1) + seg_h
    button = (right - pick(20.0, 21.0) // 2, y + picker_h // 2)
    more = (right - s.mm(16) // 2, y + s.mm(6.8) + s.mm(1.1) + seg_h // 2)
    return button, more


def book_row_center(s, index):
    """A book on the Books tab's first page."""
    _, _, y, _, compact = body(s)
    short = s.h < s.mm(100)
    row_h = s.mm(12.2 if short else (13.6 if compact else 14.5))
    y += s.mm(7.2 if compact else 7.8) + s.mm(1.6)
    return s.w // 2, y + index * row_h + row_h // 2


def months_back(s, months):
    """‹ on the Calendar, `months` times."""
    _, _, y, _, compact = body(s)
    nav_h = s.mm(7.6 if compact else 8.8)
    return [*sim.tap((s.mm(5) + nav_h // 2, y + nav_h // 2))] * months


def overview(books):
    """Home and the Reading Stats tabs, seeded with a history."""
    for device, orientation, s in sim.device_screens():
        name = f'{device}-{orientation}'
        state = sim.state(OUT / 'state' / f'overview-{name}', books)
        sim.run(OUT / f'overview-{name}-opened.png', s.open_book(), state, books, size=(s.size, s.dpi))
        seed_history(state, sim.read_json(state / 'library.json')['books'][0]['id'])
        stats = sim.tap(sim.stats_card_center(s.size, s.dpi))
        sim.run(OUT / f'home-{name}.png', [], state, books, size=(s.size, s.dpi))
        sim.run(OUT / f'overview-week-{name}.png', stats, state, books, size=(s.size, s.dpi))
        # The goal picker, stepped from 30 min to 1 h 15 min.
        button, more = goal_points(s)
        sim.run(OUT / f'overview-goal-{name}.png', [*stats, *sim.tap(button), *sim.tap(more) * 3], state, books,
                size=(s.size, s.dpi))
        sim.run(OUT / f'overview-year-{name}.png', [*stats, *sim.tap(span_center(s, 2))], state, books,
                size=(s.size, s.dpi))
        # November 2026: six rows.
        today = datetime.date.today()
        back = (today.year - 2026) * 12 + today.month - 11
        calendar = [*stats, *sim.tap(tab_center(s, 1)), *months_back(s, back)]
        sim.run(OUT / f'calendar-{name}.png', calendar, state, books, size=(s.size, s.dpi))
        sim.run(OUT / f'calendar-day-{name}.png', [*calendar, *sim.tap(day_center(s, 2026, 11, 26))], state, books,
                size=(s.size, s.dpi))
        listed = [*stats, *sim.tap(tab_center(s, 2))]
        sim.run(OUT / f'books-{name}.png', listed, state, books, size=(s.size, s.dpi))
        sim.run(OUT / f'book-sheet-{name}.png', [*listed, *sim.tap(book_row_center(s, 1))], state, books,
                size=(s.size, s.dpi))
        finished = [*listed, *sim.tap((s.mm(5) + s.mm(30), book_row_center(s, 0)[1] - s.mm(10)))]
        sim.run(OUT / f'books-finished-{name}.png', finished, state, books, size=(s.size, s.dpi))
        sim.run(OUT / f'book-sheet-untimed-{name}.png', [*finished, *sim.tap(book_row_center(s, 1))], state, books,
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
