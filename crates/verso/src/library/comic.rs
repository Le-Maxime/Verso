//! Comic metadata for the library: `ComicInfo.xml` at the archive root (read
//! through MuPDF's archive API, so ZIP and TAR work alike) and the file name
//! when it is missing. The cover is page 1, drawn by `covers` as for a PDF.
//! Comics have no text, so their language is the file's `LanguageISO` or
//! nothing.

use super::{Metadata, pdf::COVER, series_number};
use crate::document::pdf;
use anyhow::{Result, ensure};
use quick_xml::{Reader, events::Event};
use std::collections::HashMap;
use std::path::Path;

/// The most of `ComicInfo.xml` read; real ones are a few KB.
const INFO_LIMIT: usize = 1 << 20;

/// The comic's metadata as written in its `ComicInfo.xml`; the title may be
/// empty. Fails for archives that don't open as comics.
pub fn read_metadata(path: &Path) -> Result<Metadata> {
    pdf::info(path, "comic")?;
    let mut meta = Metadata { synopsis: Some(false), version: Metadata::VERSION, ..Metadata::default() };
    meta.cover = Some(COVER.into());
    // A missing or broken ComicInfo.xml leaves the comic with its file name.
    if let Ok(Some(xml)) = pdf::archive_entry(path, "ComicInfo.xml", INFO_LIMIT)
        && let Ok(fields) = comic_info(&xml)
    {
        apply(&mut meta, &fields);
    }
    Ok(meta)
}

/// [`read_metadata`], with the file name as the title when it has none.
pub fn read(path: &Path) -> Result<Metadata> {
    let mut meta = read_metadata(path)?;
    if meta.title.is_empty() {
        meta.title = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    }
    Ok(meta)
}

/// The title (else the series with its number: `Saga 12`), writers as authors
/// (comma-separated, as EPUB's), series and language.
fn apply(meta: &mut Metadata, fields: &HashMap<String, String>) {
    let field = |name: &str| fields.get(name).map_or("", String::as_str);
    let (series, number) = (field("Series"), series_number(field("Number")));
    meta.title = match field("Title") {
        "" if !series.is_empty() && !number.is_empty() => format!("{series} {number}"),
        "" => series.to_owned(),
        title => title.to_owned(),
    };
    meta.authors = field("Writer").split(',').map(str::trim).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(", ");
    meta.language = field("LanguageISO").to_owned();
    if !series.is_empty() {
        meta.series = series.to_owned();
        meta.series_index = number;
    }
}

/// The text of the elements directly inside the root, trimmed, by name.
fn comic_info(xml: &[u8]) -> Result<HashMap<String, String>> {
    let xml = xml.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(xml);
    let mut reader = Reader::from_reader(xml);
    let (mut fields, mut depth, mut name) = (HashMap::new(), 0usize, String::new());
    let mut text = String::new();
    let mut events = 0;
    loop {
        events += 1;
        ensure!(events <= 20_000, "ComicInfo.xml is too complex");
        match reader.read_event()? {
            Event::Start(e) => {
                depth += 1;
                if depth == 2 {
                    name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                    text.clear();
                }
            }
            Event::End(_) => {
                if depth == 2 && !name.is_empty() {
                    fields.insert(std::mem::take(&mut name), text.trim().to_owned());
                }
                depth = depth.saturating_sub(1);
            }
            Event::Text(e) if depth == 2 => text.push_str(&e.xml_content(quick_xml::XmlVersion::Implicit1_0)?),
            Event::CData(e) if depth == 2 => text.push_str(&e.xml_content(quick_xml::XmlVersion::Implicit1_0)?),
            Event::GeneralRef(e) if depth == 2 => {
                text.push_str(&quick_xml::escape::unescape(&format!("&{};", e.decode()?))?)
            }
            Event::DocType(e) => ensure!(!e.contains(&b'['), "ComicInfo.xml entity declarations are unsupported"),
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
    }

    #[test]
    fn metadata_from_comic_info_or_the_file_name() -> Result<()> {
        // A title, two writers and a language.
        let cbz = read(&fixture("comic.cbz"))?;
        assert_eq!((cbz.title.as_str(), cbz.authors.as_str()), ("The Lighthouse Keeper", "Ana Writer, Ben Writer"));
        assert_eq!((cbz.language.as_str(), cbz.cover.as_deref(), cbz.series.as_str()), ("en", Some(COVER), ""));
        // No title: the series and its number; read from a TAR.
        let cbt = read(&fixture("comic.cbt"))?;
        assert_eq!(
            (cbt.title.as_str(), cbt.authors.as_str(), cbt.language.as_str()),
            ("Harbour Lights 3", "Ana Writer", "")
        );
        assert_eq!(
            crate::screens::format::series_label(&cbt, crate::i18n::L10n::default()).as_deref(),
            Some("Harbour Lights · Book 3")
        );
        // No ComicInfo.xml: the file name.
        let plain = read(&fixture("webp.cbz"))?;
        assert_eq!((plain.title.as_str(), plain.authors.as_str(), plain.cover.as_deref()), ("webp", "", Some(COVER)));
        // An archive with no images is an error, as a broken PDF is.
        assert!(read(&fixture("no-images.cbz")).is_err());
        Ok(())
    }

    #[test]
    fn comic_info_fields_and_fallbacks() -> Result<()> {
        let parse = |xml: &str| -> HashMap<String, String> { comic_info(xml.as_bytes()).unwrap() };
        let mut meta = Metadata::default();
        apply(
            &mut meta,
            &parse(
                "<ComicInfo><Series> Saga </Series><Number>12.0</Number><Writer>A &amp; B,, C </Writer><Title/></ComicInfo>",
            ),
        );
        assert_eq!((meta.title.as_str(), meta.authors.as_str()), ("Saga 12", "A & B, C"));
        // A series without a number is the title; an unknown element is ignored.
        let mut meta = Metadata::default();
        apply(&mut meta, &parse("<ComicInfo><Series>Saga</Series><Pages><Page Image=\"0\"/></Pages></ComicInfo>"));
        assert_eq!((meta.title.as_str(), meta.series.as_str(), meta.series_index.as_str()), ("Saga", "Saga", ""));
        assert!(comic_info(b"<ComicInfo><Title>x").is_ok_and(|f| f.is_empty()), "cut off: nothing");
        assert!(comic_info(b"<!DOCTYPE x [<!ENTITY a 'b'>]><ComicInfo/>").is_err());
        Ok(())
    }
}
