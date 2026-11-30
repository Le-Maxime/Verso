#!/usr/bin/env python3
"""Simulator screenshots of the rotation panel (Top Drawer) and Settings → Display.

Run cargo build first. Outputs live in gitignored screenshots/rotation/.
"""
import sim

OUT = sim.out_dir('rotation', clean=True)
SMALL = {'VERSO_SIM_SIZE': '600x800', 'VERSO_SIM_DPI': '167'}
LAND = {'orientation': 'landscape'}


def main():
    small, small_land = sim.Screen(600, 800, 167), sim.Screen(800, 600, 167)

    def display(screen):
        return [*sim.tap(sim.settings_button_center(screen.size, screen.dpi)),
                *sim.tap(sim.settings_tab_center(screen.size, screen.dpi, 1))]

    scenes = {
        # The drawer, then its Orientation tile (second row, first tile).
        'small-portrait-drawer': ({}, ['--swipe', '300,10,300,500', '--tap', '96,341'], SMALL),
        'pw6-landscape-drawer': (LAND, ['--swipe', '848,20,848,700', '--tap', '249,499'], {}),
        'small-portrait-display': ({}, display(small), SMALL),
        'small-landscape-display': (LAND, display(small_land), SMALL),
    }
    for name, (settings, steps, env) in scenes.items():
        state = sim.state(OUT / 'state' / name, None, settings)
        sim.run(OUT / (name + '.png'), steps, state, env=env)
    print(OUT)


if __name__ == '__main__':
    main()
