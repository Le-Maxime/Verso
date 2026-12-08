//! Worker replies and the requests that lead to them: `receive` handles
//! each reply and `report_error` shows what failed; `display` and
//! `show_preview` put a page on screen. Layouts: `send_layout`,
//! `close_text`, `layout_landed`, `trying_text`, `layout_notice`. Pages:
//! `prefetch`, `neighbour`, `is_target`, `target_shown`, `request_target`.
use super::draw::same_pixels;
use super::*;

impl Reader {
    pub fn receive(&mut self, reply: Reply, cx: &mut EventCx) {
        match reply {
            reply @ Reply::Resolved { generation, preview, revision, .. } if generation == self.cache.generation => {
                let current = if preview {
                    revision == self.annotations.import_id
                } else {
                    revision == self.annotations.revision
                };
                let bookmarked = self.page_bookmarked();
                if current && self.annotations.receive(reply) {
                    if !preview {
                        // Pages painted under another revision are rendered
                        // again only where highlights were or now are; the
                        // others would come back with the same pixels.
                        let annotations = &self.annotations;
                        let stale = |p: &Page| {
                            p.annotation_revision != annotations.painted
                                && (!p.annotations.is_empty()
                                    || !p.painted.is_empty()
                                    || annotations.highlighted(p.number))
                        };
                        self.cache.evict(stale);
                        let shown = self.shown.as_ref().is_some_and(|p| {
                            p.generation == self.cache.generation
                                && self.is_target(p)
                                && p.dark == self.dark
                                && !stale(p)
                        });
                        if !shown && self.cache.get(self.target, self.target_part).is_none() {
                            self.annotations.paint_pending = true;
                            self.request_target();
                        }
                        self.prefetch();
                    }
                    if let Overlay::Highlights(view) = &mut self.overlay {
                        let numbering = PageNumbering {
                            map: &self.page_map,
                            mode: self.settings.page_numbers(),
                            hidden: Hidden::none(),
                        };
                        view.refresh_keep(&self.annotations, numbering);
                    }
                    self.redraw_for_annotations(bookmarked, cx);
                }
            }
            Reply::Selection { request, result } if self.highlight_pending == Some(request) => {
                self.highlight_pending = None;
                match result {
                    Ok(Some(found)) if self.hit_shown(request, &found.range.start) => {
                        self.show_hit(request, found.rects);
                        cx.redraw();
                    }
                    // Not on screen yet: keep it for when its page arrives.
                    Ok(Some(found)) if request.generation == self.cache.generation && !self.layout.running() => {
                        self.highlight_found = Some((request, found.range.start, found.rects));
                    }
                    Ok(_) => {}
                    Err(message) => log::warn!("search highlight: {message}"),
                }
            }
            Reply::Selection { request, result } => {
                let context = self.selection_context();
                self.selection.receive(request, result, context, &self.worker, cx);
                self.selection_released(cx);
            }
            Reply::Jumped { jump, page } if page.generation == self.cache.generation => {
                if jump == self.jump {
                    self.jump = 0;
                    self.jump_destination = None;
                    self.target = page.number;
                    self.target_part = page.part;
                }
                let dark_ok = page.dark == self.dark;
                let current = page.contrast == self.contrast() && dark_ok;
                if current {
                    self.cache.insert(page.clone(), (self.target, self.target_part));
                }
                if self.is_target(&page) {
                    if dark_ok {
                        self.display(page, cx);
                    } else if let Some(cached) = self.cache.get(self.target, self.target_part) {
                        self.display(cached, cx);
                    }
                    if !current {
                        self.request_target();
                    }
                }
            }
            Reply::Link { request, result } => self.link_arrived(request, result, cx),
            Reply::Image { request, result } => self.image_arrived(request, result, cx),
            Reply::Located { request, found } if self.pill_lookup(request) => self.pill_located(request, found, cx),
            Reply::Located { request, found } => self.offer_located(request, found, cx),
            Reply::Opening { request, result } => {
                let chapter =
                    reader::chapter(&self.toc, request.page).map(|i| self.toc[i].title.clone()).unwrap_or_default();
                let before = self.annotations.bookmarked(request.page);
                if let Some(message) = self.annotations.receive_opening(request, result, self.cache.generation, chapter)
                {
                    cx.toast(message, None);
                }
                if self.annotations.bookmarked(request.page) != before {
                    self.mark_changed();
                }
                cx.redraw();
            }
            Reply::Search { request, result } => {
                if self.search.receive(request, result)
                    && (matches!(self.overlay, Overlay::Search(_)) || self.search_bar.is_some())
                    && (!self.search.running() || self.search_redraw.is_none_or(|t| cx.now >= t))
                {
                    // Bounded e-ink updates while hits stream in; the final reply always shows.
                    self.search_redraw = Some(cx.now + Duration::from_secs(1));
                    cx.redraw();
                }
            }
            Reply::Opened { generation, metadata, toc, page_map, pages, current, part, lost, pdf, flows, starts }
                if generation == self.cache.generation =>
            {
                self.metadata = metadata;
                // Untitled books (common for PDFs) show their file name, as
                // in the library, rather than the bars' "Book".
                if self.metadata.title.trim().is_empty()
                    && let Some(path) = &self.book_path
                {
                    self.metadata.title = file_title(path);
                }
                self.toc = toc;
                self.bars.ticks = None;
                // None yet (a PDF has none to build): asked for once reading
                // pauses. Empty although built first: the book has none.
                let unbuilt = page_map.is_empty() && pdf.is_none();
                self.map_none |= unbuilt && self.map_first;
                self.map_wanted = (unbuilt && !self.map_none).then_some(generation);
                self.map_at = None;
                self.page_map = page_map;
                self.pages = pages.max(1);
                self.bars.flows = flows;
                self.bars.starts = starts;
                self.pdf = pdf;
                self.rebuild_hidden();
                // The crop computed on first open, or a view the book thread
                // corrected: saved in order with positions.
                if let Some(view) = &self.pdf
                    && self.saved_pdf.as_ref() != Some(view)
                {
                    self.saved_pdf = Some(view.clone());
                    self.persistence.save_pdf_view(view.clone());
                }
                // Not lost progress: a KOReader position that doesn't fit.
                if lost && generation == self.bars.opened && self.offer.saved_from_koreader() {
                    cx.toast(offer::LOST, None);
                }
                self.offer_locate(cx);
                self.annotations.resolve(generation, &self.worker);
                self.target = current.min(self.pages - 1);
                self.target_part = part;
                if matches!(self.overlay, Overlay::Contents(_)) {
                    self.open_contents(cx.theme);
                    cx.redraw();
                } else if let Overlay::Highlights(view) = &mut self.overlay {
                    let numbering = PageNumbering {
                        map: &self.page_map,
                        mode: self.settings.page_numbers(),
                        hidden: Hidden::none(),
                    };
                    view.refresh_keep(&self.annotations, numbering);
                    cx.redraw();
                } else if matches!(self.overlay, Overlay::Menu(_)) {
                    cx.redraw();
                }
            }
            Reply::TextMap { generation, map } if generation == self.bars.opened => {
                self.bars.text = Some(map);
                self.bars.ticks = None;
                self.rebuild_hidden();
                if matches!(self.overlay, Overlay::Contents(_))
                    && self.bars.text.as_ref().is_some_and(|t| t.has_non_linear_flows)
                {
                    self.open_contents(cx.theme);
                    cx.redraw();
                }
                let has_hidden = !self.bars.hidden.is_empty();
                if has_hidden {
                    self.save_pending = true;
                }
                // Time left, ticks and (with hidden ranges) percentage can now show;
                // the first page is often up already.
                let layout = &self.settings.page_layout;
                let uses = |bar: &crate::page_layout::Bar| {
                    bar.on
                        && bar.slots.iter().flatten().any(|i| {
                            matches!(
                                i,
                                crate::page_layout::BarItem::TimeLeftChapter
                                    | crate::page_layout::BarItem::TimeLeftBook
                            ) || (has_hidden && *i == crate::page_layout::BarItem::Percent)
                        })
                };
                let bars_need = uses(&layout.top)
                    || uses(&layout.bottom)
                    || layout.progress != crate::page_layout::ProgressLine::Off
                    || (has_hidden && matches!(self.overlay, Overlay::Menu(_)));
                if self.shown.is_some() && bars_need {
                    cx.redraw();
                }
            }
            Reply::PageMap { generation, map } if generation == self.cache.generation => {
                self.map_none = map.is_empty();
                self.page_map = map;
                // Book pages turned on since the layout was asked for.
                if self.shown.is_some() && self.settings.shows_book_pages() {
                    cx.redraw();
                }
            }
            // Drawn before a contrast or polarity change: only the page wanted now is drawn again.
            Reply::Page(page)
                if page.generation == self.cache.generation
                    && (page.contrast != self.contrast() || page.dark != self.dark) =>
            {
                if self.is_target(&page)
                    && !self.pending_turn
                    && self.cache.get(self.target, self.target_part).is_none()
                    && self.cache.request(page.number, page.part)
                {
                    self.worker.send(Command::Page {
                        generation: page.generation,
                        number: page.number,
                        part: page.part,
                        dark: self.dark,
                        prefetch: false,
                    });
                }
            }
            Reply::Page(page)
                if page.generation == self.cache.generation
                    && (self.annotations.service.is_none()
                        || self.annotations.resolving
                        || page.annotation_revision == self.annotations.painted) =>
            {
                self.cache.insert(page.clone(), (self.target, self.target_part));
                if self.is_target(&page) && !self.pending_turn {
                    self.annotations.paint_pending = false;
                    self.display(page, cx);
                }
            }
            // Painted under a resolution since replaced: asked for again if
            // wanted now, and never left in `requested`.
            Reply::Page(page) if page.generation == self.cache.generation => {
                self.cache.failed(page.number);
                if page.number == self.target && !self.pending_turn && self.cache.request(page.number, page.part) {
                    self.worker.send(Command::Page {
                        generation: page.generation,
                        number: page.number,
                        part: page.part,
                        dark: self.dark,
                        prefetch: false,
                    });
                }
            }
            // Dropped for a newer turn or a jump: the target (turned back
            // to) is asked for now, and a neighbour of the page on screen
            // too; otherwise the next prefetch asks again.
            Reply::PrefetchDropped { generation, number, part } if generation == self.cache.generation => {
                self.cache.dropped(number, part);
                if number == self.target && !self.pending_turn {
                    self.request_target();
                } else if !self.pending_turn
                    && self.jump == 0
                    && !self.layout.running()
                    && self.shown.as_ref().is_some_and(|p| p.generation == generation && self.is_target(p))
                {
                    self.prefetch();
                }
            }
            Reply::PageFailed { generation, number, message } if generation == self.cache.generation => {
                self.cache.failed(number);
                log::error!("page {}: {message}", number + 1);
                // A speculative failure must not abandon another pending turn.
                if number == self.target {
                    self.target_shown();
                    self.turn_pending = false;
                    self.pending_turn = false;
                    // Over a page still shown, the toast is enough: reading goes on.
                    if self.shown.is_none() {
                        self.error = Some(message.clone());
                        self.opening_dots.stop();
                    }
                    self.report_error(message, cx);
                }
            }
            Reply::Preview(page) if page.generation == self.cache.generation && self.layout.trying() => {
                self.show_preview(page, cx);
            }
            Reply::Error { generation, message } if generation == 0 || generation == self.cache.generation => {
                log::error!("{message}");
                let dropped = self.offer.abandon();
                self.offer_dropped(dropped);
                self.error = Some(message.clone());
                // A failed layout drops the resolution it would have started.
                self.annotations.resolving = false;
                self.opening_notice_at = None;
                self.opening_dots.stop();
                self.layout = LayoutState::Idle { trying: self.layout.trying() };
                self.pending_position = None;
                self.jump = 0;
                self.jump_destination = None;
                self.turn_pending = false;
                self.pending_turn = false;
                self.target_shown();
                if self.shown.is_none() {
                    cx.refresh(self.screen, RefreshMode::Ui);
                }
                self.report_error(message, cx);
            }
            _ => {}
        }
    }
    /// A toast over the page; without one, `draw` shows the error itself.
    fn report_error(&self, message: String, cx: &mut EventCx) {
        if self.shown.is_some() {
            cx.toast(message, None);
        } else {
            cx.redraw();
        }
    }
    pub(super) fn display(&mut self, page: Arc<Page>, cx: &mut EventCx) {
        let layout_changed = self.layout.running();
        // The full layout after closing the Text sheet: usually the same
        // pixels as the preview on screen, which then stays without a flash.
        let finalized = matches!(self.layout, LayoutState::Finalizing { .. });
        let unchanged = finalized && self.shown.as_ref().is_some_and(|shown| same_pixels(shown, &page));
        let queued = match &mut self.layout {
            LayoutState::Finalizing { pending_step } => pending_step.take(),
            _ => None,
        };
        let different = self
            .shown
            .as_ref()
            .is_none_or(|p| p.generation != page.generation || (p.number, p.part) != (page.number, page.part));
        if !different {
            // A jump to the page already shown: it has arrived.
            if page.number == self.target {
                self.turn_pending = false;
                self.bars.stepping = false;
                // Drawn again (a polarity change, say): the engine works again.
                if self.error.take().is_some() {
                    cx.redraw();
                }
            }
            if let Some(shown) = &self.shown
                && (shown.annotation_revision != page.annotation_revision
                    || shown.contrast != page.contrast
                    || shown.dark != page.dark)
            {
                let polarity_changed = shown.dark != page.dark;
                // Rendered again after a resolution: without highlights on
                // either version, the pixels are the same.
                let unmarked = |p: &Page| p.annotations.is_empty() && p.painted.is_empty();
                let contrast_changed = shown.contrast != page.contrast;
                let same = !polarity_changed && !contrast_changed && unmarked(shown) && unmarked(&page);
                self.shown = Some(page);
                if contrast_changed && self.pdf.is_some() {
                    // Like a PDF's other Page view changes.
                    cx.refresh(self.screen, RefreshMode::Full);
                } else if !same {
                    cx.redraw();
                }
                if polarity_changed {
                    self.prefetch();
                }
            }
            return;
        }
        self.opening_notice_at = None;
        self.opening_dots.stop();
        if layout_changed {
            // The latest layout asked for, in full.
            self.layout.landed(true);
            self.bars.pages_stale = false;
        }
        let turn = match self.shown.as_deref() {
            Some(p) if std::mem::take(&mut self.bars.stepping) && !layout_changed => {
                let last = p.part + 1 >= p.parts;
                if (page.number, page.part) == (p.number, p.part + 1)
                    || page.number == p.number + 1 && page.part == 0 && last
                {
                    Turn::Forward
                } else if page.number == p.number && page.part + 1 == p.part
                    || page.number + 1 == p.number && page.part + 1 >= page.parts && p.part == 0
                {
                    Turn::Back
                } else {
                    Turn::Jump
                }
            }
            _ => Turn::Jump,
        };
        self.stats_turn = turn;
        if turn == Turn::Forward {
            self.turned_forward_onto(&page);
        }
        if let Some(sample) = self.bars.sampler.shown(cx.now, page.offset, turn) {
            self.bars.speed.add(sample);
            self.bars.global_speed.add(sample);
            self.bars.unsaved_seed = true;
        }
        self.bars.stepping = false;
        self.bars.live_due = true;
        if !self.selection.extending {
            self.selection.clear();
        }
        self.highlight = None;
        if !self.trying_text() {
            self.anchor = page.position.clone();
        }
        if let Some((request, _, rects)) = self.highlight_found.take_if(|(r, at, _)| {
            page.generation == r.generation
                && page.number == r.page
                && (self.pdf.is_none() || pdf::parse_position(at).is_some_and(|(_, part)| part == page.part))
        }) && self.layout.due().is_none()
        {
            self.show_hit(request, rects);
        }
        self.offer.shown(page.generation, page.number);
        if page.number == self.target {
            // A last part asked for is now known.
            self.target_part = page.part;
        }
        self.shown = Some(page.clone());
        self.pill_shown(cx);
        if self.selection.extending
            && let Some(context) = self.selection_context()
        {
            self.selection.page(context, &self.worker);
        }
        self.save_pending = true;
        self.error = None;
        // Each part of a PDF page is a turn of its own; its chapter starts
        // on the first part.
        let chapter_start = page.part == 0 && self.toc.iter().any(|c| c.page == page.number);
        let mode = if unchanged {
            // Only the bars change: `FrameDiff` finds them.
            None
        } else if finalized && page.images || layout_changed && !finalized && !self.trying_text() {
            Some(RefreshMode::Full)
        } else if layout_changed {
            // Trying text settings, and the layout after: calm, no flash.
            Some(RefreshMode::Ui)
        } else if self.turn_pending {
            self.turned = true;
            let mode = self.refresh.turn(page.images, chapter_start, cx.dark, cx.now);
            // Only a plain turn: flashes stay as they are.
            if mode == RefreshMode::Page
                && self.settings.page_animation
                && self.store.has_page_animation()
                && let Some(dir) = self.turn_direction
            {
                cx.swipe(if self.is_rtl() { dir.invert() } else { dir });
            }
            Some(mode)
        } else {
            Some(RefreshMode::Ui)
        };
        self.turn_pending = false;
        match mode {
            Some(mode) => cx.refresh(self.screen, mode),
            None => cx.redraw(),
        }
        self.prefetch();
        // Building a synthetic map can take seconds with every command
        // queued behind it waiting: asked for once reading pauses (`on_tick`).
        if self.map_wanted == Some(page.generation) && self.map_at.is_none() {
            self.map_at = Some(cx.now + MAP_IDLE);
        }
        if let Overlay::Menu(menu) = &mut self.overlay {
            // The slider runs over main pages.
            menu.progress.value = self.bars.hidden.main_index(page.number, self.pages) as f32;
            menu.progress.max = self.bars.hidden.main_total(self.pages).saturating_sub(1) as f32;
        }
        if layout_changed && let Overlay::Contents(contents) = &mut self.overlay {
            let numbering =
                PageNumbering { map: &self.page_map, mode: self.settings.page_numbers(), hidden: &self.bars.hidden };
            contents.refresh_labels(numbering, self.target, self.pages, self.bars.pages_stale);
        }
        if layout_changed && let Some(position) = self.pending_position.take() {
            self.jump_position(None, position, cx);
        }
        if let Some(step) = queued {
            self.step(step, cx);
        }
        self.maybe_shaping_relayout();
    }
    /// A preview of tried text settings, in partial layout at the pinned
    /// anchor. It is no place to save or read ahead from: the full layout
    /// that follows closing the sheet is.
    fn show_preview(&mut self, page: Arc<Page>, cx: &mut EventCx) {
        self.layout.landed(false);
        self.bars.pages_stale = true;
        self.error = None;
        self.shown = Some(page);
        cx.refresh(self.screen, RefreshMode::Ui);
    }
    /// The Text sheet or Font list is open: text settings are being tried.
    pub(super) fn trying_text(&self) -> bool {
        matches!(self.overlay, Overlay::Text(_) | Overlay::Fonts(_))
    }
    /// Whether `draw` shows "Laying out…".
    pub(super) fn layout_notice(&self) -> bool {
        match self.layout {
            LayoutState::Finalizing { pending_step } => pending_step.is_some(),
            _ if self.trying_text() => self.layout.notice() == Notice::Shown,
            _ => self.layout.busy(),
        }
    }
    /// Sends the layout for the current settings at the anchor; the caller
    /// sets `layout`.
    pub(super) fn send_layout(&mut self, preview: bool) {
        if !preview {
            self.language.pending_shaping_relayout = false;
        }
        self.map_first = self.settings.shows_book_pages() && !self.map_none;
        self.worker.send(Command::Layout {
            generation: self.cache.generation,
            typography: self.settings.typography.clone(),
            page: self.settings.page_layout.clone(),
            position: self.anchor.clone(),
            pdf: self.pdf.clone(),
            preview,
            book_pages: self.map_first,
            shaping: Some(self.effective_shaping()),
            language: Some(self.book_language()),
        });
        // Hit pages belong to a layout: re-run the query for the new one. A
        // search would end a preview with a full layout, so it waits for one.
        if !preview {
            self.search.refresh_after_layout(self.cache.generation, &self.worker);
        }
    }
    /// Closes the Text sheet or Font list onto the page on screen. After
    /// settings were tried, the book is laid out in full at once, silently.
    pub(super) fn close_text(&mut self) {
        self.overlay = Overlay::None;
        if !self.layout.trying() && self.layout.due().is_none() && !self.language.pending_shaping_relayout {
            return;
        }
        self.language.pending_shaping_relayout = false;
        // Previews of the old generation that land late are dropped.
        self.cache.reset(self.cache.generation + 1);
        self.layout = LayoutState::Finalizing { pending_step: None };
        self.send_layout(false);
    }
    /// Asks for the wanted page map now, if this layout still wants one.
    pub(super) fn send_page_map(&mut self) {
        self.map_at = None;
        if let Some(generation) = self.map_wanted.take_if(|g| *g == self.cache.generation) {
            self.worker.send(Command::PageMap { generation });
        }
    }
    /// Book pages turned on while the map is wanted: it shows, so ask now.
    pub(super) fn book_pages_changed(&mut self) {
        if self.settings.shows_book_pages() {
            self.send_page_map();
        }
    }
    /// A key or touch: reading goes on, so the page map waits.
    pub(super) fn postpone_page_map(&mut self, now: Instant) {
        if self.map_at.is_some() {
            self.map_at = Some(now + MAP_IDLE);
        }
    }
    pub(super) fn prefetch(&mut self) {
        // Skipping turns land beyond the next page: keep what they render.
        self.cache.ahead = [self.neighbour(true), self.neighbour(false)];
        self.cache.retain_neighbours((self.target, self.target_part));
        // Forward first: it is the common direction.
        for (number, part) in [self.neighbour(true), self.neighbour(false)].into_iter().flatten() {
            if self.cache.request(number, part) {
                self.worker.send(Command::Page {
                    generation: self.cache.generation,
                    number,
                    part,
                    dark: self.dark,
                    prefetch: true,
                });
            }
        }
    }
    /// The page and part one turn forward or back from the target: the
    /// next part of a PDF page, else the next page (onto its last part going
    /// back), over hidden sections with `skip_hidden`. A page whose parts
    /// aren't known yet turns as a whole.
    pub(super) fn neighbour(&self, forward: bool) -> Option<(usize, usize)> {
        let (page, part) = (self.target, self.cache.resolve(self.target, self.target_part));
        let parts = self.cache.parts(page);
        if forward {
            match parts {
                Some(parts) if part + 1 < parts => Some((page, part + 1)),
                _ => self.turn_page(true).map(|p| (p, 0)),
            }
        } else if part > 0 && part != LAST_PART {
            Some((page, part - 1))
        } else {
            let last = if self.pdf.is_some() { LAST_PART } else { 0 };
            self.turn_page(false).map(|p| (p, last))
        }
    }
    /// The page a turn from the target's page lands on, if any.
    pub(super) fn turn_page(&self, forward: bool) -> Option<usize> {
        self.bars.hidden.turn(self.target, forward, self.pages, self.settings.skip_hidden)
    }
    /// Whether `p` is the page and part the reader wants on screen.
    pub(super) fn is_target(&self, p: &Page) -> bool {
        reader::shows(p, self.target, self.target_part)
    }
    /// The target goes back to the page on screen.
    fn target_shown(&mut self) {
        (self.target, self.target_part) = self.shown.as_ref().map_or((0, 0), |p| (p.number, p.part));
    }
    /// Asks for the target page unless it is cached or on its way.
    pub(super) fn request_target(&mut self) {
        if self.cache.request(self.target, self.target_part) {
            self.worker.send(Command::Page {
                generation: self.cache.generation,
                number: self.target,
                part: self.target_part,
                dark: self.dark,
                prefetch: false,
            });
        }
    }
}
