#!/usr/bin/env python3
"""Sleep pictures captures (pw6, portrait): the Sleep screen page (Settings →
Display → Sleep screen) with one picture ready, and the sleep screen showing
that picture, filled and fitted.

Run `cargo build` first. Output and disposable state stay under
screenshots/sleep-pictures; the sleep folder is state/sleep, beside each
scene's data folder.
"""
import shutil

import sim

OUT = sim.out_dir('sleep-pictures', clean=True)
DEVICE = 'pw6'
# Where Display's Sleep screen row is in portrait.
SLEEP_ROW = (636, 1025)


def capture(name, steps, settings):
    data = sim.state(OUT / 'state' / name, None, settings)
    sim.run(OUT / f'{name}.png', steps, data, device=DEVICE, quiet=False)


if __name__ == '__main__':
    w, h, dpi = sim.DEVICES[DEVICE]
    s = sim.Screen(w, h, dpi)
    folder = OUT / 'state' / 'sleep'
    folder.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(sim.FIXTURES / 'markdown-cover.png', folder / 'cover.png')
    pictures = {'sleep_show': 'pictures'}
    # From Home, whose library worker prepares the pictures.
    display = [*sim.tap(sim.settings_button_center(s.size, dpi)), *sim.tap(sim.settings_row_center(s.size, dpi, 1))]
    capture('display', display, pictures)
    # Settled, so the note counts the picture.
    capture('page', [*display, *s.tap(*SLEEP_ROW), '--settle'], pictures)
    capture('sleep-fill', ['--sleep'], pictures)
    capture('sleep-fit', ['--sleep'], {**pictures, 'sleep_fit': 'fit'})
    print('captured', sorted(p.name for p in OUT.glob('*.png')))
