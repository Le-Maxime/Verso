//! The English wording of each formatter, byte for byte, and Russian where
//! its grammar differs: plurals, dates and the decimal comma.

use super::*;
use crate::clock::LocalTime;
use crate::i18n::locale;
use crate::library::language::DETECTOR_VERSION;

fn en() -> L10n {
    L10n::english()
}

fn ru() -> L10n {
    locale("ru")
}

fn at(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> LocalDateTime {
    LocalDateTime { year, month, day, time: LocalTime { hour, minute }, second: 0 }
}

#[test]
fn says_when_relative_to_now() {
    let now = at(2026, 3, 1, 10, 0);
    let new_year = at(2026, 1, 1, 0, 1);
    for (l10n, dt, now, since_text, ago_text) in [
        (en(), at(2026, 3, 1, 9, 5), now, "today at 09:05", "today"),
        (en(), at(2026, 2, 28, 23, 59), now, "yesterday at 23:59", "yesterday"),
        (en(), at(2026, 2, 27, 8, 0), now, "on 27 Feb", "2 days ago"),
        (en(), at(2026, 2, 26, 8, 0), now, "on 26 Feb", "3 days ago"),
        (en(), at(2025, 12, 31, 8, 0), new_year, "yesterday at 08:00", "yesterday"),
        (en(), at(2026, 2, 22, 8, 0), now, "on 22 Feb", "7 days ago"),
        (en(), at(2026, 2, 21, 8, 0), now, "on 21 Feb", "21 Feb"),
        (en(), at(2025, 11, 3, 8, 0), now, "on 3 Nov 2025", "3 Nov 2025"),
        // A time ahead of the clock (it was set back) shows its date.
        (en(), at(2026, 3, 4, 8, 0), now, "on 4 Mar", "4 Mar"),
        (ru(), at(2026, 3, 1, 9, 5), now, "сегодня в 09:05", "сегодня"),
        (ru(), at(2026, 2, 26, 8, 0), now, "26 фев", "3 дня назад"),
        (ru(), at(2025, 11, 3, 8, 0), now, "3 ноя 2025", "3 ноя 2025"),
    ] {
        assert_eq!(since(dt, now, l10n), since_text, "{l10n:?} {dt:?}");
        assert_eq!(ago(dt, now, l10n), ago_text, "{l10n:?} {dt:?}");
    }
    assert_eq!(date(at(2026, 11, 23, 8, 0), en()), "23 Nov 2026");
    assert_eq!(date(at(2026, 5, 1, 8, 0), ru()), "1 мая 2026");
}

#[test]
fn counts_take_each_plural_form() {
    let authors = |n| browse_counted(Browse::Authors, n, ru());
    let days = |n| ru().count("clock-ago-days", n);
    for (n, author, day) in [
        (1, "1 автор", "1 день назад"),
        (2, "2 автора", "2 дня назад"),
        (5, "5 авторов", "5 дней назад"),
        (11, "11 авторов", "11 дней назад"),
        (21, "21 автор", "21 день назад"),
    ] {
        assert_eq!((authors(n), days(n)), (author.to_owned(), day.to_owned()), "{n}");
    }
    assert_eq!(browse_counted(Browse::Authors, 3, en()), "3 authors");
    assert_eq!(browse_counted(Browse::Series, 1, en()), "1 series");
}

#[test]
fn decimals_use_the_languages_separator() {
    for (bytes, english, russian) in
        [(6_095_497, "6.1 MB", "6,1 МБ"), (94, "0.1 MB", "0,1 МБ"), (2_400_000_000, "2.4 GB", "2,4 ГБ")]
    {
        assert_eq!((file_size(bytes, en()), file_size(bytes, ru())), (english.to_owned(), russian.to_owned()));
    }
    assert_eq!(decimal(12.345, 2, ru()), "12,35");
}

#[test]
fn update_failures_have_a_heading_and_plain_words() {
    let space = DownloadError::NotEnoughSpace { needed: 2_400_000_000, free: 0 };
    assert_eq!(download_error_title(&space, en()), "Not enough space");
    assert!(download_error_plain(&space, en()).contains("2.4 GB"), "{}", download_error_plain(&space, en()));
    let needed = 2_000_000;
    let short = DownloadError::NotEnoughSpace { needed, free: needed - 1 };
    let wifi = DownloadError::Check(CheckError::WifiOff);
    assert_eq!(download_error_title(&wifi, en()), "Wi-Fi is off");
    for (error, plain) in [
        (short, "The update needs 0.1 MB more space on the Kindle. Remove some books and try again."),
        (DownloadError::LowBattery(12), "The battery is at 12%. Charge it to 20% or plug in a charger to update."),
        (DownloadError::Network(FetchError::Timeout), "The download was interrupted. Try again to continue it."),
        (wifi, "Turn on Wi-Fi in Settings → Wi-Fi & transfer, then try again."),
    ] {
        assert_eq!(download_error_plain(&error, en()), plain);
    }
    for (reason, text) in [
        (Reason::Requested, None),
        (Reason::Signal(6), Some("It stopped on an internal error while starting.")),
        (Reason::Signal(11), Some("It crashed while starting (signal 11).")),
        (Reason::Hang, Some("It didn’t open within two minutes.")),
    ] {
        assert_eq!(rollback_reason(&reason, en()).as_deref(), text);
    }
}

#[test]
fn online_errors_name_the_service() {
    use FetchError as F;
    for (error, title) in [
        (OnlineError::WifiOff, "Wi-Fi is off"),
        (OnlineError::Connecting, "Wi-Fi is still connecting"),
        (OnlineError::NoConnection, "Couldn’t connect to Wi-Fi"),
        (OnlineError::Fetch(F::Tls("expired".into())), "Couldn’t make a secure connection"),
        (OnlineError::Fetch(F::Timeout), "Wikipedia took too long to answer"),
        (OnlineError::Fetch(F::Unreachable("dns".into())), "Couldn’t reach Wikipedia"),
        (OnlineError::Fetch(F::Status(429)), "Wikipedia is busy"),
        (OnlineError::Fetch(F::Status(503)), "Wikipedia had a problem"),
        (OnlineError::Fetch(F::TooLarge(1)), "Wikipedia had a problem"),
        (OnlineError::Unauthorized, "Wikipedia rejected the API key"),
        (OnlineError::QuotaExceeded, "Wikipedia quota exceeded"),
        (OnlineError::TextTooLong, "Too long to translate"),
    ] {
        assert_eq!(online_error_title(&error, "Wikipedia", en()), title, "{error:?}");
        assert!(!online_error_plain(&error, en()).is_empty(), "{error:?}");
    }
}

#[test]
fn book_details_show_the_detected_and_tagged_language() {
    let german = DetectedLanguage { code: "de".into(), reliable: true, version: DETECTOR_VERSION };
    let unsure = DetectedLanguage { reliable: false, ..german.clone() };
    for (tag, detected, expected) in [
        ("en", Some(&german), "German (detected; tagged English)"),
        ("", Some(&german), "German (detected)"),
        ("de-DE", Some(&german), "German"),
        ("en", Some(&unsure), "English"),
        ("x-klingon", Some(&german), "German (detected; tagged x-klingon)"),
        ("x-klingon", None, "x-klingon"),
        ("", None, "Unknown"),
    ] {
        assert_eq!(language_describe(tag, detected, en()), expected, "{tag} {detected:?}");
    }
}

#[test]
fn series_label_isolates_rtl_series() {
    let m = |series: &str, index: &str| Metadata {
        series: series.into(),
        series_index: index.into(),
        ..Default::default()
    };
    for (meta, expected) in [
        (m("Mistborn", "3"), Some("Mistborn · Book 3")),
        (m("الثلاثية", ""), Some("الثلاثية")),
        (m("الثلاثية", "1"), Some("\u{2068}الثلاثية\u{2069} · Book 1")),
        (m("", "1"), None),
    ] {
        assert_eq!(series_label(&meta, en()).as_deref(), expected);
    }
}

#[test]
fn every_page_bar_item_has_its_own_name() {
    let labels: std::collections::HashSet<_> = BarItem::ALL.iter().map(|&i| bar_item_label(i, en())).collect();
    assert_eq!(labels.len(), BarItem::ALL.len());
}
