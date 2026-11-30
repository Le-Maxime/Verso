#!/usr/bin/env python3
"""Simulator screenshots of Settings → Updates & downloads → Downloads (portrait): the list with one
module installed and one available, the install sheet for a font pack, and
"Update Verso first" while a newer release is out.

Run cargo build first (it builds verso-release too); needs minisign. Each
scene packs a small release with `verso-release`, signs it with a throwaway
key, serves it locally (VERSO_UPDATE_URL, trusted through VERSO_UPDATE_KEY)
and records app and Russian word forms as installed. Outputs live in
gitignored screenshots/downloads/.
"""
import functools
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import re
import shutil
import subprocess
import threading

import sim

OUT = sim.out_dir('downloads', clean=True)
RELEASE = sim.ROOT / 'target/debug/verso-release'
APP_VERSION = re.search(r'^version = "(.+)"', (sim.ROOT / 'Cargo.toml').read_text(), re.M).group(1)
COMPONENTS = [
    {'id': 'app', 'install': 'verso', 'required': True, 'description': 'Verso'},
    {'id': 'wordforms-ru', 'install': 'verso/wordforms', 'required': False,
     'name': 'Russian word forms', 'description': 'Dictionary lookup of inflected words'},
    {'id': 'fonts-serif', 'install': 'verso/fonts/serif', 'required': False,
     'name': 'Serif fonts', 'description': 'Charis, Source Serif 4 and EB Garamond'},
]
# Module sizes, in random (incompressible) bytes, for realistic download sizes.
SIZES = {'wordforms-ru': 2_800_000, 'fonts-serif': 4_300_000}


def release(folder, version, app_build):
    """A signed release in folder/release; `app_build` changes the app's bytes."""
    stage, out, keys = folder / 'stage', folder / 'release', folder / 'keys'
    for c in COMPONENTS:
        (stage / c['id']).mkdir(parents=True)
    (stage / 'app/verso').write_text(f'app build {app_build}\n')
    rng = __import__('random').Random(7)
    for module, size in SIZES.items():
        (stage / module / 'data.bin').write_bytes(rng.randbytes(size))
    sim.write_json(folder / 'components.json', COMPONENTS)
    (folder / 'notes.txt').write_text('Faster page turns.\n')
    subprocess.run([RELEASE, 'pack', '--components', folder / 'components.json', '--stage', stage, '--out', out,
                    '--version', version, '--released', '2026-12-01', '--notes', folder / 'notes.txt'],
                   check=True, stdout=subprocess.DEVNULL)
    keys.mkdir()
    subprocess.run(['minisign', '-G', '-W', '-f', '-p', keys / 'test.pub', '-s', keys / 'test.key'],
                   check=True, stdout=subprocess.DEVNULL)
    subprocess.run(['minisign', '-S', '-s', keys / 'test.key', '-m', out / 'latest.json', '-t', f'verso {version}'],
                   check=True, stdout=subprocess.DEVNULL)
    return out, keys / 'test.pub'


def serve(folder):
    class Quiet(SimpleHTTPRequestHandler):
        def log_message(self, *args):
            pass

    server = ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(Quiet, directory=str(folder)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f'http://127.0.0.1:{server.server_port}/'


def installed(device, manifest, ids):
    """installed.json for this build with `ids` of the device's release (`manifest`)."""
    components = [{'id': c['id'], 'hash': c['hash'], 'install': c['install'], 'files': [f['path'] for f in c['files']]}
                  for c in manifest['components'] if c['id'] in ids]
    path = device / 'verso/installed.json'
    path.parent.mkdir(parents=True, exist_ok=True)
    sim.write_json(path, {'format': 1, 'version': APP_VERSION, 'components': components})


def scene(name, version, steps=()):
    """Downloads with a release `version` served; the device has this build."""
    folder = OUT / 'state' / name
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    out, key = release(folder, version, 'next' if version != APP_VERSION else 'this')
    # The device runs the served release's sibling built from this build's app.
    mine = out if version == APP_VERSION else release(folder / 'mine', APP_VERSION, 'this')[0]
    data = sim.state(folder / 'data')
    device = folder / 'device'
    installed(device, json.loads((mine / 'latest.json').read_text()), ['app', 'wordforms-ru'])
    env = {'VERSO_UPDATE_URL': serve(out), 'VERSO_UPDATE_KEY': str(key), 'VERSO_LAUNCHER_PROTOCOL': '1',
           'VERSO_STORAGE_ROOT': str(device)}
    sim.run(OUT / f'{name}.png', ['--screen', 'downloads', *steps], data, device=DEVICE, env=env)


DEVICE = 'pw6'


def install_button(row):
    """The Install or Remove button of list row `row` (portrait, no notice above)."""
    w, h, dpi = sim.DEVICES[DEVICE]
    s = sim.Screen(w, h, dpi)
    top = s.mm(13) + s.mm(5)
    return s.tap(w - s.mm(5) - s.mm(26) / 2, top + row * s.mm(15) + s.mm(15) / 2)


def main():
    scene('portrait-list', APP_VERSION)
    scene('portrait-install-sheet', APP_VERSION, install_button(1))
    scene('portrait-update-first', '99.0.0')
    print(OUT)


if __name__ == '__main__':
    main()
