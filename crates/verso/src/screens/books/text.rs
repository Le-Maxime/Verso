//! Text for the Books screens: `status` and `reading_stats` for a book,
//! `smart_counts` and `counted`, `folder_subtitle` and
//! `folder_delete_message`, `path_tail` for shortened paths, and
//! `missing_message` for missing library folders.
use super::*;

/// What Library says in place of books when library folders are missing.
pub(super) fn missing_message(missing: &[PathBuf]) -> String {
    let paths = missing.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" • ");
    if crate::i18n::is_ru() {
        let folder =
            if missing.len() == 1 { "папку библиотеки" } else { "папки библиотеки" };
        let it = if missing.len() == 1 {
            "Она могла быть переименована, перемещена или удалена"
        } else {
            "Они могли быть переименованы, перемещены или удалены"
        };
        let back = if missing.len() == 1 { "она вернётся" } else { "они вернутся" };
        return format!(
            "Verso не может найти {folder} {paths}. {it}.\nВыберите папки заново или нажмите «Обновить», если {back}."
        );
    }
    let (folder, it, back) = if missing.len() == 1 { ("folder", "It", "it's") } else { ("folders", "They", "they're") };
    format!(
        "Verso can't find the library {folder} {paths}. {it} may have been renamed, moved or deleted.\nChoose your folders again, or tap Refresh if {back} back."
    )
}

/// Smart folder/book count omitting zero parts:
/// `"23 folders · 7 books"`, `"14 books"`, `"5 folders"`, or `"Empty"`.
pub(super) fn smart_counts(folders: usize, books: usize) -> String {
    match (folders, books) {
        (0, 0) => crate::i18n::tr("Empty").into(),
        (f, 0) => counted(f, "folder"),
        (0, b) => counted(b, "book"),
        (f, b) => format!("{} · {}", counted(f, "folder"), counted(b, "book")),
    }
}
/// The status text for Details: `New`, `34%`, `Finished · 23 Nov 2026`,
/// `Finished · 23 Nov 2026 · re-reading 34%`, `Did not finish · 23 Nov 2026 · 34%`
/// (no date for books marked before dates were kept).
pub(super) fn status(state: &BookState) -> String {
    let percent = state.progress.min(10000) / 100;
    if state.did_not_finish {
        let mut text = String::from(crate::i18n::tr("Did not finish"));
        if let Some(at) = crate::clock::LocalDateTime::at(state.status_at).filter(|_| state.status_at > 0) {
            text += &format!(" · {}", at.date());
        }
        if !state.position.0.is_empty() {
            text += &format!(" · {percent}%");
        }
        return text;
    }
    if !state.finished {
        return if state.position.0.is_empty() { crate::i18n::tr("New").into() } else { format!("{percent}%") };
    }
    let mut text = String::from(crate::i18n::tr("Finished"));
    if let Some(at) = crate::clock::LocalDateTime::at(state.status_at).filter(|_| state.status_at > 0) {
        text += &format!(" · {}", at.date());
    }
    if state.rereading {
        let lbl = crate::i18n::tr("re-reading");
        text += &format!(" · {lbl} {percent}%");
    }
    text
}
/// The Reading stats block of Book details, from the totals cached in the
/// book's state; None until the book has recorded time or a pace. Pace
/// falls back to the time-left estimate's speed before any timed turn.
pub(super) fn reading_stats(state: &BookState) -> Option<String> {
    let stats = state.stats.clone().unwrap_or_default();
    let pace = stats.totals().words_per_min().or_else(|| {
        let chars_per_sec = state.reading_speed.as_ref()?.value()?;
        Some((chars_per_sec * 12.0).round() as u32)
    });
    if stats.read_secs == 0 && pace.is_none() {
        return None;
    }
    let ru = crate::i18n::is_ru();
    let mut lines = vec![crate::i18n::tr("Reading stats").to_owned()];
    if stats.read_secs > 0 {
        let dur = crate::reader::speed::format_duration(stats.read_secs as f32);
        lines.push(if ru { format!("Время чтения: {dur}") } else { format!("Time read: {dur}") });
    }
    if let Some(pace) = pace {
        lines.push(if ru {
            format!("Скорость чтения: {pace} слов/мин")
        } else {
            format!("Reading pace: {pace} words/min")
        });
    }
    if stats.read_pages > 0 {
        lines.push(if ru {
            format!("Прочитано страниц: {}", stats.read_pages)
        } else {
            format!("Pages read: {}", stats.read_pages)
        });
    }
    if stats.days_read > 0 {
        lines.push(if ru {
            format!("Дней чтения: {}", stats.days_read)
        } else {
            format!("Days read: {}", stats.days_read)
        });
    }
    // The day it was read on; files from before that was kept have only
    // the time, shown in the zone the Kindle is in now.
    let first = crate::stats::Day::parse(&stats.first_read_day).map(crate::screens::stats::long_date).or_else(|| {
        crate::clock::LocalDateTime::at(stats.first_read).filter(|_| stats.first_read > 0).map(|t| t.date())
    });
    if let Some(first) = first {
        lines.push(if ru { format!("Начато: {first}") } else { format!("First read: {first}") });
    }
    Some(lines.join("\n"))
}
/// A folder holding only empty folders is not itself "Empty". A library
/// folder (no parent) with nothing listed may still hold other files, so it
/// says "No books".
pub(super) fn folder_subtitle(folder: &collections::Folder) -> String {
    match (folder.count, folder.children.len()) {
        (0, 0) if folder.parent.is_none() => crate::i18n::tr("No books").into(),
        (0, 0) => crate::i18n::tr("Empty").into(),
        (0, children) => counted(children, "folder"),
        (count, _) => counted(count, "book"),
    }
}
/// Names what a folder delete would lose: books with their progress, and other
/// files such as PDFs and Kindle books. An empty tree says so instead of "0 books".
pub(super) fn folder_delete_message(name: &str, contents: &files::Contents) -> String {
    if crate::i18n::is_ru() {
        if contents.books == 0 && contents.other_files == 0 {
            return match contents.folders {
                0 => format!("Пустая папка «{name}» будет удалена с этого устройства."),
                1 => format!("«{name}» и пустая папка внутри будут удалены с этого устройства."),
                n => format!(
                    "«{name}» и {n} {} внутри будут удалены с этого устройства.",
                    crate::i18n::ru_plural(n, "пустая папка", "пустые папки", "пустых папок")
                ),
            };
        }
        let mut parts = Vec::new();
        if contents.books > 0 {
            parts.push(format!("{} и прогресс чтения", counted(contents.books, "book")));
        }
        if contents.other_files > 0 {
            parts.push(counted(contents.other_files, "other file"));
        }
        return format!("«{name}» и всё содержимое будут удалены с этого устройства: {}.", parts.join(", "));
    }
    if contents.books == 0 && contents.other_files == 0 {
        return match contents.folders {
            0 => format!("The empty folder “{name}” will be removed from this device."),
            1 => format!("“{name}” and the empty folder in it will be removed from this device."),
            n => format!("“{name}” and the {n} empty folders in it will be removed from this device."),
        };
    }
    let mut parts = Vec::new();
    if contents.books > 0 {
        let progress = if contents.books == 1 { "its" } else { "their" };
        parts.push(format!("{} and {progress} reading progress", counted(contents.books, "book")));
    }
    if contents.other_files > 0 {
        parts.push(counted(contents.other_files, "other file"));
    }
    format!("“{name}” and everything in it will be removed from this device: {}.", parts.join(", "))
}
pub(super) fn counted(count: usize, noun: &str) -> String {
    if crate::i18n::is_ru() {
        let form = match noun {
            "folder" => crate::i18n::ru_plural(count, "папка", "папки", "папок"),
            "book" => crate::i18n::ru_plural(count, "книга", "книги", "книг"),
            "other file" => crate::i18n::ru_plural(count, "другой файл", "других файла", "других файлов"),
            "item" => crate::i18n::ru_plural(count, "элемент", "элемента", "элементов"),
            "result" => crate::i18n::ru_plural(count, "результат", "результата", "результатов"),
            _ => noun,
        };
        return format!("{count} {form}");
    }
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}
/// Keep the nearest parents visible; tapping a path shows its complete value.
pub(super) fn path_tail(
    text: &mut crate::gfx::TextRenderer,
    path: &str,
    style: crate::gfx::TextStyle,
    width: i32,
) -> String {
    if text.width(path, style) <= width as f32 {
        return path.into();
    }
    let chars: Vec<_> = path.char_indices().map(|(i, _)| i).chain(std::iter::once(path.len())).collect();
    let mut low = 0;
    let mut high = chars.len() - 1;
    while low < high {
        let mid = (low + high) / 2;
        if text.width(&format!("…{}", &path[chars[mid]..]), style) <= width as f32 {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    format!("…{}", &path[chars[low]..])
}
