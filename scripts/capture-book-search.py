#!/usr/bin/env python3
"""Simulator screenshots of search in book, using the original search fixture.

Run cargo build first. Outputs live in gitignored screenshots/book-search/.
Coordinates assume the 1272 x 1696 simulator screen.
"""
import sim

OUT = sim.out_dir('book-search')


def main():
    books = sim.books(OUT / 'books', 'search.epub')
    opening = ['--tap', '636,1560', '--tap', '165,500']
    menu = [*opening, '--tap', '636,848']
    search = [*menu, '--tap', '895,77']
    results = [*search, '--text', 'ada', '--edit', 'submit']
    opened = [*results, '--swipe', '900,1000,300,1000', '--tap', '600,1000']
    passage = [*opening, '--hold-drag', '190,297,500,297']
    fold = ['--tap', '1035,1625']
    bars_off = {'page_layout': {'bottom': {'on': False}, 'progress': 'off'}}
    scenes = {
        'reader': opening,
        'menu': menu,
        'keyboard': [*search, '--text', 'new york'],
        'results': results,
        'variants': [*search, '--text', 'привет', '--edit', 'submit'],
        'word-start': [*search, '--text', 'vin', '--edit', 'submit'],
        'no-result': [*search, '--text', 'absent phrase', '--edit', 'submit'],
        'opened': opened,
        'next': [*opened, '--tap', '500,1625'],
        # Hit 16 is under the bar, which folds; a swipe up from the bottom
        # edge unfolds it for hit 17, on the next page.
        'uncovered': [*opened, *['--tap', '500,1625'] * 6],
        'uncovered-next': [*opened, *['--tap', '500,1625'] * 6, '--swipe', '300,1690,300,1300', '--tap', '500,1625'],
        # The fold button folds the bar into the bottom bar's band; there
        # Show bar unfolds it and the folded › steps on, staying folded.
        'folded': [*opened, *fold],
        'unfolded': [*opened, *fold, '--tap', '1200,1670'],
        'folded-next': [*opened, *fold, '--tap', '722,1650'],
        # With the bottom bar and progress line off: a line on the bottom edge.
        'folded-bar-off': [*opened, *fold],
        'results-again': [*opened, '--tap', '635,1625'],
        'returned': [*opened, '--tap', '860,1625'],
        'passage': passage,
        'passage-search': [*passage, '--tap', '469,481'],
        'dictionary-search': [*opening, '--long-press', '190,297', '--tap', '778,1616'],
    }
    for name, steps in scenes.items():
        settings = bars_off if name == 'folded-bar-off' else None
        state = sim.state(OUT / (name + '-state'), books, settings=settings)
        sim.run(OUT / (name + '.png'), steps, state, books, quiet=False)
    print(OUT)


if __name__ == '__main__':
    main()
