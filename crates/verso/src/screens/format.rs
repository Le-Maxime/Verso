//! View-layer formatting of domain types into localized strings.
//!
//! Domain crates and modules (`clock`, `library`, `page_layout`, `store`,
//! `update`, `dictionary`) stay language-neutral; screens call these helpers
//! with their current [`L10n`].

use std::borrow::Cow;

use fluent_bundle::FluentValue;
use verso_update::Error as ReleaseError;
use verso_update::check::{ModuleRefusal, Refusal};

use crate::annotations::{Color, Style};
use crate::clock::LocalDateTime;
use crate::dictionary::downloads::InstallError;
use crate::dictionary::languages::normalize_language;
use crate::i18n::L10n;
use crate::library::Metadata;
use crate::library::groups::{Browse, Group, ReadingStatus};
use crate::library::language::DetectedLanguage;
use crate::library::sort::Sort;
use crate::net::FetchError;
use crate::page_layout::BarItem;
use crate::store::AutoRotate;
use crate::sync::SyncError;
use crate::update::download::{DownloadError, MIN_BATTERY};
use crate::update::{CheckError, Status};

const SHORT_MONTH_KEYS: [&str; 12] = [
    "month-short-1",
    "month-short-2",
    "month-short-3",
    "month-short-4",
    "month-short-5",
    "month-short-6",
    "month-short-7",
    "month-short-8",
    "month-short-9",
    "month-short-10",
    "month-short-11",
    "month-short-12",
];

const LONG_MONTH_KEYS: [&str; 12] = [
    "month-long-1",
    "month-long-2",
    "month-long-3",
    "month-long-4",
    "month-long-5",
    "month-long-6",
    "month-long-7",
    "month-long-8",
    "month-long-9",
    "month-long-10",
    "month-long-11",
    "month-long-12",
];

/// Browse view label (`Folders`, `All books`, `Authors`, ...).
pub fn browse_label(browse: Browse, l10n: L10n) -> Cow<'static, str> {
    let key = match browse {
        Browse::Folders => "browse-folders",
        Browse::Books => "browse-all-books",
        Browse::Authors => "browse-authors",
        Browse::Series => "browse-series",
        Browse::Genres => "browse-genres",
        Browse::Status => "browse-status",
    };
    l10n.t(key)
}

/// Counted label for a browse view (`3 authors`, `1 series`, ...).
pub fn browse_counted(browse: Browse, count: usize, l10n: L10n) -> String {
    let key = match browse {
        Browse::Folders => "browse-count-folders",
        Browse::Books => "browse-count-books",
        Browse::Authors => "browse-count-authors",
        Browse::Series => "browse-count-series",
        Browse::Genres => "browse-count-genres",
        Browse::Status => "browse-count-groups",
    };
    l10n.count(key, count)
}

/// Reading status category name.
pub fn reading_status_name(status: ReadingStatus, l10n: L10n) -> Cow<'static, str> {
    let key = match status {
        ReadingStatus::Reading => "status-reading",
        ReadingStatus::Unread => "status-unread",
        ReadingStatus::Finished => "status-finished",
        ReadingStatus::DidNotFinish => "status-did-not-finish",
    };
    l10n.t(key)
}

/// Localized display name of a library group (status buckets and unknown author).
pub fn group_display_name<'a>(browse: Browse, group: &'a Group, l10n: L10n) -> Cow<'a, str> {
    if browse == Browse::Status {
        let status = match group.key.as_str() {
            "reading" => Some(ReadingStatus::Reading),
            "unread" => Some(ReadingStatus::Unread),
            "finished" => Some(ReadingStatus::Finished),
            "did-not-finish" => Some(ReadingStatus::DidNotFinish),
            _ => None,
        };
        if let Some(status) = status {
            return reading_status_name(status, l10n);
        }
    }
    if browse == Browse::Authors && group.key.is_empty() {
        return l10n.t("library-unknown-author");
    }
    Cow::Borrowed(&group.name)
}

/// Sort menu label.
pub fn sort_label(sort: Sort, l10n: L10n) -> Cow<'static, str> {
    let key = match sort {
        Sort::Title => "sort-title",
        Sort::Author => "sort-author",
        Sort::Series => "sort-series",
        Sort::RecentlyRead => "sort-recently-read",
        Sort::RecentlyAdded => "sort-recently-added",
    };
    l10n.t(key)
}

/// Page bar item name in Settings.
pub fn bar_item_label(item: BarItem, l10n: L10n) -> Cow<'static, str> {
    let key = match item {
        BarItem::ChapterTitle => "bar-item-chapter-title",
        BarItem::ChapterPagesLeft => "bar-item-chapter-pages-left",
        BarItem::BookTitle => "bar-item-book-title",
        BarItem::Author => "bar-item-author",
        BarItem::PagesLeft => "bar-item-pages-left",
        BarItem::PageInChapter => "bar-item-page-in-chapter",
        BarItem::TimeLeftChapter => "bar-item-time-left-chapter",
        BarItem::Percent => "bar-item-percent",
        BarItem::PageTotal => "bar-item-page-total",
        BarItem::BookPage => "bar-item-book-page",
        BarItem::TimeLeftBook => "bar-item-time-left-book",
        BarItem::Clock24 => "bar-item-clock-24",
        BarItem::Clock12 => "bar-item-clock-12",
        BarItem::Battery => "bar-item-battery",
    };
    l10n.t(key)
}

/// Annotation style label.
pub fn style_name(style: Style, l10n: L10n) -> Cow<'static, str> {
    let key = match style {
        Style::Highlight => "annotation-style-highlight",
        Style::Underline => "annotation-style-underline",
        Style::Strikethrough => "annotation-style-strikethrough",
    };
    l10n.t(key)
}

/// Annotation highlight colour label.
pub fn color_name(color: Color, l10n: L10n) -> Cow<'static, str> {
    let key = match color {
        Color::Yellow => "color-yellow",
        Color::Orange => "color-orange",
        Color::Blue => "color-blue",
        Color::Pink => "color-pink",
        Color::Green => "color-green",
    };
    l10n.t(key)
}

/// Auto-rotate option label.
pub fn auto_rotate_label(rotate: AutoRotate, l10n: L10n) -> Cow<'static, str> {
    let key = match rotate {
        AutoRotate::Off => "auto-rotate-off",
        AutoRotate::Portrait => "auto-rotate-portrait",
        AutoRotate::Landscape => "auto-rotate-landscape",
        AutoRotate::All => "auto-rotate-all",
    };
    l10n.t(key)
}

/// Compact reading duration (`< 1 min`, `12 min`, `1 h`, `1 h 5 min`).
pub fn duration(seconds: f32, l10n: L10n) -> String {
    let minutes = (seconds / 60.0).round() as u64;
    match (minutes / 60, minutes % 60) {
        (0, 0) => l10n.t("duration-under-min").into_owned(),
        (0, m) => l10n.fmt("duration-min", &[("minutes", FluentValue::from(m))]),
        (h, 0) => l10n.fmt("duration-hours", &[("hours", FluentValue::from(h))]),
        (h, m) => l10n.fmt("duration-hours-min", &[("hours", FluentValue::from(h)), ("minutes", FluentValue::from(m))]),
    }
}

/// `6.1 MB`, never `0.0 MB`; `2.4 GB` from a gigabyte.
pub fn file_size(bytes: u64, l10n: L10n) -> String {
    if bytes >= 1_000_000_000 {
        let value = format!("{:.1}", bytes as f64 / 1e9);
        return l10n.fmt("size-gb", &[("value", value.into())]);
    }
    let value = format!("{:.1}", (bytes as f64 / 1e6).max(0.1));
    l10n.fmt("size-mb", &[("value", value.into())])
}

/// Abbreviated month name (`month` is 1..=12).
pub fn short_month(month: u8, l10n: L10n) -> Cow<'static, str> {
    let index = usize::from(month.clamp(1, 12) - 1);
    l10n.t(SHORT_MONTH_KEYS[index])
}

/// Full month name (`month` is 1..=12).
pub fn long_month(month: u8, l10n: L10n) -> Cow<'static, str> {
    let index = usize::from(month.clamp(1, 12) - 1);
    l10n.t(LONG_MONTH_KEYS[index])
}

/// First uppercase character of the month's short name (UTF-8 safe).
pub fn month_initial(month: u8, l10n: L10n) -> String {
    short_month(month, l10n).chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()
}

/// Calendar date (`23 Nov 2026`).
pub fn date_ymd(year: i32, month: u8, day: u8, l10n: L10n) -> String {
    l10n.fmt("clock-date", &[("day", day.into()), ("month", short_month(month, l10n).into()), ("year", year.into())])
}

/// Calendar date (`23 Nov 2026`, or `23 Nov` when in `today_year`).
pub fn date_short_or_year(year: i32, month: u8, day: u8, today_year: i32, l10n: L10n) -> String {
    if year == today_year {
        l10n.fmt("clock-date-short", &[("day", day.into()), ("month", short_month(month, l10n).into())])
    } else {
        date_ymd(year, month, day, l10n)
    }
}

/// Calendar date of a [`LocalDateTime`].
pub fn date(dt: LocalDateTime, l10n: L10n) -> String {
    date_ymd(dt.year, dt.month, dt.day, l10n)
}

/// Relative timestamp (`today at 14:02`, `yesterday at 23:59`, `on 27 Feb`, `on 3 Nov 2025`).
pub fn since(dt: LocalDateTime, now: LocalDateTime, l10n: L10n) -> String {
    let time = dt.time.h24();
    match now.days() - dt.days() {
        0 => l10n.fmt("clock-since-today", &[("time", time.into())]),
        1 => l10n.fmt("clock-since-yesterday", &[("time", time.into())]),
        _ if dt.year == now.year => {
            l10n.fmt("clock-since-month-day", &[("day", dt.day.into()), ("month", short_month(dt.month, l10n).into())])
        }
        _ => l10n.fmt(
            "clock-since-date",
            &[("day", dt.day.into()), ("month", short_month(dt.month, l10n).into()), ("year", dt.year.into())],
        ),
    }
}

/// Short relative day label (`today`, `yesterday`, `3 days ago`, `21 Feb`, `3 Nov 2025`).
pub fn ago(dt: LocalDateTime, now: LocalDateTime, l10n: L10n) -> String {
    match now.days() - dt.days() {
        0 => l10n.t("clock-ago-today").into_owned(),
        1 => l10n.t("clock-ago-yesterday").into_owned(),
        days @ 2..=7 => l10n.count("clock-ago-days", days as usize),
        _ => date_short_or_year(dt.year, dt.month, dt.day, now.year, l10n),
    }
}

/// Localized [`since`] from a Unix timestamp when positive and convertible.
pub fn since_unix(timestamp: u64, now: Option<LocalDateTime>, l10n: L10n) -> Option<String> {
    if timestamp == 0 {
        return None;
    }
    let dt = LocalDateTime::at(timestamp)?;
    Some(match now {
        Some(now) => since(dt, now, l10n),
        None => date(dt, l10n),
    })
}

/// Human-readable description of a book's language and detected fallback.
pub fn language_describe(tag: &str, detected: Option<&DetectedLanguage>, l10n: L10n) -> String {
    let tag = tag.trim();
    let tagged = normalize_language(tag);
    let tag_name = if crate::dictionary::languages::language_name(&tagged) == tagged {
        tag.to_owned()
    } else {
        crate::dictionary::languages::language_name(&tagged).to_owned()
    };
    match detected.and_then(DetectedLanguage::trusted) {
        Some(code) if code == tagged => tag_name,
        Some(code) => {
            let name = crate::dictionary::languages::language_name(code);
            if tag.is_empty() {
                l10n.fmt("library-language-detected", &[("language", name.into())])
            } else {
                l10n.fmt("library-language-detected-tagged", &[("language", name.into()), ("tagged", tag_name.into())])
            }
        }
        None if tag.is_empty() => l10n.t("library-language-unknown").into_owned(),
        None => tag_name,
    }
}

/// Book series label (`Mistborn · Book 1` or just `Mistborn`).
pub fn series_label(meta: &Metadata, l10n: L10n) -> Option<String> {
    if meta.series.is_empty() {
        return None;
    }
    let number = crate::library::series_number(&meta.series_index);
    Some(if number.is_empty() {
        meta.series.clone()
    } else {
        let series = crate::gfx::isolate_bidi(&meta.series);
        l10n.fmt("book-series-number", &[("series", series.into()), ("number", number.into())])
    })
}

/// Settings update-check error explanation.
pub fn check_error_plain(error: &CheckError, l10n: L10n) -> String {
    match error {
        CheckError::WifiOff => l10n.t("update-err-wifi-off").into_owned(),
        CheckError::NotConnected => l10n.t("update-err-not-connected").into_owned(),
        CheckError::NoConnection => l10n.t("update-err-no-connection").into_owned(),
        CheckError::Fetch(FetchError::Timeout) => l10n.t("update-err-timeout").into_owned(),
        CheckError::Fetch(FetchError::Unreachable(_)) => l10n.t("update-err-unreachable").into_owned(),
        CheckError::Fetch(FetchError::Tls(_)) => {
            l10n.fmt("update-err-tls", &[("device", crate::platform::device_name().into())])
        }
        CheckError::Fetch(FetchError::Status(404)) => l10n.t("update-err-not-found").into_owned(),
        CheckError::Fetch(FetchError::Status(code)) => l10n.fmt("update-err-http-status", &[("code", (*code).into())]),
        CheckError::Fetch(FetchError::TooLarge(_)) => l10n.t("update-err-too-large").into_owned(),
        CheckError::Fetch(FetchError::Insecure(_)) => l10n.t("update-err-insecure").into_owned(),
        CheckError::Fetch(FetchError::Other(_)) => l10n.t("update-err-fetch-other").into_owned(),
        CheckError::Release(ReleaseError::NoKeys) => l10n.t("update-err-no-keys").into_owned(),
        CheckError::Release(ReleaseError::UnsupportedFormat(_))
        | CheckError::Refused(Refusal::NeedsNewerApp { .. }) => l10n.t("update-err-needs-newer").into_owned(),
        CheckError::Release(ReleaseError::Manifest(_)) => l10n.t("update-err-manifest").into_owned(),
        CheckError::Release(_) => l10n.t("update-err-unsigned").into_owned(),
        CheckError::Refused(Refusal::Stale { .. }) => l10n.t("update-err-stale").into_owned(),
        CheckError::Unread => l10n.t("update-err-unread").into_owned(),
    }
}

/// Summary line shown under the version in Updates settings.
pub fn update_status_note(status: &Status, now: Option<LocalDateTime>, l10n: L10n) -> String {
    if status.checking {
        return l10n.t("update-status-checking").into_owned();
    }
    if let Some(problem) = &status.problem {
        return check_error_plain(problem, l10n);
    }
    let when = |at: u64| since_unix(at, now, l10n).unwrap_or_default();
    let s = &status.state;
    if let Some(error) = &s.error {
        let tried = s
            .attempted
            .map(|at| l10n.fmt("update-status-tried-prefix", &[("when", when(at).into())]))
            .unwrap_or_default();
        let checked = s
            .checked
            .map(|at| l10n.fmt("update-status-last-checked-suffix", &[("when", when(at).into())]))
            .unwrap_or_default();
        return l10n.fmt(
            "update-status-error",
            &[("tried", tried.into()), ("error", error.as_str().into()), ("checked", checked.into())],
        );
    }
    let checked =
        s.checked.map(|at| l10n.fmt("update-status-checked-suffix", &[("when", when(at).into())])).unwrap_or_default();
    if let Some(offer) = s.available.as_ref().filter(|o| o.version > status.current) {
        let skipped = if s.is_skipped(&offer.version) {
            l10n.t("update-status-skipped-suffix").into_owned()
        } else {
            String::new()
        };
        let version = offer.version.to_string();
        let size = file_size(offer.download, l10n);
        return l10n.fmt(
            "update-status-available",
            &[
                ("version", version.into()),
                ("size", size.into()),
                ("skipped", skipped.into()),
                ("checked", checked.into()),
            ],
        );
    }
    if s.checked.is_some() {
        l10n.fmt("update-status-up-to-date", &[("checked", checked.into())])
    } else {
        l10n.t("update-status-never-checked").into_owned()
    }
}

/// Update screen heading for a download error.
pub fn download_error_title(error: &DownloadError, l10n: L10n) -> Cow<'static, str> {
    use FetchError as F;
    let key = match error {
        DownloadError::Check(CheckError::WifiOff) => "update-dl-title-wifi-off",
        DownloadError::Check(CheckError::NotConnected) => "update-dl-title-not-connected",
        DownloadError::Check(CheckError::NoConnection) => "update-dl-title-no-connection",
        DownloadError::Check(CheckError::Fetch(F::Tls(_))) => "update-dl-title-tls",
        DownloadError::Check(CheckError::Fetch(_)) => "update-dl-title-server",
        DownloadError::Check(CheckError::Release(_)) | DownloadError::Damaged(_) => "update-dl-title-verification",
        DownloadError::Check(CheckError::Refused(_)) => "update-dl-title-refused",
        DownloadError::Check(CheckError::Unread) => "update-dl-title-unread",
        DownloadError::LowBattery(_) => "update-dl-title-low-battery",
        DownloadError::NotEnoughSpace { .. } | DownloadError::DiskFull => "update-dl-title-no-space",
        DownloadError::UpToDate => "update-dl-title-up-to-date",
        DownloadError::ReleaseChanged(_) => "update-dl-title-newer",
        DownloadError::Module(ModuleRefusal::UpdateFirst) => "update-dl-title-update-first",
        DownloadError::Module(ModuleRefusal::Installed) => "update-dl-title-already-installed",
        DownloadError::Module(ModuleRefusal::Unknown) => "update-dl-title-unavailable",
        DownloadError::NotInstalled => "update-dl-title-already-removed",
        DownloadError::Network(_) => "update-dl-title-stopped",
        DownloadError::Storage(_) => "update-dl-title-save",
        DownloadError::Cancelled => "update-dl-title-cancelled",
    };
    l10n.t(key)
}

/// Update screen explanation for a download error.
pub fn download_error_plain(error: &DownloadError, l10n: L10n) -> String {
    let device = crate::platform::device_name();
    match error {
        DownloadError::Check(CheckError::WifiOff) => l10n.t("update-dl-err-wifi-off").into_owned(),
        DownloadError::Check(CheckError::NotConnected) => l10n.t("update-dl-err-not-connected").into_owned(),
        DownloadError::Check(CheckError::Release(ReleaseError::Manifest(_))) => {
            l10n.t("update-dl-err-manifest").into_owned()
        }
        DownloadError::Check(CheckError::Release(_)) => l10n.t("update-dl-err-unsigned").into_owned(),
        DownloadError::Check(e) => check_error_plain(e, l10n),
        DownloadError::LowBattery(percent) => {
            l10n.fmt("update-dl-err-low-battery", &[("percent", (*percent).into()), ("min", MIN_BATTERY.into())])
        }
        DownloadError::NotEnoughSpace { needed, free } => l10n.fmt(
            "update-dl-err-no-space",
            &[("size", file_size(needed.saturating_sub(*free), l10n).into()), ("device", device.into())],
        ),
        DownloadError::DiskFull => l10n.fmt("update-dl-err-disk-full", &[("device", device.into())]),
        DownloadError::UpToDate => l10n.t("update-dl-err-up-to-date").into_owned(),
        DownloadError::ReleaseChanged(v) => {
            l10n.fmt("update-dl-err-release-changed", &[("version", v.to_string().into())])
        }
        DownloadError::Module(ModuleRefusal::UpdateFirst) => l10n.t("update-dl-err-module-update-first").into_owned(),
        DownloadError::Module(ModuleRefusal::Installed) => l10n.t("update-dl-err-module-installed").into_owned(),
        DownloadError::Module(ModuleRefusal::Unknown) => l10n.t("update-dl-err-module-unknown").into_owned(),
        DownloadError::NotInstalled => l10n.t("update-dl-err-not-installed").into_owned(),
        DownloadError::Network(_) => l10n.t("update-dl-err-network").into_owned(),
        DownloadError::Damaged(_) => l10n.t("update-dl-err-damaged").into_owned(),
        DownloadError::Storage(_) => l10n.fmt("update-dl-err-storage", &[("device", device.into())]),
        DownloadError::Cancelled => l10n.t("update-dl-err-cancelled").into_owned(),
    }
}

/// Explanation for a dictionary pack download/install error.
pub fn install_error_plain(error: &InstallError, l10n: L10n) -> String {
    match error {
        InstallError::Network(CheckError::Fetch(FetchError::Status(404))) => {
            l10n.t("dict-dl-err-not-found").into_owned()
        }
        InstallError::Network(CheckError::Fetch(FetchError::Status(code))) => {
            l10n.fmt("dict-dl-err-http-status", &[("code", (*code).into())])
        }
        InstallError::Network(CheckError::Fetch(FetchError::Timeout | FetchError::Unreachable(_))) => {
            l10n.t("dict-dl-err-unreachable").into_owned()
        }
        InstallError::Network(e) => check_error_plain(e, l10n),
        InstallError::Catalog(ReleaseError::UnsupportedFormat(_)) => l10n.t("dict-dl-err-catalog-newer").into_owned(),
        InstallError::Catalog(ReleaseError::Catalog(_)) => l10n.t("dict-dl-err-catalog-damaged").into_owned(),
        InstallError::Catalog(_) => l10n.t("dict-dl-err-catalog-unsigned").into_owned(),
        InstallError::Stale(..) => l10n.t("dict-dl-err-stale").into_owned(),
        InstallError::NotOffered => l10n.t("dict-dl-err-not-offered").into_owned(),
        InstallError::UpdateVerso(version) => {
            l10n.fmt("dict-dl-err-update-verso", &[("version", version.to_string().into())])
        }
        InstallError::LowBattery(percent) => {
            l10n.fmt("dict-dl-err-low-battery", &[("percent", (*percent).into()), ("min", MIN_BATTERY.into())])
        }
        InstallError::NotEnoughSpace { needed, free } => l10n.fmt(
            "dict-dl-err-no-space",
            &[("needed", file_size(*needed, l10n).into()), ("free", file_size(*free, l10n).into())],
        ),
        InstallError::DiskFull => l10n.t("dict-dl-err-disk-full").into_owned(),
        InstallError::Download(_) => l10n.t("dict-dl-err-download").into_owned(),
        InstallError::Damaged(_) => l10n.t("dict-dl-err-damaged").into_owned(),
        InstallError::Storage(e) => l10n.fmt("dict-dl-err-storage", &[("error", e.as_str().into())]),
        InstallError::NotInstalled => l10n.t("dict-dl-err-not-installed").into_owned(),
        InstallError::Cancelled => l10n.t("dict-dl-err-cancelled").into_owned(),
    }
}

/// Progress sync error explanation.
pub fn sync_error(error: &SyncError, l10n: L10n) -> String {
    match error {
        SyncError::Unauthorized => l10n.t("sync-err-unauthorized").into_owned(),
        SyncError::Forbidden => l10n.t("sync-err-forbidden").into_owned(),
        SyncError::TooManyRequests { .. } => l10n.t("sync-err-too-many-requests").into_owned(),
        SyncError::Status(code) => l10n.fmt("sync-err-status", &[("code", (*code).into())]),
        SyncError::Network(e) => l10n.fmt("sync-err-network", &[("error", e.as_str().into())]),
        SyncError::Unreadable => l10n.t("sync-err-unreadable").into_owned(),
        SyncError::Off => l10n.t("sync-err-off").into_owned(),
        SyncError::NoLogin => l10n.t("sync-err-no-login").into_owned(),
        SyncError::Storage => l10n.t("sync-err-storage").into_owned(),
    }
}

/// Localized sync server address validation error.
pub fn sync_address_error(raw: &'static str, l10n: L10n) -> Cow<'static, str> {
    match raw {
        "An address can’t contain spaces" => l10n.t("sync-addr-spaces"),
        "Start the address with https:// or http://" => l10n.t("sync-addr-scheme"),
        _ => Cow::Borrowed(raw),
    }
}

/// Localized DeepL API key validation error.
pub fn deepl_key_error(raw: &'static str, l10n: L10n) -> Cow<'static, str> {
    match raw {
        "API key is too long." => l10n.t("translate-key-too-long"),
        "That doesn’t look like a DeepL API key." => l10n.t("translate-key-invalid"),
        _ => Cow::Borrowed(raw),
    }
}

/// Localized drawer / Wi-Fi / SSH background worker toast error.
pub fn net_error(raw: &'static str, l10n: L10n) -> Cow<'static, str> {
    match raw {
        "Couldn't turn Wi-Fi off" => l10n.t("net-err-wifi-off"),
        "Couldn't turn Wi-Fi on" => l10n.t("net-err-wifi-on"),
        "Couldn't switch Bluetooth" => l10n.t("net-err-bluetooth-switch"),
        "Couldn't turn Bluetooth on" => l10n.t("net-err-bluetooth-on"),
        "Couldn't turn Bluetooth off" => l10n.t("net-err-bluetooth-off"),
        "Couldn't switch Wi-Fi or SSH" => l10n.t("net-err-wifi-ssh"),
        "Couldn't stop SSH. Wi-Fi left on." => l10n.t("net-err-ssh-stop-wifi-on"),
        "Couldn't start SSH" => l10n.t("net-err-ssh-start"),
        "Couldn't stop SSH" => l10n.t("net-err-ssh-stop"),
        _ => Cow::Borrowed(raw),
    }
}

/// Localized SSH unavailability reason.
pub fn ssh_unavailable(raw: &'static str, l10n: L10n) -> Cow<'static, str> {
    if raw.contains("dropbear") {
        let path = if raw.contains(".adds") { ".adds/verso/bin/dropbear" } else { "verso/bin/dropbear" };
        Cow::Owned(l10n.fmt("ssh-not-installed", &[("path", path.into())]))
    } else if raw.contains("authorized_keys") {
        let path = if raw.contains(".adds") { ".adds/verso/ssh/authorized_keys" } else { "verso/ssh/authorized_keys" };
        Cow::Owned(l10n.fmt("ssh-no-keys", &[("path", path.into())]))
    } else {
        Cow::Borrowed(raw)
    }
}
