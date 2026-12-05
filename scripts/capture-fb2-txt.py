#!/usr/bin/env python3
"""Simulator screenshots for FB2 and TXT books, and Settings → Library →
Text files with its panel for typing the minimum size; build the simulator
first."""
import shutil

import sim

OUT = sim.out_dir('fb2-txt', clean=True)

# An FB2 without a cover (title card) whose annotation is the synopsis.
WINTER = """<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0">
<description><title-info>
<genre>adv_geo</genre>
<author><first-name>Mara</first-name><last-name>Lindqvist</last-name></author>
<book-title>A Winter Road</book-title>
<annotation><p>Two surveyors cross the frozen north to map a road nobody has travelled in fifty years.</p>
<p>A short travel story written for Verso's tests.</p></annotation>
<lang>en</lang>
</title-info></description>
<body><section><p>The road began where the last village ended.</p></section></body>
</FictionBook>
"""
# Text files' Minimum size row, on pw6 in portrait.
MIN_SIZE_ROW = (636, 390)


def main():
    books = OUT / 'books'
    books.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(sim.FIXTURES / 'tale.fb2', books / 'tale.fb2')
    shutil.copyfile(sim.FIXTURES / 'tale.fbz', books / 'tale-zipped.fb2.zip')
    (books / 'winter.fb2').write_text(WINTER, encoding='utf-8')

    s = sim.Screen(*sim.DEVICES['pw6'])
    open_library = sim.tap(sim.library_card_center(s.size, s.dpi))
    # Title sort puts "A Winter Road" in cell (0, 0).
    cell0 = sim.grid_cell_center(s.size, s.dpi, 0, 0)
    details = sim.menu_point(s.size, s.dpi, cell0, 7, 1)
    synopsis = sim.menu_point(s.size, s.dpi, cell0, 7, 2)

    state = sim.state(OUT / 'state-library', books)
    sim.run(OUT / 'library.png', open_library, state, books, device='pw6', quiet=False)
    sim.run(OUT / 'details.png', [*open_library, *sim.hold(cell0), *sim.tap(details)], state, books, device='pw6', quiet=False)
    sim.run(OUT / 'synopsis.png', [*open_library, *sim.hold(cell0), *sim.tap(synopsis)], state, books, device='pw6', quiet=False)

    settings = sim.state(OUT / 'state-settings', books)
    sim.run(OUT / 'settings-library.png', (), settings, books, device='pw6', screen='settings/library', quiet=False)
    sim.run(OUT / 'text-files.png', (), settings, books, device='pw6', screen='settings/text-files', quiet=False)
    sim.run(OUT / 'text-files-typing.png', [*sim.tap(MIN_SIZE_ROW), '--text', '1a0'], settings, books,
            device='pw6', screen='settings/text-files', quiet=False)
    print(OUT)


if __name__ == '__main__':
    main()
