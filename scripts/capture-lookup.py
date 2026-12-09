#!/usr/bin/env python3
"""Longest-match lookup captures: a long-press on a Chinese character whose
dictionary word is two characters (the highlight shrinks from the run to the
word), and on the first word of an English phrase the dictionary has (the
highlight grows to the phrase). Uses lookup.epub; run `cargo build` first.

    scripts/capture-lookup.py

Writes screenshots/lookup/{page,chinese,english}.png on the PW6. The
presses are at 中 and at "in" of the fixture's page in the default text
settings: check page.png when those change.
"""
import sim

out = sim.out_dir('lookup', clean=True)
library = sim.books(out / 'books', 'lookup.epub')
screen = sim.Screen(*sim.DEVICES['pw6'])
data = sim.state(out / 'state', library)
sim.dictionary(data, 'Chinese sample', sorted([
    ('中', '<k>中</k> zhōng — middle'),
    ('中文', '<k>中文</k> Zhōngwén — Chinese (language)'),
]))
sim.dictionary(data, 'English sample', sorted([
    ('in spite of', '<k>in spite of</k> without being prevented by'),
    ('in', '<k>in</k> inside'),
]))
sim.run(out / 'page.png', screen.open_book(), data, library, device='pw6')
for name, (x, y) in (('chinese', (242, 65)), ('english', (785, 297))):
    sim.run(out / f'{name}.png', [*screen.open_book(), *screen.long_press(x, y), '--settle'], data, library,
            device='pw6')
