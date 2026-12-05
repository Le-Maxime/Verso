//! Settings → Display → Interface: links to the Interface font, Dark mode,
//! Top Drawer and Keyboard layouts pages, and Confirm before exiting; plus
//! the Keyboard layouts page. Interface font is the font list (`FontList::page`)
//! with "Inter (default)" first and no "Publisher font". A tap saves the
//! font's name and file (Inter saves `None`) and returns `Action::UiFont`;
//! the app then rebuilds every screen in the new font and lands back here.
use crate::document::FontFace;
use crate::geom::Rect;
use crate::platform::KeyAction;
use crate::screens::downloads::DownloadsScreen;
use crate::screens::text_sheet::{FirstFont, FontEvent, FontList, INTER, MoreFonts};
use crate::screens::{Action, EventCx, RelayoutState, Screen};
use crate::store::{Settings, Store, UiFont};
use crate::ui::gesture::Gesture;
use crate::ui::theme::{PAPER, Theme};
use crate::ui::widget::DrawCx;
use crate::ui::widgets::{KeyboardLayout, TopBar, fix_keyboard_layouts};

use super::model::{Page, Row, RowEvent, RowId, Section};
use super::{Env, PageId, SettingsScreen, join, save};

/// The interface font's name, for its row and search.
pub(super) fn font_summary(s: &Settings) -> String {
    s.ui_font.as_ref().map_or(INTER, |f| f.name.as_str()).to_owned()
}

/// The Interface row's value: the font, and dark mode and exit
/// confirmation when they're on.
pub(super) fn summary(s: &Settings) -> String {
    join(&[
        Some(font_summary(s)),
        s.dark_mode.then(|| "dark mode".into()),
        s.confirm_exit.then(|| "exit confirmation".into()),
    ])
}

/// A link to `opens` that says so when the interface font's file couldn't
/// be loaded (link rows have no note, so the second line carries it).
pub(super) fn link(store: &Store, id: RowId, opens: PageId) -> Row {
    let s = store.settings();
    let row = Row::link(id, opens.title()).value(opens.summary(store)).opens(opens);
    match &s.ui_font {
        Some(font) if store.ui_font_failed() => row.sub(format!("{} not found, using Inter", font.name)),
        _ => row,
    }
}

pub(super) struct InterfacePage {
    env: Env,
}

impl InterfacePage {
    pub(super) fn new(env: Env) -> Self {
        Self { env }
    }
}

impl Page for InterfacePage {
    fn id(&self) -> PageId {
        PageId::Interface
    }

    fn sections(&self) -> Vec<Section> {
        let store = &self.env.store;
        vec![
            Section::new(vec![
                link(store, "ui_font", PageId::InterfaceFont),
                Row::link("dark_mode", PageId::DarkMode.title())
                    .value(PageId::DarkMode.summary(store))
                    .opens(PageId::DarkMode),
                Row::link("top_drawer", PageId::TopDrawer.title())
                    .value(PageId::TopDrawer.summary(store))
                    .opens(PageId::TopDrawer),
                Row::link("keyboard", PageId::KeyboardLayouts.title())
                    .value(PageId::KeyboardLayouts.summary(store))
                    .keywords(&["language", "typing", "russian", "danish"])
                    .opens(PageId::KeyboardLayouts),
            ]),
            Section::new(vec![
                Row::switch("confirm_exit", "Confirm before exiting", store.settings().confirm_exit)
                    .note("Ask before closing Verso, and whether to stop SSH if it’s running.")
                    .keywords(&["quit", "close", "ssh"]),
            ]),
        ]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        let page = match (id, event) {
            ("ui_font", RowEvent::Tap) => PageId::InterfaceFont,
            ("dark_mode", RowEvent::Tap) => PageId::DarkMode,
            ("top_drawer", RowEvent::Tap) => PageId::TopDrawer,
            ("keyboard", RowEvent::Tap) => PageId::KeyboardLayouts,
            ("confirm_exit", RowEvent::Switch(on)) => {
                save(&self.env.store, cx, "exit confirmation", |s| s.confirm_exit = on);
                return Action::None;
            }
            _ => return Action::None,
        };
        Action::Push(page.open(cx.theme, cx.screen, &self.env))
    }
}

/// The layouts' names, in the keyboard's order.
pub(super) fn keyboard_summary(s: &Settings) -> String {
    s.keyboard_layouts.iter().map(|l| l.name()).collect::<Vec<_>>().join(", ")
}

/// Settings → Display → Interface → Keyboard layouts: a switch per layout. The last
/// one on can't be switched off.
pub(super) struct KeyboardLayoutsPage {
    store: Store,
}

impl KeyboardLayoutsPage {
    pub(super) fn new(store: Store) -> Self {
        Self { store }
    }
}

/// A layout's row.
fn layout_row(layout: KeyboardLayout) -> RowId {
    match layout {
        KeyboardLayout::En => "en",
        KeyboardLayout::De => "de",
        KeyboardLayout::Da => "da",
        KeyboardLayout::No => "no",
        KeyboardLayout::Sv => "sv",
        KeyboardLayout::Ru => "ru",
        KeyboardLayout::Uk => "uk",
    }
}

impl Page for KeyboardLayoutsPage {
    fn id(&self) -> PageId {
        PageId::KeyboardLayouts
    }

    fn sections(&self) -> Vec<Section> {
        let on = self.store.settings().keyboard_layouts;
        let mut rows: Vec<_> = KeyboardLayout::ALL
            .into_iter()
            .map(|layout| {
                let enabled = on.contains(&layout);
                Row::switch(layout_row(layout), layout.name(), enabled)
                    .enabled(!(enabled && on.len() == 1))
                    .keywords(&["keyboard", "layout", "language"])
            })
            .collect();
        rows.push(Row::text(
            "keyboard_note",
            "With more than one on, the globe key on the keyboard switches between them.",
        ));
        vec![Section::new(rows)]
    }

    fn on_row(&mut self, id: RowId, event: RowEvent, cx: &mut EventCx) -> Action {
        let layout = KeyboardLayout::ALL.into_iter().find(|&l| layout_row(l) == id);
        if let (Some(layout), RowEvent::Switch(on)) = (layout, event) {
            save(&self.store, cx, "keyboard layouts", |s| {
                let others = s.keyboard_layouts.iter().copied().filter(|&l| l != layout);
                let chosen: Vec<_> = others.chain(on.then_some(layout)).collect();
                if !chosen.is_empty() {
                    s.keyboard_layouts = fix_keyboard_layouts(chosen);
                }
            });
        }
        Action::None
    }
}

pub(super) struct InterfaceFontScreen {
    env: Env,
    screen: Rect,
    top: TopBar,
    list: FontList,
    fonts: Vec<FontFace>,
    fonts_pending: bool,
}

impl InterfaceFontScreen {
    pub(super) fn new(t: &Theme, screen: Rect, env: Env) -> Self {
        let mut top = TopBar::new(PageId::InterfaceFont.title(), true);
        top.show_battery = true;
        top.place(screen, t);
        let (list, fonts, fonts_pending) = Self::list(t, screen, &top, &env.store);
        Self { env, screen, top, list, fonts, fonts_pending }
    }

    /// The list as the store has it now: the fonts registered so far and
    /// the saved font chosen.
    fn list(t: &Theme, screen: Rect, top: &TopBar, store: &Store) -> (FontList, Vec<FontFace>, bool) {
        let fonts = store.fonts();
        let pending = store.fonts_pending();
        let more = MoreFonts::new(&store.updates().offers());
        let current = font_summary(&store.settings());
        let list = FontList::page(t, screen, top.rect().bottom(), &fonts, FirstFont::Inter, &current, more)
            .with_loading(pending);
        (list, fonts, pending)
    }

    fn reload(&mut self, t: &Theme) {
        (self.list, self.fonts, self.fonts_pending) = Self::list(t, self.screen, &self.top, &self.env.store);
    }

    /// Saves the font named `name` (Inter: `None`) and asks the app to
    /// apply it; nothing when it is the font already saved.
    fn choose(&mut self, name: &str, cx: &mut EventCx) -> Action {
        let font = if name == INTER {
            None
        } else {
            let Some(file) = self.fonts.iter().find(|f| f.name == name).and_then(|f| f.file.clone()) else {
                log::warn!("interface font {name}: no file to load it from");
                return Action::None;
            };
            Some(UiFont { name: name.to_owned(), file })
        };
        if self.env.store.settings().ui_font == font {
            return Action::None;
        }
        let saved = font.clone();
        if save(&self.env.store, cx, "interface font", |s| s.ui_font = saved) {
            Action::UiFont(font)
        } else {
            self.reload(cx.theme);
            Action::None
        }
    }
}

impl Screen for InterfaceFontScreen {
    fn name(&self) -> &'static str {
        PageId::InterfaceFont.title()
    }

    fn relayout_state(&self, state: &mut RelayoutState) {
        state.settings.push(SettingsScreen::Page(PageId::InterfaceFont));
    }

    fn can_auto_turn(&self) -> bool {
        true
    }

    fn busy(&self) -> bool {
        self.fonts_pending
    }

    fn draw(&mut self, cx: &mut DrawCx) {
        cx.fill(self.screen, PAPER);
        self.top.draw(cx);
        self.list.draw(cx);
    }

    fn on_key(&mut self, key: KeyAction, cx: &mut EventCx) -> Action {
        if self.list.on_key(key) {
            cx.redraw();
        }
        Action::None
    }

    fn on_gesture(&mut self, g: Gesture, cx: &mut EventCx) -> Action {
        if self.top.on_gesture(&g) {
            return Action::Pop;
        }
        let before = self.list.visual_state();
        let event = self.list.on_gesture(&g);
        if event.is_some() || self.list.visual_state() != before {
            cx.redraw();
        }
        match event {
            Some(FontEvent::Chosen(name)) => self.choose(&name, cx),
            Some(FontEvent::More) => Action::Push(Box::new(DownloadsScreen::new(
                cx.theme,
                self.screen,
                self.env.store.clone(),
                self.env.waker.clone(),
            ))),
            // A page's list has no header to go back or close with.
            Some(FontEvent::Back | FontEvent::Close) | None => Action::None,
        }
    }

    fn on_background(&mut self, cx: &mut EventCx) {
        if self.fonts_pending && !self.env.store.fonts_pending() {
            self.reload(cx.theme);
            cx.redraw();
        }
    }

    /// Back from Downloads, maybe with a font pack installed.
    fn on_return(&mut self, cx: &mut EventCx) {
        self.reload(cx.theme);
        cx.redraw();
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use super::super::screen::SettingsPage;
    use super::super::screen::tests::{back, draw, env, tap};
    use super::*;

    const PW: Rect = Rect { x: 0, y: 0, w: 1272, h: 1696 };

    #[test]
    fn picking_saves_the_name_and_file_and_inter_saves_none() {
        let dir = tempfile::tempdir().unwrap();
        let fonts = vec![
            FontFace { name: "Bookerly".into(), file: Some("/fonts/Bookerly.ttf".into()) },
            FontFace { name: "Inter".into(), file: Some("/fonts/Inter.ttf".into()) },
            FontFace { name: "Literata".into(), file: Some("/fonts/Literata.ttf".into()) },
        ];
        let store = Store::at(dir.path().join("data")).with_fonts(Arc::new(Mutex::new(Some(fonts))));
        let t = Theme::for_dpi(300);
        let mut s = InterfaceFontScreen::new(&t, PW, env(&store));
        draw(&mut s, &t, PW);
        // Inter first, once (not the installed copy too), and no Publisher font.
        assert_eq!(s.list.names(), ["Inter", "Bookerly", "Literata"]);

        let bookerly = s.list.row_rect(1);
        let Action::UiFont(chosen) = tap(&mut s, &t, PW, bookerly).0 else { panic!("no UiFont action") };
        let expected = UiFont { name: "Bookerly".into(), file: PathBuf::from("/fonts/Bookerly.ttf") };
        assert_eq!((chosen.as_ref(), store.settings().ui_font.as_ref()), (Some(&expected), Some(&expected)));
        assert_eq!(PageId::InterfaceFont.summary(&store), "Bookerly");
        // The Display row says when the file couldn't be loaded.
        store.set_ui_font_failed(true);
        let failed = link(&store, "ui_font", PageId::InterfaceFont);
        assert!(
            matches!(&failed.kind, super::super::model::Kind::Link { sub: Some(s), .. } if s == "Bookerly not found, using Inter")
        );

        // The same font again changes nothing; Inter saves None.
        let mut s = InterfaceFontScreen::new(&t, PW, env(&store));
        draw(&mut s, &t, PW);
        let (inter, bookerly) = (s.list.row_rect(0), s.list.row_rect(1));
        assert!(matches!(tap(&mut s, &t, PW, bookerly).0, Action::None));
        assert!(matches!(tap(&mut s, &t, PW, inter).0, Action::UiFont(None)));
        assert_eq!(store.settings().ui_font, None);
        assert!(matches!(tap(&mut s, &t, PW, back(&t)).0, Action::Pop));
    }

    /// Confirm before exiting saves, and shows in the Interface row.
    #[test]
    fn confirm_before_exiting_saves() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let t = Theme::for_dpi(300);
        let mut page = SettingsPage::new(&t, PW, store.clone(), InterfacePage::new(env(&store)));
        draw(&mut page, &t, PW);
        let confirm = page.control("confirm_exit");
        tap(&mut page, &t, PW, confirm);
        assert!(store.settings().confirm_exit);
        assert_eq!(PageId::Interface.summary(&store), "Inter · exit confirmation");
    }

    #[test]
    fn keyboard_layouts_switch_and_the_last_stays_on() {
        use KeyboardLayout::{Da, En};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut page = SettingsPage::new(&t, screen, store.clone(), KeyboardLayoutsPage::new(store.clone()));
        draw(&mut page, &t, screen);
        let mut flip = |id| {
            let at = page.control(id);
            tap(&mut page, &t, screen, at);
            draw(&mut page, &t, screen);
            store.settings().keyboard_layouts
        };
        assert_eq!(flip("da"), [En, Da]);
        assert_eq!(flip("en"), [Da]);
        assert_eq!(flip("da"), [Da], "the last one on can't go");
        assert_eq!(PageId::KeyboardLayouts.summary(&store), "Dansk");
    }
}
