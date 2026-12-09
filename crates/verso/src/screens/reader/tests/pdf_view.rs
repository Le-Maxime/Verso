//! PDF views: turning through parts and changing the view.

use super::*;

fn serve_pdf(r: &mut Reader, commands: &std::sync::mpsc::Receiver<Command>, parts: &[usize], cx: &mut EventCx) {
    while let Ok(command) = commands.try_recv() {
        if let Command::Page { generation, number, part, dark, .. } = command {
            let part = part.min(parts[number] - 1);
            let mut page = (*test_page(generation, number)).clone();
            (page.part, page.parts, page.dark) = (part, parts[number], dark);
            page.position = pdf::position(number, part);
            r.receive(Reply::Page(Arc::new(page)), cx);
        }
    }
}

#[test]
fn pdf_turns_step_through_parts_then_pages_in_each_view_forward_and_back() {
    use crate::document::Document;
    let theme = Theme::for_dpi(150);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/columns.pdf");
    for view in [pdf::View::Page, pdf::View::Width, pdf::View::Columns] {
        let view = PdfView { view, ..PdfView::default() };
        // Each page's part count in this view, from the document itself.
        let mut d =
            pdf::PdfDocument::open(&path, (600, 800), 150, &PageLayout::default(), Some(view.clone()), 0).unwrap();
        let parts: Vec<usize> = (0..d.page_count()).map(|n| d.parts(n).unwrap().len()).collect();
        assert_eq!(parts.iter().any(|&n| n > 1), view.view != pdf::View::Page, "{view:?}: {parts:?}");
        let order: Vec<(usize, usize)> =
            parts.iter().enumerate().flat_map(|(n, &count)| (0..count).map(move |k| (n, k))).collect();

        let (mut r, commands) = test_reader(&format!("pdf-turns-{:?}", view.view));
        // Only chapter starts flash.
        r.refresh = Refresh::new(0);
        let chapter = TocEntry { title: "Two".into(), level: 1, page: 1, position: pdf::position(1, 0), y: None };
        // Shows the first page (x = 0) or taps at x: what shows, and whether it flashed.
        let turn = |r: &mut Reader, x: i32| {
            let mut forced = vec![];
            let mut cx = EventCx {
                theme: &theme,
                screen: Rect::new(0, 0, 600, 800),
                now: Instant::now(),
                toast: &mut None,
                forced: &mut forced,
                needs_redraw: &mut false,
                swipe: &mut None,
                battery: None,
                dark: false,
                l10n: L10n::default(),
            };
            if x == 0 {
                let opened = Reply::Opened {
                    contents_pending: false,
                    generation: 1,
                    metadata: Default::default(),
                    toc: vec![chapter.clone()],
                    page_map: Default::default(),
                    pages: parts.len(),
                    current: 0,
                    part: 0,
                    lost: false,
                    pdf: Some(view.clone()),
                    flows: vec![],
                    starts: vec![],
                };
                r.receive(opened, &mut cx);
                r.receive(Reply::Page(Arc::new(Page { parts: parts[0], ..(*test_page(1, 0)).clone() })), &mut cx);
            } else {
                let p = crate::geom::Point::new(x, 400);
                r.on_gesture(Gesture::Down(p), &mut cx);
                r.on_gesture(Gesture::Tap(p), &mut cx);
            }
            serve_pdf(r, &commands, &parts, &mut cx);
            let page = r.shown.as_ref().unwrap();
            ((page.number, page.part), forced.iter().any(|u| u.mode == RefreshMode::Full))
        };
        let (shown, flashes): (Vec<_>, Vec<_>) =
            (0..order.len()).map(|i| turn(&mut r, if i == 0 { 0 } else { 550 })).unzip();
        assert_eq!(shown, order, "{view:?} forward");
        let starts: Vec<bool> = order.iter().map(|&spot| spot == (1, 0)).collect();
        assert_eq!(flashes[1..], starts[1..], "{view:?}: a chapter flashes on its first part only");
        let shown: Vec<_> = (1..order.len()).map(|_| turn(&mut r, 50).0).collect();
        let back: Vec<_> = order.iter().rev().skip(1).copied().collect();
        assert_eq!(shown, back, "{view:?} back");
        remove_store(&format!("pdf-turns-{:?}", view.view));
    }
}

#[test]
fn a_pdf_view_change_is_saved_and_lays_out_again_at_the_same_page_with_full() {
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("pdf-view-change");
    let width = PdfView { view: pdf::View::Width, ..PdfView::default() };
    r.saved_pdf_view(Some(width.clone()));
    let opened = |generation, part, view: &PdfView| Reply::Opened {
        contents_pending: false,
        generation,
        metadata: Default::default(),
        toc: vec![],
        page_map: Default::default(),
        pages: 5,
        current: 2,
        part,
        lost: false,
        pdf: Some(view.clone()),
        flows: vec![],
        starts: vec![],
    };
    let page = |generation, part, parts| {
        let mut page = (*test_page(generation, 2)).clone();
        (page.part, page.parts, page.position) = (part, parts, pdf::position(2, part));
        Arc::new(page)
    };
    test_cx(&theme, |cx| {
        r.receive(opened(1, 1, &width), cx);
        r.receive(Reply::Page(page(1, 1, 3)), cx);
    });
    let _ = commands.try_iter().count();
    // Page view: View → Page, the first segment.
    r.page_view(&theme);
    let Overlay::PageView(_) = &r.overlay else { panic!("the Page view sheet opens") };
    let segment = crate::geom::Point::new(
        theme.margin + theme.mm(32.0) + 4,
        r.screen.bottom() - theme.mm(PageViewSheet::HEIGHT_MM) + theme.mm(13.0) + theme.mm(5.5),
    );
    tap_at(&mut r, &theme, segment);
    let page_view = PdfView { view: pdf::View::Page, ..width };
    assert_eq!(r.pdf, Some(page_view.clone()));
    r.layout.debounce(Instant::now());
    test_cx(&theme, |cx| {
        r.on_tick(cx);
    });
    let sent: Vec<_> = commands.try_iter().collect();
    let [Command::Layout { generation: 2, position, pdf: Some(view), .. }, ..] = sent.as_slice() else {
        panic!("lays out again: {}", sent.len())
    };
    assert_eq!((position, view), (&pdf::position(2, 1), &page_view), "at the page shown, in the new view");
    // The book thread keeps the page; the part the view lacks is its first.
    let mut forced = vec![];
    let mut cx = EventCx {
        theme: &theme,
        screen: r.screen,
        now: Instant::now(),
        toast: &mut None,
        forced: &mut forced,
        needs_redraw: &mut false,
        swipe: &mut None,
        battery: None,
        dark: false,
        l10n: L10n::default(),
    };
    r.receive(opened(2, 0, &page_view), &mut cx);
    r.receive(Reply::Page(page(2, 0, 1)), &mut cx);
    assert_eq!(r.shown.as_ref().map(|p| (p.number, p.part)), Some((2, 0)));
    assert!(forced.iter().any(|u| u.mode == RefreshMode::Full), "{forced:?}");
    r.persistence.flush().unwrap();
    assert_eq!(r.store.book("book").pdf, Some(page_view), "saved through the position FIFO");
    remove_store("pdf-view-change");
}

#[test]
fn a_pdf_contrast_change_draws_the_page_again_with_full_without_a_layout() {
    let theme = Theme::for_dpi(150);
    let (mut r, commands) = test_reader("pdf-contrast-change");
    let width = PdfView { view: pdf::View::Width, ..PdfView::default() };
    let page = |contrast| {
        let mut page = (*test_page(1, 2)).clone();
        (page.part, page.parts, page.position, page.contrast) = (1, 3, pdf::position(2, 1), contrast);
        Arc::new(page)
    };
    let opened = |generation, view: &PdfView| Reply::Opened {
        contents_pending: false,
        generation,
        metadata: Default::default(),
        toc: vec![],
        page_map: Default::default(),
        pages: 5,
        current: 2,
        part: 1,
        lost: false,
        pdf: Some(view.clone()),
        flows: vec![],
        starts: vec![],
    };
    test_cx(&theme, |cx| {
        r.receive(opened(1, &width), cx);
        r.receive(Reply::Page(page(0)), cx);
    });
    let _ = commands.try_iter().count();
    // A view change lays out again (above); contrast alone doesn't.
    let darker = PdfView { contrast: 2, ..width };
    r.pdf_changed(darker.clone());
    assert!(r.layout.due().is_none() && !r.layout.running(), "no layout");
    let sent: Vec<_> = commands.try_iter().collect();
    assert!(
        matches!(sent.as_slice(), [Command::Contrast(2), Command::Page { generation: 1, number: 2, part: 1, .. }]),
        "{} commands",
        sent.len()
    );
    let (forced, _) = refreshes(&theme, |cx| r.receive(Reply::Page(page(2)), cx));
    assert_eq!(r.shown.as_ref().map(|p| p.contrast), Some(2));
    assert_eq!(forced.iter().map(|u| u.mode).collect::<Vec<_>>(), [RefreshMode::Full], "still flashes");
    r.persistence.flush().unwrap();
    assert_eq!(r.store.book("book").pdf, Some(darker.clone()));
    // While a layout is under way, contrast lays out again: that layout's
    // Opened carries the view it was sent with, which would undo it.
    let uncropped = PdfView { crop: false, ..darker };
    r.pdf_changed(uncropped.clone());
    r.layout.debounce(Instant::now());
    test_cx(&theme, |cx| {
        r.on_tick(cx);
    });
    assert!(matches!(commands.try_iter().last(), Some(Command::Layout { generation: 2, .. })));
    let lighter = PdfView { contrast: 1, ..uncropped.clone() };
    r.pdf_changed(lighter.clone());
    test_cx(&theme, |cx| r.receive(opened(2, &uncropped), cx));
    assert_eq!((r.contrast(), r.pdf.as_ref()), (1, Some(&lighter)));
    assert!(!commands.try_iter().any(|c| matches!(c, Command::Contrast(_))));
    remove_store("pdf-contrast-change");
}
