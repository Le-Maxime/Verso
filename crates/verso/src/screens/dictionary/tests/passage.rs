//! Passages: long text reaching the dictionaries and the online tabs, and
//! the passage bar beside the selection.

use super::*;

#[test]
fn long_text_reaches_the_dictionaries_and_is_never_cut() {
    let (root, store) = fixture();
    // Paclitaxel, with a space: over the length a long press takes for a word.
    let chemical = "(2α,4α,5β,7β,10β,13α)-4,10-Bis(acetyloxy)-13-{[(2R,3S)-3-(benzoylamino)-2-hydroxy-3-phenylpropanoyl]oxy}\
                    -1,7-dihydroxy-9-oxo-5,20-epoxytax-11-en-2-yl benzoate";
    let longest = format!("{chemical} {}", "x".repeat(QUERY_LIMIT - chemical.chars().count() - 1));
    let long = format!("{longest}x");
    let path = store.dictionary_dir().join("02");
    let mut idx = Vec::new();
    for word in [chemical, &long] {
        idx.extend_from_slice(word.as_bytes());
        idx.push(0);
        idx.extend_from_slice(&0u32.to_be_bytes());
        idx.extend_from_slice(&7u32.to_be_bytes());
    }
    fs::write(path.with_extension("idx"), &idx).unwrap();
    fs::write(path.with_extension("dict"), "Meaning").unwrap();
    let ifo = format!(
        "StarDict's dict ifo file\nversion=2.4.2\nbookname=Chemistry\nwordcount=2\nidxfilesize={}\nsametypesequence=m\n",
        idx.len()
    );
    fs::write(path.with_extension("ifo"), ifo).unwrap();
    let worker = Rc::new(Worker::new(store, Waker::new(|| {})));
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let card = |query: &str| {
        let mut lookup =
            Lookup::new(query, worker.clone(), &t, screen, None, Default::default(), Tabs::offline(Tab::Dictionary));
        wait(&mut lookup, &t, screen);
        lookup
    };
    let go = |lookup: &mut Lookup, tab| {
        lookup.place(&t);
        let p = lookup.tab_point(tab);
        tap(lookup, p, &t, screen);
        lookup.tabs.current()
    };
    let found = |lookup: &Lookup| matches!(lookup.state, State::Definition { .. });
    // From the book, and from a definition; only Wikipedia has a limit.
    for (word, wikipedia) in [(chemical, Tab::Wikipedia), (long.as_str(), Tab::Dictionary)] {
        let mut chained = card("boxes");
        chained.look_up_word(word.into(), None);
        wait(&mut chained, &t, screen);
        for mut lookup in [card(word), chained] {
            assert!(found(&lookup) && lookup.on_dictionary(), "{word}");
            assert_eq!(go(&mut lookup, Tab::Wikipedia), wikipedia, "{word}");
            assert_eq!(go(&mut lookup, Tab::Translate), Tab::Translate);
            assert_eq!(go(&mut lookup, Tab::Wikipedia) == Tab::Wikipedia, wikipedia == Tab::Wikipedia, "{word}");
            assert_eq!(go(&mut lookup, Tab::Dictionary), Tab::Dictionary);
            assert!(found(&lookup));
        }
    }
    // A miss offers the field only for text that fits it whole.
    let mut lookup = card(&longest);
    assert!(!found(&lookup) && lookup.edit_row());
    assert_eq!(lookup.field.value(), longest);
    cx(&t, screen, |cx| {
        lookup.start_editing();
        lookup.on_text_input(&TextInput::Insert("x".into()), cx);
    });
    assert_eq!(lookup.field.value(), longest, "typing stops at the limit");
    let mut lookup = card(&format!("{long}x"));
    assert!(!found(&lookup) && !lookup.edit_row());
    let heading = lookup.heading.center();
    tap(&mut lookup, heading, &t, screen);
    assert!(!lookup.keyboard.visible);
    capture(&mut lookup, &t, screen, "long-miss");
    go(&mut lookup, Tab::Translate);
    capture(&mut lookup, &t, screen, "long-passage");
    worker.flush().unwrap();
    drop(lookup);
    drop(worker);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn long_text_is_sent_nowhere_unless_its_tab_was_chosen() {
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let long = "字".repeat(QUERY_LIMIT + 1);
    for (tab, sent) in [(Tab::Dictionary, 0), (Tab::Wikipedia, 0), (Tab::Translate, 1)] {
        let server = online();
        let link = Arc::new(AtomicU64::new(2));
        let languages = Languages::for_test(None, Some("de"));
        let mut lookup = online_card(tab, &long, &server, &link, Duration::from_secs(5), languages, &t, screen);
        answered(&mut lookup, &t, screen);
        assert_eq!((lookup.tabs.current(), server.requests.lock().unwrap().len()), (tab, sent));
    }
}

#[test]
fn the_passage_bar_floats_beside_the_selection_on_every_screen() {
    for (w, h, dpi) in [(1272, 1696, 300), (1696, 1272, 300), (600, 800, 167), (800, 600, 167)] {
        let t = Theme::for_dpi(dpi);
        let screen = Rect::new(0, 0, w, h);
        let clearance = t.mm(4.5);
        let line = |y| Rect::new(w / 4, y, w / 2, t.mm(4.0));
        let upper = line(h / 4);
        let lower = line(h - t.mm(20.0));
        let longest = "x".repeat(QUERY_LIMIT);
        let whole = Rect::new(t.mm(4.0), t.mm(8.0), w - t.mm(8.0), h - t.mm(12.0));
        let mut text = crate::gfx::TextRenderer::new();
        for &l10n in crate::i18n::locales() {
            let bar = SelectionActions::new(&t, screen, upper, &longest, l10n);
            let wide: Vec<_> =
                bar.label_fits(&t, &mut text).into_iter().filter(|(_, needed, room)| needed > room).collect();
            assert!(wide.is_empty(), "{w}×{h} ({}): labels wider than their cells: {wide:?}", l10n.code());
        }
        for (selection, placement) in [(upper, "below"), (lower, "above"), (whole, "docked")] {
            let mut bar = SelectionActions::new(&t, screen, selection, &longest, L10n::default());
            let r = bar.rect();
            assert!(r.w <= t.mm(115.0) && r.w <= w - 2 * t.margin, "{w}×{h}");
            assert!(r.x >= t.margin && r.right() <= w - t.margin && r.y >= t.margin && r.bottom() <= h - t.margin);
            match placement {
                "below" => assert_eq!(r.y, selection.bottom() + clearance),
                "above" => assert_eq!(r.bottom(), selection.y - clearance),
                _ => assert_eq!(r.bottom(), h - t.margin),
            }
            if placement != "docked" {
                assert!(r.inset(-clearance + 1).intersect(&selection).is_none(), "the handles stay clear");
                assert!((r.center().x - selection.center().x).abs() <= 1, "centred on the passage");
            }
            let actions = [
                SelectionAction::Highlight,
                SelectionAction::Note,
                SelectionAction::Search,
                SelectionAction::Dictionary,
                SelectionAction::Wikipedia,
                SelectionAction::Translate,
                SelectionAction::Extend,
            ];
            for action in actions {
                let cell = bar.cell(action);
                assert!(cell.w >= t.target && cell.h >= t.target, "{w}×{h}: touch targets");
                let p = cell.center();
                bar.on_gesture(&Gesture::Down(p));
                assert_eq!(bar.on_gesture(&Gesture::Tap(p)), Some(action));
            }
            let outside = crate::geom::Point::new(r.x + r.w / 2, if r.y > h / 2 { t.mm(2.0) } else { h - t.mm(2.0) });
            assert_eq!(bar.on_gesture(&Gesture::Down(outside)), None);
            assert_eq!(bar.on_gesture(&Gesture::Tap(outside)), Some(SelectionAction::Dismiss));
            // A long-press is a slow tap, except on Highlight: there it asks
            // for the style picker while the finger is still down.
            let hold = |bar: &mut SelectionActions, p| {
                [Gesture::Down(p), Gesture::LongPress(p), Gesture::End(p)].map(|g| bar.on_gesture(&g))
            };
            let note = bar.cell(SelectionAction::Note).center();
            assert_eq!(hold(&mut bar, note), [None, None, Some(SelectionAction::Note)]);
            let highlight = bar.cell(SelectionAction::Highlight).center();
            assert_eq!(hold(&mut bar, highlight), [None, Some(SelectionAction::PickStyle), None]);
            // One tap in the picker saves: a style with the remembered
            // colour, a colour with the remembered style, the selected
            // ones too. A touch outside brings the bar back.
            use crate::annotations::{Color, Mark, Style};
            let mark = Mark { style: Style::Underline, color: Color::Blue };
            let tap = |bar: &mut SelectionActions, p| {
                bar.on_gesture(&Gesture::Down(p));
                bar.on_gesture(&Gesture::Tap(p))
            };
            for color in [false, true] {
                bar.pick_style(&t, mark, color);
                let picker = bar.picker().unwrap();
                let rects: Vec<_> = Style::ALL
                    .iter()
                    .map(|&s| picker.style_rect(s))
                    .chain(Color::ALL.iter().filter_map(|&c| picker.color_rect(c)))
                    .collect();
                assert_eq!(rects.len(), if color { 8 } else { 3 });
                for s in &rects {
                    assert!(s.w >= t.target && s.h >= t.target, "{w}×{h}: touch targets");
                    assert!(s.intersect(&r) == Some(*s), "{w}×{h}: in the bar's place");
                }
                let mut picks = vec![
                    (picker.style_rect(Style::Strikethrough), Mark { style: Style::Strikethrough, ..mark }),
                    (picker.style_rect(Style::Underline), mark),
                ];
                if color {
                    picks.push((picker.color_rect(Color::Green).unwrap(), Mark { color: Color::Green, ..mark }));
                    picks.push((picker.color_rect(Color::Blue).unwrap(), mark));
                }
                for (segment, picked) in picks {
                    bar.pick_style(&t, mark, color);
                    assert_eq!(tap(&mut bar, segment.center()), Some(SelectionAction::HighlightAs(picked)));
                }
                // Coloured swatches never go out as black-and-white Fast.
                let mut canvas = Canvas::new(w as u32, h as u32);
                let (mut text, mut icons, mut hints) = (TextRenderer::new(), IconRenderer::default(), vec![]);
                bar.draw(&mut DrawCx::english(&mut canvas, &mut text, &mut icons, &t, &mut hints));
                assert!(hints.iter().all(|u| u.mode != crate::platform::RefreshMode::Fast));
                assert_eq!(tap(&mut bar, outside), None);
                assert!(bar.picker().is_none());
                assert_eq!(tap(&mut bar, highlight), Some(SelectionAction::Highlight));
            }
        }
        // One character more: too long for Wikipedia, so Wiki ignores taps.
        let mut bar = SelectionActions::new(&t, screen, upper, &format!("{longest}x"), L10n::default());
        for (action, works) in [
            (SelectionAction::Dictionary, true),
            (SelectionAction::Wikipedia, false),
            (SelectionAction::Translate, true),
        ] {
            let p = bar.cell(action).center();
            bar.on_gesture(&Gesture::Down(p));
            assert_eq!(bar.on_gesture(&Gesture::Tap(p)), works.then_some(action));
        }
        {
            let mut canvas = Canvas::new(w as u32, h as u32);
            canvas.fill(crate::ui::theme::PAPER);
            let (mut text, mut icons) = (TextRenderer::new(), IconRenderer::default());
            bar.draw(&mut DrawCx::english(&mut canvas, &mut text, &mut icons, &t, &mut vec![]));
            save_capture(&canvas, w, h, "passage-bar-long");
            let style = t.caption.weight(Weight::SemiBold);
            for (label, action) in
                [("Highlight", SelectionAction::Highlight), ("Translate", SelectionAction::Translate)]
            {
                assert!(text.width(label, style) <= (bar.cell(action).w - t.mm(1.0)) as f32, "{w}×{h}: {label} is cut");
            }
        }
        // Drawn: the primary cell is ink, with its label in paper.
        let mut bar = SelectionActions::new(&t, screen, upper, &longest, L10n::default());
        let mut canvas = Canvas::new(w as u32, h as u32);
        canvas.fill(crate::ui::theme::PAPER);
        let (mut text, mut icons, mut hints) = (TextRenderer::new(), IconRenderer::default(), vec![]);
        bar.draw(&mut DrawCx::english(&mut canvas, &mut text, &mut icons, &t, &mut hints));
        let gray = |canvas: &Canvas, p: crate::geom::Point| canvas.gray_data()[(p.y * w + p.x) as usize];
        let highlight = bar.cell(SelectionAction::Highlight);
        assert_eq!(
            gray(&canvas, crate::geom::Point::new(highlight.x + 3, highlight.center().y)),
            crate::ui::theme::INK_FILL
        );
        let shadow = crate::geom::Point::new(bar.rect().center().x, bar.rect().bottom() + t.mm(0.5));
        assert_eq!(gray(&canvas, shadow), crate::ui::theme::SHADOW);
        save_capture(&canvas, w, h, "passage-bar");
        let note = bar.cell(SelectionAction::Note).center();
        bar.on_gesture(&Gesture::Down(note));
        let mut pressed = vec![];
        bar.draw(&mut DrawCx::english(&mut canvas, &mut text, &mut icons, &t, &mut pressed));
        assert!(pressed.iter().any(|u| u.mode == crate::platform::RefreshMode::Fast && u.rect.contains(note)));
    }
}

fn save_capture(canvas: &Canvas, w: i32, h: i32, name: &str) {
    let Some(folder) = std::env::var_os("VERSO_DICTIONARY_CAPTURES") else { return };
    let folder = std::path::PathBuf::from(folder);
    fs::create_dir_all(&folder).unwrap();
    image::save_buffer(
        folder.join(format!("{w}x{h}-{name}.png")),
        canvas.gray_data(),
        w as u32,
        h as u32,
        image::ColorType::L8,
    )
    .unwrap();
}
