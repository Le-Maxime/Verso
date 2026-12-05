//! TXT metadata: the title from the file name, the length and a language
//! sample from the decoded text. Never invokes crengine, which decodes the
//! text it shows with its own detection.
//!
//! The first [`PROBE`] bytes pick the encoding: a BOM (UTF-8, UTF-16 LE or
//! BE) decides; else valid UTF-8; else chardetng guesses (windows-1251,
//! KOI8-R and the like) and encoding_rs decodes. A NUL byte there without a
//! UTF-16 BOM means the file isn't text, and it fails like a broken EPUB.
//! The rest of the file streams through the same decoder.
use super::Metadata;
use super::language::{self, SAMPLE_LIMIT};
use anyhow::{Context, Result, ensure};
use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};
use std::io::Read;
use std::path::Path;

/// The start of the file that decides its encoding; also the read size.
const PROBE: usize = 64 * 1024;

/// The encoding of a file starting with `head`; `whole` when `head` is the
/// whole file. Fails for a NUL byte without a UTF-16 BOM.
fn encoding(head: &[u8], whole: bool) -> Result<&'static Encoding> {
    let bom = Encoding::for_bom(head).map(|(encoding, _)| encoding);
    if let Some(utf16) = bom.filter(|&e| e == UTF_16LE || e == UTF_16BE) {
        return Ok(utf16);
    }
    ensure!(!head.contains(&0), "not a text file");
    if let Some(bom) = bom {
        return Ok(bom);
    }
    // A probe can end inside a character; the whole file can't.
    let utf8 = match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(e) => !whole && e.error_len().is_none(),
    };
    if utf8 {
        return Ok(UTF_8);
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(head, whole);
    Ok(detector.guess(None, Utf8Detection::Deny))
}

/// Streams the file's decoded text to `visit` until it returns false.
fn decode(path: &Path, mut visit: impl FnMut(&str) -> bool) -> Result<()> {
    let mut file = std::fs::File::open(path)?;
    let mut chunk = Vec::with_capacity(PROBE);
    (&mut file).take(PROBE as u64).read_to_end(&mut chunk)?;
    let mut last = chunk.len() < PROBE;
    let mut decoder = encoding(&chunk, last)?.new_decoder_with_bom_removal();
    let mut text = String::new();
    loop {
        text.clear();
        text.reserve(decoder.max_utf8_buffer_length(chunk.len()).context("text chunk too large")?);
        // With room for the worst case, the whole chunk decodes at once.
        let _ = decoder.decode_to_string(&chunk, &mut text, last);
        if !visit(&text) || last {
            return Ok(());
        }
        chunk.clear();
        (&mut file).take(PROBE as u64).read_to_end(&mut chunk)?;
        last = chunk.len() < PROBE;
    }
}

/// The title (the file name without `.txt`), the length in text characters
/// (a run of whitespace as one, as `epub::TextCounter` counts) and the
/// language detected from the opening text. No authors, cover or synopsis.
pub fn read(path: &Path) -> Result<Metadata> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    Ok(Metadata { title: super::format::split_name(&name).0.to_owned(), ..read_metadata(path)? })
}

/// [`read`] without the title (an upload's `.part` file has the wrong name).
pub fn read_metadata(path: &Path) -> Result<Metadata> {
    let (mut length, mut space, mut sample) = (0u64, false, String::new());
    decode(path, |text| {
        for c in text.chars() {
            let blank = c.is_ascii_whitespace();
            if !(blank && space) {
                length += 1;
            }
            space = blank;
        }
        if sample.len() < SAMPLE_LIMIT {
            sample.push_str(text);
        }
        true
    })?;
    let detected = language::detect(&language::truncate(sample));
    Ok(Metadata {
        language: detected.trusted().unwrap_or_default().to_owned(),
        synopsis: Some(false),
        length: length.min(u32::MAX as u64) as u32,
        version: Metadata::VERSION,
        ..Metadata::default()
    })
}

/// At least the first `limit` bytes of the decoded text (all of it in a
/// shorter file), for language detection.
pub fn sample(path: &Path, limit: usize) -> Result<String> {
    let mut sample = String::new();
    decode(path, |text| {
        sample.push_str(text);
        sample.len() < limit
    })?;
    Ok(sample)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUSSIAN: &str = "Над городом медленно поднимался туман. Старый мост через реку помнил \
        ещё те времена, когда по нему ездили телеги, а мальчишки ловили рыбу прямо с перил. \
        Каждое утро бабушка открывала окно, слушала колокола и рассказывала внукам сказки \
        о хитрой лисе и добром медведе, который жил за рекой. ";

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> Result<std::path::PathBuf> {
        let path = dir.join(name);
        std::fs::write(&path, bytes)?;
        Ok(path)
    }

    #[test]
    fn decodes_by_bom_utf8_or_a_guess_and_refuses_nul() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let text = RUSSIAN.repeat(40);
        let encoded = |encoding: &'static Encoding| encoding.encode(&text).0.into_owned();
        let utf16 = |le: bool| -> Vec<u8> {
            let units = text.encode_utf16().flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() });
            (if le { vec![0xFF, 0xFE] } else { vec![0xFE, 0xFF] }).into_iter().chain(units).collect()
        };
        let cases: [(&str, Vec<u8>); 6] = [
            ("utf8.txt", text.as_bytes().to_vec()),
            ("utf8-bom.txt", [&[0xEF, 0xBB, 0xBF][..], text.as_bytes()].concat()),
            ("utf16le.txt", utf16(true)),
            ("utf16be.txt", utf16(false)),
            ("cp1251.txt", encoded(encoding_rs::WINDOWS_1251)),
            ("koi8r.txt", encoded(encoding_rs::KOI8_R)),
        ];
        for (name, bytes) in cases {
            let path = write(dir.path(), name, &bytes)?;
            let m = read(&path)?;
            assert_eq!((m.title.as_str(), m.language.as_str()), (&name[..name.len() - 4], "ru"), "{name}");
            assert!(m.authors.is_empty() && m.cover.is_none() && m.synopsis == Some(false), "{name}");
            assert!(sample(&path, 64)?.starts_with("Над городом"), "{name}");
            let expected = text.split_ascii_whitespace().map(|w| w.chars().count() + 1).sum::<usize>();
            assert_eq!(m.length as usize, expected, "{name}");
        }
        // The Phase 1 fixture: a windows-1251 Russian file.
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/russian.txt");
        assert_eq!(read(&fixture)?.language, "ru");
        // A NUL byte means it isn't text, unless a UTF-16 BOM says so.
        let binary = write(dir.path(), "binary.txt", b"PK\x03\x04\x00\x00 not text")?;
        assert!(read(&binary).is_err() && sample(&binary, 64).is_err());
        let bom_nul = write(dir.path(), "bom-nul.txt", b"\xEF\xBB\xBFtext\x00")?;
        assert!(read(&bom_nul).is_err());
        Ok(())
    }
}
