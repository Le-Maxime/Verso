#!/usr/bin/env python3
"""Settings pages captures: Dark mode (Settings → Display → Dark mode) on pw6
in portrait and landscape, where the sections stand in two columns, with a
hand-made mix (Custom), and on a 6" Basic; Translate (Settings → Advanced →
Translate) on pw6 with Google, DeepL without and with a key, and typing a key.

Run `cargo build` first. Output and disposable state stay under
screenshots/settings-pages.
"""
import sim

OUT = sim.out_dir('settings-pages', clean=True)

# Where the tabs' rows that open the pages are, by (device, orientation).
DARK_ROW = {
    ('pw6', 'portrait'): (636, 910),
    ('pw6', 'landscape'): (1270, 692),
    ('basic-167', 'portrait'): (300, 506),
}
TRANSLATE_ROW = {('pw6', 'portrait'): (330, 930)}
# Translate's key field with DeepL and no key.
KEY_ROW = {('pw6', 'portrait'): (636, 645)}

DEEPL = {'translate_provider': 'deepl'}
KEY = {**DEEPL, 'deepl_api_key': '12345678-1234-1234-1234-1234567890ab:fx'}


def capture(name, device, orientation, tab, row, settings=None, steps=()):
    w, h, dpi = sim.DEVICES[device]
    s = sim.Screen(*((w, h) if orientation == 'portrait' else (h, w)), dpi)
    data = sim.state(OUT / 'state' / name, None, {'orientation': orientation, **(settings or {})})
    opened = [*sim.tap(sim.settings_tab_center(s.size, dpi, tab)), *s.tap(*row[(device, orientation)])]
    sim.run(OUT / f'{name}.png', [*opened, *steps], data, device=device, screen='settings', quiet=False)


if __name__ == '__main__':
    display, advanced = 1, 4
    capture('dark-mode-pw6-portrait', 'pw6', 'portrait', display, DARK_ROW)
    capture('dark-mode-pw6-landscape', 'pw6', 'landscape', display, DARK_ROW)
    capture('dark-mode-pw6-portrait-custom', 'pw6', 'portrait', display, DARK_ROW,
            {'dark_page_flash': 24, 'dark_pictures': 'full'})
    capture('dark-mode-basic-167-portrait', 'basic-167', 'portrait', display, DARK_ROW)
    capture('translate-pw6-google', 'pw6', 'portrait', advanced, TRANSLATE_ROW)
    capture('translate-pw6-deepl', 'pw6', 'portrait', advanced, TRANSLATE_ROW, DEEPL)
    capture('translate-pw6-key', 'pw6', 'portrait', advanced, TRANSLATE_ROW, KEY)
    capture('translate-pw6-typing', 'pw6', 'portrait', advanced, TRANSLATE_ROW, DEEPL,
            [*sim.tap(KEY_ROW[('pw6', 'portrait')]), '--text', 'abc-123'])
    print('captured', sorted(p.name for p in OUT.glob('*.png')))
