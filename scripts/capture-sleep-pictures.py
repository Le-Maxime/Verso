#!/usr/bin/env python3
"""Sleep pictures captures (pw6, portrait): the Sleep screen page (Settings →
Display → Sleep screen) with one picture ready, and the sleep screen showing
that picture, filled and fitted (Home shows through Fit's bars), and a
transparent picture over Home and on white (its own folder, state/clear).

Run `cargo build` first. Output and disposable state stay under
screenshots/sleep-pictures; the sleep folder is state/sleep, beside each
scene's data folder.
"""
import shutil
import struct
import zlib

import sim

OUT = sim.out_dir('sleep-pictures', clean=True)
DEVICE = 'pw6'
# Where Display's Sleep screen row is in portrait.
SLEEP_ROW = (636, 1025)


def transparent_png(path, w=600, h=800):
    """A dark disc with a light ring on a see-through square."""
    rows = []
    for y in range(h):
        row = bytearray([0])
        for x in range(w):
            d = ((x - w / 2) ** 2 + (y - h / 2) ** 2) ** 0.5
            gray, alpha = (40, 255) if d < 200 else (230, 255) if d < 240 else (0, 0)
            row += bytes([gray, alpha])
        rows.append(bytes(row))

    def chunk(kind, data):
        return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))

    header = struct.pack('>IIBBBBB', w, h, 8, 4, 0, 0, 0)
    path.write_bytes(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', header) + chunk(b'IDAT', zlib.compress(b''.join(rows))) + chunk(b'IEND', b''))


def capture(name, steps, settings, state=OUT / 'state'):
    data = sim.state(state / name, None, settings)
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
    # Its own state folder, so its sleep folder holds only the transparent picture.
    clear = OUT / 'state' / 'clear'
    (clear / 'sleep').mkdir(parents=True, exist_ok=True)
    transparent_png(clear / 'sleep' / 'disc.png')
    capture('sleep-transparent', ['--sleep'], pictures, clear)
    capture('sleep-white', ['--sleep'], {**pictures, 'sleep_background': 'white'}, clear)
    print('captured', sorted(p.name for p in OUT.glob('*.png')))
