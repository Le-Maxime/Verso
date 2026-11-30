//! Settings: five tabs (Reading, Display, Library, Device, Advanced), each
//! placed by hand, with the sheets they open in their own modules.
mod dark_mode;
mod layout;
mod report;
mod sleep;
mod translate;
mod wifi;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::clock::LocalDateTime;
use crate::document::TextShaping;
use crate::geom::{Point, Rect};
use crate::gfx::{HAlign, Icon};
use crate::online::translate::parse_deepl_key;
use crate::platform::{RefreshMode, TextInput, Waker, awake, ssh};
use crate::screens::developer::DeveloperScreen;
use crate::screens::dictionaries::Dictionaries;
use crate::screens::downloads::DownloadsScreen;
use crate::screens::folders::{FolderPicker, display_folder};
use crate::screens::koreader_import::{ImportSheet, Outcome};
use crate::screens::setup::SetupScreen;
use crate::screens::transfer::TransferScreen;
use crate::screens::update::{GoBackSheet, OfferEvent, OfferSheet, UpdateScreen, WhatsNewSheet};
use crate::screens::{Action, EventCx, RelayoutState, Screen};
use crate::store::{FolderPreview, Settings, Store, TapZones, TranslateProvider};
use crate::ui::gesture::Gesture;
use crate::ui::theme::{FILL, INK, INK2, LINE, Theme};
use crate::ui::widget::{DrawCx, Press, PressEvent};
use crate::ui::widgets::{
    Button, ButtonKind, IconButton, List, ListEvent, Pager, PagerEvent, RotationPicker, Row, Segmented, Toggle, TopBar,
    rotation_picker,
};
use crate::update::{self, Job, Updates, whats_new};
use verso_update::Version;
use verso_update::check::CHECK_EVERY;

use dark_mode::{DarkModeEvent, DarkModeSheet, DarkSettings, dark_summary};
use layout::{CONTROL_MM, Column, LABEL_MM, NOTE_GAP_MM, SECTION_GAP_MM, button_w, note_beside, note_h};
pub(super) use layout::{draw_zones, switch_row};
use report::ReportSheet;
use sleep::{SleepChoice, SleepEvent, SleepSheet, sleep_summary};
use translate::{TranslateEvent, TranslateSheet, translate_summary};
use wifi::{SSH_RECHECK, SSH_RECHECK_FOR, wifi_switch_on};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Reading,
    Display,
    Library,
    Device,
    Advanced,
}
const TABS: [Tab; 5] = [Tab::Reading, Tab::Display, Tab::Library, Tab::Device, Tab::Advanced];

/// Full-flash intervals offered in Settings (0 = never).
const FLASH_CHOICES: [u32; 4] = [1, 6, 12, 0];

/// The offered choice closest to `every`, for hand-edited settings.
fn flash_choice(every: u32) -> usize {
    if every == 0 {
        return FLASH_CHOICES.len() - 1;
    }
    (0..FLASH_CHOICES.len() - 1).min_by_key(|&i| FLASH_CHOICES[i].abs_diff(every)).unwrap_or(1)
}

pub struct SystemSettings {
    top: TopBar,
    tabs: Segmented,
    tab: Tab,
    store: Store,
    /// For the dictionary-folder screen's catalog worker.
    waker: Waker,
    screen: Rect,
    content: Rect,
    /// The top of the area below the tabs.
    body: i32,
    /// `Store::settings_saves` when the folder list was last read.
    settings_seen: u64,
    /// Two columns side by side in landscape, which is too short for one;
    /// in portrait both are the content area. Every tab but Library places
    /// its controls as it draws, below the notes it measured.
    left: Rect,
    right: Rect,
    // Reading: tap zones, then the switches below the preview, or (landscape)
    // the zones note and the switches on the right.
    zones: Segmented,
    zones_preview: Rect,
    /// "Tap the top-right corner to bookmark".
    corner: Toggle,
    /// "Check KOReader progress".
    koreader: Toggle,
    /// "Swap page buttons", on devices with buttons; always below the preview.
    swap: Toggle,
    // Display: one column in portrait; in landscape, orientation and series
    // numbers beside folder previews and dark mode, with refresh below both.
    /// Orientation: the edge tapped becomes the top.
    rotation: RotationPicker,
    /// "Auto-rotate" under the orientation note, on devices with a motion sensor.
    auto_rotate: Option<Toggle>,
    flash: Segmented,
    previews: Segmented,
    /// "Series numbers on covers", below orientation in landscape or at the bottom in portrait.
    series_badges: Toggle,
    dark_refresh_entry: List,
    dark_refresh_sheet: Option<DarkModeSheet>,
    /// The panel has eclipse waveforms: full updates count towards a dark preset.
    eclipse: bool,
    // Library: folders on the left; the dictionaries and KOReader entries
    // below them side by side, or (landscape) one above the other on the right.
    library: Rect,
    dictionaries: Rect,
    dictionary_entry: List,
    koreader_area: Rect,
    /// "Import" progress and highlights from KOReader.
    koreader_entry: List,
    import_sheet: Option<ImportSheet>,
    /// The book open in the reader under Settings, which the import leaves out.
    open_book: Option<String>,
    folders: Vec<PathBuf>,
    removes: Vec<IconButton>,
    folder_row: i32,
    folder_pager: Pager,
    add_folder: Button,
    // Device: Wi-Fi, then (or on the right) updates.
    /// The version in the Updates section. Tap it five times to turn
    /// developer mode on or off (more access in Wi-Fi transfer's Files).
    version: Rect,
    version_press: Press,
    version_taps: (u8, Instant),
    developer: bool,
    /// Wi-Fi as the keeper last had it, and whether it's on (`Status::enabled`).
    wifi_status: crate::platform::wifi::Status,
    wifi: Option<bool>,
    wifi_toggle: Toggle,
    /// Settings → Device → Automatic Wi-Fi.
    wifi_auto_toggle: Toggle,
    /// Settings → Device → Sleep screen, and its sheet.
    sleep_entry: List,
    sleep_sheet: Option<SleepSheet>,
    /// The switch to hand to the keeper once "Turning on/off…" is on screen.
    wifi_pending: Option<bool>,
    /// Opens Wi-Fi transfer, beside the Wi-Fi note.
    transfer: Button,
    ssh: ssh::Status,
    ssh_toggle: Toggle,
    /// Start (true) or stop the SSH server once "Starting…" is on screen.
    ssh_pending: Option<bool>,
    /// When the SSH status was last read, and until when to keep re-reading
    /// it while it's incomplete (see SSH_RECHECK).
    ssh_read_at: Instant,
    ssh_recheck_until: Instant,
    /// The device slept: re-read the SSH status once it's awake.
    ssh_read_on_wake: bool,
    // Updates
    updates: Arc<Updates>,
    update_status: update::Status,
    /// Framed callout card at the top of Device while an update is available.
    update_card: Rect,
    update_card_press: Press,
    /// "Check for updates", or "Update" inside the callout card while an update is available.
    check_button: Button,
    auto_check: Toggle,
    /// The installed version and the previous one, while "Go back" can
    /// restore it.
    go_back: Option<(Version, Version)>,
    go_back_button: Button,
    offer: Option<OfferSheet>,
    go_back_sheet: Option<GoBackSheet>,
    /// "What’s new" beside "Go back", only when this build has this version's notes.
    whats_new_button: Option<Button>,
    whats_new_sheet: Option<WhatsNewSheet>,
    // Advanced: text shaping, translation provider/key, then (or on the right)
    // help and the SSH switch.
    translate_entry: List,
    /// Opens Settings → Downloads, beside Translate: the Device tab has no
    /// room for it on 6" screens.
    downloads_entry: List,
    translate_sheet: Option<TranslateSheet>,
    setup_button: Button,
    report_button: Button,
    report_rx: Option<std::sync::mpsc::Receiver<anyhow::Result<String>>>,
    report_sheet: Option<ReportSheet>,
    shaping: Segmented,
    hanging: Toggle,
    /// Opens Settings → Developer, in developer mode.
    developer_entry: List,
}
impl SystemSettings {
    pub fn new(t: &Theme, screen: Rect, store: Store, waker: Waker) -> Self {
        let mut top = TopBar::new("Settings", true);
        top.show_battery = true;
        top.place(screen, t);
        let content = screen.split_top(t.top_bar).1.inset(t.margin);
        let settings = store.settings();
        let mut tabs = Segmented::texts(&["Reading", "Display", "Library", "Device", "Advanced"], 0);
        tabs.place(Rect::new(content.x, content.y, content.w, t.mm(CONTROL_MM)));
        let body = tabs.rect().bottom() + t.mm(4.0);
        let landscape = screen.w > screen.h;
        let (left, right) = if landscape {
            let gap = t.mm(10.0);
            let w = (content.w - gap) / 2;
            (Rect { w, ..content }, Rect { x: content.right() - w, w, ..content })
        } else {
            (content, content)
        };

        let selected = TapZones::ALL.iter().position(|&z| z == settings.tap_zones).unwrap_or(0);
        let zones = Segmented::texts(&["Standard", "Left-handed", "Halves"], selected);
        let flash =
            Segmented::texts(&["Every page", "Every 6", "Every 12", "Never"], flash_choice(settings.page_flash));
        let selected = FolderPreview::OFFERED.iter().position(|&m| m == settings.folder_preview).unwrap_or(0);
        // Covers is disabled for now; see FolderPreview::OFFERED.
        let previews = Segmented::texts(&["Stack", "Latest", "Icon"], selected);
        let eclipse = store.has_eclipse_waveforms();
        let dark_refresh_entry =
            List::new(vec![Row::new("Dark mode").value(dark_summary(&settings, eclipse)).chevron()]);
        let sleep_entry = List::new(vec![Row::new("Sleep screen").value(sleep_summary(&settings)).chevron()]);

        let mut add_folder = Button::new("Add folder", ButtonKind::Secondary).with_icon(Icon::Folder);
        add_folder.place(Rect::new(content.x, 0, content.w, t.mm(CONTROL_MM)), t);
        let mut folder_pager = Pager::new(1);
        folder_pager.place(Rect::new(content.x, content.bottom() - t.mm(11.0), content.w, t.mm(11.0)), t);
        // The dictionary and KOReader entries: a section label and one row
        // each. Landscape is too short for them below the library folders,
        // and a 6" portrait screen has room for only one row of entries
        // there, so they stand side by side.
        let label_h = t.mm(LABEL_MM);
        let entry_h = label_h + t.row2;
        let (library, dictionaries, koreader_area) = if landscape {
            // The folder pager stays under the folders.
            folder_pager.place(Rect { w: left.w, ..folder_pager.rect() }, t);
            let dictionaries = Rect { y: body, h: entry_h, ..right };
            (left, dictionaries, Rect { y: dictionaries.bottom() + t.mm(SECTION_GAP_MM), ..dictionaries })
        } else {
            let y = folder_pager.rect().y - t.mm(2.0) - entry_h;
            let half = screen.x + screen.w / 2;
            let left = Rect::new(content.x, y, half - t.margin - content.x, entry_h);
            (content, left, Rect { x: half + t.margin, w: content.right() - half - t.margin, ..left })
        };
        let mut dictionary_entry = List::new(vec![Row::new("Dictionaries").sub("Sets, order and folders").chevron()]);
        let mut koreader_entry = List::new(vec![Row::new("Import").sub("Progress and highlights")]);
        if landscape {
            dictionary_entry.place(Rect { y: dictionaries.y + label_h, h: t.row2, ..dictionaries }, t.row2, 0);
            koreader_entry.place(Rect { y: koreader_area.y + label_h, h: t.row2, ..koreader_area }, t.row2, 0);
        } else {
            // Rows reach the screen edges, their text inset by the margin.
            let half = screen.x + screen.w / 2;
            let row = |x: i32, right: i32| Rect::new(x, dictionaries.y + label_h, right - x, t.row2);
            dictionary_entry.place(row(screen.x, half), t.row2, t.margin);
            koreader_entry.place(row(half, screen.right()), t.row2, t.margin);
        }

        // A fresh reading comes in the background (`on_background`).
        let keeper = store.wifi();
        keeper.refresh();
        let wifi_status = keeper.status();
        let wifi = wifi_status.enabled();
        let mut wifi_toggle = Toggle::new(wifi_switch_on(&wifi_status));
        wifi_toggle.enabled = wifi.is_some();
        let mut wifi_auto_toggle = Toggle::new(wifi_status.auto);
        wifi_auto_toggle.enabled = keeper.auto_available();
        let updates = store.updates();
        let update_status = updates.status();
        let go_back = updates.previous();
        let label = go_back.as_ref().map_or_else(String::new, |(_, previous)| format!("Go back to {previous}"));
        let selected = TextShaping::ALL.iter().position(|&m| m == settings.text_shaping).unwrap_or(1);
        let shaping = Segmented::texts(&["Full", "Light", "FreeType"], selected);
        let whats_new_button =
            whats_new::notes_for(&update::app_version()).map(|_| Button::new("What’s new", ButtonKind::Secondary));
        let translate_entry = List::new(vec![Row::new("Translate").value(translate_summary(&settings)).chevron()]);
        let ssh = ssh::status();
        let ssh_read_at = Instant::now();
        let ssh_toggle = Toggle::new(ssh.running);
        let rotation = RotationPicker::new(store.orientation());
        let auto_rotate = store.has_accelerometer().then(|| Toggle::new(settings.auto_rotate));
        let mut this = Self {
            top,
            tabs,
            tab: Tab::Reading,
            settings_seen: store.settings_saves(),
            store,
            waker,
            screen,
            content,
            body,
            left,
            right,
            zones,
            zones_preview: Rect::default(),
            corner: Toggle::new(settings.bookmark_corner),
            koreader: Toggle::new(settings.koreader_progress),
            swap: Toggle::new(settings.swap_page_buttons),
            rotation,
            auto_rotate,
            flash,
            previews,
            series_badges: Toggle::new(settings.series_badges),
            dark_refresh_entry,
            dark_refresh_sheet: None,
            eclipse,
            library,
            dictionaries,
            dictionary_entry,
            koreader_area,
            koreader_entry,
            import_sheet: None,
            open_book: None,
            folders: Vec::new(),
            removes: Vec::new(),
            folder_row: t.row,
            folder_pager,
            add_folder,
            version: Rect::default(),
            version_press: Press::default(),
            version_taps: (0, Instant::now()),
            developer: settings.developer,
            wifi_status,
            wifi,
            wifi_toggle,
            wifi_auto_toggle,
            sleep_entry,
            sleep_sheet: None,
            wifi_pending: None,
            transfer: Button::new("Wi-Fi transfer", ButtonKind::Secondary),
            ssh,
            ssh_toggle,
            ssh_pending: None,
            ssh_read_at,
            ssh_recheck_until: ssh_read_at + SSH_RECHECK_FOR,
            ssh_read_on_wake: false,
            updates,
            update_status,
            update_card: Rect::default(),
            update_card_press: Press::default(),
            check_button: Button::new("Check for updates", ButtonKind::Secondary),
            auto_check: Toggle::new(settings.check_updates),
            go_back,
            go_back_button: Button::new(label, ButtonKind::Secondary),
            offer: None,
            go_back_sheet: None,
            whats_new_button,
            whats_new_sheet: None,
            translate_entry,
            downloads_entry: List::new(vec![Row::new("Downloads").chevron()]),
            translate_sheet: None,
            setup_button: Button::new("Run setup again", ButtonKind::Secondary),
            report_button: Button::new("Create problem report", ButtonKind::Secondary),
            report_rx: None,
            report_sheet: None,
            shaping,
            hanging: Toggle::new(settings.hanging_punctuation),
            developer_entry: List::new(vec![Row::new("Developer").chevron()]),
        };
        this.load_folders(t);
        this.sync_check_button();
        this.sync_ssh_toggle();
        this.remember_hostname();
        this
    }

    /// Settings over an open book (from the top drawer): the KOReader import
    /// leaves that book out.
    pub fn with_open_book(mut self, id: Option<String>) -> Self {
        self.open_book = id;
        self
    }

    /// Settings reopened after turning the screen, where the choice was made.
    pub fn on_display_tab(mut self) -> Self {
        self.tab = Tab::Display;
        self.tabs.selected = TABS.iter().position(|&t| t == Tab::Display).unwrap_or(0);
        self
    }

    /// Settings opened to choose library folders.
    pub fn on_library_tab(mut self) -> Self {
        self.tab = Tab::Library;
        self.tabs.selected = TABS.iter().position(|&t| t == Tab::Library).unwrap_or(0);
        self
    }

    // ---- Reading ----

    fn save(&mut self, cx: &mut EventCx, what: &str, change: impl FnOnce(&mut Settings)) -> bool {
        match self.store.update_settings(change) {
            Ok(_) => true,
            Err(e) => {
                log::error!("saving {what}: {e:#}");
                cx.toast(format!("Couldn't save {what}"), None);
                false
            }
        }
    }

    fn draw_reading(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        let landscape = self.left != self.right;
        let mut col = Column::new(self.left, self.body);
        col.label(cx, "Tap zones");
        self.zones.place(col.control(t));
        self.zones.draw(cx);
        // A small page with the zones drawn on it, shaped like the screen,
        // leaving room for the switch rows below it: the page buttons' and,
        // in portrait, the two others.
        let top = col.y + t.mm(3.0);
        let buttons = self.store.has_page_buttons();
        let rows = i32::from(buttons) + if landscape { 0 } else { 2 };
        let switch_rows = rows * t.mm(14.2);
        let h = (self.content.bottom() - top - switch_rows).clamp(t.mm(20.0), t.mm(36.0));
        let w = (h * self.screen.w / self.screen.h.max(1)).min(col.w);
        let h = h.min(w * self.screen.h / self.screen.w.max(1));
        self.zones_preview = Rect::new(col.x, top, w, h);
        let zones = TapZones::ALL[self.zones.selected];
        // The corner square at the preview's scale.
        let corner =
            self.corner.on.then(|| t.mm(crate::reader::BOOKMARK_CORNER_MM) * self.zones_preview.w / self.screen.w);
        draw_zones(cx, self.zones_preview, zones, corner, None);
        let note = match zones {
            TapZones::Standard => "Tap the left side to go back and anywhere else to go forward.",
            TapZones::Mirrored => "Tap the right side to go back and anywhere else to go forward.",
            TapZones::Halves => "Tap the left half to go back and the right half to go forward.",
        };
        let gap = if landscape { "\n" } else { "\n\n" };
        let note = format!("{note}{gap}Tap the middle for the menu. Swiping left or right also turns pages.");
        let style = t.small.gray(INK2);
        // The note beside the preview and the switches below it, or
        // (landscape) the note heading the right column and the switches
        // following it.
        let mut y = if landscape {
            let h = note_h(cx, &note, self.right.w);
            cx.paragraph(&note, style, Rect { y: self.body, h, ..self.right }, HAlign::Left);
            self.body + h + t.mm(4.0)
        } else {
            let x = self.zones_preview.right() + t.mm(5.0);
            cx.paragraph(&note, style, Rect { x, w: self.content.right() - x, ..self.zones_preview }, HAlign::Left);
            self.zones_preview.bottom() + t.mm(SECTION_GAP_MM)
        };
        let (x, w) = (self.right.x, self.right.w);
        if buttons {
            let swap = ("Swap page buttons", "Each button turns the other way.");
            let below = self.zones_preview.bottom() + t.mm(SECTION_GAP_MM);
            let end = switch_row(cx, &mut self.swap, swap, self.left.x, below, self.left.w);
            if !landscape {
                y = end;
            }
        }
        let corner = ("Tap the top-right corner to bookmark", "Tap it again to remove the bookmark.");
        y = switch_row(cx, &mut self.corner, corner, x, y, w);
        let koreader = ("Check KOReader progress", "When you open a book, offer KOReader’s newer position.");
        switch_row(cx, &mut self.koreader, koreader, x, y, w);
    }

    fn reading_gesture(&mut self, g: &Gesture, cx: &mut EventCx) {
        if let Some(on) = self.corner.on_gesture(g)
            && !self.save(cx, "the corner tap", |s| s.bookmark_corner = on)
        {
            self.corner.on = !on;
        }
        if let Some(on) = self.koreader.on_gesture(g)
            && !self.save(cx, "KOReader progress", |s| s.koreader_progress = on)
        {
            self.koreader.on = !on;
        }
        if self.store.has_page_buttons()
            && let Some(on) = self.swap.on_gesture(g)
            && !self.save(cx, "the page buttons", |s| s.swap_page_buttons = on)
        {
            self.swap.on = !on;
        }
        if let Some(i) = self.zones.on_gesture(g)
            && !self.save(cx, "tap zones", |s| s.tap_zones = TapZones::ALL[i])
        {
            let current = self.store.settings().tap_zones;
            self.zones.selected = TapZones::ALL.iter().position(|&z| z == current).unwrap_or(0);
        }
    }

    // ---- Display ----

    /// Portrait: one column. Landscape: orientation and series numbers beside
    /// folder previews and dark mode, with refresh across both below them.
    fn draw_display(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        let mut col = Column::new(self.left, self.body);
        // The picker on the right, with its label and note beside it rather
        // than above: 6" screens have no height to spare.
        // Auto-rotate's switch goes under the note, in the same column.
        let (w, h) = RotationPicker::size(t);
        let text_w = col.w - w - t.mm(3.0);
        let hint_h = note_h(cx, rotation_picker::HINT, text_w);
        let auto_h = if self.auto_rotate.is_some() { t.mm(1.0) + t.target } else { 0 };
        let block = col.take(h.max(t.mm(LABEL_MM + NOTE_GAP_MM) + hint_h + auto_h));
        self.rotation.place(Point::new(block.right() - w, block.y), t);
        let label = Rect::new(block.x, block.y, text_w, t.mm(LABEL_MM));
        cx.section_label("Orientation", label);
        let note_y = label.bottom() + t.mm(NOTE_GAP_MM);
        let note = Rect::new(block.x, note_y, text_w, hint_h);
        cx.paragraph(rotation_picker::HINT, t.small.gray(INK2), note, HAlign::Left);
        if let Some(toggle) = &mut self.auto_rotate {
            let row = Rect::new(block.x, note.bottom() + t.mm(1.0), text_w, t.target);
            cx.line(rotation_picker::AUTO, t.body, row, HAlign::Left);
            toggle.place(row.right(), row.center().y, t);
            toggle.draw(cx);
        }
        self.rotation.draw(cx);
        if self.left == self.right {
            // No gap: ▼'s box sits inside its touch target, and 6" has no
            // height to spare.
            self.draw_refresh(cx, &mut col);
            col.y += t.mm(1.5);
            self.draw_dark_refresh(cx, &mut col);
            col.y += t.mm(3.0);
            self.draw_previews(cx, &mut col);
            self.draw_badges(cx, &mut col);
        } else {
            // ▼'s box sits inside its touch target, so a shorter gap looks the same.
            col.y += t.mm(3.0);
            self.draw_badges(cx, &mut col);
            col.gap(t);
            let mut right = Column::new(self.right, self.body);
            self.draw_previews(cx, &mut right);
            right.y += t.mm(1.0);
            self.draw_dark_refresh(cx, &mut right);
            right.y += t.mm(2.0);
            let mut across = Column::new(self.content, col.y.max(right.y));
            self.draw_refresh(cx, &mut across);
        }
    }

    fn draw_dark_refresh(&mut self, cx: &mut DrawCx, col: &mut Column) {
        let row = col.take(cx.theme.row);
        self.dark_refresh_entry.place(row, cx.theme.row, 0);
        self.dark_refresh_entry.draw(cx);
    }

    fn draw_refresh(&mut self, cx: &mut DrawCx, col: &mut Column) {
        col.label(cx, "Full page refresh");
        self.flash.place(col.control(cx.theme));
        self.flash.draw(cx);
        col.note(cx, "Clears ghosting. Chapters and pictures always flash.", &[]);
    }

    fn draw_previews(&mut self, cx: &mut DrawCx, col: &mut Column) {
        col.label(cx, "Folder previews");
        self.previews.place(col.control(cx.theme));
        self.previews.draw(cx);
        let note = |preview| match preview {
            FolderPreview::Covers => "Four covers in a grid, most recently read first.",
            FolderPreview::Stack => "Three stacked covers, most recently read in front.",
            FolderPreview::Latest => "Cover of the most recently read book.",
            FolderPreview::Icon => "Folder icon and book count.",
        };
        let variants: Vec<_> = FolderPreview::OFFERED.iter().map(|&p| note(p)).collect();
        col.note(cx, note(FolderPreview::OFFERED[self.previews.selected]), &variants);
    }

    /// The series numbers switch, ending without a gap. Its label's line has
    /// room above the text, so a shorter gap before it looks like the others
    /// and keeps 6" screens inside their margins.
    fn draw_badges(&mut self, cx: &mut DrawCx, col: &mut Column) {
        let t = cx.theme;
        if self.left == self.right {
            col.y += t.mm(2.5);
        } else {
            // Beside the folder previews, 6" landscape has no height to spare.
            col.y -= t.mm(3.0);
        }
        let badges = ("Series numbers on covers", "From each book’s series metadata.");
        col.y = switch_row(cx, &mut self.series_badges, badges, col.x, col.y, col.w) - t.mm(SECTION_GAP_MM);
    }

    fn display_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> Action {
        if let Some(ListEvent::Tapped(_)) = self.dark_refresh_entry.on_gesture(g) {
            let settings = self.store.settings();
            self.dark_refresh_sheet = Some(DarkModeSheet::new(cx.theme, self.screen, &settings, self.eclipse));
            return Action::None;
        }
        // Collections shows the new previews when Settings closes.
        if let Some(i) = self.previews.on_gesture(g)
            && !self.save(cx, "folder previews", |s| s.folder_preview = FolderPreview::OFFERED[i])
        {
            let current = self.store.settings().folder_preview;
            self.previews.selected = FolderPreview::OFFERED.iter().position(|&m| m == current).unwrap_or(0);
        }
        if let Some(on) = self.series_badges.on_gesture(g)
            && !self.save(cx, "series numbers", |s| s.series_badges = on)
        {
            self.series_badges.on = !on;
        }
        if let Some(i) = self.flash.on_gesture(g)
            && !self.save(cx, "page refresh", |s| s.page_flash = FLASH_CHOICES[i])
        {
            self.flash.selected = flash_choice(self.store.settings().page_flash);
        }
        if let Some(toggle) = &mut self.auto_rotate
            && let Some(on) = toggle.on_gesture(g)
        {
            // Off locks the screen where it is now.
            let shown = self.store.orientation();
            let saved = self.save(cx, "auto-rotate", |s| {
                s.auto_rotate = on;
                if !on {
                    s.orientation = shown;
                }
            });
            if !saved && let Some(toggle) = &mut self.auto_rotate {
                toggle.on = !on;
            }
            return if saved { Action::AutoRotate(on) } else { Action::None };
        }
        // An arrow locks the screen that way, ▲ too while auto-rotate is on.
        let auto = self.auto_rotate.as_ref().is_some_and(|t| t.on);
        if let Some(orientation) = self.rotation.on_gesture(g)
            && (orientation != self.rotation.orientation || auto)
            && self.save(cx, "orientation", |s| {
                s.orientation = orientation;
                s.auto_rotate = false;
            })
        {
            if let Some(toggle) = &mut self.auto_rotate {
                toggle.on = false;
            }
            return Action::Orientation(orientation);
        }
        Action::None
    }

    fn refresh_dark_mode(&mut self) {
        let settings = self.store.settings();
        if let Some(row) = self.dark_refresh_entry.rows.first_mut() {
            row.value = Some(dark_summary(&settings, self.eclipse).into());
        }
        if let Some(sheet) = &mut self.dark_refresh_sheet {
            sheet.sync(DarkSettings::of(&settings));
        }
    }

    /// Saves a change from the dark mode sheet. Of the refresh settings only a
    /// waveform change goes to the platform: the reader reads the cadence from
    /// the settings.
    fn handle_dark_mode_event(&mut self, event: DarkModeEvent, cx: &mut EventCx) -> Action {
        let dark = match event {
            DarkModeEvent::Close => {
                self.dark_refresh_sheet = None;
                return Action::None;
            }
            DarkModeEvent::Switch(on) => {
                if self.save(cx, "dark mode", |s| s.dark_mode = on) {
                    return Action::DarkMode(on);
                }
                if let Some(sheet) = &mut self.dark_refresh_sheet {
                    sheet.on.on = !on;
                }
                return Action::None;
            }
            DarkModeEvent::Change(dark) => dark,
        };
        let before = self.store.settings().dark_refresh();
        let saved = self.save(cx, "dark mode", |s| dark.apply(s));
        self.refresh_dark_mode();
        let after = self.store.settings().dark_refresh();
        if saved && after != before { Action::DarkRefresh(after) } else { Action::None }
    }

    // ---- Library ----

    fn load_folders(&mut self, t: &Theme) {
        self.folders = self.store.library_folders();
        let editable = !Store::library_folders_overridden();
        self.removes = self
            .folders
            .iter()
            .map(|_| {
                let mut b = IconButton::new(Icon::Close);
                b.size = Some(t.icon_small);
                b.enabled = editable && self.folders.len() > 1;
                b
            })
            .collect();
        self.add_folder.enabled = editable;
        let page = self.folder_pager.page;
        self.folder_pager.set(page, self.folders.len().div_ceil(self.folders_per_page(t)));
        self.place_folders(t);
    }

    fn folders_top(&self, t: &Theme) -> i32 {
        self.body + t.mm(LABEL_MM)
    }

    /// Rows that fit above the add button, note and pager (and, in portrait,
    /// the dictionary entry).
    fn folders_per_page(&self, t: &Theme) -> usize {
        let bottom = if self.library.w == self.content.w { self.dictionaries.y } else { self.folder_pager.rect().y };
        let space = bottom - t.mm(24.0) - self.folders_top(t);
        (space / self.folder_row).max(1) as usize
    }

    fn visible_folders(&self, t: &Theme) -> std::ops::Range<usize> {
        let per = self.folders_per_page(t);
        let start = (self.folder_pager.page * per).min(self.folders.len());
        start..(start + per).min(self.folders.len())
    }

    fn place_folders(&mut self, t: &Theme) {
        let top = self.folders_top(t);
        let range = self.visible_folders(t);
        for (k, i) in range.clone().enumerate() {
            let row = Rect::new(self.library.x, top + k as i32 * self.folder_row, self.library.w, self.folder_row);
            self.removes[i].place(Rect::new(row.right() - t.target + t.mm(2.0), row.y, t.target, row.h));
        }
        let y = top + range.len() as i32 * self.folder_row + t.mm(3.0);
        self.add_folder.place(Rect::new(self.library.x, y, self.library.w, t.mm(CONTROL_MM)), t);
    }

    fn draw_library(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        let c = self.library;
        cx.section_label("Library folders", Rect::new(c.x, self.body, c.w, t.mm(LABEL_MM)));
        let top = self.folders_top(t);
        for (k, i) in self.visible_folders(t).enumerate() {
            let row = Rect::new(c.x, top + k as i32 * self.folder_row, c.w, self.folder_row);
            let label = Rect { w: row.w - t.target, ..row };
            cx.line(&display_folder(&self.folders[i]), t.body, label, HAlign::Left);
            self.removes[i].draw(cx);
            cx.hline(row.bottom() - t.hairline / 2 - 1, row.x, row.right(), t.hairline, LINE);
        }
        self.add_folder.draw(cx);
        let note = if Store::library_folders_overridden() {
            "Set by VERSO_BOOKS for this session."
        } else if self.folders.len() == 1 {
            "Verso shows EPUB and Markdown books from these folders and their subfolders. Add another folder before removing this one."
        } else {
            "Verso shows EPUB and Markdown books from these folders and their subfolders. Removing a folder keeps its books and reading progress on the Kindle."
        };
        let y = self.add_folder.rect().bottom() + t.mm(2.0);
        cx.paragraph(note, t.small.gray(INK2), Rect::new(c.x, y, c.w, t.mm(14.0)), HAlign::Left);
        self.folder_pager.draw(cx);
        let d = self.dictionaries;
        cx.section_label("Dictionaries", Rect::new(d.x, d.y, d.w, t.mm(LABEL_MM)));
        self.dictionary_entry.draw(cx);
        let k = self.koreader_area;
        cx.section_label("KOReader", Rect::new(k.x, k.y, k.w, t.mm(LABEL_MM)));
        self.koreader_entry.draw(cx);
    }

    fn library_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> Action {
        if let Some(PagerEvent::Changed(_)) = self.folder_pager.on_gesture(g) {
            self.place_folders(cx.theme);
            return Action::None;
        }
        if let Gesture::Swipe { dir, .. } = *g
            && self.folder_pager.on_swipe(dir).is_some()
        {
            self.place_folders(cx.theme);
            return Action::None;
        }
        if let Some(ListEvent::Tapped(_)) = self.koreader_entry.on_gesture(g) {
            let (store, waker) = (self.store.clone(), self.waker.clone());
            self.import_sheet = Some(ImportSheet::open(cx.theme, self.screen, store, waker, self.open_book.clone()));
            return Action::None;
        }
        if let Some(ListEvent::Tapped(_)) = self.dictionary_entry.on_gesture(g) {
            return Action::Push(Box::new(Dictionaries::new(
                cx.theme,
                self.screen,
                self.store.clone(),
                self.waker.clone(),
                None,
            )));
        }
        if self.add_folder.on_gesture(g) {
            return Action::Push(Box::new(FolderPicker::new(
                cx.theme,
                self.screen,
                self.store.clone(),
                self.folders.clone(),
            )));
        }
        let range = self.visible_folders(cx.theme);
        if let Some(i) = range.clone().find(|&i| self.removes[i].on_gesture(g)) {
            let mut folders = self.folders.clone();
            let removed = folders.remove(i);
            match self.store.save_library_folders(folders) {
                Ok(()) => cx.toast(format!("Removed {}", display_folder(&removed)), None),
                Err(e) => {
                    log::error!("saving library folders: {e:#}");
                    cx.toast("Couldn't save library folders", None);
                }
            }
            self.load_folders(cx.theme);
        }
        Action::None
    }

    // ---- Device ----

    /// Leaving developer mode turns off what its screen turned on: no
    /// switch is left for it.
    fn tap_version(&mut self, cx: &mut EventCx) -> Action {
        let (count, last) = self.version_taps;
        let count = if cx.now.duration_since(last) < Duration::from_millis(1500) { count + 1 } else { 1 };
        self.version_taps = (count, cx.now);
        if count < 5 {
            return Action::None;
        }
        self.version_taps.0 = 0;
        let developer = !self.store.settings().developer;
        if !self.save(cx, "settings", |s| s.developer = developer) {
            return Action::None;
        }
        self.developer = developer;
        let mut text = if developer { "Developer mode on" } else { "Developer mode off" };
        if !developer
            && awake::kept_awake().unwrap_or(false)
            && let Err(e) = awake::keep_awake(false)
        {
            log::error!("turning off keep-awake: {e:#}");
            text = "Developer mode off. Restart the Kindle to let it sleep.";
        }
        cx.toast(text, None);
        Action::None
    }

    fn draw_device(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        let has_update = self.update_status.update().is_some();
        if !has_update {
            self.update_card = Rect::default();
        }
        let portrait = self.left == self.right;
        let gap = if portrait && has_update { t.mm(4.0) } else { t.mm(SECTION_GAP_MM) };
        let mut col = Column::new(self.left, self.body);
        if portrait && has_update {
            self.draw_updates(cx, &mut col);
            col.y += gap;
        }
        // The Wi-Fi switch, then its note with Wi-Fi transfer beside it.
        let row = col.take(t.mm(6.0));
        cx.line("Wi-Fi", t.body, Rect { w: row.w - Toggle::size(t).0 - t.mm(3.0), ..row }, HAlign::Left);
        self.wifi_toggle.place(row.right(), row.center().y, t);
        self.wifi_toggle.draw(cx);
        let transfer_w = button_w(cx, &[&self.transfer.label], col.w);
        // The button clear of the switch above it, and of its touch area.
        note_beside(cx, &mut col, self.wifi_note(), &mut self.transfer, transfer_w, t.mm(2.5));
        col.gap(t);
        let auto_note = if self.wifi_auto_toggle.enabled {
            "Turns Wi-Fi on when something needs it and off 3 minutes later."
        } else {
            "Starts the next time you open Verso."
        };
        let auto = ("Automatic Wi-Fi", auto_note);
        col.y = switch_row(cx, &mut self.wifi_auto_toggle, auto, col.x, col.y, col.w) - t.mm(SECTION_GAP_MM);
        // No gap: the row's text sits inside its touch height.
        let row = col.take(t.row);
        self.sleep_entry.place(row, t.row, 0);
        self.sleep_entry.draw(cx);
        // Updates below in portrait (when up to date), or heading the right column in landscape.
        if !portrait {
            let mut right = Column::new(self.right, self.body);
            self.draw_updates(cx, &mut right);
        } else if !has_update {
            col.gap(t);
            self.draw_updates(cx, &mut col);
        }
    }

    // ---- Updates (on the Device tab) ----

    fn refresh_update_status(&mut self) {
        self.update_status = self.updates.status();
        self.sync_check_button();
    }

    /// The download checks again anyway, so with an update available the
    /// button opens the update sheet instead of checking, and the Device tab
    /// carries the update dot.
    fn sync_check_button(&mut self) {
        self.check_button.enabled = !self.update_status.checking;
        let available = self.update_status.update().is_some();
        self.check_button.label = if available { "Update" } else { "Check for updates" }.into();
        self.check_button.kind = if available { ButtonKind::Primary } else { ButtonKind::Secondary };
        self.tabs.dot = available.then(|| TABS.iter().position(|&t| t == Tab::Device)).flatten();
    }

    /// Framed callout at the top of Updates while an update is available.
    fn draw_update_card(&mut self, cx: &mut DrawCx, col: &mut Column, offer: &verso_update::check::Offer) {
        let t = cx.theme;
        let pad_x = t.mm(3.0);
        let pad_y = t.mm(2.2);
        let gap_x = t.mm(3.0);
        let btn_h = t.mm(CONTROL_MM);
        let btn_w = button_w(cx, &["Update"], col.w - 2 * pad_x);
        let text_w = (col.w - 2 * pad_x - btn_w - gap_x).max(0);
        let title = format!("Verso {} is available", offer.version);
        let now = LocalDateTime::at(update::unix_now());
        let checked = self.update_status.state.checked.map(|at| match (LocalDateTime::at(at), now) {
            (Some(at), Some(now)) => at.since(now),
            _ => "earlier".into(),
        });
        let mut sub = format!("{} download", update::file_size(offer.download));
        if self.update_status.state.is_skipped(&offer.version) {
            sub.push_str(" · Skipped");
        } else if let Some(when) = checked {
            sub.push_str(&format!(" · Checked {when}"));
        }
        let title_h = cx.text.measure(&title, t.button, Some(text_w as f32)).1.ceil() as i32;
        let sub_h = note_h(cx, &sub, text_w);
        let text_gap = t.mm(0.6);
        let text_h = title_h + text_gap + sub_h;
        let card = col.take(text_h.max(btn_h) + 2 * pad_y);
        self.update_card = card;
        if self.update_card_press.is_down() {
            cx.canvas.fill_rounded_rect(card, t.radius, FILL);
            cx.hint(card, RefreshMode::Fast);
        }
        cx.canvas.stroke_rounded_rect(card, t.radius, t.border as f32, INK);
        let text_x = card.x + pad_x;
        let text_y = card.y + (card.h - text_h) / 2;
        cx.paragraph(&title, t.button.gray(INK), Rect::new(text_x, text_y, text_w, title_h), HAlign::Left);
        cx.paragraph(
            &sub,
            t.small.gray(INK2),
            Rect::new(text_x, text_y + title_h + text_gap, text_w, sub_h),
            HAlign::Left,
        );
        let btn_rect = Rect::new(card.right() - pad_x - btn_w, card.y + (card.h - btn_h) / 2, btn_w, btn_h);
        self.check_button.place(btn_rect, t);
        self.check_button.draw(cx);
    }

    /// The version and the check button, the check's note, "What’s new" and
    /// "Go back to …", and the automatic check. When an update is available,
    /// the framed callout card heads the section, with room for one of the
    /// two buttons.
    fn draw_updates(&mut self, cx: &mut DrawCx, col: &mut Column) {
        let t = cx.theme;
        if let Some(news) = &mut self.whats_new_button {
            news.place(Rect::default(), t); // Out of reach unless drawn below.
        }
        if let Some(offer) = self.update_status.update().cloned() {
            self.draw_update_card(cx, col, &offer);
            col.y += t.mm(2.0);
            // One button beside the version: Go back, else What’s new.
            let one =
                if self.go_back.is_some() { Some(&mut self.go_back_button) } else { self.whats_new_button.as_mut() };
            let label = format!("Installed: Verso {}", self.update_status.current);
            if let Some(button) = one {
                let w = button_w(cx, &[&button.label], col.w);
                let (rect, version) = col.control(t).split_right(w);
                self.version = Rect { w: version.w - t.mm(3.0), ..version };
                button.place(rect, t);
                button.draw(cx);
            } else {
                self.version = col.take(t.mm(5.5));
            }
            cx.line(&label, t.body, self.version, HAlign::Left);
            col.y += t.mm(2.0);
        } else {
            col.label(cx, "Updates");
            let check_w = button_w(cx, &["Check for updates"], col.w);
            let (check, version) = col.control(t).split_right(check_w);
            // The installed release, which a data-only release moves past the app's own version.
            self.version = Rect { w: version.w - t.mm(3.0), ..version };
            cx.line(&format!("Verso {}", self.update_status.current), t.body, self.version, HAlign::Left);
            self.check_button.place(check, t);
            self.check_button.draw(cx);
            let now = LocalDateTime::at(update::unix_now());
            let note = self.update_status.note(|at| match (LocalDateTime::at(at), now) {
                (Some(at), Some(now)) => at.since(now),
                _ => "earlier".into(),
            });
            // One button sits beside the note, two under it.
            let one = match (&mut self.whats_new_button, self.go_back.is_some()) {
                (Some(news), false) => Some(news),
                (None, true) => Some(&mut self.go_back_button),
                _ => None,
            };
            if let Some(button) = one {
                col.y += t.mm(NOTE_GAP_MM);
                note_beside(cx, col, &note, button, check_w, 0); // As wide as the check button above.
                col.y += t.mm(3.0);
            } else if self.whats_new_button.is_some() {
                col.note(cx, &note, &[]);
                col.y += t.mm(1.0);
                self.draw_update_buttons(cx, col);
                col.y += t.mm(2.0);
            } else {
                col.note(cx, &note, &[]);
                col.y += t.mm(3.0);
            }
        }
        let every = format!("Every {} hours, at start or wake with Wi-Fi on.", CHECK_EVERY / 3600);
        let auto = if !self.auto_check.on {
            "Off. Verso checks only when you ask."
        } else if self.update_status.dev {
            "Off for development installs."
        } else {
            &every
        };
        col.y = switch_row(cx, &mut self.auto_check, ("Check automatically", auto), col.x, col.y, col.w);
    }

    /// "What’s new" (when this build has this version's notes) and "Go back
    /// to …" (when there is a version to go back to), each half the width,
    /// right-aligned with the check button. (Under a note, one alone sits
    /// beside it instead.)
    fn draw_update_buttons(&mut self, cx: &mut DrawCx, col: &mut Column) {
        let t = cx.theme;
        let mut buttons: Vec<&mut Button> = self.whats_new_button.iter_mut().collect();
        if self.go_back.is_some() {
            buttons.push(&mut self.go_back_button);
        }
        if buttons.is_empty() {
            return;
        }
        let (row, gap) = (col.control(t), t.mm(3.0));
        let w = (row.w - gap) / 2;
        for (i, button) in buttons.into_iter().rev().enumerate() {
            button.place(Rect::new(row.right() - w - i as i32 * (w + gap), row.y, w, row.h), t);
            button.draw(cx);
        }
    }

    fn updates_gesture(&mut self, g: &Gesture, cx: &mut EventCx) {
        let card_body = if self.update_card.w > 0 {
            Rect { w: (self.check_button.rect().x - self.update_card.x).max(0), ..self.update_card }
        } else {
            Rect::default()
        };
        let button_tapped = self.check_button.on_gesture(g);
        let card_tapped = self.update_card_press.on_gesture(g, card_body) == Some(PressEvent::Tap);
        if button_tapped || card_tapped {
            if let Some(offer) = self.update_status.update() {
                self.offer = Some(OfferSheet::new(cx.theme, self.screen, offer.clone()));
            } else {
                self.updates.check_now(&self.waker);
                self.refresh_update_status();
            }
        }
        if let Some((current, previous)) = &self.go_back
            && self.go_back_button.on_gesture(g)
        {
            self.go_back_sheet = Some(GoBackSheet::new(cx.theme, self.screen, current, previous));
        }
        if let Some(on) = self.auto_check.on_gesture(g)
            && !self.save(cx, "update checks", |s| s.check_updates = on)
        {
            self.auto_check.on = self.store.settings().check_updates;
        }
        if self.whats_new_button.as_mut().is_some_and(|b| b.on_gesture(g)) {
            self.whats_new_sheet = Some(WhatsNewSheet::for_version(cx.theme, self.screen, &update::app_version()));
        }
    }

    fn device_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> Action {
        if let Some(ListEvent::Tapped(_)) = self.sleep_entry.on_gesture(g) {
            let pictures = self.store.running_library_worker().map(|w| w.sleep_pictures()).unwrap_or_default();
            self.sleep_sheet = Some(SleepSheet::new(cx.theme, self.screen, &self.store.settings(), pictures));
            return Action::None;
        }
        if self.wifi_switching().is_none() && self.ssh_pending.is_none() && self.transfer.on_gesture(g) {
            let screen = TransferScreen::new(cx.theme, self.screen, self.store.clone(), self.waker.clone());
            return Action::Push(Box::new(screen));
        }
        if self.wifi_switching().is_none()
            && self.ssh_pending.is_none()
            && let Some(on) = self.wifi_toggle.on_gesture(g)
        {
            self.wifi_pending = Some(on);
        }
        if self.wifi_pending.is_none()
            && let Some(on) = self.wifi_auto_toggle.on_gesture(g)
        {
            if self.save(cx, "Automatic Wi-Fi", |s| s.wifi_auto = on) {
                let keeper = self.store.wifi();
                keeper.set_auto(on);
                // SSH holds Wi-Fi in Automatic mode only.
                keeper.keep(ssh::SSH_HOLD, self.ssh.running);
            }
            self.sync_wifi();
        }
        self.updates_gesture(g, cx);
        if let Some(PressEvent::Tap) = self.version_press.on_gesture(g, self.version) {
            return self.tap_version(cx);
        }
        Action::None
    }

    fn refresh_sleep(&mut self) {
        let settings = self.store.settings();
        if let Some(row) = self.sleep_entry.rows.first_mut() {
            row.value = Some(sleep_summary(&settings).into());
        }
        if let Some(sheet) = &mut self.sleep_sheet {
            sheet.sync(SleepChoice::of(&settings));
        }
    }

    /// Saves a change from the sleep screen sheet and asks the library
    /// worker to prepare pictures for it.
    fn handle_sleep_event(&mut self, event: SleepEvent, cx: &mut EventCx) {
        match event {
            SleepEvent::Close => self.sleep_sheet = None,
            SleepEvent::Change(choice) => {
                if self.save(cx, "sleep screen", |s| choice.apply(s))
                    && let Some(worker) = self.store.running_library_worker()
                {
                    worker.prepare_sleep_pictures();
                }
                self.refresh_sleep();
            }
        }
    }

    fn start_report(&mut self) {
        self.report_button.enabled = false;
        self.report_button.label = "Creating report…".into();
        let (tx, rx) = std::sync::mpsc::channel();
        let data = self.store.root();
        let waker = self.waker.clone();
        self.report_rx = Some(rx);
        std::thread::Builder::new()
            .name("verso-report".into())
            .spawn(move || {
                let res = crate::report::create_report(&data);
                let _ = tx.send(res);
                waker.wake();
            })
            .ok();
    }
}

impl SystemSettings {
    // ---- Advanced ----

    fn refresh_translate(&mut self) {
        let settings = self.store.settings();
        if let Some(row) = self.translate_entry.rows.first_mut() {
            row.value = Some(translate_summary(&settings));
        }
    }

    fn draw_advanced(&mut self, cx: &mut DrawCx) {
        let t = cx.theme;
        let portrait = self.left == self.right;
        let mut col = Column::new(self.left, self.body);
        col.label(cx, "Text shaping");
        self.shaping.place(col.control(t));
        self.shaping.draw(cx);
        let notes = TextShaping::ALL.map(|shaping| match shaping {
            TextShaping::Full => {
                "HarfBuzz with ligatures such as “fi” and “Th”, and full support for scripts like Arabic or Hindi. The slowest to lay out a book."
            }
            TextShaping::Light => {
                "HarfBuzz with kerning but no ligatures. Lines break as with Full, and books lay out 10–30% faster. The default."
            }
            TextShaping::FreeType => {
                "The simplest shaping. Books lay out about three times faster, but without ligatures, and spacing and hyphenation can look rougher."
            }
        });
        col.note(cx, notes[self.shaping.selected], &notes);
        col.y += t.mm(3.5);
        let hanging = ("Hanging punctuation", "Punctuation at line ends hangs into the margin.");
        col.y = switch_row(cx, &mut self.hanging, hanging, col.x, col.y, col.w) - t.mm(SECTION_GAP_MM);
        col.note(cx, "Both apply from the next book you open.", &[]);
        if !portrait && self.developer {
            let row = col.take(t.row);
            self.developer_entry.place(row, t.row, 0);
            self.developer_entry.draw(cx);
        }
        // Translate, Help and the SSH section below in portrait, or on the right in landscape.
        let mut col = if portrait {
            col.y += t.mm(3.5);
            self.draw_entries(cx, &mut col);
            col.y += t.mm(3.5);
            col
        } else {
            Column::new(self.right, self.body)
        };
        self.draw_help(cx, &mut col);
        if !portrait {
            col.y += t.mm(3.0);
            self.draw_entries(cx, &mut col);
        }
        col.y += t.mm(3.5);
        let note = self.ssh_note();
        switch_row(cx, &mut self.ssh_toggle, ("SSH server", &note), col.x, col.y, col.w);
    }

    /// Translate and Downloads side by side, and in portrait Developer
    /// beside them in developer mode (in landscape it has its own row on the
    /// left). Translate shows its provider where it fits.
    fn draw_entries(&mut self, cx: &mut DrawCx, col: &mut Column) {
        let t = cx.theme;
        let row = col.take(t.row);
        let developer = self.developer && self.left == self.right;
        let (count, gap) = if developer { (3, t.mm(4.0)) } else { (2, t.mm(6.0)) };
        let w = (row.w - gap * (count - 1)) / count;
        // The provider shows where it fits (refresh_translate sets it again).
        self.refresh_translate();
        if let Some(entry) = self.translate_entry.rows.first_mut() {
            let summary = entry.value.as_deref().unwrap_or_default();
            let needed = cx.text.width(&format!("Translate {summary}"), t.body).ceil() as i32 + t.mm(10.0);
            if needed > w {
                entry.value = None;
            }
        }
        self.translate_entry.place(Rect { w, ..row }, t.row, 0);
        self.downloads_entry.place(Rect { x: row.x + w + gap, w, ..row }, t.row, 0);
        self.translate_entry.draw(cx);
        self.downloads_entry.draw(cx);
        if developer {
            self.developer_entry.place(Rect { x: row.right() - w, w, ..row }, t.row, 0);
            self.developer_entry.draw(cx);
        }
    }

    /// Run setup again and the problem report, side by side where both
    /// labels fit, or one above the other.
    fn draw_help(&mut self, cx: &mut DrawCx, col: &mut Column) {
        let t = cx.theme;
        col.label(cx, "Help");
        let half = (col.w - t.mm(3.0)) / 2;
        let labels = [self.setup_button.label.as_str(), "Create problem report", "Creating report…"];
        let text = labels.iter().map(|l| cx.text.width(l, t.button)).fold(0.0_f32, f32::max);
        if text.ceil() as i32 + t.mm(4.0) <= half {
            let row = col.control(t);
            self.setup_button.place(Rect { w: half, ..row }, t);
            self.report_button.place(Rect { x: row.right() - half, w: half, ..row }, t);
        } else {
            self.setup_button.place(col.control(t), t);
            col.y += t.mm(2.0);
            self.report_button.place(col.control(t), t);
        }
        self.setup_button.draw(cx);
        self.report_button.draw(cx);
    }

    fn advanced_gesture(&mut self, g: &Gesture, cx: &mut EventCx) -> Action {
        if self.wifi_switching().is_none()
            && self.ssh_pending.is_none()
            && let Some(on) = self.ssh_toggle.on_gesture(g)
        {
            self.ssh_pending = Some(on);
        }
        if let Some(on) = self.hanging.on_gesture(g)
            && !self.save(cx, "hanging punctuation", |s| s.hanging_punctuation = on)
        {
            self.hanging.on = !on;
        }
        if let Some(i) = self.shaping.on_gesture(g)
            && !self.save(cx, "text shaping", |s| s.text_shaping = TextShaping::ALL[i])
        {
            let current = self.store.settings().text_shaping;
            self.shaping.selected = TextShaping::ALL.iter().position(|&m| m == current).unwrap_or(1);
        }
        if let Some(ListEvent::Tapped(_)) = self.translate_entry.on_gesture(g) {
            self.translate_sheet = Some(TranslateSheet::new(cx.theme, self.screen, &self.store.settings()));
            return Action::None;
        }
        if let Some(ListEvent::Tapped(_)) = self.downloads_entry.on_gesture(g) {
            let (updates, waker) = (self.updates.clone(), self.waker.clone());
            return Action::Push(Box::new(DownloadsScreen::new(cx.theme, self.screen, updates, waker)));
        }
        if self.setup_button.on_gesture(g) {
            let setup = SetupScreen::new(cx.theme, self.screen, self.store.clone(), self.waker.clone(), None);
            return Action::Push(Box::new(setup.with_open_book(self.open_book.clone())));
        }
        if self.report_rx.is_none() && self.report_button.on_gesture(g) {
            self.start_report();
        }
        if self.developer
            && let Some(ListEvent::Tapped(_)) = self.developer_entry.on_gesture(g)
        {
            let screen = DeveloperScreen::new(cx.theme, self.screen);
            return Action::Push(Box::new(screen));
        }
        Action::None
    }

    fn handle_translate_event(&mut self, event: TranslateEvent, cx: &mut EventCx) -> Action {
        match event {
            TranslateEvent::Close => self.translate_sheet = None,
            TranslateEvent::Provider(provider) => {
                if self.save(cx, "translation provider", |s| s.translate_provider = provider) {
                    self.refresh_translate();
                }
                if let Some(sheet) = &mut self.translate_sheet {
                    sheet.sync(cx.theme, &self.store.settings());
                }
            }
            TranslateEvent::SaveKey(raw) => match parse_deepl_key(&raw) {
                Ok(Some(key)) => {
                    if self.save(cx, "DeepL API key", |s| {
                        s.deepl_api_key = Some(key);
                        s.translate_provider = TranslateProvider::DeepL;
                    }) {
                        self.refresh_translate();
                        cx.toast("DeepL API key saved", None);
                    }
                    if let Some(sheet) = &mut self.translate_sheet {
                        sheet.stop_editing(cx.theme, &self.store.settings());
                    }
                }
                Ok(None) => cx.toast("Enter an API key", None),
                Err(msg) => cx.toast(msg, None),
            },
            TranslateEvent::RemoveKey => {
                if self.save(cx, "DeepL API key", |s| s.deepl_api_key = None) {
                    self.refresh_translate();
                    cx.toast("DeepL API key removed", None);
                }
                if let Some(sheet) = &mut self.translate_sheet {
                    sheet.sync(cx.theme, &self.store.settings());
                }
            }
            TranslateEvent::OpenTransfer => {
                self.translate_sheet = None;
                let screen = TransferScreen::new(cx.theme, self.screen, self.store.clone(), self.waker.clone());
                return Action::Push(Box::new(screen));
            }
        }
        Action::None
    }
}
impl SystemSettings {
    fn import_closed(&mut self, outcome: Outcome, cx: &mut EventCx) {
        self.import_sheet = None;
        if let Outcome::Imported(message) = outcome {
            cx.toast(message, None);
        }
        cx.redraw();
    }
}

impl Screen for SystemSettings {
    fn on_return(&mut self, cx: &mut EventCx) {
        self.refresh_dark_mode();
        self.refresh_translate();
        if let Some(sheet) = &mut self.translate_sheet {
            sheet.sync(cx.theme, &self.store.settings());
        }
        cx.redraw();
    }
    fn relayout_state(&self, state: &mut RelayoutState) {
        state.in_settings = true;
    }
    /// Only the Display tab with nothing open or pending: Settings comes
    /// back on that tab (`on_display_tab`), without sheets.
    fn can_auto_turn(&self) -> bool {
        self.tab == Tab::Display
            && self.offer.is_none()
            && self.go_back_sheet.is_none()
            && self.whats_new_sheet.is_none()
            && self.report_sheet.is_none()
            && self.report_rx.is_none()
            && self.translate_sheet.is_none()
            && self.dark_refresh_sheet.is_none()
            && self.sleep_sheet.is_none()
            && self.wifi_pending.is_none()
            && self.ssh_pending.is_none()
    }
    fn draw(&mut self, cx: &mut DrawCx) {
        self.top.draw(cx);
        self.tabs.draw(cx);
        match self.tab {
            Tab::Reading => self.draw_reading(cx),
            Tab::Display => self.draw_display(cx),
            Tab::Library => self.draw_library(cx),
            Tab::Device => self.draw_device(cx),
            Tab::Advanced => self.draw_advanced(cx),
        }
        if let Some(offer) = &mut self.offer {
            offer.draw(cx);
        }
        if let Some(sheet) = &self.go_back_sheet {
            sheet.draw(cx);
        }
        if let Some(sheet) = &mut self.whats_new_sheet {
            sheet.draw(cx);
        }
        if let Some(sheet) = &self.report_sheet {
            sheet.draw(cx);
        }
        if let Some(sheet) = &self.import_sheet {
            sheet.draw(cx);
        }
        if let Some(sheet) = &self.translate_sheet {
            sheet.draw(cx);
        }
        if let Some(sheet) = &self.dark_refresh_sheet {
            sheet.draw(cx);
        }
        if let Some(sheet) = &self.sleep_sheet {
            sheet.draw(cx);
        }
    }
    fn on_gesture(&mut self, g: Gesture, cx: &mut EventCx) -> Action {
        cx.redraw();
        if let Some(sheet) = &mut self.dark_refresh_sheet {
            if let Some(event) = sheet.on_gesture(&g) {
                return self.handle_dark_mode_event(event, cx);
            }
            return Action::None;
        }
        if let Some(sheet) = &mut self.sleep_sheet {
            if let Some(event) = sheet.on_gesture(&g) {
                self.handle_sleep_event(event, cx);
            }
            return Action::None;
        }
        if let Some(sheet) = &mut self.translate_sheet {
            if let Some(event) = sheet.on_gesture(&g, cx.theme) {
                return self.handle_translate_event(event, cx);
            }
            return Action::None;
        }
        if let Some(sheet) = &mut self.import_sheet {
            if let Some(outcome) = sheet.on_gesture(&g, cx.theme) {
                self.import_closed(outcome, cx);
            }
            return Action::None;
        }
        if let Some(sheet) = &mut self.report_sheet {
            if sheet.on_gesture(&g) {
                self.report_sheet = None;
            }
            return Action::None;
        }
        if let Some(sheet) = &mut self.whats_new_sheet {
            if sheet.on_gesture(&g) {
                self.whats_new_sheet = None;
            }
            return Action::None;
        }
        if let Some(sheet) = &mut self.go_back_sheet {
            if sheet.on_gesture(&g) == Some(false) {
                self.go_back_sheet = None;
            }
            return Action::None;
        }
        if let Some(offer) = &mut self.offer {
            if let Some(event) = offer.on_gesture(&g) {
                let offer = self.offer.take().unwrap();
                offer.apply(&event, &self.updates);
                self.refresh_update_status();
                if event == OfferEvent::Update {
                    let (updates, waker) = (self.updates.clone(), self.waker.clone());
                    let job = Job::Update(offer.offer.version.clone());
                    return Action::Push(Box::new(UpdateScreen::new(cx.theme, self.screen, updates, waker, job, cx)));
                }
            }
            return Action::None;
        }
        if self.top.on_gesture(&g) {
            return Action::Pop;
        }
        if let Some(i) = self.tabs.on_gesture(&g) {
            self.tab = TABS[i];
            return Action::None;
        }
        match self.tab {
            Tab::Reading => self.reading_gesture(&g, cx),
            Tab::Display => return self.display_gesture(&g, cx),
            Tab::Library => return self.library_gesture(&g, cx),
            Tab::Device => return self.device_gesture(&g, cx),
            Tab::Advanced => return self.advanced_gesture(&g, cx),
        }
        Action::None
    }
    /// Called when the folder picker closes (show its addition) and when
    /// the update check finishes.
    fn on_background(&mut self, cx: &mut EventCx) {
        if self.sync_wifi() {
            cx.redraw();
        }
        if let Some(error) = self.store.wifi().take_errors().pop() {
            cx.toast(error, None);
        }
        if let Some(sheet) = &mut self.import_sheet {
            let mut changed = false;
            if let Some(outcome) = sheet.on_background(cx.theme, &mut changed) {
                self.import_closed(outcome, cx);
            } else if changed {
                cx.redraw();
            }
        }
        if let Some(rx) = &self.report_rx {
            match rx.try_recv() {
                Ok(res) => {
                    self.report_rx = None;
                    self.report_button.enabled = true;
                    self.report_button.label = "Create problem report".into();
                    match res {
                        Ok(filename) => {
                            self.report_sheet = Some(ReportSheet::new(cx.theme, self.screen, filename));
                        }
                        Err(e) => {
                            log::error!("creating problem report: {e:#}");
                            cx.toast("Couldn't create problem report", None);
                        }
                    }
                    cx.redraw();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.report_rx = None;
                    self.report_button.enabled = true;
                    self.report_button.label = "Create problem report".into();
                    cx.toast("Couldn't create problem report", None);
                    cx.redraw();
                }
            }
        }
        if self.updates.revision() != self.update_status.revision {
            let had_dot = self.tabs.dot;
            self.refresh_update_status();
            if self.tab == Tab::Device || self.tabs.dot != had_dot {
                cx.redraw();
            }
        }
        // A pass finished: the sheet's counts.
        if let Some(sheet) = &mut self.sleep_sheet
            && let Some(worker) = self.store.running_library_worker()
        {
            let pictures = worker.sleep_pictures();
            if !Arc::ptr_eq(&pictures, &sheet.pictures) {
                sheet.pictures = pictures;
                cx.redraw();
            }
        }
        let saves = self.store.settings_saves();
        if saves != self.settings_seen {
            self.settings_seen = saves;
            self.refresh_dark_mode();
            self.refresh_sleep();
            self.refresh_translate();
            if let Some(toggle) = &mut self.auto_rotate {
                toggle.on = self.store.settings().auto_rotate;
            }
            if let Some(sheet) = &mut self.translate_sheet {
                sheet.sync(cx.theme, &self.store.settings());
            }
            let folders = self.store.library_folders();
            if folders != self.folders {
                self.load_folders(cx.theme);
            }
            cx.redraw();
        }
    }
    fn on_text_input(&mut self, input: &TextInput, cx: &mut EventCx) -> bool {
        let Some(sheet) = &mut self.translate_sheet else { return false };
        let Some(handled) = sheet.on_text_input(input) else { return false };
        cx.redraw();
        if let Some(event) = handled {
            let _ = self.handle_translate_event(event, cx);
        }
        true
    }
    /// Re-reads the SSH status while Wi-Fi is still connecting, and once
    /// after a wake. Nothing otherwise.
    fn deadline(&self) -> Option<Instant> {
        if self.ssh_read_on_wake {
            return Some(self.ssh_read_at);
        }
        let visible = self.tab == Tab::Advanced;
        (visible && self.ssh_rechecking()).then(|| (self.ssh_read_at + SSH_RECHECK).min(self.ssh_recheck_until))
    }
    fn on_tick(&mut self, cx: &mut EventCx) -> Action {
        if std::mem::take(&mut self.ssh_read_on_wake) {
            // Wi-Fi reconnects after a wake, which can take about a minute.
            self.ssh_recheck_until = cx.now + SSH_RECHECK_FOR;
        }
        let before = (self.ssh.clone(), self.ssh_rechecking());
        self.read_ssh();
        if (self.ssh.clone(), self.ssh_rechecking()) != before {
            cx.redraw();
        }
        Action::None
    }
    fn on_sleep(&mut self) {
        self.ssh_read_on_wake = true;
    }
    fn exit_refused(&mut self) {
        self.go_back_sheet = None;
        self.whats_new_sheet = None;
    }
    fn has_pending_work(&self) -> bool {
        self.wifi_pending.is_some()
            || self.ssh_pending.is_some()
            || self.go_back_sheet.as_ref().is_some_and(|s| s.exit().is_some())
    }
    /// Scripted screenshots wait for a running update check or report build.
    fn busy(&self) -> bool {
        self.update_status.checking
            || self.wifi_status.pending.is_some()
            || self.report_rx.is_some()
            || self.import_sheet.as_ref().is_some_and(ImportSheet::busy)
    }
    fn run_pending_work(&mut self, cx: &mut EventCx) -> Action {
        // "Going back…" is on screen: the launcher does the rest.
        if let Some(exit) = self.go_back_sheet.as_ref().and_then(GoBackSheet::exit) {
            return exit;
        }
        if let Some(on) = self.wifi_pending.take() {
            let keeper = self.store.wifi();
            // With Automatic mode off, stop SSH before losing the network. If
            // stopping fails, leave Wi-Fi alone so the server can still be
            // reached and stopped. The keeper switches in the background.
            let stop_ssh = if on || keeper.auto() { Ok(()) } else { ssh::stop() };
            if let Err(e) = stop_ssh {
                log::error!("stopping SSH before Wi-Fi off: {e:#}");
                cx.toast("Couldn't stop SSH. Wi-Fi left on.", None);
            } else {
                keeper.set_manual(on);
            }
            self.sync_wifi();
            self.read_ssh();
            self.ssh_recheck_until = self.ssh_read_at + SSH_RECHECK_FOR;
            cx.redraw();
        }
        if let Some(on) = self.ssh_pending.take() {
            let result = if on { ssh::start(&self.store.settings().hostname) } else { ssh::stop() };
            if let Err(e) = result {
                log::error!("SSH server: {e:#}");
                cx.toast(if on { "Couldn't start SSH" } else { "Couldn't stop SSH" }, None);
            }
            self.read_ssh();
            self.store.wifi().keep(ssh::SSH_HOLD, self.ssh.running);
            self.ssh_recheck_until = self.ssh_read_at + SSH_RECHECK_FOR;
            cx.redraw();
        }
        Action::None
    }
}

/// The settings sheets, for `screens/fit_tests.rs`.
#[cfg(test)]
pub(super) fn fit_samples(t: &Theme, screen: Rect, text: &mut crate::gfx::TextRenderer) -> Vec<crate::ui::fit::Parts> {
    let mut samples = report::fit_samples(t, screen, text);
    samples.extend(translate::fit_samples(t, screen, text));
    samples.extend(sleep::fit_samples(t, screen, text));
    samples.extend(dark_mode::fit_samples(t, screen, text));
    samples
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::PAPER;

    pub(super) fn draw(s: &mut SystemSettings, t: &Theme, w: i32, h: i32) -> crate::gfx::Canvas {
        use crate::gfx::{Canvas, IconRenderer, TextRenderer};
        let (mut canvas, mut text, mut icons) =
            (Canvas::new(w as u32, h as u32), TextRenderer::new(), IconRenderer::default());
        let mut hints = vec![];
        s.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, t, &mut hints));
        canvas
    }

    pub(super) fn tap(s: &mut SystemSettings, t: &Theme, screen: Rect, rect: Rect) -> Option<String> {
        let p = crate::geom::Point::new(rect.center().x, rect.center().y);
        let mut toast = None;
        let mut cx = EventCx {
            theme: t,
            screen,
            now: Instant::now(),
            toast: &mut toast,
            forced: &mut vec![],
            needs_redraw: &mut false,
            battery: None,
            dark: false,
        };
        s.on_gesture(Gesture::Down(p), &mut cx);
        s.on_gesture(Gesture::Tap(p), &mut cx);
        toast.map(|t| t.text)
    }

    /// Waits for the import sheet's job, as the main loop would.
    fn settle(s: &mut SystemSettings, t: &Theme, screen: Rect) -> Option<String> {
        let mut toast = None;
        for _ in 0..1000 {
            let mut cx = EventCx {
                theme: t,
                screen,
                now: Instant::now(),
                toast: &mut toast,
                forced: &mut vec![],
                needs_redraw: &mut false,
                battery: None,
                dark: false,
            };
            s.on_background(&mut cx);
            if !s.busy() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        toast.map(|t| t.text)
    }

    #[test]
    fn auto_rotate_only_rebuilds_the_display_tab() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(150), Rect::new(0, 0, 600, 800));
        let mut s = SystemSettings::new(&t, screen, store, Waker::new(|| {})).on_display_tab();
        assert!(s.can_auto_turn());
        s.tab = Tab::Advanced;
        assert!(!s.can_auto_turn(), "it would come back on Display");
        s.tab = Tab::Display;
        s.dark_refresh_sheet = Some(DarkModeSheet::new(&t, screen, &s.store.settings(), false));
        assert!(!s.can_auto_turn(), "a sheet would close");
        Ok(())
    }

    #[test]
    fn settings_rows_fit_every_screen_save_and_import() -> anyhow::Result<()> {
        use crate::geom::Point;
        let dir = tempfile::tempdir()?;
        let store = Store::at(dir.path().join("data"));
        for (w, h, dpi) in crate::ui::fit::SCREENS {
            let t = Theme::for_dpi(dpi);
            let screen = Rect::new(0, 0, w, h);
            let mut s = SystemSettings::new(&t, screen, store.clone(), Waker::new(|| {}));
            // Every tab ends above the bottom margin.
            for tab in TABS {
                s.tab = tab;
                let canvas = draw(&mut s, &t, w, h);
                let margin = &canvas.gray_data()[(s.content.bottom() * w) as usize..];
                assert!(margin.iter().all(|&g| g == PAPER), "{w}x{h}: {tab:?} reaches the bottom margin");
            }
            // Device tab with an available update card and Go back button also fits.
            s.update_status.state.available = Some(verso_update::check::Offer {
                version: "99.0.0".parse()?,
                released: "2026-12-01".into(),
                notes: "Faster page turns.".into(),
                components: vec!["app".into()],
                download: 6_100_000,
                unpacked: 7_000_000,
            });
            s.go_back = Some(("0.2.0".parse()?, "0.1.0".parse()?));
            s.go_back_button.label = "Go back to 0.1.0".into();
            s.sync_check_button();
            assert_eq!(s.tabs.dot, Some(3), "Device tab carries the update dot");
            s.tab = Tab::Device;
            let canvas = draw(&mut s, &t, w, h);
            let margin = &canvas.gray_data()[(s.content.bottom() * w) as usize..];
            assert!(margin.iter().all(|&g| g == PAPER), "{w}x{h}: Device with update card reaches the bottom margin");
            assert!(s.update_card.y == s.body, "{w}x{h}: update card sits at the top of Device");
            // Tapping the card body opens the offer sheet.
            let card_left = Rect::new(s.update_card.x, s.update_card.y, t.mm(10.0), s.update_card.h);
            tap(&mut s, &t, screen, card_left);
            assert!(s.offer.is_some(), "{w}x{h}: tapping update card opens offer sheet");
            s.offer = None;
            s.update_status.state.available = None;
            s.sync_check_button();
            // Without the card, What's new and Go back share a row.
            let canvas = draw(&mut s, &t, w, h);
            let margin = &canvas.gray_data()[(s.content.bottom() * w) as usize..];
            assert!(margin.iter().all(|&g| g == PAPER), "{w}x{h}: Device with both buttons reaches the bottom margin");
            let (news, back) = (s.whats_new_button.as_ref().unwrap().rect(), s.go_back_button.rect());
            assert!(news.right() < back.x && news.y == back.y, "{w}x{h}: {news:?} {back:?}");
            s.go_back = None;
            s.sync_check_button();
            assert_eq!(s.tabs.dot, None);
            // What's new: its button ends above the margin and opens the sheet.
            draw(&mut s, &t, w, h);
            let button = s.whats_new_button.as_ref().expect("this version's notes are built in").rect();
            assert!(button.bottom() <= s.content.bottom(), "{w}x{h}: {button:?}");
            tap(&mut s, &t, screen, button);
            assert!(s.whats_new_sheet.is_some(), "{w}x{h}: the button opens What's new");
            s.whats_new_sheet = None;
            s.tab = Tab::Reading;
            draw(&mut s, &t, w, h);
            let (corner, koreader) = (s.corner.rect(), s.koreader.rect());
            assert!(corner.bottom() < koreader.y, "{w}x{h}: one row after the other");
            assert!(koreader.bottom() <= s.content.bottom(), "{w}x{h}: {koreader:?}");
            assert!(corner.y > s.zones.rect().bottom() && corner.x > s.zones_preview.right(), "{w}x{h}");
            // With page buttons, a third switch still fits.
            let buttons = store.clone().with_page_buttons(true);
            let mut b = SystemSettings::new(&t, screen, buttons, Waker::new(|| {}));
            let canvas = draw(&mut b, &t, w, h);
            let margin = &canvas.gray_data()[(b.content.bottom() * w) as usize..];
            assert!(margin.iter().all(|&g| g == PAPER), "{w}x{h}: the switches reach the bottom margin");
            let (swap, corner) = (b.swap.rect(), b.corner.rect());
            assert!(swap.bottom() < corner.y || swap.right() < corner.x, "{w}x{h}: {swap:?} {corner:?}");
            assert!(swap.y > b.zones_preview.bottom(), "{w}x{h}: {swap:?}");
            let at = b.swap.rect();
            assert!(!store.settings().swap_page_buttons);
            tap(&mut b, &t, screen, at);
            assert!(store.settings().swap_page_buttons, "{w}x{h}: saved");
            tap(&mut b, &t, screen, at);
            s.tab = Tab::Library;
            draw(&mut s, &t, w, h);
            let (d, k) = (s.dictionaries, s.koreader_area);
            assert!(d.bottom() <= k.y || d.right() <= k.x, "{w}x{h}: {d:?} {k:?}");
            assert!(k.bottom() <= s.content.bottom() && k.right() <= s.content.right(), "{w}x{h}: {k:?}");
            assert!(k.y > s.add_folder.rect().bottom() || k.x >= s.library.right(), "{w}x{h}: below the folders");
            if w > h {
                assert_eq!((d.x, k.x), (s.library.right() + t.mm(10.0), d.x), "{w}x{h}: right column");
            } else {
                assert_eq!(d.y, k.y, "{w}x{h}: side by side");
            }
        }
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));

        // The KOReader progress switch: off, saved; on again.
        let mut s = SystemSettings::new(&t, screen, store.clone(), Waker::new(|| {}));
        draw(&mut s, &t, 1272, 1696);
        for on in [false, true] {
            let p = Point::new(s.koreader.rect().center().x, s.koreader.rect().center().y);
            let mut toast = None;
            let mut cx = EventCx {
                theme: &t,
                screen,
                now: Instant::now(),
                toast: &mut toast,
                forced: &mut vec![],
                needs_redraw: &mut false,
                battery: None,
                dark: false,
            };
            s.on_gesture(Gesture::Down(p), &mut cx);
            s.on_gesture(Gesture::Tap(p), &mut cx);
            assert_eq!(store.settings().koreader_progress, on);
        }

        // A book with KOReader progress, and one open under Settings.
        let lib = dir.path().join("lib");
        let books: Vec<_> = (0..2)
            .map(|i| crate::library::Book {
                path: lib.join(format!("{i}.epub")),
                ..crate::library::selection_tests::book(i)
            })
            .collect();
        for book in &books {
            let path = crate::koreader::metadata_path(&book.path).unwrap();
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::write(&path, "return { last_xpointer = '/k', percent_finished = 0.25 }")?;
        }
        store.save_library(&crate::library::LibraryIndex { books, ..Default::default() })?;
        let mut s = SystemSettings::new(&t, screen, store.clone(), Waker::new(|| {})).with_open_book(Some("1".into()));
        s.tab = Tab::Library;
        let row = Rect { y: s.koreader_area.y + t.mm(LABEL_MM), h: t.row2, ..s.koreader_area };
        // Cancel: nothing written.
        tap(&mut s, &t, screen, row);
        assert!(s.import_sheet.is_some());
        settle(&mut s, &t, screen);
        draw(&mut s, &t, 1272, 1696);
        let cancel = s.import_sheet.as_ref().unwrap().button("Cancel").unwrap();
        tap(&mut s, &t, screen, cancel);
        assert!(s.import_sheet.is_none());
        assert!(store.book("0").position.0.is_empty());
        // Import: the open book is left out.
        tap(&mut s, &t, screen, row);
        settle(&mut s, &t, screen);
        let import = s.import_sheet.as_ref().unwrap().button("Import").unwrap();
        assert_eq!(tap(&mut s, &t, screen, import), None);
        let toast = settle(&mut s, &t, screen);
        assert_eq!(toast.as_deref(), Some("Imported KOReader progress for 1 book"));
        assert!(s.import_sheet.is_none());
        assert_eq!((store.book("0").position.0.as_str(), store.book("1").position.0.as_str()), ("/k", ""));
        Ok(())
    }

    #[test]
    fn rotation_picker_saves_and_turns_the_screen() {
        use crate::platform::Orientation::*;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut s = SystemSettings::new(&t, screen, store.clone(), Waker::new(|| {}));
        s.tab = Tab::Display;
        draw(&mut s, &t, 1272, 1696);
        let tap_action = |s: &mut SystemSettings, rect: Rect| {
            let mut toast = None;
            let mut cx = EventCx {
                theme: &t,
                screen,
                now: Instant::now(),
                toast: &mut toast,
                forced: &mut vec![],
                needs_redraw: &mut false,
                battery: None,
                dark: false,
            };
            s.on_gesture(Gesture::Down(rect.center()), &mut cx);
            match s.on_gesture(Gesture::Tap(rect.center()), &mut cx) {
                Action::Orientation(o) => Some(o),
                _ => None,
            }
        };
        use crate::platform::Edge;
        // ▲ is the way it is already: nothing to save.
        let (top, left) = (s.rotation.arrow_rect(Edge::Top), s.rotation.arrow_rect(Edge::Left));
        assert_eq!(tap_action(&mut s, top), None);
        assert_eq!(tap_action(&mut s, left), Some(Landscape));
        assert_eq!(store.settings().orientation, Landscape);
        assert!(s.auto_rotate.is_none(), "no sensor, no switch");
        // With the sensor: auto-rotate turned the screen without saving, and
        // switching it off saves where it is.
        let store = store.with_accelerometer(true);
        store.update_settings(|s| (s.orientation, s.auto_rotate) = (Portrait, true)).unwrap();
        store.set_orientation_shown(PortraitFlipped);
        let mut s = SystemSettings::new(&t, screen, store.clone(), Waker::new(|| {}));
        s.tab = Tab::Display;
        draw(&mut s, &t, 1272, 1696);
        assert_eq!(s.rotation.orientation, PortraitFlipped, "▲ is the way it's shown");
        let switch = s.auto_rotate.as_ref().unwrap().rect();
        assert!(matches!(act(&mut s, &t, screen, switch), Action::AutoRotate(false)));
        let settings = store.settings();
        assert_eq!((settings.auto_rotate, settings.orientation), (false, PortraitFlipped));
    }

    fn act(s: &mut dyn Screen, t: &Theme, screen: Rect, rect: Rect) -> Action {
        let mut toast = None;
        let mut cx = EventCx {
            theme: t,
            screen,
            now: Instant::now(),
            toast: &mut toast,
            forced: &mut vec![],
            needs_redraw: &mut false,
            battery: None,
            dark: false,
        };
        s.on_gesture(Gesture::Down(rect.center()), &mut cx);
        s.on_gesture(Gesture::Tap(rect.center()), &mut cx)
    }

    #[test]
    fn developer_options_need_developer_mode_and_stop_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        store.update_settings(|s| s.developer = true).unwrap();
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1264, 1680));
        let mut s = SystemSettings::new(&t, screen, store.clone(), Waker::new(|| {}));
        s.tab = Tab::Advanced;
        draw(&mut s, &t, screen.w, screen.h);
        let entry = s.developer_entry.row_rect(0);
        let Action::Push(mut developer) = act(&mut s, &t, screen, entry) else { panic!("no Developer screen") };
        // Its switch, below the top bar: keep awake.
        let mut canvas = crate::gfx::Canvas::new(screen.w as u32, screen.h as u32);
        let (mut text, mut icons) = (crate::gfx::TextRenderer::new(), crate::gfx::IconRenderer::default());
        developer.draw(&mut DrawCx::new(&mut canvas, &mut text, &mut icons, &t, &mut vec![]));
        let x = screen.w - t.margin - t.mm(5.0);
        let y = t.top_bar + t.margin + t.mm(6.0);
        assert!(matches!(act(developer.as_mut(), &t, screen, Rect::new(x, y, 1, 1)), Action::None));
        assert!(awake::kept_awake().unwrap());
        // Leaving developer mode (five taps on the version) stops it.
        s.tab = Tab::Device;
        draw(&mut s, &t, screen.w, screen.h);
        let version = s.version;
        for _ in 0..5 {
            act(&mut s, &t, screen, version);
        }
        assert!(!store.settings().developer && !awake::kept_awake().unwrap());
        s.tab = Tab::Advanced;
        draw(&mut s, &t, screen.w, screen.h);
        // Downloads has widened into that space.
        let Action::Push(other) = act(&mut s, &t, screen, entry) else { panic!("no screen") };
        assert_eq!(other.name(), "DownloadsScreen");
    }

    #[test]
    fn automatic_wifi_switch_saves_the_mode_and_tells_the_keeper() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("data"));
        let (t, screen) = (Theme::for_dpi(300), Rect::new(0, 0, 1272, 1696));
        let mut s = SystemSettings::new(&t, screen, store.clone(), Waker::new(|| {}));
        s.tab = Tab::Device;
        draw(&mut s, &t, 1272, 1696);
        assert!(s.wifi_auto_toggle.on && store.wifi().auto());
        for on in [false, true] {
            let rect = s.wifi_auto_toggle.rect();
            tap(&mut s, &t, screen, rect);
            assert_eq!((store.settings().wifi_auto, store.wifi().auto(), s.wifi_auto_toggle.on), (on, on, on));
        }
    }
}
