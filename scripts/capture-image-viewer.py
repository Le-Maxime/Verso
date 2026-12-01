#!/usr/bin/env python3
"""The image viewer, Phase 3: holding the padded diagram in images.epub opens
it trimmed; then untrimmed, turned, zoomed (with the position box), zoomed and
panned, the bar hidden, and closed back to the page, in light and dark mode.
Also the opened viewer on a 6" screen, where the bar is tightest.

Run cargo build first. Outputs go to gitignored screenshots/image-viewer/,
each scene with isolated state. Taps come from scripts/sim.py.

    python3 scripts/capture-image-viewer.py
"""
import sim

OUT = sim.out_dir('image-viewer', clean=True)


def scenes(s):
    """The diagram sits about a third of the way down the first page."""
    opened = [*s.open_book(), *s.long_press(s.w / 2, s.h * 0.35)]
    bar = s.image_viewer_bar()
    zoomed = [*opened, *bar['in'], *bar['in']]
    return {
        'open': opened,
        'untrimmed': [*opened, *bar['trim']],
        'rotated': [*opened, *bar['rotate']],
        'zoomed': zoomed,
        'panned': [*zoomed, *s.swipe(s.w * 0.7, s.h / 2, s.w * 0.3, s.h / 2)],
        'hidden': [*zoomed, *s.tap(s.w / 2, s.h / 2)],
        'closed': [*opened, *bar['close']],
    }


def main():
    sim.books(OUT / 'book', 'images.epub')
    for dark in (False, True):
        mode = 'dark' if dark else 'light'
        for name, steps in scenes(sim.Screen(*sim.DEVICES['pw6'])).items():
            state = sim.state(OUT / 'state' / f'{mode}-{name}', OUT / 'book', {'dark_mode': dark})
            sim.run(OUT / f'{mode}-{name}.png', steps, state, OUT / 'book', device='pw6')
    small = scenes(sim.Screen(*sim.DEVICES['basic-167']))
    state = sim.state(OUT / 'state/small', OUT / 'book')
    sim.run(OUT / 'small-open.png', small['open'], state, OUT / 'book', device='basic-167')
    print(OUT)


if __name__ == '__main__':
    main()
