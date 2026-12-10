#!/usr/bin/env python3
"""Capture highlights (saving, extending, import), notes, and highlight styles and colours, with original fixtures
and isolated state; build the simulator first."""
from datetime import datetime, timezone
import json
import re
import shutil
import zipfile

import sim

OUT = sim.out_dir('highlights')


def main():
    books = sim.books(OUT / 'books', 'selection.epub')
    opening = ['--tap', '636,1560', '--tap', '165,500']  # Home → Library → book
    passage = [*opening, '--hold-drag', '200,110,500,190']
    extend = [*passage, '--tap', '1125,340']  # the passage bar's Extend
    moved = [*extend, '--tap', '490,1600', '--tap', '500,200']
    # Done goes back to the passage bar, below the selection; then Highlight.
    save = [*moved, '--tap', '800,1600', '--tap', '141,367']
    scenes = {'passage': passage, 'extension': extend, 'cross-page': moved,
              'saved': save, 'cancel': [*moved, '--tap', '1100,1600'],
              'backward': [*moved, '--tap', '200,1600', '--tap', '180,110']}
    for name, steps in scenes.items():
        sim.run(OUT / (name + '.png'), steps, sim.state(OUT / (name + '-state'), books), books, quiet=False)
    state = OUT / 'saved-state'
    resume = ['--tap', '200,550']
    # The saved highlight covers page 1 and the top of page 2, where the book
    # reopens: a centre tap there → Reader Menu → Notes.
    listing = [*resume, '--tap', '636,848', '--tap', '487,1584']
    # Notes list rows (15 mm each) start under the All · Highlights ·
    # Bookmarks filter: the first is centred at y 548, then 726 and 903.
    for name, steps in {'restarted': resume, 'list': listing, 'details': [*listing, '--tap', '400,548']}.items():
        sim.run(OUT / (name + '.png'), steps, state, books, quiet=False)
    # On a copy: jumping would move the book to page 1, all highlighted.
    jump = OUT / 'jump-state'
    shutil.rmtree(jump, ignore_errors=True)
    sim.run(OUT / 'jump.png', [*listing, '--tap', '400,548', '--tap', '300,1500'], shutil.copytree(state, jump), books,
            quiet=False)
    # Import only original fixture text. An edited source quotation must stay
    # readable/removable as unresolved; removing a valid import retains its ID.
    manifest = next((state / 'annotations').glob('book-*.json'))
    ids = json.loads(manifest.read_text())['records']
    annotation = json.loads((state / 'annotations' / (ids[0] + '.json')).read_text())
    sidecar = books / 'selection.sdr'
    sidecar.mkdir(exist_ok=True)
    quote = lambda text: json.dumps(text, ensure_ascii=False)
    entries = []
    for text in [annotation['quotation'], 'Edited quotation']:
        entries.append('{drawer="lighten",pos0=' + quote(annotation['range']['start']) + ',pos1=' + quote(annotation['range']['end']) + ',text=' + quote(text) + ',note="Imported note",datetime="2026-11-15 00:00:00",chapter="Fixture"}')
    source = sidecar / 'metadata.epub.lua'
    source.write_text('return {annotations={' + ','.join(entries) + '}}')
    before = source.read_bytes()
    importing = [*listing, '--tap', '338,230']
    for name, steps in {'preview': importing, 'imported': [*importing, '--tap', '300,1500'],
                        'imported-note': [*listing, '--tap', '400,726'],
                        'unresolved': [*listing, '--tap', '400,903'],
                        'removed-import': [*listing, '--tap', '400,726', '--tap', '900,1500'],
                        'duplicates-after-removal': importing,
                        # Editing the path hides the old counts; a missing file
                        # reports an import error, never "Retry saving".
                        'stale-path': [*importing, '--tap', '600,370', '--text', 'x', '--edit', 'submit'],
                        'import-error': [*importing, '--tap', '600,370', '--text', 'x', '--edit', 'submit',
                                         '--tap', '300,1500'],
                        'after-import-error': [*importing, '--tap', '600,370', '--text', 'x', '--edit', 'submit',
                                               '--tap', '300,1500', '--tap', '80,75']}.items():
        sim.run(OUT / (name + '.png'), steps, state, books, quiet=False)
    result = json.loads(manifest.read_text())
    assert len(result['records']) == 2 and len(result['sources']) == 2
    assert source.read_bytes() == before
    settings = json.loads((state / 'settings.json').read_text())
    settings['orientation'] = 'landscape'
    settings['typography'] = {'size_pt': 16.0}
    sim.write_json(state / 'settings.json', sim.with_language(settings))
    sim.run(OUT / 'landscape.png', resume, state, books, quiet=False)
    notes(passage, resume)
    styles()
    style_picker()
    print(OUT)


def notes(passage, resume):
    """Phase 5: notes from a selection and from details, the list, export."""
    # A copy of the fixture with an author, so the export shows one.
    books = OUT / 'notes-books'
    shutil.rmtree(books, ignore_errors=True)
    books.mkdir(parents=True)
    with zipfile.ZipFile(sim.FIXTURES / 'selection.epub') as src, \
            zipfile.ZipFile(books / 'selection.epub', 'w') as dst:
        for item in src.infolist():
            data = src.read(item)
            if item.filename.endswith('.opf'):
                data = data.replace(b'</dc:title>', b'</dc:title><dc:creator>Fixture Author</dc:creator>')
            dst.writestr(item, data)

    def run(name, steps, state, fresh=False):
        if fresh:
            sim.state(state, books)
        sim.run(OUT / (name + '.png'), steps, state, books, quiet=False)

    add_note = [*passage, '--tap', '308,340']  # the passage bar's Note
    first = 'A first thought on this passage.'
    run('note-sheet', passage, OUT / 'scratch-state', fresh=True)
    run('note-editor', [*add_note, '--text', first], OUT / 'scratch-state', fresh=True)
    state = OUT / 'notes-state'
    run('note-saved', [*add_note, '--text', first, '--edit', 'submit'], state, fresh=True)
    listing = [*resume, '--tap', '636,848', '--tap', '487,1584']
    edit = [*listing, '--tap', '400,548', '--tap', '300,1337', '--edit', 'clear', '--text',
            'An edited note that is long enough to wrap across more than one line of the note box, with ünïcödé.']
    run('notes-list', listing, state)
    run('note-details', [*listing, '--tap', '400,548'], state)
    run('note-edit', edit, state)
    run('note-edit-hidden-keyboard', [*edit, '--edit', 'dismiss'], state)
    run('note-edited', [*edit, '--edit', 'submit'], state)
    run('notes-exported', [*listing, '--tap', '930,230'], state)
    manifest = next((state / 'annotations').glob('book-*.json'))
    ids = json.loads(manifest.read_text())['records']
    assert len(ids) == 1
    record = json.loads((state / 'annotations' / (ids[0] + '.json')).read_text())
    assert record['note'].startswith('An edited note'), record
    exports = list((state / 'exports').glob('*.md'))
    assert len(exports) == 1, exports
    md = exports[0].read_text(encoding='utf-8')
    quote = ' '.join(record['quotation'].split())
    for expected in ['# Selection fixture', 'Fixture Author', '## ', '> ' + quote.split()[0],
                     '**Note:** An edited note', 'ünïcödé']:
        assert expected in md, (expected, md)
    created = record['created']
    if created.endswith(' UTC'):
        created = datetime.strptime(created, '%Y-%m-%d %H:%M:%S UTC').replace(tzinfo=timezone.utc).astimezone().strftime('%Y-%m-%d %H:%M:%S')
    assert re.search(r'\n\*p\. \d+ of \d+ · ' + re.escape(created) + r'\*\n', md), md
    print(exports[0])
    # Deleting the note keeps the highlight.
    run('note-deleted', [*listing, '--tap', '400,548', '--tap', '900,1337'], state)
    record = json.loads((state / 'annotations' / (json.loads(manifest.read_text())['records'][0] + '.json')).read_text())
    assert record['note'] is None and len(json.loads(manifest.read_text())['records']) == 1
    # Landscape: tapping the highlight opens details; the editor and the
    # floating passage bar fit the short screen.
    settings = json.loads((state / 'settings.json').read_text())
    settings['orientation'] = 'landscape'
    sim.write_json(state / 'settings.json', sim.with_language(settings))
    run('landscape-note-editor', [*resume, '--tap', '500,110', '--tap', '445,913', '--text', 'Landscape note'], state)
    run('landscape-selection-bar', [*resume, '--hold-drag', '360,270,700,350'], state)



# Marks for the styles page: (top line's centre, bottom line's centre, x from,
# x to, style, colour), on lines 74 px apart from y 65, the same on pw6 and
# colorsoft though the words break differently. Each spans two words or more (one word opens the lookup
# card) and starts and ends on whole words (half of a hyphenated word
# selects the other half too). The line through
# the centre (y 879) stays unmarked so a centre tap opens the menu.
MARKS = [(139, 139, 100, 660, 'underline', 'yellow'), (213, 213, 100, 560, 'strikethrough', 'green'),
         (435, 435, 300, 1000, 'highlight', 'yellow'), (583, 583, 300, 1000, 'underline', 'blue'),
         (731, 731, 300, 1000, 'strikethrough', 'pink'), (805, 805, 300, 900, 'highlight', 'green'),
         (1027, 1027, 400, 900, 'highlight', 'orange'), (1101, 1101, 300, 800, 'underline', 'green'),
         (1175, 1175, 400, 900, 'strikethrough', 'orange'), (1249, 1323, 300, 900, 'highlight', 'blue'),
         (1471, 1471, 250, 800, 'highlight', 'pink'), (1545, 1545, 300, 1000, 'underline', 'pink')]


def styles():
    """Highlight styles and colours: a page of marks saved with Highlight after
    setting the remembered style and colour, light and dark, the details
    sheet and the Notes list filtered by a colour chip."""
    for device in ('pw6', 'colorsoft'):
        screen = sim.Screen(*sim.DEVICES[device])
        books = sim.books(OUT / 'styles-books', 'selection.epub')
        state = sim.state(OUT / f'styles-{device}-state', books)
        shot = OUT / f'styles-{device}-step.png'
        for top, bottom, x1, x2, style, color in MARKS:
            settings = sim.read_json(state / 'settings.json')
            settings['highlight'] = {'style': style, 'color': color}
            sim.write_json(state / 'settings.json', sim.with_language(settings))
            steps = [*screen.open_book(), '--hold-drag', f'{x1},{top},{x2},{bottom}',
                     *screen.passage_highlight(top - 41, bottom + 33)]
            sim.run(shot, steps, state, books, device=device)
        shot.unlink()
        records = [sim.read_json(p) for p in (state / 'annotations').glob('*.json') if 'records' not in sim.read_json(p)]
        assert sorted((r.get('style', 'highlight'), r.get('color', 'yellow')) for r in records) == \
            sorted((style, color) for *_, style, color in MARKS), records
        sim.run(OUT / f'styles-{device}-page.png', screen.open_book(), state, books, device=device)
        color = device == 'colorsoft'
        if color:
            # Through the Kaleido preview: colour at half resolution.
            sim.run(OUT / f'styles-{device}-page-kaleido.png', screen.open_book(), state, books, device=device,
                    env={'VERSO_SIM_KALEIDO': '1'})
        menu = [*screen.open_book(), *screen.tap(screen.w / 2, screen.h / 2), *screen.menu_button(1)]
        sim.run(OUT / f'styles-{device}-details.png', [*screen.open_book(), *screen.tap(600, 583)], state, books,
                device=device)
        if color:
            sim.run(OUT / f'styles-{device}-notes-blue.png', [*menu, *screen.notes_chip(2)], state, books,
                    device=device)
        settings = sim.read_json(state / 'settings.json')
        if not color:
            # The widest line spacing: lines follow the line box, not the text.
            wide = OUT / f'styles-{device}-wide-state'
            shutil.rmtree(wide, ignore_errors=True)
            shutil.copytree(state, wide)
            sim.write_json(wide / 'settings.json', sim.with_language({**settings, 'typography': {'line_spacing': 200}}))
            sim.run(OUT / f'styles-{device}-page-wide.png', screen.open_book(), wide, books, device=device)
        settings['dark_mode'] = True
        sim.write_json(state / 'settings.json', sim.with_language(settings))
        sim.run(OUT / f'styles-{device}-page-dark.png', screen.open_book(), state, books, device=device)
        if color:
            sim.run(OUT / f'styles-{device}-details-dark.png', [*screen.open_book(), *screen.tap(600, 583)], state,
                    books, device=device)


def style_picker():
    """A long-press on the passage bar's Highlight: the style picker in the
    bar's place, with the colours on colour screens; on the colour screen a
    tap on Green saves a green highlight in the remembered style."""
    top, bottom, x1, x2 = 435, 435, 300, 1000
    for device in ('pw6', 'colorsoft'):
        screen = sim.Screen(*sim.DEVICES[device])
        books = sim.books(OUT / 'picker-books', 'selection.epub')
        state = sim.state(OUT / f'picker-{device}-state', books)
        steps = [*screen.open_book(), '--hold-drag', f'{x1},{top},{x2},{bottom}',
                 *screen.passage_highlight(top - 41, bottom + 33, hold=True)]
        sim.run(OUT / f'picker-{device}.png', steps, state, books, device=device)
        if device != 'colorsoft':
            continue
        # The colours fill the right 5/8 of the bar, inside its 1.2 mm inset.
        y = bottom + 33 + screen.mm(4.5) + screen.mm(11.5) / 2
        right = screen.mm(5) + min(screen.w - 2 * screen.mm(5), screen.mm(115)) - screen.mm(1.2)
        green = right - (right - screen.mm(5)) * 5 / 8 / 5 / 2
        sim.run(OUT / f'picker-{device}-saved.png', [*steps, *screen.tap(green, y)], state, books, device=device)
        records = [sim.read_json(p) for p in (state / 'annotations').glob('*.json') if 'records' not in sim.read_json(p)]
        assert [(r.get('style', 'highlight'), r.get('color')) for r in records] == [('highlight', 'green')], records
        assert sim.read_json(state / 'settings.json')['highlight'] == {'style': 'highlight', 'color': 'green'}


if __name__ == '__main__':
    main()
