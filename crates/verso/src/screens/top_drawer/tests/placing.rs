//! Drawer layouts: grids per device and orientation, tile counts, the
//! in-book header and tile labels that fit.

use super::*;

fn rows(l: &DrawerLayout) -> Vec<Vec<Rect>> {
    let mut rows: Vec<Vec<Rect>> = Vec::new();
    for &r in &l.tiles {
        match rows.last_mut() {
            Some(row) if row[0].y == r.y => row.push(r),
            _ => rows.push(vec![r]),
        }
    }
    rows
}

fn check_layout(t: &Theme, l: &DrawerLayout, screen: Rect) {
    let last_divider = *l.dividers.last().unwrap();
    for (i, a) in l.tiles.iter().enumerate() {
        assert!(a.x >= l.status.x && a.right() <= l.status.right(), "{a:?} inside the margins");
        assert!(a.y > last_divider && a.bottom() < l.handle.y, "{a:?} between divider and handle");
        assert_eq!(a.h, t.mm(13.4));
        for b in &l.tiles[i + 1..] {
            assert!(a.intersect(b).is_none(), "{a:?} overlaps {b:?}");
        }
    }
    for row in rows(l) {
        let (min, max) = (row.iter().map(|r| r.w).min().unwrap(), row.iter().map(|r| r.w).max().unwrap());
        assert!(max - min <= 1, "equal tiles in a row: {row:?}");
        assert_eq!(row.first().unwrap().x, l.status.x, "rows start at the margin");
        assert!((row.last().unwrap().right() - l.status.right()).abs() <= 1, "rows end at the margin");
    }
    for s in &l.sliders {
        assert!(s.y > l.dividers[0] && s.bottom() < last_divider);
    }
    assert_eq!(l.panel.y, screen.y);
    assert!(l.panel.bottom() <= screen.bottom());
    assert!(l.handle.bottom() < l.panel.bottom());
    assert_eq!(l.handle.center().x, screen.center().x);
}

#[test]
fn paperwhite_portrait_grids_have_the_same_height() {
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let seven = DrawerLayout::new(&t, screen, 2, 7, false, false);
    check_layout(&t, &seven, screen);
    let h = mm(&t, seven.panel.h);
    assert!((62.0..=66.0).contains(&h), "about 65 mm, not {h}");
    assert!(seven.panel.h * 2 < screen.h, "over half the page stays visible below");
    let r7 = rows(&seven);
    assert_eq!(r7.iter().map(Vec::len).collect::<Vec<_>>(), [4, 3]);
    assert!(r7[1][0].w > r7[0][0].w, "the second row has three wider tiles");
    // Stacked sliders, about 8.5 mm apart.
    assert_eq!(seven.sliders.len(), 2);
    assert_eq!(seven.sliders[0].x, seven.sliders[1].x);
    let pitch = mm(&t, seven.sliders[1].y - seven.sliders[0].y);
    assert!((8.0..=9.0).contains(&pitch), "{pitch}");
    assert_eq!(seven.dividers.len(), 2);
    assert!((7.5..=8.6).contains(&mm(&t, seven.dividers[0])), "status strip about 8 mm");
}

#[test]
fn paperwhite_landscape_puts_sliders_side_by_side_and_tiles_in_one_row() {
    let t = Theme::for_dpi(300);
    for screen in [Rect::new(0, 0, 1696, 1272), Rect::new(0, 0, 1648, 1236)] {
        let l = DrawerLayout::new(&t, screen, 2, 7, false, false);
        check_layout(&t, &l, screen);
        assert_eq!(rows(&l).len(), 1, "7 tiles in one row on {screen:?}");
        assert!(mm(&t, l.tiles[0].w) >= MIN_ROW_TILE_MM);
        assert_eq!(l.sliders[0].y, l.sliders[1].y, "light and warmth side by side");
        assert!(l.sliders[0].right() < l.sliders[1].x);
        let h = mm(&t, l.panel.h);
        assert!((36.0..=41.0).contains(&h), "about 40 mm, not {h}");
        assert!(l.panel.h * 2 < screen.h, "less than half height on {screen:?}");
    }
    // Without warmth, light takes the whole row.
    let screen = Rect::new(0, 0, 1696, 1272);
    let l = DrawerLayout::new(&t, screen, 1, 7, false, false);
    assert_eq!(l.sliders.len(), 1);
    assert_eq!(l.sliders[0].w, l.status.w);
}

#[test]
fn small_screens_scale_and_narrow_landscape_rows_wrap() {
    let t = Theme::for_dpi(167);
    let portrait = Rect::new(0, 0, 600, 800);
    let l = DrawerLayout::new(&t, portrait, 2, 7, false, false);
    check_layout(&t, &l, portrait);
    assert_eq!(rows(&l).iter().map(Vec::len).collect::<Vec<_>>(), [4, 3]);
    assert!(l.panel.h * 100 / portrait.h < 60, "{}", l.panel.h);
    let landscape = Rect::new(0, 0, 800, 600);
    let seven = DrawerLayout::new(&t, landscape, 2, 7, false, false);
    check_layout(&t, &seven, landscape);
    assert_eq!(rows(&seven).len(), 2, "seven tiles on 6\" landscape are under 17 mm wide: wrap to 4 + 3");
    assert_eq!(rows(&seven).iter().map(Vec::len).collect::<Vec<_>>(), [4, 3]);
    assert!(seven.panel.h * 100 / landscape.h < 65);
    // 6" at 300 dpi.
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1072, 1448);
    let p300 = DrawerLayout::new(&t, screen, 1, 7, false, false);
    check_layout(&t, &p300, screen);
    assert_eq!(rows(&p300).iter().map(Vec::len).collect::<Vec<_>>(), [4, 3]);
}

#[test]
fn scribe_portrait_keeps_the_tiles_in_one_row() {
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1860, 2480);
    let l = DrawerLayout::new(&t, screen, 2, 7, false, false);
    check_layout(&t, &l, screen);
    assert_eq!(rows(&l).len(), 1, "7 tiles in one row on 10.2\"");
    assert!(mm(&t, l.tiles[0].w) >= MIN_ROW_TILE_MM);
    assert!(l.panel.h * 100 / screen.h < 25, "{}", l.panel.h);
    // Paperwhite portrait balances into 4 + 3.
    let l = DrawerLayout::new(&t, Rect::new(0, 0, 1272, 1696), 2, 7, false, false);
    assert_eq!(rows(&l).iter().map(Vec::len).collect::<Vec<_>>(), [4, 3]);
}

#[test]
fn no_frontlight_reading_leaves_out_the_slider_rows() {
    let t = Theme::for_dpi(300);
    let screen = Rect::new(0, 0, 1272, 1696);
    let none = DrawerLayout::new(&t, screen, 0, 7, false, false);
    check_layout(&t, &none, screen);
    assert!(none.sliders.is_empty());
    assert_eq!(none.dividers.len(), 1);
    assert!(none.panel.h < DrawerLayout::new(&t, screen, 1, 7, false, false).panel.h);
}

#[test]
fn every_tile_count_fits_and_makes_room_for_the_rotation_panel() {
    for (dpi, screen) in [
        (300, Rect::new(0, 0, 1272, 1696)),
        (300, Rect::new(0, 0, 1696, 1272)),
        (300, Rect::new(0, 0, 1072, 1448)),
        (300, Rect::new(0, 0, 1448, 1072)),
        (167, Rect::new(0, 0, 600, 800)),
        (167, Rect::new(0, 0, 800, 600)),
    ] {
        let t = Theme::for_dpi(dpi);
        let picker = RotationPicker::size(&t);
        for (book, n) in [false, true].into_iter().flat_map(|b| (1..=MAX_DRAWER_TILES).map(move |n| (b, n))) {
            let at = format!("{screen:?} book {book}, {n} tiles");
            let mut l = DrawerLayout::new(&t, screen, 2, n, book, false);
            // With the sensor's Auto-rotate row, as `TopDrawer::place` grows it.
            l.rotation.h = l.rotation.h.max(RotationPanel::height(&t, true));
            check_layout(&t, &l, screen);
            let sizes: Vec<usize> = rows(&l).iter().map(Vec::len).collect();
            assert_eq!(sizes.iter().sum::<usize>(), n, "{at}");
            let most = if screen.w > screen.h { 2 } else { 3 };
            assert!(sizes.len() <= most && sizes[0] >= *sizes.last().unwrap(), "{at}: {sizes:?}");
            assert!(sizes[0] - sizes.last().unwrap() <= 1, "{at}: balanced rows {sizes:?}");
            let closed = l.clone();
            l.show_rotation(true, screen);
            assert!(l.rotation.h >= picker.1 && l.rotation.bottom() < l.handle.y, "{at}");
            assert!(l.handle.bottom() < l.panel.bottom() && l.panel.bottom() <= screen.bottom(), "{at}");
            if sizes.len() == 1 && closed.tiles[0].h < picker.1 {
                assert!(l.panel.h > closed.panel.h, "{at}: one row grows the drawer");
            }
            for &l10n in crate::i18n::locales() {
                let panel = RotationPanel::new(&t, l.rotation, Orientation::Portrait, Some(AutoRotate::All), l10n);
                let (p, (modes, label)) = (panel.picker.rect(), panel.auto.unwrap());
                assert!(l.rotation.contains_rect(&p), "{at}");
                assert!(panel.title.w > 0 && panel.hint.w > 0 && label.w > 0, "{at}");
                let mut text = TextRenderer::new();
                assert!(
                    text.width(&rotation_picker::auto(l10n), t.body) <= label.w as f32,
                    "{at} [{}]: label overflows",
                    l10n.code()
                );
                for (mode, seg) in AutoRotate::ALL.iter().zip(modes.segments()) {
                    let label = format::auto_rotate_label(*mode, l10n);
                    assert!(
                        Segmented::label_fits(&t, &mut text, &label, seg),
                        "{at} [{}]: {label:?} doesn't fit {}x{}",
                        l10n.code(),
                        seg.w,
                        seg.h
                    );
                }
                let m = modes.rect();
                assert!(
                    l.rotation.contains_rect(&m) && m.y >= p.bottom() && m.h >= t.target,
                    "{at}: modes below the picker"
                );
            }
            l.show_rotation(false, screen);
            assert_eq!(l, closed, "{at}");
        }
    }
}

#[test]
fn in_book_drawer_header_geometry_and_actions_in_portrait_landscape_and_small() {
    let book = || Some(TopDrawerBook { title: "Ender's Game".into(), searchable: true });
    for (dpi, screen, orientation, head_range) in [
        (300, Rect::new(0, 0, 1272, 1696), Orientation::Portrait, 11.0..=12.0),
        (300, Rect::new(0, 0, 1696, 1272), Orientation::Landscape, 9.3..=10.0),
        (167, Rect::new(0, 0, 600, 800), Orientation::Portrait, 11.0..=12.0),
    ] {
        let t = Theme::for_dpi(dpi);
        let mut d = TopDrawer::new(
            &t,
            screen,
            orientation,
            false,
            Some(LIGHT),
            LightRange::default(),
            net(Some(true), false),
            LEGACY_DRAWER_TILES.to_vec(),
            book(),
            Instant::now(),
            crate::i18n::L10n::english(),
        );
        check_layout(&t, d.layout(), screen);
        let head_mm = mm(&t, d.layout().status.h);
        assert!(head_range.contains(&head_mm), "{screen:?}: head {head_mm} mm");
        assert!(d.layout().ssh_note.is_none());
        let back = d.back_rect().expect("back button");
        let search = d.search_rect().expect("search button");
        assert!(back.right() < search.x && search.right() < d.layout().status.right());
        assert!(back.y >= 0 && back.bottom() <= d.layout().dividers[0]);
        assert!(search.y >= 0 && search.bottom() <= d.layout().dividers[0]);
        assert_eq!(tap(&mut d, back.center()), Some(DrawerEvent::CloseBook));
        assert_eq!(tap(&mut d, search.center()), Some(DrawerEvent::Search));
        // Over half the page stays visible in Paperwhite portrait and landscape.
        if dpi == 300 {
            assert!(d.rect().h * 2 < screen.h, "{screen:?}: panel {}", d.rect().h);
        }
        // Enabling SSH in developer mode adds the compact subline below the header.
        let before_h = d.rect().h;
        d.set_net(&t, net(Some(true), true), Instant::now());
        let note = d.layout().ssh_note.expect("SSH subline appears while running");
        assert!(note.y >= d.layout().status.bottom() && note.bottom() <= d.layout().dividers[0]);
        assert!(d.rect().h > before_h);
        // Drawing succeeds cleanly with book header, battery, clock, and SSH subline.
        let mut canvas = Canvas::new(screen.w as u32, screen.h as u32);
        let (mut text, mut icons, mut hints) = (TextRenderer::new(), IconRenderer::default(), Vec::new());
        let mut cx = DrawCx::english(&mut canvas, &mut text, &mut icons, &t, &mut hints);
        cx.battery = Some(crate::platform::Battery { percent: 82, charging: false });
        d.draw(&mut cx);
    }
    // A comic has nothing to search.
    let t = Theme::for_dpi(300);
    let comic = TopDrawer::new(
        &t,
        Rect::new(0, 0, 1272, 1696),
        Orientation::Portrait,
        false,
        Some(LIGHT),
        LightRange::default(),
        net(Some(true), false),
        LEGACY_DRAWER_TILES.to_vec(),
        Some(TopDrawerBook { title: "Saga 12".into(), searchable: false }),
        Instant::now(),
        crate::i18n::L10n::english(),
    );
    assert!(comic.back_rect().is_some() && comic.search_rect().is_none());
    // Home/Library drawer has no back/search buttons.
    let (_, home) = drawer(net(Some(true), false));
    assert!(home.back_rect().is_none() && home.search_rect().is_none());
}

#[test]
fn tile_labels_fit_across_devices() {
    let mut text = TextRenderer::new();
    for (name, dpi, screen) in [
        ("pw5-l", 300, Rect::new(0, 0, 1648, 1236)),
        ("pw6-l", 300, Rect::new(0, 0, 1696, 1272)),
        ("pw6-p", 300, Rect::new(0, 0, 1272, 1696)),
        ("basic-167-p", 167, Rect::new(0, 0, 600, 800)),
        ("basic-167-l", 167, Rect::new(0, 0, 800, 600)),
        ("basic-300-p", 300, Rect::new(0, 0, 1072, 1448)),
        ("basic-300-l", 300, Rect::new(0, 0, 1448, 1072)),
    ] {
        let t = Theme::for_dpi(dpi);
        let d = TopDrawer::new(
            &t,
            screen,
            if screen.w > screen.h { Orientation::Landscape } else { Orientation::Portrait },
            false,
            Some(LIGHT),
            LightRange::default(),
            // Eight: the narrowest tiles there can be.
            NetState { bluetooth: Some(false), ..net(Some(true), false) },
            LEGACY_DRAWER_TILES.to_vec(),
            None,
            Instant::now(),
            crate::i18n::L10n::english(),
        );
        let title_style = t.small.weight(Weight::SemiBold);
        let sub_style = t.caption;
        // The narrowest tiles, at whichever count makes them (a full row).
        let min_tile_w = (1..=MAX_DRAWER_TILES)
            .flat_map(|n| DrawerLayout::new(&t, screen, 2, n, false, false).tiles)
            .map(|r| r.w)
            .min()
            .unwrap();
        let inner = (min_tile_w - 2 * t.mm(1.2)) as f32;
        for &l10n in crate::i18n::locales() {
            for tile in Tile::ALL {
                let (_, _, title, _) = d.tile_view(tile, l10n);
                let w = text.width(&title, title_style);
                assert!(
                    w <= inner,
                    "{name} [{}] title {title:?} width {w} > inner {inner} (tile {min_tile_w}px)",
                    l10n.code()
                );
            }
        }
        for sub in [
            "Turning off…",
            "Unavailable",
            "Checking…",
            "Clear screen",
            "All options",
            "Landscape",
            "Portrait",
            "Now",
            "To Kindle",
            "Problems",
            "RAM & CPU",
            "In 3 seconds",
        ] {
            let w = text.width(sub, sub_style);
            assert!(w <= inner, "{name} sub {sub:?} width {w} > inner {inner} (tile {min_tile_w}px)");
        }
    }
}
