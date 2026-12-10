//! [`FontList`], the font picker, and its More fonts… row.

use super::*;

impl MoreFonts {
    /// From the offered modules (`Updates::offers`); None without a font pack.
    pub fn new(offers: &[Module], l10n: L10n) -> Option<Self> {
        let packs: Vec<_> = offers.iter().filter(|m| m.has_fonts() && m.id != "fonts-scripts").collect();
        if packs.is_empty() {
            return None;
        }
        // "Charis, Source Serif 4 and EB Garamond" lists faces.
        let faces =
            packs.iter().flat_map(|m| m.description.split(", ").flat_map(|s| s.split(" and "))).map(String::from);
        let download = packs.iter().map(|m| m.download).sum();
        Some(Self { faces: faces.collect(), download: file_size(download, l10n) })
    }
}

impl FontList {
    /// Over the book in `language`, which picks the Kindle script fonts listed.
    pub fn new(
        t: &Theme,
        screen: Rect,
        fonts: &[FontFace],
        first: FirstFont,
        current: &str,
        language: &str,
        more: Option<MoreFonts>,
    ) -> Self {
        Self::build(t, screen, fonts, first, current, language, more, Mode::Sheet)
    }

    /// Embedded in Settings → Reading → Text: no `×` button, and tapping above
    /// the sheet returns to the Text controls (`FontEvent::Back`).
    pub fn embedded(
        t: &Theme,
        screen: Rect,
        fonts: &[FontFace],
        first: FirstFont,
        current: &str,
        more: Option<MoreFonts>,
    ) -> Self {
        Self::build(t, screen, fonts, first, current, "", more, Mode::Embedded)
    }

    /// The list alone, from `top` to the bottom of the screen, for a page
    /// with its own top bar: it never asks to go back or close.
    pub fn page(
        t: &Theme,
        screen: Rect,
        top: i32,
        fonts: &[FontFace],
        first: FirstFont,
        current: &str,
        more: Option<MoreFonts>,
    ) -> Self {
        Self::build(t, screen, fonts, first, current, "", more, Mode::Page { top })
    }

    /// The panel it draws over the screen, opaque throughout; None for
    /// the list alone (`page`), which draws none.
    pub fn panel(&self) -> Option<Rect> {
        (!matches!(self.mode, Mode::Page { .. })).then(|| self.sheet.rect())
    }

    /// Notes that `verso-book` is still registering fonts, so an empty list
    /// shows "Loading fonts…" instead of looking empty.
    pub fn with_loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// Fonts are still registering and nothing past the first row (the
    /// Publisher or Inter row, with no file) is listed yet.
    fn waiting(&self) -> bool {
        self.loading && self.fonts.len() <= usize::from(self.fonts.first().is_some_and(|f| f.file.is_none()))
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        t: &Theme,
        screen: Rect,
        fonts: &[FontFace],
        first: FirstFont,
        current: &str,
        language: &str,
        more: Option<MoreFonts>,
        mode: Mode,
    ) -> Self {
        let wide = screen.w > screen.h;
        let m = t.margin;
        let panel = screen.split_bottom(t.mm(96.0)).0;
        let sheet = Sheet::panel(panel, screen);
        let top_pad = t.mm(if wide { 1.5 } else { 2.0 });
        let head_h = t.button_h;
        let head_gap = t.mm(1.0);
        let head_y = panel.y + top_pad;
        let close_rect = Rect::new(screen.right() - m - t.target, head_y + (head_h - t.target) / 2, t.target, t.target);
        let mut close = IconButton::new(Icon::Close);
        close.round = true;
        close.place(close_rect);
        let back_w = t.mm(28.0).min(close_rect.x - m - t.mm(2.0));
        let back_rect = Rect::new(m, head_y, back_w, head_h);

        let mut fonts = menu_fonts(fonts, &listing_folders(), language, current);
        // An installed Inter is the default row already.
        fonts.retain(|f| !(first == FirstFont::Inter && f.name.eq_ignore_ascii_case(INTER)));
        match first {
            FirstFont::None => {}
            FirstFont::Publisher => {
                fonts.insert(0, FontFace { name: crate::document::PUBLISHER_FONT.into(), file: None })
            }
            FirstFont::Inter => fonts.insert(0, FontFace { name: INTER.into(), file: None }),
        }
        let mut pager = Pager::new(1);
        pager.place(Rect::new(m, screen.bottom() - t.mm(11.0), screen.w - 2 * m, t.mm(11.0)), t);
        let area_y = match mode {
            Mode::Page { top } => top,
            Mode::Sheet | Mode::Embedded => head_y + head_h + head_gap,
        };
        let area = Rect::new(0, area_y, screen.w, pager.rect().y - area_y);
        let mut rows: Vec<_> = fonts.iter().map(|_| Row::new("")).collect();
        if more.is_some() {
            rows.push(Row::new("").chevron());
        }
        let mut list = List::new(rows);
        list.place(area, t.row, m);
        let selected = fonts.iter().position(|f| f.name == current);
        let index = selected.unwrap_or(0);
        let per = (area.h / t.row).max(1) as usize;
        pager.set(index / per, list.paging().pages());
        list.page = pager.page;
        Self {
            sheet,
            mode,
            first,
            loading: false,
            back_rect,
            back_press: Press::default(),
            close,
            list,
            pager,
            fonts,
            selected,
            more,
            area,
        }
    }
    pub fn draw(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        if !matches!(self.mode, Mode::Page { .. }) {
            self.draw_header(cx);
        }

        if self.waiting() {
            let note = Rect::new(t.margin, self.area.y + t.mm(3.0), self.area.w - 2 * t.margin, t.row);
            cx.line(&cx.l10n.t("font-loading"), t.body.gray(INK2), note, HAlign::Left);
            return;
        }
        self.list.draw(cx);
        let per = (self.area.h / t.row).max(1) as usize;
        for (k, i) in self.list.paging().range(self.list.page).enumerate() {
            let slot = k % per;
            let pressed = self.list.is_pressed(i);
            let Some(f) = self.fonts.get(i) else {
                if let Some(more) = &self.more {
                    self.draw_more(cx, more, self.text_rect(t, slot), if pressed { PAPER } else { INK2 });
                }
                continue;
            };
            // Each row in its own font: the Inter row in Inter itself, not
            // in the interface font that replaces it.
            let family = cx.text.book_family(&f.name, f.file.as_deref());
            let label = if i == 0 && self.first == FirstFont::Inter {
                cx.l10n.t("font-inter-default")
            } else if i == 0 && self.first == FirstFont::Publisher {
                cx.l10n.t("font-publisher")
            } else {
                Cow::Borrowed(f.name.as_str())
            };
            if self.selected == Some(i) {
                let row_rect = Rect::new(self.area.x, self.area.y + slot as i32 * t.row, self.area.w, t.row);
                // Clear the previous row's bottom hairline and this row's hairline so the pill floats cleanly.
                if slot > 0 && !self.list.is_pressed(i.saturating_sub(1)) {
                    cx.hline(row_rect.y - t.hairline / 2 - 1, t.margin, self.area.w - t.margin, t.hairline, PAPER);
                }
                cx.fill(row_rect, PAPER);
                let v_inset = t.mm(0.8);
                let pill = Rect::new(t.margin, row_rect.y + v_inset, self.area.w - 2 * t.margin, t.row - 2 * v_inset);
                let radius = pill.h as f32 / 2.0;
                let fg = if pressed {
                    cx.canvas.fill_rounded_rect(pill, radius, INK_FILL);
                    cx.hint(pill, RefreshMode::Fast);
                    PAPER
                } else {
                    cx.canvas.fill_rounded_rect(pill, radius, PAPER);
                    cx.canvas.stroke_rounded_rect(pill, radius, t.border as f32, INK);
                    INK
                };
                let pad = t.mm(3.0);
                let check_rect = Rect::new(pill.right() - pad - t.icon_small, pill.y, t.icon_small, pill.h);
                cx.icon(Icon::Check, check_rect, t.icon_small, fg);
                let text_x = pill.x + pad;
                let text_rect = Rect::new(text_x, pill.y, (check_rect.x - t.mm(1.5) - text_x).max(0), pill.h);
                cx.line(&label, t.body.family(family).gray(fg), text_rect, HAlign::Left);
            } else {
                let gray = if pressed { PAPER } else { INK };
                cx.line(&label, t.body.family(family).gray(gray), self.text_rect(t, slot), HAlign::Left);
            }
        }
        self.pager.draw(cx);
    }
    /// The sheet with `← Font` on the left and a circular-press `×` on the
    /// right.
    fn draw_header(&self, cx: &mut DrawCx) {
        self.sheet.draw(cx);
        let t = cx.theme;
        let r = self.back_rect;
        let back_fg = if self.back_press.is_down() {
            cx.canvas.fill_rounded_rect(r, t.radius, INK_FILL);
            cx.hint(r, RefreshMode::Fast);
            PAPER
        } else {
            INK
        };
        let icon_rect = Rect::new(r.x, r.y, t.icon, r.h);
        cx.icon(Icon::ArrowLeft, icon_rect, t.icon, back_fg);
        let title_x = icon_rect.right() + t.mm(2.0);
        let title_rect = Rect::new(title_x, r.y, (r.right() - title_x).max(0), r.h);
        cx.line(&cx.l10n.t("text-sheet-font"), t.heading.gray(back_fg), title_rect, HAlign::Left);
        if self.mode == Mode::Sheet {
            self.close.draw(cx);
        }
    }
    /// The text of the `k`th row on a page, clear of the check or chevron.
    pub(super) fn text_rect(&self, t: &Theme, k: usize) -> Rect {
        Rect::new(t.margin, self.area.y + k as i32 * t.row, self.area.w - 2 * t.margin - t.mm(8.0), t.row)
    }
    /// "More fonts…" over the faces and download size; faces that don't fit
    /// give way to "…", whole, so the size stays.
    fn draw_more(&self, cx: &mut DrawCx, more: &MoreFonts, rect: Rect, gray: u8) {
        let t = cx.theme;
        let (label, sub) = two_lines(t, rect);
        cx.line(&cx.l10n.t("font-more"), t.body.gray(gray), label, HAlign::Left);
        let n = more.faces.len();
        let line = (1..=n)
            .rev()
            .map(|k| {
                let ellipsis = if k < n { ", …" } else { "" };
                let faces = format!("{}{ellipsis}", more.faces[..k].join(", "));
                cx.l10n.fmt("font-more-faces", &[("faces", faces.into()), ("size", more.download.as_str().into())])
            })
            .find(|s| cx.text.width(s, t.small).ceil() as i32 <= sub.w)
            .unwrap_or_else(|| cx.l10n.fmt("font-more-size", &[("size", more.download.as_str().into())]));
        cx.line(&line, t.small.gray(gray), sub, HAlign::Left);
    }
    #[allow(clippy::type_complexity)]
    pub fn visual_state(&self) -> (bool, bool, (usize, usize, bool, bool, bool), (usize, Option<usize>, bool)) {
        (self.back_press.is_down(), self.close.is_pressed(), self.pager.visual_state(), self.list.visual_state())
    }

    pub fn on_key(&mut self, key: crate::platform::KeyAction) -> bool {
        let Some(page) = self.pager.on_key(key) else { return false };
        self.list.page = page;
        true
    }

    pub fn on_gesture(&mut self, g: &Gesture) -> Option<FontEvent> {
        match self.mode {
            Mode::Page { .. } => {}
            Mode::Sheet | Mode::Embedded => {
                if self.sheet.on_gesture(g) {
                    return Some(if self.mode == Mode::Embedded { FontEvent::Back } else { FontEvent::Close });
                }
                if self.mode == Mode::Sheet && self.close.on_gesture(g) {
                    return Some(FontEvent::Close);
                }
                if matches!(
                    self.back_press.on_gesture(g, self.back_rect),
                    Some(PressEvent::Tap | PressEvent::LongPressEnd)
                ) {
                    return Some(FontEvent::Back);
                }
            }
        }
        if self.waiting() {
            return None;
        }
        self.pager.on_gesture(g);
        if let Gesture::Swipe { dir, .. } = g {
            self.pager.on_swipe(*dir);
        }
        self.list.page = self.pager.page;
        if let Some(ListEvent::Tapped(i)) = self.list.on_gesture(g) {
            return Some(self.fonts.get(i).map_or(FontEvent::More, |f| FontEvent::Chosen(f.name.clone())));
        }
        None
    }

    #[cfg(test)]
    pub(crate) fn back_rect(&self) -> Rect {
        self.back_rect
    }

    #[cfg(test)]
    pub(crate) fn close_rect(&self) -> Rect {
        self.close.rect()
    }

    #[cfg(test)]
    pub(crate) fn sheet_rect(&self) -> Rect {
        self.sheet.rect()
    }

    /// The fonts listed, the first row's included.
    #[cfg(test)]
    pub(crate) fn names(&self) -> Vec<&str> {
        self.fonts.iter().map(|f| f.name.as_str()).collect()
    }
    #[cfg(test)]
    pub(crate) fn row_rect(&self, visible_row: usize) -> Rect {
        self.list.row_rect(visible_row)
    }
}
