#!/usr/bin/env python3
"""Simulator screenshots of the rotation panel (Top Drawer) and Settings → Display.

Run cargo build first. Outputs live in gitignored screenshots/rotation/.
"""
import sim

OUT = sim.out_dir('rotation', clean=True)
SMALL = {'VERSO_SIM_SIZE': '600x800', 'VERSO_SIM_DPI': '167'}
LAND = {'orientation': 'landscape'}
# The Oasis 3 has the motion sensor, so the Auto-rotate switch shows.
AUTO = {'auto_rotate': True}


def main():
    small, small_land = sim.Screen(600, 800, 167), sim.Screen(800, 600, 167)
    oasis = sim.Screen(1264, 1680, 300)

    def display(screen):
        return [*sim.tap(sim.settings_button_center(screen.size, screen.dpi)),
                *sim.tap(sim.settings_row_center(screen.size, screen.dpi, 1))]

    scenes = {
        # The drawer, then its Orientation tile (second row, first tile).
        'small-portrait-drawer': ({}, ['--swipe', '300,10,300,500', '--tap', '96,341'], SMALL, None),
        'pw6-landscape-drawer': (LAND, ['--swipe', '848,20,848,700', '--tap', '249,499'], {}, None),
        'small-portrait-display': ({}, display(small), SMALL, None),
        'small-landscape-display': (LAND, display(small_land), SMALL, None),
        'oasis3-auto-drawer': (AUTO, ['--swipe', '632,10,632,1000', '--tap', '195,612'], {}, 'oasis3'),
        'oasis3-auto-display': (AUTO, display(oasis), {}, 'oasis3'),
    }
    for name, (settings, steps, env, device) in scenes.items():
        state = sim.state(OUT / 'state' / name, None, settings)
        sim.run(OUT / (name + '.png'), steps, state, env=env, device=device)
    print(OUT)


if __name__ == '__main__':
    main()
