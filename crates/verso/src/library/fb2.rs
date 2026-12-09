//! FB2 metadata, synopsis, language sample and cover, streamed with
//! quick-xml from a `.fb2` or the first `.fb2` entry of a `.fbz` /
//! `.fb2.zip`. Never invokes crengine and never holds the whole book.
//!
//! Every field comes from `description`: `title-info` (title, authors,
//! genres, language, annotation, cover, series) and `document-info`
//! (identifier), with `publish-info`'s series when `title-info` has none.
//! Translators are their own element, so they're left out. Genre codes map
//! to English names ([`genres::fb2_name`]); unknown ones are dropped. The
//! length counts text characters in the bodies, leaving out the `notes` and
//! `comments` bodies (footnotes), the way `epub::TextCounter` counts HTML.
//! The XML declaration picks the encoding (`windows-1251` is common) through
//! quick-xml's `encoding` feature.
//!
//! The cover is a `<binary>`, usually at the end of the file after the
//! bodies: `Metadata::cover` keeps its id only when that binary exists, and
//! [`cover`] streams to it again to decode it.
use super::{Creator, Metadata, genres, squash};
use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

/// The most XML read from an FB2, zipped or not.
pub const XML_LIMIT: u64 = 64 * 1024 * 1024;
/// Deeper nesting than any real book has; a guard against hostile files.
const DEPTH_LIMIT: usize = 256;
const BUFFER: usize = 64 * 1024;

/// Runs `read` on the book's XML: the file itself, or the first `.fb2`
/// entry of a zipped one (a file starting with a ZIP header), at most
/// [`XML_LIMIT`] bytes of it.
fn with_xml<T>(path: &Path, read: impl FnOnce(&mut dyn BufRead) -> Result<T>) -> Result<T> {
    // Told by content, not by name: an upload's `.part` file has neither.
    let mut file = BufReader::with_capacity(BUFFER, std::fs::File::open(path)?);
    if !file.fill_buf()?.starts_with(b"PK\x03\x04") {
        return read(&mut file.take(XML_LIMIT));
    }
    let mut zip = zip::ZipArchive::new(file).context("not a zipped FB2 book")?;
    ensure!(zip.len() <= 10_000, "too many entries in the zipped FB2");
    let index = (0..zip.len())
        .find(|&i| zip.name_for_index(i).and_then(Result::ok).is_some_and(|n| n.to_lowercase().ends_with(".fb2")))
        .context("no .fb2 file in the archive")?;
    let entry = zip.by_index(index)?;
    ensure!(entry.size() <= XML_LIMIT, "the FB2 in the archive exceeds {XML_LIMIT} bytes");
    read(&mut BufReader::with_capacity(BUFFER, entry.take(XML_LIMIT)))
}

/// Reads the book's metadata without filling an empty title from the file
/// name (an upload's `.part` file has the wrong one).
pub fn read_metadata(path: &Path) -> Result<Metadata> {
    with_xml(path, |xml| Ok(walk(xml, Pass::Metadata)?.metadata))
}

/// [`read_metadata`] with an empty title filled from the file name.
pub fn read(path: &Path) -> Result<Metadata> {
    let mut metadata = read_metadata(path)?;
    if metadata.title.is_empty() {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        metadata.title = super::format::split_name(&name).0.to_owned();
    }
    Ok(metadata)
}

/// The annotation, its paragraphs separated by blank lines; `None` when it
/// has no text. Reads no further than `description`.
pub fn synopsis(path: &Path) -> Result<Option<String>> {
    let synopsis = with_xml(path, |xml| Ok(walk(xml, Pass::Synopsis)?.synopsis))?;
    Ok((!synopsis.is_empty()).then_some(synopsis))
}

/// At least the first `limit` bytes of body text (all of it in a shorter
/// book), for language detection.
pub fn sample(path: &Path, limit: usize) -> Result<String> {
    with_xml(path, |xml| Ok(walk(xml, Pass::Sample(limit))?.sample))
}

/// The decoded `<binary>` with this id (`Metadata::cover`), refusing one
/// over `limit` bytes.
pub fn cover(path: &Path, id: &str, limit: u64) -> Result<Vec<u8>> {
    with_xml(path, |xml| walk(xml, Pass::Cover(id, limit))?.cover.context("cover image not found"))
}

/// What a pass reads, so each stops as soon as it has it.
#[derive(Clone, Copy)]
enum Pass<'a> {
    Metadata,
    Synopsis,
    Sample(usize),
    Cover(&'a str, u64),
}

/// The `title-info` / `document-info` field whose text is being read.
#[derive(Clone, Copy)]
enum Field {
    Title,
    Genre,
    Lang,
    Id,
    First,
    Middle,
    Last,
    Nickname,
}

#[derive(Default)]
struct Author {
    first: String,
    middle: String,
    last: String,
    nickname: String,
}
impl Author {
    /// `First Middle Last`, or the nickname alone; sorted as
    /// `Last, First Middle` (no sort name without a last name).
    fn creator(self) -> Option<Creator> {
        let given: Vec<&str> =
            [self.first.as_str(), self.middle.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
        let full: Vec<&str> = given.iter().copied().chain([self.last.as_str()]).filter(|s| !s.is_empty()).collect();
        let name = if full.is_empty() { self.nickname.clone() } else { full.join(" ") };
        let sort = match (self.last.is_empty(), given.is_empty()) {
            (true, _) => String::new(),
            (false, true) => self.last.clone(),
            (false, false) => format!("{}, {}", self.last, given.join(" ")),
        };
        (!name.is_empty()).then_some(Creator { name, sort })
    }
}

/// Elements whose end closes a paragraph of annotation or body text.
const BLOCKS: [&str; 7] = ["p", "v", "subtitle", "text-author", "empty-line", "title", "epigraph"];

/// The state of one pass over the XML.
#[derive(Default)]
struct Walk {
    stack: Vec<String>,
    metadata: Metadata,
    description_done: bool,
    /// The field being read, the depth of its element and its text.
    field: Option<(Field, usize, String)>,
    author: Option<Author>,
    /// The annotation's depth while inside it, its paragraphs and the one
    /// being read.
    annotation: Option<usize>,
    paragraphs: Vec<String>,
    paragraph: String,
    series: Option<(String, String)>,
    publish_series: Option<(String, String)>,
    cover_id: String,
    cover_found: bool,
    /// The depth of the body whose text counts while inside it.
    body: Option<usize>,
    /// Characters as `epub::TextCounter` counts them: a run of whitespace as one.
    count: u64,
    space: bool,
    sample: String,
    /// How much body text `sample` keeps: only the sample pass wants it,
    /// and the metadata pass reads every body.
    sample_limit: usize,
    /// The wanted cover's base64 while inside its `<binary>`.
    binary: Option<Vec<u8>>,
}

impl Walk {
    /// An element starts: what its path says to read.
    fn start(&mut self, name: &str, e: &BytesStart, empty: bool, decoder: quick_xml::Decoder) -> Result<()> {
        let attribute = |key: &str| -> Result<String> {
            for attr in e.attributes() {
                let attr = attr?;
                if local(attr.key.as_ref()) == key {
                    return Ok(attr.decoded_and_normalized_value(XmlVersion::Implicit1_0, decoder)?.into_owned());
                }
            }
            Ok(String::new())
        };
        let depth = self.stack.len();
        let field = |f| Some((f, depth, String::new()));
        let path: Vec<&str> = self.stack.iter().map(String::as_str).collect();
        match (path.as_slice(), name) {
            ([_, "description", "title-info"], "book-title") => self.field = field(Field::Title),
            ([_, "description", "title-info"], "genre") => self.field = field(Field::Genre),
            ([_, "description", "title-info"], "lang") => self.field = field(Field::Lang),
            ([_, "description", "title-info"], "author") => self.author = Some(Author::default()),
            ([_, "description", "title-info"], "annotation") if !empty => self.annotation = Some(self.stack.len()),
            ([_, "description", "title-info"], "sequence") if self.series.is_none() => {
                self.series = Some((attribute("name")?, attribute("number")?));
            }
            ([_, "description", "title-info", "coverpage"], "image") if self.cover_id.is_empty() => {
                self.cover_id = attribute("href")?.trim().strip_prefix('#').unwrap_or_default().to_owned();
            }
            ([_, "description", "title-info", "author"], part) => {
                self.field = match part {
                    "first-name" => field(Field::First),
                    "middle-name" => field(Field::Middle),
                    "last-name" => field(Field::Last),
                    "nickname" => field(Field::Nickname),
                    _ => None,
                };
            }
            ([_, "description", "document-info"], "id") => self.field = field(Field::Id),
            ([_, "description", "publish-info"], "sequence") if self.publish_series.is_none() => {
                self.publish_series = Some((attribute("name")?, attribute("number")?));
            }
            ([_], "body") if !empty && !matches!(attribute("name")?.trim(), "notes" | "comments") => {
                self.body = Some(self.stack.len());
            }
            _ => {}
        }
        if empty {
            self.end(name);
        } else {
            self.stack.push(name.to_owned());
            ensure!(self.stack.len() <= DEPTH_LIMIT, "FB2 XML is too deeply nested");
        }
        Ok(())
    }

    /// An element (already off the stack) ends: what it finishes.
    fn end(&mut self, name: &str) {
        let depth = self.stack.len();
        if let Some((field, _, text)) = self.field.take_if(|(_, start, _)| *start == depth) {
            let text = squash(&text);
            let m = &mut self.metadata;
            match field {
                Field::Title => m.title = text,
                Field::Lang => m.language = text,
                Field::Id => m.identifier = text,
                Field::Genre => {
                    if let Some(genre) = genres::fb2_name(&text.to_lowercase()) {
                        super::push_subject(&mut m.subjects, genre);
                    }
                }
                Field::First => self.author.get_or_insert_default().first = text,
                Field::Middle => self.author.get_or_insert_default().middle = text,
                Field::Last => self.author.get_or_insert_default().last = text,
                Field::Nickname => self.author.get_or_insert_default().nickname = text,
            }
        }
        if depth == 3 && name == "author" {
            let creator = self.author.take().and_then(Author::creator);
            self.metadata.creators.extend(creator);
        }
        if let Some(annotation) = self.annotation {
            if depth > annotation && BLOCKS.contains(&name) || depth == annotation {
                let paragraph = squash(&std::mem::take(&mut self.paragraph));
                if !paragraph.is_empty() {
                    self.paragraphs.push(paragraph);
                }
            }
            if depth == annotation {
                self.annotation = None;
            }
        }
        if let Some(body) = self.body {
            if BLOCKS.contains(&name) && self.sample.len() < self.sample_limit && !self.sample.ends_with(' ') {
                self.sample.push(' ');
            }
            if depth == body {
                self.body = None;
            }
        }
        if depth == 1 && name == "description" {
            self.description_done = true;
        }
    }

    fn text(&mut self, text: &str) {
        if let Some(binary) = &mut self.binary {
            binary.extend(text.bytes().filter(|b| !b.is_ascii_whitespace()));
        } else if let Some((_, _, field)) = &mut self.field {
            field.push_str(text);
        } else if self.annotation.is_some() {
            self.paragraph.push_str(text);
        } else if self.body.is_some() {
            for c in text.chars() {
                let space = c.is_ascii_whitespace();
                if !(space && self.space) {
                    self.count += 1;
                }
                self.space = space;
            }
            if self.sample.len() < self.sample_limit {
                // Cut to the limit: one text event can be the whole body. A
                // cut ends the sample there, even a few bytes short of it.
                let cut = text.floor_char_boundary(self.sample_limit - self.sample.len());
                self.sample.push_str(&text[..cut]);
                if cut < text.len() {
                    self.sample_limit = self.sample.len();
                }
            }
        }
    }

    fn finish(mut self) -> (Metadata, String) {
        let m = &mut self.metadata;
        let named = |s: &(String, String)| !s.0.trim().is_empty();
        let (name, number) = self.series.filter(named).or(self.publish_series.filter(named)).unwrap_or_default();
        (m.series, m.series_index) = (squash(&name), number.trim().to_owned());
        m.authors = m.creators.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ");
        m.author_sort = m.creators.first().map(|c| c.sort.clone()).unwrap_or_default();
        if self.cover_found {
            m.cover = Some(self.cover_id);
        }
        let synopsis = self.paragraphs.join("\n\n");
        m.synopsis = Some(!synopsis.is_empty());
        m.length = self.count.min(u32::MAX as u64) as u32;
        m.version = Metadata::VERSION;
        (self.metadata, synopsis)
    }
}

/// What a pass found.
#[derive(Default)]
struct Found {
    metadata: Metadata,
    synopsis: String,
    sample: String,
    cover: Option<Vec<u8>>,
}

fn local(name: &[u8]) -> &str {
    std::str::from_utf8(name.rsplit(|&b| b == b':').next().unwrap_or_default()).unwrap_or_default()
}

/// A cover's base64 up to the next tag, without whitespace, read straight
/// from the XML (base64 is ASCII in every encoding quick-xml reads). Fails
/// as soon as it is longer than an image of `limit` bytes encodes to.
fn binary_text(xml: &mut impl BufRead, limit: u64) -> Result<Vec<u8>> {
    let most = limit.div_ceil(3) * 4;
    let mut data = Vec::new();
    loop {
        let chunk = xml.fill_buf()?;
        if chunk.is_empty() {
            return Ok(data);
        }
        let end = chunk.iter().position(|&b| b == b'<');
        let text = &chunk[..end.unwrap_or(chunk.len())];
        data.extend(text.iter().filter(|b| !b.is_ascii_whitespace()));
        ensure!(data.len() as u64 <= most, "cover image exceeds {limit} bytes");
        let read = text.len();
        xml.consume(read);
        if end.is_some() {
            return Ok(data);
        }
    }
}

fn walk(xml: &mut dyn BufRead, pass: Pass) -> Result<Found> {
    let mut reader = Reader::from_reader(xml);
    let sample_limit = if let Pass::Sample(limit) = pass { limit } else { 0 };
    let mut walk = Walk { sample_limit, ..Walk::default() };
    let (mut buf, mut skip) = (Vec::new(), Vec::new());
    let mut root = false;
    loop {
        let event = match reader.read_event_into(&mut buf) {
            Ok(event) => event,
            // Broken markup in the text ends the count; the description
            // read before it stands.
            Err(_) if walk.description_done && matches!(pass, Pass::Metadata) => break,
            Err(e) => return Err(e.into()),
        };
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(e) | Event::Empty(e) => {
                let name = String::from_utf8_lossy(e.local_name().into_inner()).into_owned();
                if walk.stack.is_empty() {
                    ensure!(!root && name == "FictionBook", "not an FB2 book");
                    root = true;
                }
                let top = walk.stack.len() == 1 && !empty;
                if top && name == "body" && matches!(pass, Pass::Synopsis) {
                    break;
                }
                if top && name == "binary" {
                    let id = e
                        .attributes()
                        .flatten()
                        .find(|a| local(a.key.as_ref()) == "id")
                        .and_then(|a| a.decoded_and_normalized_value(XmlVersion::Implicit1_0, reader.decoder()).ok())
                        .map(|id| id.trim().to_owned())
                        .unwrap_or_default();
                    match pass {
                        // Read raw, so a huge block is refused before it is held.
                        Pass::Cover(wanted, limit) if id == wanted => {
                            walk.binary = Some(binary_text(&mut reader.stream(), limit)?)
                        }
                        Pass::Synopsis | Pass::Sample(_) => break,
                        _ => {
                            walk.cover_found |= !walk.cover_id.is_empty() && id == walk.cover_id;
                            // Skipped whole: base64 is no text.
                            reader.read_to_end_into(e.to_end().name(), &mut skip)?;
                            skip.clear();
                            buf.clear();
                            continue;
                        }
                    }
                } else if top && name == "body" && matches!(pass, Pass::Cover(..)) {
                    reader.read_to_end_into(e.to_end().name(), &mut skip)?;
                    skip.clear();
                    buf.clear();
                    continue;
                }
                walk.start(&name, &e, empty, reader.decoder())?;
            }
            Event::End(_) => {
                let Some(name) = walk.stack.pop() else { bail!("unexpected XML end") };
                walk.end(&name);
                if let Some(data) = walk.binary.take() {
                    let Pass::Cover(_, limit) = pass else { unreachable!("only the cover pass keeps a binary") };
                    let bytes = base64::engine::general_purpose::STANDARD_PAD_INDIFFERENT
                        .decode(data)
                        .context("cover image isn't valid base64")?;
                    ensure!(bytes.len() as u64 <= limit, "cover image exceeds {limit} bytes");
                    return Ok(Found { cover: Some(bytes), ..Found::default() });
                }
                if walk.description_done && matches!(pass, Pass::Synopsis) {
                    break;
                }
            }
            Event::Text(e) => walk.text(&e.xml_content(XmlVersion::Implicit1_0)?),
            Event::CData(e) => walk.text(&e.xml_content(XmlVersion::Implicit1_0)?),
            Event::GeneralRef(e) => {
                // An entity XML doesn't define stays as written.
                let entity = format!("&{};", e.decode()?);
                walk.text(&quick_xml::escape::unescape(&entity).map_or(entity.clone(), |s| s.into_owned()));
            }
            Event::DocType(e) => ensure!(!e.contains(&b'['), "FB2 entity declarations are unsupported"),
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
        if let Pass::Cover(_, limit) = pass
            && walk.binary.as_ref().is_some_and(|b| b.len() as u64 > limit.div_ceil(3) * 4)
        {
            bail!("cover image exceeds {limit} bytes");
        }
        if matches!(pass, Pass::Sample(_)) && walk.sample.len() >= walk.sample_limit {
            break;
        }
    }
    ensure!(root, "not an FB2 book");
    let sample = std::mem::take(&mut walk.sample);
    let (metadata, synopsis) = walk.finish();
    Ok(Found { metadata, synopsis, sample, cover: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::epub;
    use std::io::Write;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
    }

    /// A small FB2 with this `title-info` and these bodies, written to `dir`.
    fn book(dir: &Path, title_info: &str, rest: &str) -> Result<std::path::PathBuf> {
        let path = dir.join("book.fb2");
        std::fs::write(
            &path,
            format!(
                r#"<?xml version="1.0" encoding="utf-8"?><FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink"><description><title-info>{title_info}</title-info><publish-info><sequence name="Publisher Series" number="7"/></publish-info></description>{rest}</FictionBook>"#
            ),
        )?;
        Ok(path)
    }

    #[test]
    fn the_fixture_gives_every_field_zipped_or_not() -> Result<()> {
        let m = read(&fixture("tale.fb2"))?;
        // A windows-1251 book, decoded by its XML declaration.
        assert_eq!(m.title, "Сказка о мостах");
        let creator = |name: &str, sort: &str| Creator { name: name.into(), sort: sort.into() };
        // The second author has only a nickname, so no sort name.
        assert_eq!(m.creators, [creator("Анна Петровна Морозова", "Морозова, Анна Петровна"), creator("Странник", "")]);
        assert_eq!(m.authors, "Анна Петровна Морозова, Странник");
        assert_eq!(m.author_sort, "Морозова, Анна Петровна");
        assert_eq!((m.series.as_str(), m.series_index.as_str()), ("Городские сказки", "2"));
        assert_eq!((m.language.as_str(), m.identifier.as_str()), ("ru", "verso-fb2-fixture"));
        assert_eq!(m.subjects, ["Fantasy"]);
        assert_eq!((m.cover.as_deref(), m.synopsis), (Some("cover.png"), Some(true)));
        assert_eq!(m.version, Metadata::VERSION);
        assert!(m.length > 20_000, "{}", m.length);
        assert_eq!(synopsis(&fixture("tale.fb2"))?.as_deref(), Some("Короткая повесть для проверки читалки."));
        // The cover's binary comes after the bodies.
        let png = cover(&fixture("tale.fb2"), "cover.png", epub::IMAGE_LIMIT)?;
        assert!(png.starts_with(b"\x89PNG"));
        // The same book zipped, as .fbz and .fb2.zip.
        let dir = tempfile::tempdir()?;
        let zipped = dir.path().join("tale.fb2.zip");
        std::fs::copy(fixture("tale.fbz"), &zipped)?;
        for path in [fixture("tale.fbz"), zipped] {
            assert_eq!(read(&path)?, m, "{}", path.display());
            assert_eq!(cover(&path, "cover.png", epub::IMAGE_LIMIT)?, png);
        }
        Ok(())
    }

    #[test]
    fn fields_series_fallback_genres_and_annotation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = book(
            dir.path(),
            r#"<genre>det_classic</genre><genre>sf_unheard_of</genre><genre> SF_HORROR </genre><author><first-name>Arthur</first-name><middle-name>Conan</middle-name><last-name>Doyle</last-name><nickname>ACD</nickname></author><author><last-name>Watson</last-name></author><author><first-name>Mary</first-name></author><author/><book-title> A  Study &amp; More </book-title><annotation><p>First <emphasis>part</emphasis>.</p><empty-line/><p>Second.</p></annotation><translator><first-name>Ann</first-name><last-name>Translator</last-name></translator><sequence name=" "/>"#,
            "<body><p>Text.</p></body>",
        )?;
        let m = read(&path)?;
        assert_eq!(m.title, "A Study & More");
        let names: Vec<_> = m.creators.iter().map(|c| (c.name.as_str(), c.sort.as_str())).collect();
        assert_eq!(names, [("Arthur Conan Doyle", "Doyle, Arthur Conan"), ("Watson", "Watson"), ("Mary", "")]);
        // Known codes by their English names, unknown ones dropped.
        assert_eq!(m.subjects, ["Mystery", "Horror"]);
        // A nameless title-info sequence gives way to publish-info's.
        assert_eq!((m.series.as_str(), m.series_index.as_str()), ("Publisher Series", "7"));
        assert_eq!(synopsis(&path)?.as_deref(), Some("First part.\n\nSecond."));
        // No title, cover or annotation: the file name, nothing and none.
        let path = book(dir.path(), r##"<coverpage><image l:href="#missing.jpg"/></coverpage>"##, "<body/>")?;
        let m = read(&path)?;
        assert_eq!((m.title.as_str(), m.cover, m.synopsis), ("book", None, Some(false)));
        assert_eq!(synopsis(&path)?, None);
        assert!(cover(&path, "missing.jpg", epub::IMAGE_LIMIT).is_err());
        Ok(())
    }

    #[test]
    fn length_and_sample_leave_out_notes_and_binaries() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = book(
            dir.path(),
            r##"<book-title>T</book-title><annotation><p>Not counted.</p></annotation><coverpage><image l:href="#c"/></coverpage>"##,
            r#"<body><title><p>Ab</p></title><section><p>cd  &amp; e</p></section></body><body name="notes"><section><p>Note text</p></section></body><body name="comments"><p>Comment</p></body><binary id="c" content-type="image/png">AAAA</binary>"#,
        )?;
        let m = read(&path)?;
        // "Ab", "cd", one space for two, "&", " ", "e".
        assert_eq!(m.length, 8);
        assert_eq!(m.cover.as_deref(), Some("c"));
        assert_eq!(squash(&sample(&path, 1024)?), "Ab cd & e");
        // Only the sample pass keeps the text: the others read every body.
        assert!(with_xml(&path, |xml| walk(xml, Pass::Metadata))?.sample.is_empty());
        assert_eq!(cover(&path, "c", 3)?, [0, 0, 0]);
        // A cover over the limit is refused, so the title card shows.
        assert!(cover(&path, "c", 2).is_err());
        Ok(())
    }

    #[test]
    fn other_files_fail() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let xml = dir.path().join("page.fb2");
        std::fs::write(&xml, r#"<?xml version="1.0"?><html><body><p>Hi</p></body></html>"#)?;
        let text = dir.path().join("text.fb2");
        std::fs::write(&text, "Just some text.")?;
        let empty_zip = dir.path().join("empty.fbz");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&empty_zip)?);
        zip.start_file("readme.txt", zip::write::SimpleFileOptions::default())?;
        zip.write_all(b"text")?;
        zip.finish()?;
        let fake_zip = dir.path().join("fake.fb2.zip");
        std::fs::write(&fake_zip, "not a zip")?;
        for path in [xml, text, empty_zip, fake_zip] {
            assert!(read_metadata(&path).is_err(), "{}", path.display());
            assert!(synopsis(&path).is_err(), "{}", path.display());
        }
        Ok(())
    }
}
