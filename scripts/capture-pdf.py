#!/usr/bin/env python3
"""Simulator screenshots of PDFs and comics in the reader: each view, the
Page view sheet and dark mode, on the PW6 in portrait.

Run cargo build first. Outputs live in gitignored screenshots/pdf/. The view
is picked through the Page view sheet, as a reader would.
"""
import sys

import sim

OUT = sim.out_dir('pdf')
S = sim.Screen(*sim.DEVICES['pw6'])

# The reader menu (a tap in the middle of the page), then its third button,
# Page view (as Text in capture-page-layout.py).
MENU = S.tap(S.w / 2, S.h / 2)
PAGE_VIEW = S.tap(782, 1584)


def sheet_point(row, segment=None):
    """Row `row` of the Page view sheet (View, Crop margins, Contrast); for
    the View row, `segment` 0-2 is Page, Width, Columns. Sizes from
    `screens/page_view.rs`."""
    height = S.mm(13.0 + 3 * 11.5 + 6.0)
    y = S.h - height + S.mm(13.0) + row * S.mm(11.5) + S.mm(11.5) // 2
    margin = S.mm(5.0)
    x = max(margin + S.mm(32.0), S.w - margin - S.mm(72.0))
    width = S.w - margin - x
    if segment is None:
        return S.tap(S.w - margin - S.mm(5.0), y)
    return S.tap(x + width * (2 * segment + 1) / 6, y)


def view(segment):
    """Open the sheet, pick a view and close the sheet with a tap above it."""
    return [*MENU, *PAGE_VIEW, *sheet_point(0, segment), *S.tap(S.w / 2, S.mm(30.0))]


NEXT = ['--key', 'next']
# The menu's Search, a query and its first result (as in capture-top-drawer.py).
SEARCH = [*S.tap(895, 77), '--text', '7', '--edit', 'submit']
FIRST_RESULT = S.tap(S.w / 2, 520)
# The bookmark corner (top right), then the menu's Notes.
BOOKMARK = S.tap(S.w - S.mm(4.0), S.mm(4.0))
NOTES = [*MENU, *S.tap(487, 1584)]

SCENES = {
    # name: (fixture, settings, steps)
    # A body page of a book with wide margins, cropped and not.
    'text-page': ('text.pdf', {}, [*NEXT, *NEXT]),
    'text-uncropped': ('text.pdf', {}, [*NEXT, *NEXT, *MENU, *PAGE_VIEW, *sheet_point(1), *S.tap(S.w / 2, S.mm(30.0))]),
    'odd-even-page2': ('odd-even.pdf', {}, NEXT),
    # Untitled: the footer names it by its file.
    'columns-page': ('columns.pdf', {}, []),
    'columns-width': ('columns.pdf', {}, view(1)),
    'columns-width-part2': ('columns.pdf', {}, [*view(1), *NEXT]),
    'columns-columns': ('columns.pdf', {}, view(2)),
    'columns-columns-part2': ('columns.pdf', {}, [*view(2), *NEXT]),
    'sheet': ('columns.pdf', {}, [*MENU, *PAGE_VIEW, *sheet_point(0, 2)]),
    'menu': ('text.pdf', {}, MENU),
    'image': ('image.pdf', {}, []),
    'dark-text': ('text.pdf', {'dark_mode': True}, [*NEXT, *NEXT]),
    'dark-image': ('image.pdf', {'dark_mode': True}, []),
    'dark-sheet': ('columns.pdf', {'dark_mode': True}, [*MENU, *PAGE_VIEW]),
    # Search in Width: page 7's number sits in its bottom part.
    'search-results': ('text.pdf', {}, [*view(1), *MENU, *SEARCH]),
    'search-hit': ('text.pdf', {}, [*view(1), *MENU, *SEARCH, *FIRST_RESULT]),
    # Page bookmarks: words on a text page, none on a scan.
    'bookmarks': ('text.pdf', {}, [*NEXT, *NEXT, *BOOKMARK, *NEXT, *BOOKMARK, *NOTES]),
    'bookmark-scan': ('image.pdf', {}, [*BOOKMARK, *NOTES]),
    # Comics: Page view, the two-page spread (page 3) in Columns, left then
    # right, dark mode leaving the page as it is, and the menu without
    # search and Contents.
    'comic-page': ('comic.cbz', {}, NEXT),
    'comic-spread-columns': ('comic.cbz', {}, [*NEXT, *NEXT, *view(2)]),
    'comic-spread-columns-right': ('comic.cbz', {}, [*NEXT, *NEXT, *view(2), *NEXT, *NEXT]),
    'comic-dark': ('comic.cbz', {'dark_mode': True}, NEXT),
    'comic-menu': ('comic.cbz', {}, MENU),
}


def main():
    only = sys.argv[1:]  # Optional: capture only names containing one of these.
    for name, (fixture, settings, steps) in SCENES.items():
        if only and not any(o in name for o in only):
            continue
        books = sim.books(OUT / 'books' / name, fixture)
        state = sim.state(OUT / 'state' / name, books, settings)
        sim.run(OUT / (name + '.png'), ['--book', books / fixture, *steps], state, books, device='pw6')
    print(OUT)


if __name__ == '__main__':
    main()
