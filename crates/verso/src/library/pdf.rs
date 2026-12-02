//! PDF metadata for the library: the Info title and author through
//! `document::pdf`, which opens the file with a MuPDF context of its own on
//! the calling thread. The cover is page 1, drawn by `covers`.

use super::Metadata;
use crate::document::pdf;
use anyhow::Result;
use std::path::Path;

/// `Metadata::cover` of a PDF that opens: `covers` draws its page 1.
pub const COVER: &str = "page 1";

/// The PDF's metadata as written in it; the title may be empty. A
/// password-protected PDF is listed with nothing but its file name, and the
/// reader says why it doesn't open.
pub fn read_metadata(path: &Path) -> Result<Metadata> {
    let mut meta = Metadata { synopsis: Some(false), version: Metadata::VERSION, ..Metadata::default() };
    match pdf::info(path, "PDF") {
        Ok(info) => {
            (meta.title, meta.authors) = (info.title, info.authors);
            meta.cover = Some(COVER.into());
        }
        Err(e) if e.is::<pdf::PasswordProtected>() => {}
        Err(e) => return Err(e),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_from_info_or_the_file_name() -> Result<()> {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let text = read(&fixtures.join("text.pdf"))?;
        assert_eq!((text.title.as_str(), text.cover.as_deref()), ("A Quiet Test Book", Some(COVER)));
        assert_eq!(text.authors, "Verso Fixtures");
        // No Info title: the file name.
        let image = read(&fixtures.join("image.pdf"))?;
        assert_eq!((image.title.as_str(), image.cover.as_deref()), ("image", Some(COVER)));
        // Locked: listed by name, without a cover to draw.
        let locked = read(&fixtures.join("locked.pdf"))?;
        assert_eq!((locked.title.as_str(), locked.cover), ("locked", None));
        // Broken: an error, as for a broken EPUB.
        assert!(read(&fixtures.join("truncated.pdf")).is_err());
        Ok(())
    }
}
