//! The Books tab API: list, search, upload,
//! download, delete and New folder. Uploads accept `.epub`, `.pdf`, `.cbz`, `.cbt`,
//! `.fb2`, `.fbz`, `.fb2.zip`, `.txt`, `.md` and `.markdown`, and check early: the
//! zip header (EPUB, CBZ, zipped FB2), `%PDF-` (PDF), `ustar` at offset 257
//! (CBT), `<?xml` or `<FictionBook` (FB2), NUL bytes (TXT), NUL/UTF-8/size
//! (Markdown), and that a TXT would show under the Text files rule. They
//! stream into a `.part` file while hashing SHA-256 in 64 KB chunks, validate
//! with the library's metadata readers, resolve name clashes as
//! `Name (2).<ext>` (keeping `.fb2.zip` whole), and insert into the library
//! worker via `PathChange::Add` without a scan pass.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::Activity;
use super::http::{BUFFER, Body, Request, Response, ScratchPath};
use super::server::PartFile;
use super::upload::{
    ActivitySink, Reservation, Space, UploadGuard, create_part, err, read_error, read_json, receive, restart_first,
    write_error,
};
use crate::annotations::{self, Collection, Manifest, export};
use crate::i18n::L10n;
use crate::library::collections::{self, Collections};
use crate::library::format::BookFormat;
use crate::library::{self, Book, Cover, LibraryIndex, PathChange, epub, files, search};
use crate::markdown;
use crate::store::{BookState, Store, book_id_with_size};

const ZIP_HEADER: &[u8; 4] = b"PK\x03\x04";
const PDF_HEADER: &[u8; 5] = b"%PDF-";
/// PDF readers accept `%PDF-` anywhere in this many leading bytes (after a
/// BOM or a mail gateway's junk), so the upload check does too.
const PDF_HEADER_WITHIN: usize = 1024;
/// A TAR (`.cbt`) has "ustar" at this offset of its first header.
const TAR_MAGIC: (usize, &[u8; 5]) = (257, b"ustar");
/// An FB2 starts with `<?xml` or `<FictionBook` within this many bytes
/// (after a BOM and blank lines).
const FB2_HEADER_WITHIN: usize = 64;
/// The refusal for a file that isn't a book; `page.html` says the same.
const UNSUPPORTED_BOOK: &str = "Only EPUB, PDF, FB2, comic (CBZ, CBT), Markdown and text (TXT) books can be added here. Use the Files tab for other files.";
const WINDOWS_UNSAFE: [char; 7] = [':', '*', '?', '"', '<', '>', '|'];
const MAX_FILENAME_BYTES: usize = 235;

/// Everything the Books API handlers need.
pub struct Books {
    store: Store,
    library: library::worker::Worker,
    space: Space,
    activity: Arc<dyn ActivitySink>,
}

impl Books {
    pub fn new(store: Store, library: library::worker::Worker, space: Space, activity: Arc<dyn ActivitySink>) -> Self {
        Self { store, library, space, activity }
    }

    /// `GET /api/books[?q=…]`
    pub fn list(&self, request: &Request) -> Response {
        let roots = self.store.library_folders();
        let index = self.library.current();
        let query = request.param("q").map(|q| search::fold(q.trim())).unwrap_or_default();
        let l10n = self.store.l10n();

        let (default_folder, folders) = destination_folders(&index, &roots);
        // One listing each of the saved states and annotations, then only
        // the books shown are read.
        let saved = self.store.book_state_ids();
        let annotated = annotation_manifests(&self.store);

        let books = title_order(&index.books);

        let mut out = Vec::with_capacity(books.len());
        for book in books {
            let folder = book.path.parent().unwrap_or_else(|| Path::new(""));
            let (group, loose) = group_label(folder, &roots, l10n);
            let filename = book.path.file_name().unwrap_or_default().to_string_lossy();
            if !query.is_empty() && !matches_query(book, &filename, &group, &query) {
                continue;
            }
            let state = saved.as_ref().is_none_or(|ids| ids.contains(&book.id)).then(|| self.store.book(&book.id));
            let ann_id = annotation_id_of(book);
            let highlight_count = if annotated.contains(ann_id) { highlight_count(&self.store, ann_id) } else { 0 };
            out.push(book_json(book, folder, (&group, loose), &filename, state.as_ref(), highlight_count));
        }

        let folder_list: Vec<Value> = folders
            .into_iter()
            .map(|(path, label)| json!({ "path": path.to_string_lossy(), "label": label }))
            .collect();

        Response::json(
            200,
            &json!({
                "default_folder": default_folder.map(|p| p.to_string_lossy().into_owned()),
                "folders": folder_list,
                "books": out,
            }),
        )
    }

    /// Books tab changes save the library index and reading state at once,
    /// so after a developer edited Verso's live data they wait for Restart
    /// to apply: they would overwrite the edits. `409`, with `restart`.
    fn locked(&self) -> Option<Response> {
        self.store.live_data_edited().then(|| {
            Response::json(
                409,
                &json!({
                    "error": restart_first(&self.store),
                    "restart": true,
                }),
            )
        })
    }

    /// Checks a book upload before any of its body is read: lock state,
    /// destination folder, filename and free space for `size` bytes. Shared
    /// with `GET /api/books/check`, which the page asks first so a refusal
    /// before a large body is read doesn't surface as a reset connection.
    fn plan_upload(
        &self,
        folder_param: Option<String>,
        name_param: Option<String>,
        size: u64,
    ) -> Result<(Vec<PathBuf>, PathBuf, String, BookFormat, Reservation), Response> {
        if let Some(locked) = self.locked() {
            return Err(locked);
        }
        let Some(folder_param) = folder_param else {
            return Err(err(400, "Choose a destination folder."));
        };
        let Some(name_param) = name_param else {
            return Err(err(400, "Missing file name."));
        };
        let roots = self.store.library_folders();
        let dest_dir = match validate_destination(&folder_param, &roots, super::files::list_names) {
            Ok(dir) => dir,
            Err((status, msg)) => return Err(err(status, &msg)),
        };
        let name = match sanitize_book_name(&name_param) {
            Ok(name) => name,
            Err(msg) => return Err(err(400, msg)),
        };
        let format = BookFormat::from_path(Path::new(&name)).expect("validated by sanitize_book_name");
        if format == BookFormat::Markdown && size > markdown::MAX_BYTES as u64 {
            return Err(err(413, "Markdown files can be at most 16 MB."));
        }
        let plain_xml = format == BookFormat::Fb2 && !is_zipped_fb2(&name);
        if (plain_xml || format == BookFormat::Text) && size > library::fb2::XML_LIMIT {
            return Err(err(413, "FB2 and text files can be at most 64 MB."));
        }
        if format == BookFormat::Text {
            text_shown(&self.store.settings().text_files(), &name, size).map_err(|msg| err(400, &msg))?;
        }
        let reserved = self.space.reserve(&dest_dir, size)?;
        Ok((roots, dest_dir, name, format, reserved))
    }

    /// `GET /api/books/check?folder=…&name=…&size=…`: `200` if a `PUT` with
    /// these would be taken, or the refusal it would get.
    pub fn check_upload(&self, request: &Request) -> Response {
        let Some(size) = request.param("size").and_then(|s| s.parse::<u64>().ok()) else {
            return err(400, "Missing size.");
        };
        match self.plan_upload(request.param("folder"), request.param("name"), size) {
            Ok(_) => Response::json(200, &json!({ "ok": true })),
            Err(response) => response,
        }
    }

    /// `PUT /api/books?folder=…&name=…`
    pub fn upload(&self, request: &Request, body: &mut Body<'_>) -> Response {
        let (roots, dest_dir, name, format, mut reserved) =
            match self.plan_upload(request.param("folder"), request.param("name"), request.content_length) {
                Ok(plan) => plan,
                Err(response) => return response,
            };

        // Check format-specific headers before touching storage or showing a Receiving row.
        let mut buf = vec![0u8; BUFFER];
        let first_len = match read_first_chunk(body, &mut buf, format, &name) {
            Ok(n) => n,
            Err(e) => return read_error(e),
        };
        if let Err(response) = sniff(format, &name, &buf[..first_len]) {
            return response;
        }

        let display_stem = crate::library::format::split_name(&name).0.to_owned();
        let guard = UploadGuard::start(&*self.activity, display_stem);
        let (target, metadata, fingerprint) =
            match receive_book(body, &mut buf, first_len, &mut reserved, &dest_dir, &name, format) {
                Ok(received) => received,
                Err(response) => return response,
            };
        // Live data can be edited (another browser's Files tab) while the
        // body streams in; adding the book would save over that edit. The
        // file stays, and the scan after Restart finds it.
        if let Some(locked) = self.locked() {
            return locked;
        }
        let book = match library_book(&target, metadata, fingerprint) {
            Ok(book) => book,
            Err(response) => return response,
        };
        let Some(book) = self.library.add_book(book) else {
            return err(503, "Wi-Fi transfer is stopping.");
        };

        let activity_folder = activity_folder_label(&dest_dir, &roots);
        guard.finish(Activity::Received { name: book.metadata.title.clone(), folder: activity_folder });

        let (group, loose) = group_label(&dest_dir, &roots, self.store.l10n());
        let filename = book.path.file_name().unwrap_or_default().to_string_lossy();
        log::info!("web app: received {} (id {})", book.path.display(), book.id);
        Response::json(201, &book_json(&book, &dest_dir, (&group, loose), &filename, None, 0))
    }

    /// `POST /api/books/mkdir`
    pub fn mkdir(&self, body: &mut Body<'_>) -> Response {
        if let Some(locked) = self.locked() {
            return locked;
        }
        #[derive(serde::Deserialize)]
        struct Input {
            parent: String,
            name: String,
        }
        let input: Input = match read_json(body, 4096, "Expected {\"parent\": \"…\", \"name\": \"…\"}.") {
            Ok(input) => input,
            Err(response) => return response,
        };
        let roots = self.store.library_folders();
        let parent = match validate_destination(&input.parent, &roots, super::files::list_names) {
            Ok(dir) => dir,
            Err((status, msg)) => return err(status, &msg),
        };
        let created = match files::create_folder(&parent, &input.name) {
            Ok(path) => collections::normalize(&path),
            Err(e) => {
                let msg = format!("{e:#}");
                let status = if msg.contains("already taken") { 409 } else { 400 };
                return err(status, &msg);
            }
        };
        self.library.apply_sync(vec![PathChange::AddEmpty(created.clone())]);
        Response::json(
            201,
            &json!({
                "path": created.to_string_lossy(),
                "label": folder_label(&created, &roots),
            }),
        )
    }

    /// `GET /api/books/<id>`
    pub fn download(&self, id: &str) -> Response {
        let index = self.library.current();
        let Some(book) = index.books.iter().find(|b| b.available && b.id == id) else {
            return err(404, "Book not found.");
        };
        let (file, len) = match super::files::open_regular(&book.path, true) {
            Ok(Some(opened)) => opened,
            Ok(None) => return err(400, "Only regular files can be downloaded."),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return err(404, "Book file no longer exists."),
            Err(e) => {
                log::warn!("web app: opening {} for download: {e}", book.path.display());
                return err(500, "Couldn't open the book.");
            }
        };
        let name = book.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| {
            let ext = BookFormat::from_path(&book.path).map_or("epub", BookFormat::extension);
            format!("{id}.{ext}")
        });
        Response::file(file, len, &name)
    }

    /// `DELETE /api/books/<id>`
    pub fn delete(&self, id: &str) -> Response {
        if let Some(locked) = self.locked() {
            return locked;
        }
        let index = self.library.current();
        let Some(book) = index.books.iter().find(|b| b.available && b.id == id).cloned() else {
            return err(404, "Book not found.");
        };
        let deletion = match files::delete_book(&book.id, &book.path, &self.store) {
            Ok(deletion) => deletion,
            Err(e) => {
                log::warn!("web app: deleting {}: {e:#}", book.path.display());
                return err(500, &format!("Couldn't delete the book: {e:#}"));
            }
        };
        self.library.apply_sync(deletion.changes);
        self.activity.push(Activity::Deleted { name: book.metadata.title.clone() });
        let warning = deletion
            .sidecar_error
            .map(|e| format!("Deleted “{}”, but couldn't remove its KOReader data: {e:#}", book.metadata.title));
        Response::json(200, &json!({ "ok": true, "warning": warning }))
    }

    /// A library book's title, author, annotation identity and records in
    /// saved order, or the error response: 404 for an unknown book or one
    /// without highlights.
    fn book_highlights(&self, id: &str) -> Result<(String, String, String, Collection), Response> {
        let index = self.library.current();
        let Some(book) = index.books.iter().find(|b| b.available && b.id == id) else {
            return Err(err(404, "Book not found."));
        };
        let ann_id = annotation_id_of(book);
        let collection = Collection::load(&self.store, ann_id).map_err(|e| {
            log::warn!("web app: reading highlights for {}: {e:#}", book.id);
            err(500, "Couldn't read this book's highlights.")
        })?;
        if collection.records.is_empty() {
            return Err(err(404, "This book has no highlights."));
        }
        Ok((book.metadata.title.clone(), book.metadata.authors.clone(), ann_id.to_owned(), collection))
    }

    /// `GET /api/highlights/<id>/preview`: the records the Markdown download
    /// holds, as JSON for the web app's preview, in saved order. Dates are
    /// local time like the download's; there are no pages (no layout here).
    pub fn highlights_preview(&self, id: &str) -> Response {
        let (title, author, _, collection) = match self.book_highlights(id) {
            Ok(found) => found,
            Err(response) => return response,
        };
        let records: Vec<Value> = collection
            .records
            .iter()
            .map(|a| {
                json!({
                    "kind": a.kind,
                    "style": a.style,
                    "color": a.color,
                    "quotation": a.quotation,
                    "chapter": a.chapter,
                    "note": a.note.as_deref().map(str::trim).filter(|n| !n.is_empty()),
                    "created": annotations::created_local(&a.created),
                })
            })
            .collect();
        Response::json(200, &json!({ "title": title, "author": author, "records": records }))
    }

    /// `GET /api/highlights/<id>`: one book's highlights, bookmarks and notes as UTF-8
    /// Markdown, in saved order (looked up by `annotation_id`).
    pub fn highlights(&self, id: &str) -> Response {
        let (title, author, ann_id, collection) = match self.book_highlights(id) {
            Ok(found) => found,
            Err(response) => return response,
        };
        let ann_id = ann_id.as_str();
        let exp = export::Export {
            title,
            author,
            records: collection.records,
            // No layout here: entries are listed without a page.
            pages: vec![],
            book_pages: vec![],
            total: 0,
        };
        let md = export::markdown(&exp, &annotations::exported_now());
        let name = export::file_name(&exp.title, ann_id);
        Response::download(md.into_bytes(), &name)
    }

    /// `GET /api/highlights.zip`: a zip of every library book's highlights as
    /// Markdown, in saved order. Highlights of deleted books are omitted.
    pub fn highlights_zip(&self) -> Response {
        let index = self.library.current();
        let books = title_order(&index.books);

        let exported = annotations::exported_now();
        // Built in a file rather than memory: a large library's highlights
        // can take megabytes. Markdown compresses well, so the reserve covers
        // the archive; running out mid-way answers 507.
        let dir = self.store.root();
        if let Err(response) = self.space.check(&dir, 0) {
            return response;
        }
        // Declared before the writer, which owns the file: on an early
        // return the file closes first, then this removes it.
        let (file, scratch) = match scratch_file(&dir) {
            Ok(made) => made,
            Err(e) => return write_error("Couldn't build the highlights archive", e),
        };
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut used_names = HashSet::new();
        let mut count = 0usize;

        for book in books {
            let ann_id = annotation_id_of(book);
            let collection = match Collection::load(&self.store, ann_id) {
                Ok(c) => c,
                Err(e) => {
                    log::warn!("web app: skipping unreadable highlights for {}: {e:#}", book.id);
                    continue;
                }
            };
            if collection.records.is_empty() {
                continue;
            }
            let exp = export::Export {
                title: book.metadata.title.clone(),
                author: book.metadata.authors.clone(),
                records: collection.records,
                // No layout here: entries are listed without a page.
                pages: vec![],
                book_pages: vec![],
                total: 0,
            };
            let md = export::markdown(&exp, &exported);
            let mut entry_name = export::file_name(&exp.title, ann_id);
            if !used_names.insert(entry_name.clone()) {
                let stem = entry_name.strip_suffix(".md").unwrap_or(&entry_name).to_owned();
                let mut n = 2u32;
                loop {
                    let candidate = format!("{stem} ({n}).md");
                    if used_names.insert(candidate.clone()) {
                        entry_name = candidate;
                        break;
                    }
                    n += 1;
                }
            }
            if let Err(e) = writer
                .start_file(&entry_name, options)
                .and_then(|()| writer.write_all(md.as_bytes()).map_err(Into::into))
            {
                log::warn!("web app: adding the highlights of {} to the zip: {e}", book.id);
                return err(500, "Couldn't build the highlights archive.");
            }
            count += 1;
        }
        if count == 0 {
            return err(404, "No highlights to download.");
        }
        let finished = writer.finish().map_err(io::Error::other).and_then(|mut file| {
            let len = file.seek(SeekFrom::End(0))?;
            file.rewind()?;
            Ok((file, len))
        });
        match finished {
            Ok((file, len)) => Response::scratch_file(file, len, Some(scratch), "verso-highlights.zip"),
            Err(e) => write_error("Couldn't build the highlights archive", e),
        }
    }
}

const SCRATCH_PREFIX: &str = ".verso-scratch-";
const SCRATCH_SUFFIX: &str = ".tmp";

/// A file for scratch work in `dir` and the guard that removes it. Kept
/// until the file is closed: Kindle FUSE storage doesn't tolerate unlinking
/// an open file. One left by a crash goes in `sweep_scratch`.
pub(super) fn scratch_file(dir: &Path) -> io::Result<(std::fs::File, ScratchPath)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("{SCRATCH_PREFIX}{}-{n}{SCRATCH_SUFFIX}", std::process::id()));
    let file = std::fs::File::options().read(true).write(true).create_new(true).open(&path)?;
    Ok((file, ScratchPath(path)))
}

/// Removes scratch files a crash left in `dir` (Verso's data folder). Run
/// as the server starts, before any download can make one.
pub(super) fn sweep_scratch(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(SCRATCH_PREFIX)
            && name.ends_with(SCRATCH_SUFFIX)
            && let Err(e) = std::fs::remove_file(entry.path())
        {
            log::warn!("web app: removing {}: {e}", entry.path().display());
        }
    }
}

/// Available books in Title order: the web listing doesn't follow the library's sort.
fn title_order(books: &[Book]) -> Vec<&Book> {
    let mut shown: Vec<usize> = (0..books.len()).filter(|&i| books[i].available).collect();
    library::sort::order(books, &mut shown, library::sort::Sort::Title, &Default::default());
    shown.into_iter().map(|i| &books[i]).collect()
}

fn annotation_id_of(book: &Book) -> &str {
    if book.annotation_id.is_empty() { &book.id } else { &book.annotation_id }
}

/// Refuses a book whose first bytes show it isn't one: an EPUB starts with
/// a zip header; Markdown is UTF-8 without NUL bytes.
fn sniff(format: BookFormat, name: &str, first: &[u8]) -> Result<(), Response> {
    match format {
        BookFormat::Epub => {
            if first.len() < ZIP_HEADER.len() || &first[..ZIP_HEADER.len()] != ZIP_HEADER {
                return Err(err(400, "This file isn't a valid EPUB. Use the Files tab for other files."));
            }
        }
        BookFormat::Pdf => {
            let window = &first[..first.len().min(PDF_HEADER_WITHIN)];
            if !window.windows(PDF_HEADER.len()).any(|w| w == PDF_HEADER) {
                return Err(err(400, "This file isn't a valid PDF. Use the Files tab for other files."));
            }
        }
        BookFormat::Comic => {
            let valid = if is_cbt(name) {
                first.get(TAR_MAGIC.0..TAR_MAGIC.0 + TAR_MAGIC.1.len()) == Some(TAR_MAGIC.1)
            } else {
                first.starts_with(ZIP_HEADER)
            };
            if !valid {
                return Err(err(400, "This file isn't a valid comic. Use the Files tab for other files."));
            }
        }
        BookFormat::Fb2 => {
            let valid = if is_zipped_fb2(name) {
                first.starts_with(ZIP_HEADER)
            } else {
                let window = &first[..first.len().min(FB2_HEADER_WITHIN)];
                let start = window.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(window).trim_ascii_start();
                start.starts_with(b"<?xml") || start.starts_with(b"<FictionBook")
            };
            if !valid {
                return Err(err(400, "This file isn't a valid FB2 book. Use the Files tab for other files."));
            }
        }
        BookFormat::Text => {
            // UTF-16 holds NUL bytes; anything else with one isn't text.
            let utf16 = first.starts_with(&[0xFF, 0xFE]) || first.starts_with(&[0xFE, 0xFF]);
            if !utf16 && first.contains(&0) {
                return Err(err(400, "This file isn't a text file. Use the Files tab for other files."));
            }
        }
        BookFormat::Markdown => {
            let invalid_utf8 = std::str::from_utf8(first).err().is_some_and(|e| e.error_len().is_some());
            if first.contains(&0) || invalid_utf8 {
                return Err(err(400, "This file isn't valid UTF-8 Markdown. Use the Files tab for other files."));
            }
        }
    }
    Ok(())
}

/// Saves a book's body (`buf` holds its first `first_len` bytes) under a
/// free name in `dir`, once it reads as a book the way the library scanner
/// reads it. Its path, metadata and SHA-256 fingerprint.
fn receive_book(
    body: &mut Body<'_>,
    buf: &mut [u8],
    first_len: usize,
    reserved: &mut Reservation,
    dir: &Path,
    name: &str,
    format: BookFormat,
) -> Result<(PathBuf, library::Metadata, String), Response> {
    // A hidden `.verso-upload*.part` name, so a part file left by a crash
    // or power loss is recognized and swept like the Files tab's.
    super::files::sweep_stale_parts(dir);
    let mut part =
        create_part(dir, super::files::UPLOAD_PART).map_err(|e| write_error("Couldn't start saving the book", e))?;
    let mut hasher = Sha256::new();
    hasher.update(&buf[..first_len]);
    part.write_all(&buf[..first_len]).map_err(|e| write_error("Couldn't write the book", e))?;
    reserved.wrote(first_len as u64);
    receive(body, &mut part, buf, "the book", reserved, |chunk| hasher.update(chunk))?;
    part.sync().map_err(|e| write_error("Couldn't finish writing the book", e))?;

    let metadata = match format {
        BookFormat::Epub => epub::read_metadata(part.path()).map_err(|e| err(400, &format!("Not a valid EPUB: {e:#}"))),
        BookFormat::Pdf => {
            library::pdf::read_metadata(part.path()).map_err(|e| err(400, &format!("Not a valid PDF: {e:#}")))
        }
        BookFormat::Comic => {
            library::comic::read_metadata(part.path()).map_err(|e| err(400, &format!("Not a valid comic: {e:#}")))
        }
        BookFormat::Fb2 => {
            library::fb2::read_metadata(part.path()).map_err(|e| err(400, &format!("Not a valid FB2 book: {e:#}")))
        }
        BookFormat::Text => {
            library::text::read_metadata(part.path()).map_err(|e| err(400, &format!("Not a valid text file: {e:#}")))
        }
        BookFormat::Markdown => {
            markdown::read_metadata(part.path()).map_err(|e| err(400, &format!("Not a valid Markdown file: {e:#}")))
        }
    }?;
    // Pick a free name (Name (2).<ext> on clash) and rename without overwriting.
    let target = finish_book_part(&mut part, dir, name).map_err(|e| write_error("Couldn't save the book", e))?;
    Ok((target, metadata, format!("{:x}", hasher.finalize())))
}

/// The library's entry for a book just saved at `target`.
fn library_book(target: &Path, mut metadata: library::Metadata, fingerprint: String) -> Result<Book, Response> {
    if metadata.title.is_empty() {
        // The whole extension goes: `Book.fb2.zip` is "Book".
        let name = target.file_name().unwrap_or_default().to_string_lossy();
        metadata.title = library::format::split_name(&name).0.to_owned();
    }
    let stamp = std::fs::metadata(target).map_err(anyhow::Error::from).and_then(|m| library::worker::stamp(&m));
    let stamp = stamp.map_err(|e| {
        log::warn!("web app: stat {}: {e:#}", target.display());
        err(500, "Couldn't read the saved book.")
    })?;
    Ok(Book {
        path: collections::normalize(target),
        id: String::new(),
        annotation_id: String::new(),
        legacy_id: book_id_with_size(target, stamp.size).unwrap_or_default(),
        fingerprint,
        fingerprint_attempted: true,
        stamp,
        metadata,
        error: None,
        cover: Cover::Pending,
        available: true,
        metadata_pending: false,
    })
}

/// Whether an uploaded FB2 is zipped (`.fbz`, `.fb2.zip`) rather than plain XML.
fn is_zipped_fb2(name: &str) -> bool {
    !crate::library::format::split_name(name).1.is_some_and(|e| e.eq_ignore_ascii_case("fb2"))
}

/// `Ok` when the library would list a text file named `name` of `size`
/// bytes, else why it wouldn't.
fn text_shown(rule: &library::format::TextFiles, name: &str, size: u64) -> Result<(), String> {
    const CHANGE: &str = "Change this in Settings → Library → Text files.";
    if !rule.show {
        Err(format!("Text files are hidden. {CHANGE}"))
    } else if !rule.names(name) {
        Err("Text files named README, LICENSE and similar are always hidden.".into())
    } else if !rule.size(size) {
        Err(format!("Text files under {} KB are hidden. {CHANGE}", rule.min_kb))
    } else {
        Ok(())
    }
}

/// Whether an uploaded comic is a TAR (`.cbt`) rather than a ZIP (`.cbz`).
fn is_cbt(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("cbt"))
}

/// Reads the first chunk from `body`. For EPUBs, PDFs, comics and FB2s, loops until their
/// header's bytes arrive or EOF so a split TCP write can't fail the header check.
fn read_first_chunk(body: &mut Body<'_>, buf: &mut [u8], format: BookFormat, name: &str) -> io::Result<usize> {
    let min_bytes = match format {
        BookFormat::Epub => ZIP_HEADER.len(),
        BookFormat::Pdf => PDF_HEADER_WITHIN,
        BookFormat::Comic if is_cbt(name) => TAR_MAGIC.0 + TAR_MAGIC.1.len(),
        BookFormat::Comic => ZIP_HEADER.len(),
        BookFormat::Fb2 if is_zipped_fb2(name) => ZIP_HEADER.len(),
        BookFormat::Fb2 => FB2_HEADER_WITHIN,
        BookFormat::Markdown | BookFormat::Text => 1,
    };
    let mut filled = 0;
    while filled < min_bytes {
        let n = body.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

/// Renames `part` to `name` in `dir`, or `Name (2).<ext>`, `Name (3).<ext>`, …
/// on a clash (including an orphan `.sdr` sidecar), never overwriting.
fn finish_book_part(part: &mut PartFile, dir: &Path, name: &str) -> io::Result<PathBuf> {
    let plain = dir.join(name);
    for _ in 0..32 {
        let candidate = if files::target_free(&plain, true).map_err(io::Error::other)? {
            plain.clone()
        } else {
            files::next_free_name(dir, OsStr::new(name), true).map_err(io::Error::other)?
        };
        match part.try_finish_noreplace(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "couldn't pick a free file name"))
}

/// Validates that `folder` is an existing directory inside one of the
/// configured library roots, with no `..`, symlink escapes, dotfiles or `.sdr`
/// segments. Returns the normalized path under the configured root.
///
/// The hidden check goes by name, so every folder under the root must be
/// spelled as its parent lists it (`list`, `files::list_names` outside
/// tests): on FAT, `ADDS~1` reaches `.adds` and `canonicalize` keeps the
/// short name.
pub(crate) fn validate_destination(
    folder: &str,
    roots: &[PathBuf],
    list: fn(&Path) -> io::Result<Vec<String>>,
) -> Result<PathBuf, (u16, String)> {
    let folder = folder.trim();
    if folder.is_empty() || folder.contains('\0') {
        return Err((400, "Choose a destination folder.".into()));
    }
    let raw = Path::new(folder);
    if !raw.is_absolute() || raw.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err((403, "Choose a folder inside your library.".into()));
    }
    let canon = match std::fs::canonicalize(raw) {
        Ok(c) => c,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err((404, "That folder doesn't exist.".into())),
        Err(_) => return Err((400, "Couldn't open that folder.".into())),
    };
    if !canon.is_dir() {
        return Err((400, "Choose a folder.".into()));
    }
    let roots = collections::distinct_roots(roots);
    for root in &roots {
        let Ok(canon_root) = std::fs::canonicalize(root) else { continue };
        let Ok(rel) = canon.strip_prefix(&canon_root) else { continue };
        if has_hidden_or_sidecar(rel) {
            return Err((403, "That folder isn't part of the library.".into()));
        }
        // Also check the lexical components under the root so a hidden symlink
        // pointing at a visible folder is refused too.
        let raw_rel = collections::normalize(raw).strip_prefix(root).ok().map(Path::to_path_buf);
        if raw_rel.as_deref().is_some_and(has_hidden_or_sidecar) {
            return Err((403, "That folder isn't part of the library.".into()));
        }
        let unlisted = |base: &Path, rel: &Path| -> io::Result<bool> {
            let mut dir = base.to_path_buf();
            for c in rel.components() {
                let name = c.as_os_str().to_string_lossy();
                if super::files::unlisted_alias(list, &dir, &name)? {
                    return Ok(true);
                }
                dir.push(c);
            }
            Ok(false)
        };
        let spelled = unlisted(&canon_root, rel).and_then(|canon_alias| match &raw_rel {
            Some(raw_rel) if !canon_alias => unlisted(root, raw_rel),
            _ => Ok(canon_alias),
        });
        match spelled {
            Ok(false) => {}
            Ok(true) => {
                log::info!("web app: refusing a destination not spelled as listed: {}", raw.display());
                return Err((400, "Use the folder's name as the library lists it.".into()));
            }
            Err(_) => return Err((400, "Couldn't open that folder.".into())),
        }
        return Ok(collections::normalize(&root.join(rel)));
    }
    Err((403, "Choose a folder inside your library.".into()))
}

fn has_hidden_or_sidecar(rel: &Path) -> bool {
    rel.components().any(|c| {
        let name = c.as_os_str().to_string_lossy();
        // FAT drops trailing dots and spaces: `Book.sdr.` is `Book.sdr`.
        name.starts_with('.') || name.trim_end_matches(['.', ' ']).to_ascii_lowercase().ends_with(".sdr")
    })
}

/// Checks that an uploaded book name is a safe filename of any [`BookFormat`]
/// (no path separators, dotfiles or control chars; Windows-reserved
/// punctuation is replaced so the Kindle stays readable over USB).
pub(crate) fn sanitize_book_name(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.starts_with('.')
        || trimmed.contains(['/', '\\'])
        || trimmed.chars().any(char::is_control)
    {
        return Err("Invalid file name.");
    }
    if !BookFormat::is_book(Path::new(trimmed)) {
        return Err(UNSUPPORTED_BOOK);
    }
    let cleaned: String = trimmed.chars().map(|c| if WINDOWS_UNSAFE.contains(&c) { '_' } else { c }).collect();
    let stem = crate::library::format::split_name(&cleaned).0.trim();
    if stem.is_empty() || stem.starts_with('.') || stem.to_ascii_lowercase().ends_with(".sdr") {
        return Err("Invalid file name.");
    }
    if cleaned.len() > MAX_FILENAME_BYTES {
        return Err("That file name is too long.");
    }
    Ok(cleaned)
}

fn root_labels(roots: &[PathBuf]) -> HashMap<PathBuf, String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for root in roots {
        *counts.entry(collections::name(root)).or_insert(0) += 1;
    }
    roots
        .iter()
        .map(|root| {
            let base = collections::name(root);
            let label = if counts.get(&base).copied().unwrap_or(0) > 1 {
                root.parent()
                    .map(collections::name)
                    .filter(|p| !p.is_empty() && p != "/")
                    .map_or_else(|| base.clone(), |p| format!("{p} / {base}"))
            } else {
                base
            };
            (root.clone(), label)
        })
        .collect()
}

fn rel_joined(rel: &Path) -> String {
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join(" / ")
}

fn folder_label(folder: &Path, roots: &[PathBuf]) -> String {
    let roots = collections::distinct_roots(roots);
    let labels = root_labels(&roots);
    for root in &roots {
        if let Ok(rel) = folder.strip_prefix(root) {
            let root_label = labels.get(root).cloned().unwrap_or_else(|| collections::name(root));
            if rel.as_os_str().is_empty() {
                return root_label;
            }
            let tail = rel_joined(rel);
            return if roots.len() == 1 { tail } else { format!("{root_label} / {tail}") };
        }
    }
    collections::name(folder)
}

/// The heading a folder's books are listed under, and whether they are
/// loose at the top of a library folder (the page lists those last).
fn group_label(folder: &Path, roots: &[PathBuf], l10n: L10n) -> (String, bool) {
    let roots = collections::distinct_roots(roots);
    let labels = root_labels(&roots);
    for root in &roots {
        if let Ok(rel) = folder.strip_prefix(root) {
            if rel.as_os_str().is_empty() {
                let label = if roots.len() == 1 {
                    l10n.t("web-books-group-loose").into_owned()
                } else {
                    let root = labels.get(root).cloned().unwrap_or_else(|| collections::name(root));
                    l10n.fmt("web-books-group-root-loose", &[("root", root.into())])
                };
                return (label, true);
            }
            let tail = rel_joined(rel);
            let label = if roots.len() == 1 {
                tail
            } else {
                format!("{} / {tail}", labels.get(root).cloned().unwrap_or_else(|| collections::name(root)))
            };
            return (label, false);
        }
    }
    (collections::name(folder), false)
}

fn activity_folder_label(folder: &Path, roots: &[PathBuf]) -> String {
    let roots = collections::distinct_roots(roots);
    if roots.iter().any(|r| r == folder) {
        let labels = root_labels(&roots);
        return labels.get(folder).cloned().unwrap_or_else(|| collections::name(folder));
    }
    collections::name(folder)
}

fn destination_folders(index: &LibraryIndex, roots: &[PathBuf]) -> (Option<PathBuf>, Vec<(PathBuf, String)>) {
    let roots = collections::distinct_roots(roots);
    let tree = Collections::from_index(index, &roots);
    let mut existing: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for root in &roots {
        if root.is_dir() && seen.insert(root.clone()) {
            existing.push(root.clone());
        }
    }
    // Where the books are; the first folder on a tie (max_by_key takes the
    // last), as in an empty library.
    let default_folder = existing
        .iter()
        .rev()
        .max_by_key(|root| tree.folders.get(*root).map_or(0, |f| f.count))
        .or_else(|| roots.first())
        .cloned();
    let mut subs: Vec<PathBuf> = tree.folders.keys().filter(|p| !seen.contains(*p) && p.is_dir()).cloned().collect();
    subs.sort_by_cached_key(|p| {
        let root_pos = roots.iter().position(|r| p.starts_with(r)).unwrap_or(usize::MAX);
        (root_pos, folder_label(p, &roots).to_lowercase(), p.clone())
    });
    let mut folders = Vec::new();
    for root in &existing {
        folders.push((root.clone(), folder_label(root, &roots)));
        for sub in subs.iter().filter(|p| p.starts_with(root)) {
            folders.push((sub.clone(), folder_label(sub, &roots)));
        }
    }
    (default_folder, folders)
}

/// The `annotation_id`s with a manifest, from one listing of `data/annotations/`.
fn annotation_manifests(store: &Store) -> HashSet<String> {
    let Ok(entries) = std::fs::read_dir(store.annotation_dir()) else { return HashSet::new() };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let id = name.to_str()?.strip_prefix("book-")?.strip_suffix(".json")?;
            Some(id.to_owned())
        })
        .collect()
}

/// How many highlights and notes a book's manifest lists (0 if it can't be read).
fn highlight_count(store: &Store, annotation_id: &str) -> usize {
    let path = store.annotation_dir().join(format!("book-{annotation_id}.json"));
    let Ok(bytes) = std::fs::read(path) else { return 0 };
    match serde_json::from_slice::<Manifest>(&bytes) {
        Ok(manifest) if manifest.version == 1 => manifest.records.len(),
        _ => 0,
    }
}

fn matches_query(book: &Book, filename: &str, group: &str, folded_query: &str) -> bool {
    let m = &book.metadata;
    [m.title.as_str(), m.authors.as_str(), m.series.as_str(), filename, group]
        .iter()
        .any(|field| search::fold(field).contains(folded_query))
}

fn book_json(
    book: &Book,
    folder: &Path,
    (group, loose): (&str, bool),
    filename: &str,
    state: Option<&BookState>,
    highlight_count: usize,
) -> Value {
    let finished = state.is_some_and(|s| s.finished);
    let progress = state.and_then(|s| {
        (s.finished || s.progress > 0 || s.last_opened > 0 || !s.position.0.is_empty())
            .then_some(s.progress.min(10000) / 100)
    });
    json!({
        "id": book.id,
        "title": book.metadata.title,
        "author": book.metadata.authors,
        "series": book.metadata.series,
        "filename": filename,
        "folder": folder.to_string_lossy(),
        "group": group,
        "loose": loose,
        "size": book.stamp.size,
        "progress": progress,
        "finished": finished,
        "rereading": finished && state.is_some_and(|s| s.rereading),
        "did_not_finish": !finished && state.is_some_and(|s| s.did_not_finish),
        "finished_at": state.filter(|s| s.finished && s.status_at > 0).map(|s| s.status_at),
        "has_highlights": highlight_count > 0,
        "highlight_count": highlight_count,
    })
}

#[cfg(test)]
mod tests;
