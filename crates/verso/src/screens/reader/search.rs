//! Search in book: the session (query, hits, where the search began), the
//! full-screen results list and the bar shown while visiting results.
//! Hits arrive in bounded batches from the book thread; only the reply for the
//! current request ID and layout generation is accepted. The reader's side:
//! `open_search`, `open_hit`, `show_hit`, `hit_shown`, `return_to_origin`,
//! `on_bar`, `on_search`.
use super::*;
use crate::document::{
    Position, SearchBatch, SearchHit, SearchStatus, TocEntry,
    thread::{Command, SearchRequest, Worker},
};
use crate::geom::{Point, Rect};
use crate::gfx::{HAlign, Icon, Weight};
use crate::i18n::L10n;
use crate::platform::{RefreshMode, TextInput};
use crate::reader;
use crate::ui::gesture::{Direction, Gesture};
use crate::ui::theme::{INK, INK_FILL, INK2, INK3, LINE, PAPER, Theme};
use crate::ui::widget::{DrawCx, Press, PressEvent};
use crate::ui::widgets::{Button, ButtonKind, IconButton, Keyboard, KeyboardLayout, Pager, TextField, TopBar};
use unicode_segmentation::UnicodeSegmentation;

/// Must match `SNIPPET_BEFORE` in the crengine shim: a context this long was cut.
const SNIPPET_BEFORE: usize = 80;

/// The page the reader showed when the user first opened a result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Origin {
    pub position: Position,
    pub page: usize,
    pub generation: u64,
}

#[derive(Default)]
pub(super) struct Session {
    pub query: String,
    request: Option<SearchRequest>,
    next_id: u64,
    pub hits: Vec<SearchHit>,
    /// None before the first search.
    pub status: Option<SearchStatus>,
    pub searched_pages: usize,
    pub pages: usize,
    pub error: Option<String>,
    /// Cancelled before finishing (sleep); resumed when search is used again.
    interrupted: bool,
    /// The last opened hit.
    pub current: Option<usize>,
    pub origin: Option<Origin>,
    pub list_page: usize,
}

impl Session {
    /// Starts a new query from the beginning of the book.
    pub fn start(&mut self, query: &str, generation: u64, worker: &Worker) {
        self.query = query.split_whitespace().collect::<Vec<_>>().join(" ");
        self.hits.clear();
        self.error = None;
        self.current = None;
        self.list_page = 0;
        self.searched_pages = 0;
        self.interrupted = false;
        if self.query.is_empty() {
            self.request = None;
            self.status = None;
            worker.send(Command::CancelSearch);
            return;
        }
        self.next_id += 1;
        let request = SearchRequest { generation, id: self.next_id };
        self.request = Some(request);
        self.status = Some(SearchStatus::Searching);
        worker.send(Command::Search { request, query: self.query.clone() });
    }

    /// Re-runs the query after a relayout or interruption. Results come back in
    /// the same order, so the opened hit, list page and origin stay meaningful.
    pub fn refresh(&mut self, generation: u64, worker: &Worker) {
        if self.request.is_none() || !self.interrupted && !self.stale(generation) {
            return;
        }
        self.refresh_after_layout(generation, worker);
    }

    /// A search queued during layout debounce can be dropped by the worker
    /// before it receives `Layout`. Reissue after that command is queued.
    pub fn refresh_after_layout(&mut self, generation: u64, worker: &Worker) {
        if self.request.is_none() {
            return;
        }
        let (current, list_page) = (self.current, self.list_page);
        let query = self.query.clone();
        self.start(&query, generation, worker);
        self.current = current;
        self.list_page = list_page;
    }

    pub fn stale(&self, generation: u64) -> bool {
        self.request.is_some_and(|r| r.generation != generation)
    }

    pub fn running(&self) -> bool {
        self.status == Some(SearchStatus::Searching) && !self.interrupted
    }

    pub fn cancel(&mut self, worker: &Worker) {
        if self.running() {
            worker.send(Command::CancelSearch);
            self.interrupted = true;
        }
    }

    /// True when the reply belongs to the current request.
    pub fn receive(&mut self, request: SearchRequest, result: Result<SearchBatch, String>) -> bool {
        if self.request != Some(request) || self.interrupted {
            return false;
        }
        match result {
            Ok(batch) => {
                self.hits.extend(batch.hits);
                self.searched_pages = batch.searched_pages;
                self.pages = batch.pages;
                self.status = Some(batch.status);
            }
            Err(message) => {
                log::warn!("search: {message}");
                self.error = Some(message);
                self.status = Some(SearchStatus::Finished);
            }
        }
        true
    }

    fn summary(&self, l10n: L10n) -> String {
        let n = self.hits.len();
        if let Some(e) = &self.error {
            return l10n.fmt("search-error", &[("error", e.as_str().into())]);
        }
        match self.status {
            None => l10n.t("search-prompt").into_owned(),
            Some(SearchStatus::Searching) => {
                let percent = (self.searched_pages * 100).checked_div(self.pages).unwrap_or(0);
                if n == 0 {
                    l10n.fmt("search-searching", &[("percent", percent.into())])
                } else {
                    l10n.fmt("search-searching-matches", &[("count", n.into()), ("percent", percent.into())])
                }
            }
            Some(SearchStatus::Finished) if n == 0 => {
                l10n.fmt("search-no-matches", &[("query", self.query.as_str().into())])
            }
            Some(SearchStatus::Finished) => l10n.count("search-matches", n),
            Some(SearchStatus::Limited) => l10n.count("search-first-matches", n),
        }
    }
}

pub(super) enum SearchEvent {
    Close,
    Submit(String),
    Open(usize),
    Return,
}

/// The full-screen query and results list.
pub(super) struct SearchView {
    top: TopBar,
    field: TextField,
    submit: Button,
    keyboard: Keyboard,
    status: Rect,
    back: Button,
    list: Rect,
    row_h: i32,
    pager: Pager,
    press: Press,
    pressed: Option<usize>,
}

impl SearchView {
    pub fn new(
        t: &Theme,
        screen: Rect,
        session: &Session,
        focus: bool,
        layouts: &[KeyboardLayout],
        l10n: L10n,
    ) -> Self {
        let mut top = TopBar::new(l10n.t("search-title"), true);
        top.place(screen, t);
        let gap = t.mm(2.0);
        let content = Rect::new(screen.x + t.margin, top.rect().bottom() + gap, screen.w - 2 * t.margin, t.target);
        let submit_w = t.mm(22.0);
        let mut field = TextField::new(l10n.t("search-placeholder"));
        field.place(Rect { w: content.w - submit_w - gap, ..content });
        field.edit(&TextInput::Insert(session.query.clone()));
        field.focused = focus;
        let mut submit = Button::new(l10n.t("search-submit"), ButtonKind::Primary);
        submit.place(Rect::new(content.right() - submit_w, content.y, submit_w, t.target), t);
        let row = Rect::new(content.x, content.bottom() + gap, content.w, t.target);
        let back_w = t.mm(42.0);
        let mut back = Button::new(l10n.t("search-return"), ButtonKind::Secondary);
        back.place(Rect::new(row.right() - back_w, row.y, back_w, row.h), t);
        let status = Rect { w: row.w - back_w - gap, ..row };
        let mut pager = Pager::new(1);
        pager.place(Rect::new(content.x, screen.bottom() - t.mm(11.0), content.w, t.mm(11.0)), t);
        let row_h = t.caption.line_height().ceil() as i32 + 2 * t.body.line_height().ceil() as i32 + 2 * t.mm(2.0);
        let list = Rect::new(screen.x, row.bottom() + gap, screen.w, pager.rect().y - row.bottom() - gap);
        let mut keyboard = Keyboard::new(layouts);
        keyboard.place(screen, t);
        keyboard.visible = focus;
        let mut view = Self {
            top,
            field,
            submit,
            keyboard,
            status,
            back,
            list,
            row_h,
            pager,
            press: Press::default(),
            pressed: None,
        };
        view.sync(session);
        view
    }

    fn per_page(&self) -> usize {
        (self.list.h / self.row_h).max(1) as usize
    }

    fn sync(&mut self, session: &Session) {
        let pages = session.hits.len().div_ceil(self.per_page());
        self.pager.set(session.list_page, pages);
    }

    /// Shows the page holding the last opened hit.
    pub fn reveal(&mut self, session: &mut Session) {
        if let Some(current) = session.current {
            session.list_page = current / self.per_page();
        }
        self.sync(session);
    }

    fn rows(&self, session: &Session) -> impl Iterator<Item = (usize, Rect)> + use<> {
        let per = self.per_page();
        let (list, row_h) = (self.list, self.row_h);
        let first = session.list_page * per;
        (first..session.hits.len().min(first + per))
            .enumerate()
            .map(move |(k, i)| (i, Rect::new(list.x, list.y + k as i32 * row_h, list.w, row_h)))
    }

    pub fn on_text_input(&mut self, input: &TextInput) -> (bool, Option<SearchEvent>) {
        if !self.field.focused {
            return (false, None);
        }
        match input {
            TextInput::Submit => {
                self.field.focused = false;
                self.keyboard.visible = false;
                return (true, Some(SearchEvent::Submit(self.field.value().to_owned())));
            }
            TextInput::Dismiss => {
                self.field.focused = false;
                self.keyboard.visible = false;
            }
            _ => {
                self.field.edit(input);
            }
        }
        (true, None)
    }

    #[allow(clippy::type_complexity)]
    pub fn visual_state(
        &self,
    ) -> (
        (bool, usize, bool, u8, Option<usize>),
        bool,
        bool,
        String,
        bool,
        bool,
        (usize, usize, bool, bool, bool),
        Option<usize>,
    ) {
        (
            self.keyboard.visual_state(),
            self.top.is_pressed(),
            self.field.focused,
            self.field.value().to_owned(),
            self.submit.is_pressed(),
            self.back.is_pressed(),
            self.pager.visual_state(),
            self.pressed.filter(|_| self.press.is_down()),
        )
    }

    /// Pages the hits as a swipe would; not while typing.
    pub fn on_key(&mut self, key: crate::platform::KeyAction, session: &mut Session) -> bool {
        if self.keyboard.visible {
            return false;
        }
        self.sync(session);
        let Some(page) = self.pager.on_key(key) else { return false };
        session.list_page = page;
        true
    }

    pub fn on_gesture(&mut self, g: &Gesture, session: &mut Session, t: &Theme) -> Option<SearchEvent> {
        if self.keyboard.visible {
            let input = self.keyboard.on_gesture(g, t)?;
            return self.on_text_input(&input).1;
        }
        if self.top.on_gesture(g) {
            return Some(SearchEvent::Close);
        }
        if self.field.on_gesture(g) {
            self.field.focused = true;
            self.keyboard.visible = true;
        }
        if self.submit.on_gesture(g) {
            return Some(SearchEvent::Submit(self.field.value().to_owned()));
        }
        if session.origin.is_some() && self.back.on_gesture(g) {
            return Some(SearchEvent::Return);
        }
        self.sync(session);
        self.pager.on_gesture(g);
        if let Gesture::Swipe { dir, .. } = g {
            self.pager.on_swipe(*dir);
        }
        session.list_page = self.pager.page;
        if let Gesture::Down(p) = *g {
            self.pressed = self.rows(session).find(|(_, r)| r.contains(p)).map(|(i, _)| i);
        }
        let index = self.pressed?;
        let area = self.rows(session).find(|(i, _)| *i == index).map_or_else(Rect::default, |(_, r)| r);
        let event = self.press.on_gesture(g, area);
        if !self.press.is_down() {
            self.pressed = None;
        }
        (event == Some(PressEvent::Tap)).then_some(SearchEvent::Open(index))
    }

    pub fn draw(
        &mut self,
        cx: &mut DrawCx,
        session: &Session,
        toc: &[TocEntry],
        generation: u64,
        numbering: PageNumbering<'_>,
    ) {
        let t = cx.theme;
        cx.canvas.fill(PAPER);
        self.top.draw(cx);
        self.field.draw(cx);
        self.submit.draw(cx);
        let status = if let Some(origin) = &session.origin {
            self.back.label = return_label(origin, generation, numbering, cx.l10n);
            self.back.draw(cx);
            self.status
        } else {
            Rect { w: self.back.rect().right() - self.status.x, ..self.status }
        };
        cx.line(&session.summary(cx.l10n), t.small.gray(INK2), status, HAlign::Left);
        self.sync(session);
        let book_fallback = cx.l10n.t("reader-book-fallback");
        for (i, r) in self.rows(session) {
            let pressed = self.pressed == Some(i) && self.press.is_down();
            if pressed {
                cx.fill(r, INK_FILL);
                cx.hint(r, RefreshMode::Fast);
            }
            let hit = &session.hits[i];
            let (fg, fg2) = if pressed { (PAPER, PAPER) } else { (INK, INK2) };
            let inner = r.inset_xy(t.margin, t.mm(2.0));
            let chapter = reader::chapter(toc, hit.page).map_or(book_fallback.as_ref(), |c| toc[c].title.as_str());
            let caption = t.caption.line_height().ceil() as i32;
            let context = result_context(chapter, hit.page, session.stale(generation), numbering, cx.l10n);
            cx.line(&context, t.caption.gray(fg2), Rect { h: caption, ..inner }, HAlign::Left);
            let lines = Rect { y: inner.y + caption, h: inner.h - caption, ..inner };
            draw_snippet(cx, hit, lines, fg, !pressed);
            if session.current == Some(i) && !pressed {
                cx.fill(Rect::new(r.x + t.margin - t.mm(2.5), inner.y, t.mm(0.8), inner.h), INK);
            }
            if !pressed {
                cx.hline(r.bottom() - t.hairline / 2 - 1, inner.x, inner.right(), t.hairline, LINE);
            }
        }
        self.pager.draw(cx);
        self.keyboard.draw(cx);
    }
}

fn return_label(origin: &Origin, generation: u64, numbering: PageNumbering<'_>, l10n: L10n) -> String {
    if origin.generation == generation
        && let Some(label) = numbering.point_label(origin.page)
    {
        l10n.fmt("search-return-page", &[("page", label.into())])
    } else {
        l10n.t("search-return").into_owned()
    }
}

fn result_context(chapter: &str, page: usize, stale: bool, numbering: PageNumbering<'_>, l10n: L10n) -> String {
    if !stale && let Some(label) = numbering.point_label(page) {
        l10n.fmt("search-result-page", &[("chapter", crate::gfx::isolate_bidi(chapter).into()), ("page", label.into())])
    } else {
        chapter.to_owned()
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Piece {
    text: String,
    matched: bool,
    x: i32,
}

/// Lays out "…before MATCH after…" into at most `lines` lines of `width`,
/// keeping the match on the first line where possible. `measure(text, bold)`
/// returns a width in pixels.
fn snippet_lines(
    hit: &SearchHit,
    width: i32,
    lines: usize,
    mut measure: impl FnMut(&str, bool) -> i32,
) -> Vec<Vec<Piece>> {
    let clean = |s: &str| s.replace('\u{ad}', "").split_whitespace().collect::<Vec<_>>().join(" ");
    let spaced_end = hit.before.ends_with(char::is_whitespace);
    let spaced_start = hit.after.starts_with(char::is_whitespace);
    let mut before: Vec<String> = clean(&hit.before).split(' ').filter(|w| !w.is_empty()).map(Into::into).collect();
    let mut cut = hit.before.chars().count() >= SNIPPET_BEFORE && !before.is_empty();
    // A partial first word is dropped, but only when there are other words to keep: text
    // without spaces (Chinese, Japanese, Thai) is one token, and dropping it would lose it all.
    if cut && before.len() > 1 && !hit.before.starts_with(char::is_whitespace) {
        before.remove(0); // a partial word
    }
    let space = (measure("x x", false) - measure("xx", false)).max(1);
    let ellipsis = measure("…", false);
    // Keep the match within the first part of the first line.
    let joined = |words: &[String], measure: &mut dyn FnMut(&str, bool) -> i32| measure(&words.join(" "), false);
    while !before.is_empty() && joined(&before, &mut measure) + ellipsis > width * 2 / 5 {
        cut = true;
        if before.len() == 1 {
            // One unspaced run: shorten it from the front one grapheme at a time
            // so combining marks (stress marks, Thai vowels/tones) aren't orphaned.
            let mut graphemes = before[0].graphemes(true);
            graphemes.next();
            before[0] = graphemes.as_str().to_string();
            if before[0].is_empty() {
                before.clear();
            }
        } else {
            before.remove(0);
        }
    }
    // (text, matched, space before)
    let mut tokens: Vec<(String, bool, bool)> = Vec::new();
    if cut {
        tokens.push(("…".into(), false, false));
    }
    for (k, w) in before.iter().enumerate() {
        tokens.push((w.clone(), false, k > 0));
    }
    for (k, w) in clean(&hit.matched).split(' ').filter(|w| !w.is_empty()).enumerate() {
        tokens.push((w.into(), true, if k == 0 { spaced_end && !before.is_empty() } else { true }));
    }
    for (k, w) in clean(&hit.after).split(' ').filter(|w| !w.is_empty()).enumerate() {
        tokens.push((w.into(), false, k > 0 || spaced_start));
    }
    struct LaidToken {
        text: String,
        matched: bool,
        spaced: bool,
        w: i32,
    }
    let mut wrapped: Vec<Vec<LaidToken>> = vec![Vec::new()];
    let mut x = 0;
    for (i, (text, matched, spaced)) in tokens.iter().enumerate() {
        let w = measure(text, *matched);
        let gap = if *spaced && x > 0 { space } else { 0 };
        let last_line = wrapped.len() == lines;
        let more = i + 1 < tokens.len();
        let limit = if last_line && more { width - ellipsis } else { width };
        if x > 0 && x + gap + w > limit {
            if last_line {
                wrapped.last_mut().unwrap().push(LaidToken {
                    text: "…".into(),
                    matched: false,
                    spaced: false,
                    w: ellipsis,
                });
                break;
            }
            wrapped.push(Vec::new());
            wrapped.last_mut().unwrap().push(LaidToken { text: text.clone(), matched: *matched, spaced: false, w });
            x = w;
            continue;
        }
        wrapped.last_mut().unwrap().push(LaidToken {
            text: text.clone(),
            matched: *matched,
            spaced: *spaced && x > 0,
            w,
        });
        x += gap + w;
    }
    wrapped
        .into_iter()
        .map(|mut line| {
            reorder_rtl_runs(&mut line, |t| &t.text, |t| t.spaced, |t, s| t.spaced = s);
            let mut x = 0;
            line.into_iter()
                .map(|t| {
                    let gap = if t.spaced && x > 0 { space } else { 0 };
                    let piece = Piece { text: t.text, matched: t.matched, x: x + gap };
                    x += gap + t.w;
                    piece
                })
                .collect()
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TokenDir {
    Ltr,
    Rtl,
    Neutral,
}

fn token_dir(text: &str) -> TokenDir {
    for c in text.chars() {
        if crate::gfx::is_rtl_char(c) {
            return TokenDir::Rtl;
        }
        if c.is_alphabetic() {
            return TokenDir::Ltr;
        }
    }
    TokenDir::Neutral
}

/// Reverses contiguous RTL runs (including neutral tokens between RTL tokens)
/// into visual left-to-right order while preserving inter-token spacing.
fn reorder_rtl_runs<T>(
    line: &mut [T],
    text: impl Fn(&T) -> &str,
    spaced: impl Fn(&T) -> bool,
    set_spaced: impl Fn(&mut T, bool),
) {
    let dirs: Vec<TokenDir> = line.iter().map(|t| token_dir(text(t))).collect();
    let mut i = 0;
    while i < dirs.len() {
        if dirs[i] != TokenDir::Rtl {
            i += 1;
            continue;
        }
        let start = i;
        let mut end = i;
        let mut j = i + 1;
        while j < dirs.len() && dirs[j] != TokenDir::Ltr {
            if dirs[j] == TokenDir::Rtl {
                end = j;
            }
            j += 1;
        }
        if end > start {
            // Preserve the gap before the run and reverse the internal gaps
            // along with the tokens so spaced and unspaced neighbours stay intact.
            let before_run = spaced(&line[start]);
            let internal: Vec<bool> = (start + 1..=end).map(|k| spaced(&line[k])).collect();
            line[start..=end].reverse();
            set_spaced(&mut line[start], before_run);
            for (offset, &gap) in internal.iter().rev().enumerate() {
                set_spaced(&mut line[start + 1 + offset], gap);
            }
        }
        i = end + 1;
    }
}

fn draw_snippet(cx: &mut DrawCx, hit: &SearchHit, rect: Rect, fg: u8, invert_match: bool) {
    let t = cx.theme;
    let regular = t.body.gray(fg);
    let bold = t.body.weight(Weight::SemiBold).gray(fg);
    let line_h = t.body.line_height().ceil() as i32;
    let lines = (rect.h / line_h).max(1) as usize;
    let laid = snippet_lines(hit, rect.w, lines, |s, matched| {
        cx.text.width(s, if matched { bold } else { regular }).ceil() as i32
    });
    let pad = t.mm(0.5);
    for (n, line) in laid.iter().enumerate() {
        let y = rect.y + n as i32 * line_h;
        for (k, piece) in line.iter().enumerate() {
            let style = if piece.matched { bold } else { regular };
            let w = cx.text.width(&piece.text, style).ceil() as i32;
            let r = Rect::new(rect.x + piece.x, y, (w + pad).min(rect.right() - rect.x - piece.x).max(0), line_h);
            if piece.matched && invert_match {
                // Exactly the glyphs, so touching punctuation stays visible;
                // adjacent words of a phrase join into one block.
                let joined = k > 0 && line[k - 1].matched;
                let left =
                    if joined { line[k - 1].x + cx.text.width(&line[k - 1].text, bold).ceil() as i32 } else { piece.x };
                cx.fill(Rect::new(rect.x + left, y + pad, piece.x + w - left, line_h - 2 * pad), INK_FILL);
                cx.line(&piece.text, style.gray(PAPER), r, HAlign::Left);
            } else {
                cx.line(&piece.text, style, r, HAlign::Left);
            }
        }
    }
}

pub(super) enum BarEvent {
    Previous,
    Next,
    Results,
    Return,
    Close,
    /// The fold button, or a swipe down on the bar: fold it.
    Fold,
    /// Show bar, or a swipe up on the folded bar: unfold it.
    Unfold,
}

/// The hit counter, `10 of 200`, with `…` while the search runs.
fn counter(session: &Session, l10n: L10n) -> String {
    let total = if session.running() { format!("{}…", session.hits.len()) } else { session.hits.len().to_string() };
    // No hit of a new query opened yet, or while a restarted search streams
    // hits again, the opened one may not be back yet.
    match session.current {
        Some(current) if current < session.hits.len() => {
            l10n.fmt("search-counter", &[("current", (current + 1).into()), ("total", total.into())])
        }
        _ => total,
    }
}

/// The hit › opens: the first one when none of this query's is open.
fn next_hit(session: &Session) -> usize {
    session.current.map_or(0, |c| c + 1)
}

/// Which part of the folded bar a touch started on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FoldedPart {
    Previous,
    Next,
    Show,
}

/// A strip over the bottom margin while visiting results: previous/next hit,
/// back to the list, return to where the search began, fold, or stay here.
/// The fold button (or a swipe down on the bar) folds it so the whole page
/// shows. Folded, it never draws over text: with the bottom bar on it takes
/// that bar's band (query, `‹ 10 of 200 ›`, Show bar), whose tap areas reach
/// up over the last line; with the bottom bar off it is a short line on the
/// bottom edge. Show bar, a tap on the line, or a swipe up from the bottom
/// edge unfolds it. It never folds itself: a hit under it stays under it
/// until the reader folds the bar.
pub(super) struct SearchBar {
    rect: Rect,
    folded: bool,
    /// The bottom bar's band the folded bar shows in, or None for the edge
    /// line. Set by `place_folded` before each draw.
    band: Option<Rect>,
    /// Tap areas of the folded band's ‹, › and Show bar, laid out by `draw`.
    band_touch: [(FoldedPart, Rect); 3],
    /// The edge line drawn when the bottom bar is off.
    edge: Rect,
    /// Where a touch reaches the edge line: at least a touch target.
    edge_touch: Rect,
    /// The folded part the current touch started on.
    pressed: Option<FoldedPart>,
    previous: IconButton,
    next: IconButton,
    counter: Rect,
    results: Button,
    back: Button,
    fold: IconButton,
    close: IconButton,
    owns: bool,
}

impl SearchBar {
    pub fn new(t: &Theme, screen: Rect, l10n: L10n) -> Self {
        let pad = t.mm(1.5);
        let rect = screen.split_bottom(t.target + 2 * pad).0;
        let row = rect.inset_xy(t.margin, pad);
        let gap = t.mm(1.5);
        let flexible = (row.w - 4 * t.target - 6 * gap) / 3;
        let mut x = row.x;
        let mut take = |w: i32| {
            let r = Rect::new(x, row.y, w, row.h);
            x += w + gap;
            r
        };
        let mut previous = IconButton::new(Icon::ChevronLeft);
        previous.place(take(t.target));
        let counter = take(flexible);
        let mut next = IconButton::new(Icon::ChevronRight);
        next.place(take(t.target));
        let mut results = Button::new(l10n.t("search-results"), ButtonKind::Secondary);
        results.place(take(flexible), t);
        let mut back = Button::new(l10n.t("search-return"), ButtonKind::Secondary);
        back.place(take(flexible), t);
        let mut fold = IconButton::new(Icon::ChevronDown);
        fold.place(take(t.target));
        let mut close = IconButton::new(Icon::Close);
        close.place(take(t.target));
        let centre = screen.center().x;
        let (edge_w, edge_h) = (t.mm(30.0), t.mm(1.0));
        let edge = Rect::new(centre - edge_w / 2, screen.bottom() - edge_h, edge_w, edge_h);
        let touch_w = 2 * t.target;
        let edge_touch = Rect::new(centre - touch_w / 2, screen.bottom() - t.target, touch_w, t.target);
        Self {
            rect,
            folded: false,
            band: None,
            band_touch: [FoldedPart::Previous, FoldedPart::Next, FoldedPart::Show].map(|p| (p, Rect::default())),
            edge,
            edge_touch,
            pressed: None,
            previous,
            next,
            counter,
            results,
            back,
            fold,
            close,
            owns: false,
        }
    }

    pub fn folded(&self) -> bool {
        self.folded
    }

    pub fn set_folded(&mut self, folded: bool) {
        self.folded = folded;
    }

    /// Where the folded bar shows: the page's bottom bar band, or the edge
    /// line when that bar is off. Call before each `draw`.
    pub fn place_folded(&mut self, bottom_bar: Option<Rect>) {
        self.band = bottom_bar;
    }

    #[cfg(test)]
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// The bar's buttons and the labels of Results and Return, for
    /// `screens/fit_tests.rs`.
    #[cfg(test)]
    pub fn fit_samples(&self, t: &Theme, text: &mut crate::gfx::TextRenderer) -> Vec<crate::ui::fit::Parts> {
        use crate::ui::fit::Parts;
        let buttons = [
            self.previous.rect(),
            self.next.rect(),
            self.results.rect(),
            self.back.rect(),
            self.fold.rect(),
            self.close.rect(),
        ];
        let mut samples = vec![Parts::new("SearchBar", self.rect, buttons)];
        for (name, button) in [("SearchBar Results", &self.results), ("SearchBar Return", &self.back)] {
            let (room, needed) = button.label_fit(text, t);
            samples.push(Parts::new(name, self.rect, []).title(room, needed));
        }
        samples
    }

    #[cfg(test)]
    pub fn results_label(&self) -> &str {
        &self.results.label
    }

    #[cfg(test)]
    pub fn fold_button(&self) -> Rect {
        self.fold.rect()
    }

    /// The folded bar's tap areas: ‹, › and Show bar in the band, or just
    /// the edge line's.
    #[cfg(test)]
    pub fn folded_touch(&self) -> Vec<Rect> {
        match self.band {
            Some(_) => self.band_touch.iter().map(|(_, r)| *r).collect(),
            None => vec![self.edge_touch],
        }
    }

    /// The folded part at `p`, if any.
    fn folded_part(&self, p: Point) -> Option<FoldedPart> {
        match self.band {
            Some(_) => self.band_touch.iter().find(|(_, r)| r.contains(p)).map(|(part, _)| *part),
            None => self.edge_touch.contains(p).then_some(FoldedPart::Show),
        }
    }

    /// Returns whether the bar owns this touch (it started on the bar, or on
    /// a folded bar's tap areas).
    pub fn on_gesture(&mut self, g: &Gesture) -> (bool, Option<BarEvent>) {
        if let Gesture::Down(p) = *g {
            self.pressed = if self.folded { self.folded_part(p) } else { None };
            self.owns = if self.folded { self.pressed.is_some() } else { self.rect.contains(p) };
        }
        if !self.owns {
            return (false, None);
        }
        if g.ends_touch() {
            self.owns = false;
        }
        if self.folded {
            let event = match (g, self.pressed) {
                (Gesture::Swipe { dir: Direction::Up, .. }, _) | (Gesture::Tap(_), Some(FoldedPart::Show)) => {
                    Some(BarEvent::Unfold)
                }
                (Gesture::Tap(_), Some(FoldedPart::Previous)) if self.previous.enabled => Some(BarEvent::Previous),
                (Gesture::Tap(_), Some(FoldedPart::Next)) if self.next.enabled => Some(BarEvent::Next),
                _ => None,
            };
            return (true, event);
        }
        let event = if self.previous.on_gesture(g) {
            Some(BarEvent::Previous)
        } else if self.next.on_gesture(g) {
            Some(BarEvent::Next)
        } else if self.results.on_gesture(g) {
            Some(BarEvent::Results)
        } else if self.back.on_gesture(g) {
            Some(BarEvent::Return)
        } else if self.fold.on_gesture(g) {
            Some(BarEvent::Fold)
        } else if self.close.on_gesture(g) {
            Some(BarEvent::Close)
        } else if matches!(g, Gesture::Swipe { dir: Direction::Down, .. }) {
            Some(BarEvent::Fold)
        } else {
            None
        };
        (true, event)
    }

    pub fn draw(&mut self, cx: &mut DrawCx, session: &Session) {
        let t = cx.theme;
        self.previous.enabled = session.current.is_some_and(|c| c > 0);
        self.next.enabled = next_hit(session) < session.hits.len();
        if self.folded {
            match self.band {
                Some(band) => self.draw_band(cx, session, band),
                None => {
                    // Rises from the screen edge: only its top corners are round.
                    let r = self.edge;
                    cx.canvas.fill_rounded_rect(r, r.h as f32 / 2.0, INK);
                    cx.fill(Rect::new(r.x, r.y + r.h / 2, r.w, r.h - r.h / 2), INK);
                }
            }
            return;
        }
        cx.fill(self.rect, PAPER);
        cx.hline(self.rect.y, self.rect.x, self.rect.right(), t.border, INK);
        cx.line(&counter(session, cx.l10n), t.small, self.counter, HAlign::Center);
        self.previous.draw(cx);
        self.next.draw(cx);
        self.results.draw(cx);
        self.back.enabled = session.origin.is_some();
        self.back.draw(cx);
        self.fold.draw(cx);
        self.close.draw(cx);
    }

    /// The folded bar in the bottom bar's band, in place of its slots: the
    /// query on the left, `‹ 10 of 200 ›` in the centre and Show bar on the
    /// right, all clipped to the band. Lays out the tap areas too.
    fn draw_band(&mut self, cx: &mut DrawCx, session: &Session, band: Rect) {
        let t = cx.theme;
        let caption = t.caption.gray(INK2);
        let bold = t.caption.weight(Weight::SemiBold).gray(INK);
        let (gap, small_gap) = (t.mm(2.0), t.mm(0.5));
        let chevron = ((t.caption.size * 1.25).round() as i32).min(band.h);
        let square = |x: i32, size: i32| Rect::new(x, band.y + (band.h - size) / 2, size, size);
        cx.fill(band, PAPER);

        // Centre: ‹ counter ›.
        let counter = counter(session, cx.l10n);
        let counter_w = cx.text.width(&counter, bold).ceil() as i32;
        let previous = square(band.center().x - (counter_w + 2 * gap + 2 * chevron) / 2, chevron);
        let counter_x = previous.right() + gap;
        let next = square(counter_x + counter_w + gap, chevron);
        let gray = |enabled: bool| if enabled { INK } else { INK3 };
        cx.icon(Icon::ChevronLeft, previous, chevron, gray(self.previous.enabled));
        cx.line_measured(&counter, bold, Rect::new(counter_x, band.y, band.right() - counter_x, band.h));
        cx.icon(Icon::ChevronRight, next, chevron, gray(self.next.enabled));

        // Right: Show bar ⌃.
        let label = cx.l10n.t("search-show-bar");
        let label_w = cx.text.width(&label, bold).ceil() as i32;
        let up = square(band.right() - chevron, chevron);
        let label_x = up.x - small_gap - label_w;
        cx.line_measured(&label, bold, Rect::new(label_x, band.y, band.right() - label_x, band.h));
        cx.icon(Icon::ChevronUp, up, chevron, INK);

        // Left: the query, ellipsized to fit before the counter.
        let search = square(band.x, (t.caption.size.round() as i32).min(band.h));
        let query_x = search.right() + small_gap;
        let query_w = previous.x - gap - query_x;
        if query_w > 0 {
            cx.icon(Icon::Search, search, search.w, INK2);
            let query = Rect::new(query_x, band.y, query_w, band.h);
            cx.line(&format!("“{}”", session.query), caption, query, HAlign::Left);
        }

        // Tap areas: a target tall from the screen bottom, over the last line.
        let bottom = self.rect.bottom();
        let target = |x: i32, w: i32| Rect::new(x, bottom - t.target, w, t.target);
        let around = |r: Rect| target(r.center().x - t.target / 2, t.target);
        let show_x = label_x - gap;
        self.band_touch = [
            (FoldedPart::Previous, around(previous)),
            (FoldedPart::Next, around(next)),
            (FoldedPart::Show, target(show_x, band.right() - show_x)),
        ];
    }
}

impl Reader {
    pub(super) fn open_search(&mut self, prefill: Option<&str>, cx: &mut EventCx) {
        let generation = self.cache.generation;
        let query = prefill.map(|q| q.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
        if !query.is_empty() && query != self.search.query {
            self.start_query(&query);
        } else {
            self.search.refresh(generation, &self.worker);
        }
        self.selection.clear();
        let mut view = SearchView::new(
            cx.theme,
            self.screen,
            &self.search,
            self.search.query.is_empty(),
            &self.store.settings().keyboard_layouts,
            cx.l10n,
        );
        view.reveal(&mut self.search);
        self.overlay = Overlay::Search(Box::new(view));
        cx.redraw();
    }
    /// Opens hit `index`; `unfold` shows the bar open (from Results)
    /// rather than keeping its folded state (stepping from the bar).
    pub(super) fn open_hit(&mut self, index: usize, unfold: bool, cx: &mut EventCx) {
        let Some(hit) = self.search.hits.get(index).cloned() else { return };
        let Some(shown) = self.shown.clone() else { return };
        // During a relayout the page numbers are about to change: queue the
        // hit's stable text position, like any other jump.
        let relayout = self.layout.busy();
        if !relayout && self.search.stale(self.cache.generation) {
            return;
        }
        self.search.origin.get_or_insert_with(|| Origin {
            position: shown.position.clone(),
            page: shown.number,
            generation: shown.generation,
        });
        self.search.current = Some(index);
        // The search bar's Return is the way back from hits.
        self.back = None;
        self.overlay = Overlay::None;
        let bar = self.search_bar.get_or_insert_with(|| SearchBar::new(cx.theme, self.screen, cx.l10n));
        if unfold {
            bar.set_folded(false);
        }
        self.highlight = None;
        self.highlight_found = None;
        if self.jump_position(Some(hit.page), hit.range.start.clone(), cx) && !relayout {
            self.next_highlight += 1;
            let request = SelectionRequest {
                generation: self.cache.generation,
                page: hit.page,
                id: HIGHLIGHT_ID | self.next_highlight,
            };
            self.highlight_pending = Some(request);
            let query = if self.pdf.is_some() {
                SelectionQuery::Boxes { at: hit.range.start.clone(), boxes: hit.boxes.clone() }
            } else {
                SelectionQuery::Range(hit.range.clone())
            };
            self.worker.send(Command::Select { request, query });
        }
        cx.redraw();
    }
    /// Highlights a search hit on the displayed page.
    pub(super) fn show_hit(&mut self, request: SelectionRequest, rects: Vec<Rect>) {
        self.highlight = Some((request, rects));
    }
    /// The highlight of a search hit for `request` fits the displayed page
    /// in the current layout (and, in a PDF, the part `at` names).
    pub(super) fn hit_shown(&self, request: SelectionRequest, at: &Position) -> bool {
        if self.layout.busy() {
            return false;
        }
        self.shown.as_ref().is_some_and(|p| {
            (p.generation, p.number) == (self.cache.generation, request.page)
                && p.generation == request.generation
                && (self.pdf.is_none() || pdf::parse_position(at).is_some_and(|(_, part)| part == p.part))
        })
    }
    fn return_to_origin(&mut self, cx: &mut EventCx) {
        let Some(origin) = self.search.origin.clone() else { return };
        let page = (origin.generation == self.cache.generation).then_some(origin.page);
        if self.jump_position(page, origin.position, cx) {
            self.search.origin = None;
            self.search_bar = None;
            self.highlight = None;
            self.highlight_pending = None;
            self.highlight_found = None;
            self.overlay = Overlay::None;
        }
        cx.redraw();
    }
    pub(super) fn on_bar(&mut self, event: BarEvent, cx: &mut EventCx) {
        // After a relayout the old hits are useless, so restart first; during
        // the layout debounce the book thread would drop that, so on_tick
        // restarts it once Layout is queued and a hit opened meanwhile goes by
        // its text position. After a sleep interruption the hits are still
        // valid: step through them, then restart the search so it streams the
        // rest. Closing the bar or returning never restarts it.
        let restart = matches!(event, BarEvent::Previous | BarEvent::Next) && self.layout.due().is_none();
        let stale = self.search.stale(self.cache.generation);
        if restart && stale {
            self.search.refresh(self.cache.generation, &self.worker);
        }
        match event {
            BarEvent::Previous => {
                if let Some(current) = self.search.current.filter(|&c| c > 0) {
                    self.open_hit(current - 1, false, cx);
                }
            }
            BarEvent::Next => self.open_hit(next_hit(&self.search), false, cx),
            BarEvent::Results => self.open_search(None, cx),
            BarEvent::Return => self.return_to_origin(cx),
            BarEvent::Close => {
                self.search.origin = None;
                self.search_bar = None;
                self.highlight = None;
                self.highlight_pending = None;
                self.highlight_found = None;
            }
            BarEvent::Fold | BarEvent::Unfold => {
                if let Some(bar) = &mut self.search_bar {
                    bar.set_folded(matches!(event, BarEvent::Fold));
                }
            }
        }
        if restart && !stale {
            self.search.refresh(self.cache.generation, &self.worker);
        }
    }
    /// A new query: the old one's hit mark goes, but the bar and the way
    /// back to where searching began stay until a hit of the new one opens.
    fn start_query(&mut self, query: &str) {
        self.search_redraw = None;
        self.highlight = None;
        self.highlight_pending = None;
        self.highlight_found = None;
        self.search.start(query, self.cache.generation, &self.worker);
    }
    pub(super) fn on_search(&mut self, event: SearchEvent, cx: &mut EventCx) {
        match event {
            SearchEvent::Close => self.overlay = Overlay::None,
            SearchEvent::Submit(query) => self.start_query(&query),
            SearchEvent::Open(index) => self.open_hit(index, true, cx),
            SearchEvent::Return => self.return_to_origin(cx),
        }
        cx.redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::TextRange;

    fn hit(before: &str, matched: &str, after: &str) -> SearchHit {
        SearchHit {
            range: TextRange { start: Position("s".into()), end: Position("e".into()) },
            page: 3,
            before: before.into(),
            matched: matched.into(),
            after: after.into(),
            boxes: Vec::new(),
        }
    }

    fn text(lines: &[Vec<Piece>]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                let mut s = String::new();
                for p in line {
                    while s.chars().count() < p.x as usize {
                        s.push(' ');
                    }
                    if p.matched {
                        s.push('[');
                        s.push_str(&p.text);
                        s.push(']');
                    } else {
                        s.push_str(&p.text);
                    }
                }
                s
            })
            .collect()
    }

    /// The folded bar never draws over text: only in the bottom bar's band,
    /// or in the bottom millimetre when that bar is off.
    #[test]
    fn a_folded_bar_draws_only_in_the_bottom_bar_or_on_the_edge() {
        use crate::gfx::{Canvas, IconRenderer, TextRenderer};
        let t = Theme::for_dpi(150);
        let screen = Rect::new(0, 0, 600, 800);
        let session = Session {
            query: "a long query that cannot fit before the counter".into(),
            hits: vec![hit("a ", "Ada", " b"); 200],
            current: Some(9),
            ..Session::default()
        };
        let band = crate::page_layout::PageLayout::default().geometry(600, 800, t.dpi).bottom_bar.unwrap();
        let edge = Rect::new(0, 800 - t.mm(1.0), 600, t.mm(1.0));
        for (bottom_bar, inside) in [(Some(band), band), (None, edge)] {
            let mut canvas = Canvas::new(600, 800);
            canvas.fill(PAPER);
            let mut bar = SearchBar::new(&t, screen, L10n::default());
            bar.set_folded(true);
            bar.place_folded(bottom_bar);
            let (mut text, mut icons) = (TextRenderer::new(), IconRenderer::default());
            bar.draw(&mut DrawCx::english(&mut canvas, &mut text, &mut icons, &t, &mut vec![]), &session);
            let pixels = canvas.gray_data();
            let ink = |r: Rect| {
                (r.y..r.bottom())
                    .flat_map(|y| (r.x..r.right()).map(move |x| pixels[y as usize * 600 + x as usize]))
                    .filter(|&p| p < PAPER)
                    .count()
            };
            let all = ink(screen);
            assert!(all > 0);
            assert_eq!(ink(inside), all, "nothing outside {inside:?}");
        }
    }

    /// One pixel per character; brackets mark the match in `text`.
    fn mono(s: &str, matched: bool) -> i32 {
        s.chars().count() as i32 + if matched { 2 } else { 0 }
    }

    #[test]
    fn snippets_keep_the_match_early_and_respect_punctuation_and_width() {
        let laid = snippet_lines(&hit("“Paragraph 12. ", "Ada", ", watched the tide while ships came"), 40, 2, mono);
        assert_eq!(text(&laid), ["“Paragraph 12. [Ada], watched the tide", "while ships came"]);
        // Long context before the match is shortened to a leading ellipsis,
        // a partial first word is dropped, and the last line ends in an ellipsis.
        let long = format!("{}tail words before ", "x".repeat(SNIPPET_BEFORE));
        let laid =
            snippet_lines(&hit(&long, "New York", " and a long list of places after it and more beyond"), 30, 2, mono);
        let lines = text(&laid);
        assert!(lines[0].starts_with('…') && lines[0].contains("[New] [York]"), "{lines:?}");
        assert!(lines[1].ends_with('…') && lines[1].chars().count() <= 30, "{lines:?}");
        assert!(laid.iter().flatten().all(|p| p.x + mono(&p.text, p.matched) <= 30));
        // Matches inside a word keep their neighbours attached; soft hyphens go.
        let laid = snippet_lines(&hit("Love", "lace", "\u{ad}ly"), 30, 2, mono);
        assert_eq!(text(&laid), ["Love[lace]ly"]);
    }

    #[test]
    fn unspaced_text_keeps_its_before_context() {
        let before = "字".repeat(SNIPPET_BEFORE);
        let laid = snippet_lines(&hit(&before, "匹配", "后文"), 40, 2, mono);
        let lines = text(&laid);
        assert!(lines[0].starts_with('…') && lines[0].contains("字字字[匹配]"), "{lines:?}");
    }

    #[test]
    fn unspaced_before_context_drops_whole_graphemes() {
        // 12 chars (11 graphemes), width 30 -> before limit 12, ellipsis 1 -> max 11.
        // Dropping a single code point would orphan U+0301 at the start of the token.
        let laid = snippet_lines(&hit("о\u{0301}бвгдежзикл", "м", ""), 30, 2, mono);
        let kept = &laid[0][1].text;
        assert_eq!(kept, "бвгдежзикл");
        assert!(!kept.starts_with('\u{0301}'));

        // Same with zero-width combining marks (e.g. Thai vowel + tone mark).
        let by_grapheme = |s: &str, matched: bool| s.graphemes(true).count() as i32 + if matched { 2 } else { 0 };
        let laid = snippet_lines(&hit("ก\u{0e34}\u{0e49}ข\u{0e35}\u{0e48}คงจ", "ฉ", ""), 12, 2, by_grapheme);
        assert_eq!(laid[0][1].text, "คงจ");
    }

    #[test]
    fn multi_word_rtl_phrases_display_in_visual_rtl_order() {
        // Pure multi-word Hebrew phrase: logical "שלום עליכם" places "עליכם" to the left of "שלום".
        let laid = snippet_lines(&hit("", "שלום עליכם", ""), 40, 2, mono);
        assert_eq!(text(&laid), ["[עליכם] [שלום]"]);
        // Mixed LTR + multi-word RTL phrase: LTR stays LTR, embedded RTL run reverses.
        let laid = snippet_lines(&hit("He said ", "שלום עליכם", " today"), 60, 2, mono);
        assert_eq!(text(&laid), ["He said [עליכם] [שלום] today"]);
        // Multi-word Arabic with neutral punctuation inside the RTL run.
        let laid = snippet_lines(&hit("«", "السلام عليكم", "»"), 40, 2, mono);
        assert_eq!(text(&laid), ["«[عليكم] [السلام]»"]);
        // Match inside an RTL word keeps pieces unspaced in RTL order.
        let laid = snippet_lines(&hit("ב", "שלום", "ו"), 40, 2, mono);
        assert_eq!(text(&laid), ["ו[שלום]ב"]);
    }

    #[test]
    fn session_accepts_only_current_replies_and_refreshes_stale_layouts() {
        let (worker, commands) = Worker::recording_stub();
        let mut session = Session::default();
        session.start("  Ada   Lovelace ", 4, &worker);
        assert_eq!(session.query, "Ada Lovelace");
        let first = match commands.try_recv().unwrap() {
            Command::Search { request, query } => {
                assert_eq!(query, "Ada Lovelace");
                request
            }
            _ => panic!("expected a search"),
        };
        let batch = |n: usize, status| SearchBatch {
            hits: (0..n).map(|_| hit("", "Ada", "")).collect(),
            searched_pages: 5,
            pages: 10,
            status,
        };
        assert!(session.receive(first, Ok(batch(2, SearchStatus::Searching))));
        let l10n = L10n::default();
        assert_eq!(session.summary(l10n), "2 matches so far · 50%");
        session.current = Some(1);
        session.start("other", 4, &worker);
        assert!(!session.receive(first, Ok(batch(3, SearchStatus::Finished))), "obsolete request");
        assert!(session.hits.is_empty() && session.current.is_none());
        let second = match commands.try_recv().unwrap() {
            Command::Search { request, .. } => request,
            _ => panic!("expected a search"),
        };
        assert!(second.id > first.id);
        session.cancel(&worker);
        assert!(matches!(commands.try_recv(), Ok(Command::CancelSearch)));
        assert!(!session.receive(second, Ok(batch(1, SearchStatus::Finished))), "cancelled before sleep");
        // Using search again resumes an interrupted or relaid-out session,
        // keeping the opened hit.
        session.current = Some(0);
        session.refresh(4, &worker);
        let third = match commands.try_recv().unwrap() {
            Command::Search { request, .. } => request,
            _ => panic!("expected a resumed search"),
        };
        assert_eq!(session.current, Some(0));
        assert!(session.receive(third, Ok(batch(1, SearchStatus::Finished))));
        assert_eq!(session.summary(l10n), "1 match");
        session.refresh(4, &worker);
        assert!(commands.try_recv().is_err(), "fresh results are kept");
        session.refresh(5, &worker);
        assert!(matches!(
            commands.try_recv(),
            Ok(Command::Search { request: SearchRequest { generation: 5, .. }, .. })
        ));
        assert!(session.stale(4) && !session.stale(5));
        session.start("   ", 5, &worker);
        assert!(matches!(commands.try_recv(), Ok(Command::CancelSearch)));
        assert_eq!(session.summary(l10n), "Type a word or phrase");
    }

    #[test]
    fn search_labels_use_book_pages_and_hide_stale_results() {
        use crate::document::{PageMap, PageMapEntry};
        use crate::page_layout::PageNumbers;
        let map = PageMap {
            entries: vec![PageMapEntry { label: "12".into(), page: 3 }, PageMapEntry { label: "13".into(), page: 3 }],
        };
        let screen =
            PageNumbering { map: &map, mode: PageNumbers::Screen, hidden: crate::reader::hidden::Hidden::none() };
        let book = PageNumbering { map: &map, mode: PageNumbers::Book, hidden: crate::reader::hidden::Hidden::none() };
        let l10n = L10n::default();
        assert_eq!(result_context("Chapter 1", 3, false, screen, l10n), "Chapter 1 · page 4");
        assert_eq!(result_context("Chapter 1", 3, false, book, l10n), "Chapter 1 · page 12");
        assert_eq!(result_context("الفصل الأول", 3, false, screen, l10n), "\u{2068}الفصل الأول\u{2069} · page 4");
        assert_eq!(result_context("الفصل الأول", 3, true, book, l10n), "الفصل الأول");
        assert_eq!(result_context("Cover", 0, false, book, l10n), "Cover");
        assert_eq!(result_context("Chapter 1", 3, true, book, l10n), "Chapter 1");
        let origin = Origin { position: Position("p".into()), page: 3, generation: 2 };
        assert_eq!(return_label(&origin, 2, screen, l10n), "Return to page 4");
        assert_eq!(return_label(&origin, 2, book, l10n), "Return to page 12");
        assert_eq!(return_label(&origin, 3, book, l10n), "Return");
        let front = Origin { position: Position("f".into()), page: 0, generation: 2 };
        assert_eq!(return_label(&front, 2, book, l10n), "Return");
    }
}
