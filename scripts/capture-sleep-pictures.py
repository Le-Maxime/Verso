#!/usr/bin/env python3
"""Sleep pictures captures (pw6, portrait): the Sleep screen sheet (Settings →
Device → Sleep screen) with one picture ready, and the sleep screen showing
that picture, filled and fitted.

Run `cargo build` first. Output and disposable state stay under
screenshots/sleep-pictures; the sleep folder is state/sleep, beside each
scene's data folder.
"""
import shutil

import sim

OUT = sim.out_dir('sleep-pictures', clean=True)
DEVICE = 'pw6'
# Where Device's Sleep screen row is in portrait.
SLEEP_ROW = (636, 790)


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
    device_tab = [*sim.tap(sim.settings_button_center(s.size, dpi)), *sim.tap(sim.settings_tab_center(s.size, dpi, 3))]
    capture('device', device_tab, pictures)
    # Settled, so the note counts the picture.
    capture('sheet', [*device_tab, *s.tap(*SLEEP_ROW), '--settle'], pictures)
    capture('sleep-fill', ['--sleep'], pictures)
    capture('sleep-fit', ['--sleep'], {**pictures, 'sleep_fit': 'fit'})
    print('captured', sorted(p.name for p in OUT.glob('*.png')))
