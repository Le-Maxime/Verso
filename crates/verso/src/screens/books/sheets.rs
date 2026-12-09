//! The Books sheets: `NameSheet` (naming a folder), `Details` (a book's
//! details, paged by `detail_pages`, synopsis from `synopsis_html`),
//! `ConfirmDelete` and `PageJump`, plus `refresh_sheet_page`.
use super::text::reading_stats;
use super::*;

#[derive(Clone)]
pub(super) enum NameOperation {
    Create(PathBuf),
    Rename(PathBuf),
}
pub(super) enum NameEvent {
    Submit,
    Cancel,
}
pub(super) struct NameSheet {
    pub(super) sheet: Sheet,
    pub(super) operation: NameOperation,
    pub(super) field: TextField,
    pub(super) keyboard: Keyboard,
    pub(super) submit: Button,
    pub(super) cancel: Button,
    pub(super) error: String,
    pub(super) error_rect: Rect,
}
impl NameSheet {
    pub(super) fn new(t: &Theme, screen: Rect, operation: NameOperation, layouts: &[KeyboardLayout]) -> Self {
        let (title, label, value) = match &operation {
            NameOperation::Create(_) => (crate::i18n::tr("New folder"), crate::i18n::tr("Create"), String::new()),
            NameOperation::Rename(path) => {
                (crate::i18n::tr("Rename folder"), crate::i18n::tr("Rename"), collections::name(path))
            }
        };
        let mut keyboard = Keyboard::new(layouts);
        keyboard.set_submit(label);
        keyboard.visible = true;
        keyboard.place(screen, t);
        // Reserve the tallest language keyboard, keeping the editor stationary
        // while languages change and on the smaller simulator panels.
        let height = (screen.bottom() - keyboard.rect().y + t.target + t.mm(50.0)).min(screen.h - t.top_bar);
        let sheet = Sheet::open(title, height, screen, t);
        let area = sheet.content(t);
        let mut field = TextField::new(crate::i18n::tr("Folder name"));
        field.edit(&TextInput::Insert(value));
        field.focused = true;
        let landscape = screen.w > screen.h;
        let field_w = if landscape { area.w * 3 / 5 - t.mm(3.0) } else { area.w };
        field.place(Rect::new(area.x, area.y, field_w, t.target));
        let error_rect =
            Rect::new(area.x, area.y + t.target + t.mm(1.0), area.w, t.mm(if landscape { 6.0 } else { 7.0 }));
        let y = error_rect.bottom() + t.mm(1.0);
        let width = (area.w - t.mm(3.0)) / 2;
        let mut submit = Button::new(label, ButtonKind::Primary);
        submit.place(Rect::new(area.right() - width, y, width, t.button_h), t);
        let mut cancel = Button::new(crate::i18n::tr("Cancel"), ButtonKind::Secondary);
        cancel.place(Rect::new(area.x, y, width, t.button_h), t);
        if landscape {
            let width = (area.w - field_w - 2 * t.mm(3.0)) / 2;
            cancel.place(Rect::new(area.x + field_w + t.mm(3.0), area.y, width, t.target), t);
            submit.place(Rect::new(area.right() - width, area.y, width, t.target), t);
        }
        Self { sheet, operation, field, keyboard, submit, cancel, error: String::new(), error_rect }
    }
    pub(super) fn draw(&mut self, cx: &mut DrawCx) {
        self.sheet.draw(cx);
        self.field.draw(cx);
        cx.paragraph(&self.error, cx.theme.caption, self.error_rect, HAlign::Left);
        self.submit.draw(cx);
        self.cancel.draw(cx);
        self.keyboard.draw(cx);
    }
    pub(super) fn edit(&mut self, input: &TextInput) -> Option<NameEvent> {
        match input {
            TextInput::Submit => return Some(NameEvent::Submit),
            TextInput::Dismiss => {
                self.keyboard.visible = false;
                self.field.focused = false;
            }
            _ if self.field.focused && self.field.edit(input) => self.error.clear(),
            _ => {}
        }
        None
    }
    pub(super) fn on_gesture(&mut self, g: &Gesture, t: &Theme) -> Option<NameEvent> {
        if self.keyboard.visible
            && let Some(input) = self.keyboard.on_gesture_inside(g, t)
        {
            return input.and_then(|i| self.edit(&i));
        }
        if self.sheet.on_gesture(g) || self.cancel.on_gesture(g) {
            return Some(NameEvent::Cancel);
        }
        if self.submit.on_gesture(g) {
            return Some(NameEvent::Submit);
        }
        if self.field.on_gesture(g) {
            self.field.focused = true;
            self.keyboard.visible = true;
        }
        None
    }
}

/// A synopsis as HTML for the styled text reader. Plain text (no tags) keeps
/// its paragraphs, which HTML would run together: blank lines part
/// paragraphs, single newlines break lines.
pub(super) fn synopsis_html(text: &str) -> String {
    let markup = text
        .match_indices('<')
        .any(|(i, _)| text[i + 1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!'));
    if markup {
        return text.to_owned();
    }
    let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace("\r\n", "\n");
    let mut html = String::with_capacity(escaped.len() + 64);
    let mut paragraph = Vec::new();
    for line in escaped.lines().map(str::trim).chain([""]) {
        if line.is_empty() {
            if !paragraph.is_empty() {
                html.push_str(&format!("<p>{}</p>", paragraph.join("<br>")));
                paragraph.clear();
            }
        } else {
            paragraph.push(line);
        }
    }
    html
}

/// A sheet of paged plain text, e.g. book details or a full folder path.
pub(crate) struct Details {
    pub(super) sheet: Sheet,
    pub(super) pager: Pager,
    pub(super) pages: Vec<String>,
    pub(super) content: String,
    pub(super) text: Rect,
}
impl Details {
    pub(super) fn new(t: &Theme, screen: Rect, book: &Book, state: &BookState) -> Self {
        let ru = crate::i18n::is_ru();
        let author = if book.metadata.authors.is_empty() { crate::i18n::tr("Unknown") } else { &book.metadata.authors };
        let series = book
            .metadata
            .series_label()
            .map(|s| if ru { format!("\n\nСерия: {s}") } else { format!("\n\nSeries: {s}") })
            .unwrap_or_default();
        let home_tag = if state.hidden_from_continue {
            crate::i18n::tr(" (removed from Home)")
        } else if state.pinned() {
            crate::i18n::tr(" (pinned to Home)")
        } else {
            ""
        };
        let err = book
            .error
            .as_ref()
            .map(|e| {
                if ru {
                    format!("\n\nОшибка метаданных: {e}")
                } else {
                    format!("\n\nMetadata error: {e}")
                }
            })
            .unwrap_or_default();
        let lang = library::language::describe(&book.metadata.language, state.language.as_ref());
        let content = if ru {
            format!(
                "{}\n\nАвтор: {author}{series}\n\nЯзык: {lang}\n\nСтатус: {}{home_tag}\n\nФайл: {}{err}",
                book.metadata.title,
                status(state),
                book.path.display(),
            )
        } else {
            format!(
                "{}\n\nAuthor: {author}{series}\n\nLanguage: {lang}\n\nStatus: {}{home_tag}\n\nFile: {}{err}",
                book.metadata.title,
                status(state),
                book.path.display(),
            )
        } + &reading_stats(state).map(|stats| format!("\n\n{stats}")).unwrap_or_default();
        Self::from_text(t, screen, crate::i18n::tr("Book details"), content)
    }
    pub(crate) fn from_text(t: &Theme, screen: Rect, title: &str, content: String) -> Self {
        let sheet = Sheet::open(title, screen.h * 3 / 4, screen, t);
        let area = sheet.content(t);
        let mut pager = Pager::new(1);
        pager.place(Rect::new(area.x, area.bottom() - t.mm(11.0), area.w, t.mm(11.0)), t);
        let text = Rect { h: area.h - t.mm(13.0), ..area };
        Self { sheet, pager, pages: Vec::new(), content, text }
    }
    pub(crate) fn draw(&mut self, cx: &mut DrawCx) {
        if self.pages.is_empty() {
            self.pages = detail_pages(cx.text, &self.content, cx.theme.body, self.text);
            self.pager.set(0, self.pages.len());
        }
        self.sheet.draw(cx);
        if let Some(page) = self.pages.get(self.pager.page) {
            let height = cx.text.measure(page, cx.theme.body, Some(self.text.w as f32)).1.ceil() as i32;
            cx.paragraph(page, cx.theme.body, Rect { h: height.min(self.text.h), ..self.text }, HAlign::Left);
        }
        self.pager.draw(cx);
    }
    /// True when the sheet should close.
    pub(crate) fn on_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> bool {
        if self.sheet.on_gesture(g) {
            return true;
        }
        let page = self.pager.page;
        self.pager.on_gesture(g);
        if let Gesture::Swipe { dir, .. } = g {
            self.pager.on_swipe(*dir);
        }
        if page != self.pager.page {
            refresh_sheet_page(self.sheet.rect(), cx);
        }
        false
    }
    pub(crate) fn on_key(&mut self, key: crate::platform::KeyAction, cx: &mut EventCx) {
        if self.pager.on_key(key).is_some() {
            refresh_sheet_page(self.sheet.rect(), cx);
        }
    }
}

/// Cleans a text sheet after a page change: a flash in light mode, none in
/// dark, where text on black ghosts too little to be worth a white flash.
pub(super) fn refresh_sheet_page(rect: Rect, cx: &mut EventCx) {
    cx.refresh(rect, if cx.dark { RefreshMode::Ui } else { RefreshMode::Full });
}

/// What a library confirmation sheet acts on once accepted.
#[derive(Clone)]
pub(super) enum ConfirmRequest {
    /// Waiting for the worker's count before this becomes `Item`.
    CountItem(Target),
    /// Waiting for the worker's count before this becomes `Selection`.
    CountSelection(Vec<Target>),
    Item(Target),
    Selection(Vec<Target>),
    /// Mark every book beneath a folder finished (true) or unfinished.
    /// Mark the books (ids) of a folder or group (its name) finished or not.
    Mark(String, Vec<String>, bool),
}

/// "Delete book?" with Cancel and Delete. Nothing is removed until Delete.
/// Also asks before deleting a dictionary set.
pub(crate) struct ConfirmDelete<T> {
    pub(crate) target: T,
    pub(super) sheet: Sheet,
    pub(super) message: String,
    pub(super) text: Rect,
    pub(crate) cancel: Button,
    pub(crate) delete: Button,
    /// A count or confirmed operation is running; the sheet ignores touches.
    pub(super) working: bool,
}
impl<T> ConfirmDelete<T> {
    pub(crate) fn new(t: &Theme, screen: Rect, target: T, title: &str, message: String) -> Self {
        Self::with_action(t, screen, target, title, message, crate::i18n::tr("Delete"), Icon::Trash)
    }
    /// Like `new`, with another name and icon on the accepting button.
    pub(crate) fn with_action(
        t: &Theme,
        screen: Rect,
        target: T,
        title: &str,
        message: String,
        action: &str,
        icon: Icon,
    ) -> Self {
        let sheet = Sheet::open(title, t.mm(62.0).min(screen.h - t.top_bar), screen, t);
        let c = sheet.content(t);
        let buttons_y = c.bottom() - t.margin - t.button_h;
        let text = Rect { h: buttons_y - c.y - t.mm(3.0), ..c };
        let w = (c.w - t.mm(3.0)) / 2;
        let mut cancel = Button::new(crate::i18n::tr("Cancel"), ButtonKind::Secondary);
        cancel.place(Rect::new(c.x, buttons_y, w, t.button_h), t);
        let mut delete = Button::new(action, ButtonKind::Primary).with_icon(icon);
        delete.place(Rect::new(c.right() - w, buttons_y, w, t.button_h), t);
        Self { target, sheet, message, text, cancel, delete, working: false }
    }
    pub(crate) fn draw(&self, cx: &mut DrawCx) {
        self.sheet.draw(cx);
        let height = cx.text.measure(&self.message, cx.theme.body, Some(self.text.w as f32)).1.ceil() as i32;
        cx.paragraph(&self.message, cx.theme.body, Rect { h: height.min(self.text.h), ..self.text }, HAlign::Left);
        self.cancel.draw(cx);
        self.delete.draw(cx);
    }
    /// Some(true) to delete, Some(false) to close without deleting.
    pub(crate) fn on_gesture(&mut self, g: &Gesture) -> Option<bool> {
        if self.working {
            return None;
        }
        if self.sheet.on_gesture(g) || self.cancel.on_gesture(g) {
            return Some(false);
        }
        self.delete.on_gesture(g).then_some(true)
    }
}
impl ConfirmDelete<ConfirmRequest> {
    pub(super) fn start_counting(&mut self) {
        self.message = match &self.target {
            ConfirmRequest::CountItem(_) => crate::i18n::tr("Counting folder contents…").into(),
            ConfirmRequest::CountSelection(_) => crate::i18n::tr("Counting selected items…").into(),
            _ => unreachable!("only a new folder or selection delete counts first"),
        };
        self.cancel.enabled = false;
        self.delete.enabled = false;
        self.working = true;
    }
    pub(super) fn finish_counting(&mut self, target: ConfirmRequest, message: String) {
        self.target = target;
        self.message = message;
        self.cancel.enabled = true;
        self.delete.enabled = true;
        self.working = false;
    }
    pub(super) fn start_working(&mut self) {
        self.message = match &self.target {
            ConfirmRequest::Selection(targets) => {
                if crate::i18n::is_ru() {
                    format!("Удаление ({})…", counted(targets.len(), "item"))
                } else {
                    format!("Deleting {}…", counted(targets.len(), "item"))
                }
            }
            ConfirmRequest::Item(_) => crate::i18n::tr("Deleting…").into(),
            ConfirmRequest::Mark(name, ..) => {
                if crate::i18n::is_ru() {
                    format!("Обновление «{name}»…")
                } else {
                    format!("Marking “{name}”…")
                }
            }
            ConfirmRequest::CountItem(_) | ConfirmRequest::CountSelection(_) => {
                unreachable!("a counting sheet has no enabled accept button")
            }
        };
        self.cancel.enabled = false;
        self.delete.enabled = false;
        self.working = true;
    }
}

/// "Go to page": a slider over the browsing pages. Releasing it jumps there.
pub(super) struct PageJump {
    pub(super) sheet: Sheet,
    pub(super) slider: Slider,
    pub(super) label: Rect,
    pub(super) start: Rect,
}
pub(super) enum JumpEvent {
    Close,
    Go(usize),
}
impl PageJump {
    pub(super) fn new(t: &Theme, screen: Rect, page: usize, pages: usize) -> Self {
        let sheet = Sheet::open(crate::i18n::tr("Go to page"), t.mm(42.0), screen, t);
        let c = sheet.content(t);
        let label = Rect::new(c.x, c.y + t.mm(1.0), c.w, t.mm(8.0));
        let start = Rect::new(c.x, label.bottom(), c.w, t.mm(6.0));
        let mut slider = Slider::new(0.0, pages.saturating_sub(1) as f32, 1.0, page as f32);
        slider.place(Rect::new(c.x, start.bottom() + t.mm(5.0), c.w, t.mm(6.0)), t);
        Self { sheet, slider, label, start }
    }
    pub(super) fn page(&self) -> usize {
        self.slider.value as usize
    }
    pub(super) fn draw(&self, cx: &mut DrawCx, pages: usize, start: &str) {
        let t = cx.theme;
        self.sheet.draw(cx);
        let page_lbl = if crate::i18n::is_ru() {
            format!("Страница {} из {pages}", self.page() + 1)
        } else {
            format!("Page {} of {pages}", self.page() + 1)
        };
        cx.line(&page_lbl, t.title, self.label, HAlign::Left);
        if !start.is_empty() {
            let starts = if crate::i18n::is_ru() {
                format!("Начинается с: {start}")
            } else {
                format!("Starts with {start}")
            };
            cx.line(&starts, t.body.gray(INK2), self.start, HAlign::Left);
        }
        self.slider.draw(cx);
    }
    pub(super) fn on_gesture(&mut self, g: &Gesture) -> Option<JumpEvent> {
        if self.sheet.on_gesture(g) {
            return Some(JumpEvent::Close);
        }
        match self.slider.on_gesture(g) {
            Some(SliderEvent::Released(v)) => Some(JumpEvent::Go(v as usize)),
            _ => None,
        }
    }
}

pub(super) fn detail_pages(
    renderer: &mut crate::gfx::TextRenderer,
    content: &str,
    style: crate::gfx::TextStyle,
    area: Rect,
) -> Vec<String> {
    let mut pages = Vec::new();
    let mut rest = content;
    while !rest.is_empty() {
        let boundaries: Vec<_> =
            rest.char_indices().map(|(i, _)| i).take(4096).chain(std::iter::once(rest.len())).collect();
        let mut low = 1;
        let mut high = boundaries.len() - 1;
        while low < high {
            let mid = (low + high).div_ceil(2);
            if renderer.measure(&rest[..boundaries[mid]], style, Some(area.w as f32)).1 <= area.h as f32 {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        let end = boundaries[low];
        pages.push(rest[..end].to_owned());
        rest = &rest[end..];
    }
    pages
}

/// The Books sheets in their fullest state, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(in crate::screens) fn fit_samples(
    t: &Theme,
    screen: Rect,
    text: &mut crate::gfx::TextRenderer,
) -> Vec<crate::ui::fit::Parts> {
    use crate::ui::fit::{Parts, text_h};
    let line = |style: crate::gfx::TextStyle| style.line_height().ceil() as i32;
    let name = NameSheet::new(t, screen, NameOperation::Rename("/books/A folder with a long name".into()), &[]);
    let error = text_h(text, "A folder with this name already exists.", t.caption, name.error_rect.w);
    let crash = CrashSheet::new(t, screen, crate::report::CrashNotice { filename: "crash-20261122-123000.txt".into() });
    let details = Details::from_text(t, screen, "Book details", "A long line of details. ".repeat(200));
    let message = selection::selection_delete_message(&files::Contents { books: 12, folders: 2, other_files: 3 }, true);
    let confirm = ConfirmDelete::new(t, screen, (), "Delete 15 items?", message);
    let jump = PageJump::new(t, screen, 3, 10);
    let mut samples = vec![
        Parts::new("NameSheet", name.sheet.rect(), [name.cancel.rect(), name.submit.rect()])
            .body(name.error_rect, error)
            .keyboard(name.keyboard.rect()),
        Parts::new("CrashSheet", crash.sheet.rect(), [crash.ok.rect()])
            .body(crash.body, text_h(text, &crash.message(), t.small, crash.body.w)),
        Parts::new("Details", details.sheet.rect(), [details.pager.rect()]).body(details.text, line(t.body)),
        Parts::new("ConfirmDelete", confirm.sheet.rect(), [confirm.cancel.rect(), confirm.delete.rect()])
            .body(confirm.text, text_h(text, &confirm.message, t.body, confirm.text.w)),
        Parts::new("PageJump", jump.sheet.rect(), [jump.slider.bounds()])
            .body(jump.label, line(t.title))
            .body(jump.start, line(t.body)),
    ];
    samples.extend(moving::fit_samples(t, screen, text));
    samples
}
