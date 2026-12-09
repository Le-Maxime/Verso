//! StarDict field framing. Markup never loads resources or executes scripts.
use super::{Block, BlockKind, markup};
use anyhow::{Context, Result, ensure};
use std::borrow::Cow;

/// The most blocks one lookup shows. Gaps and short fields cost a block each
/// but almost no text, so the text limit alone would let a crafted entry
/// (`ma\0` repeated) become hundreds of thousands of blocks.
pub const MAX_BLOCKS: usize = 8192;

/// Formats one entry's fields. It stops after one block past
/// [`MAX_BLOCKS`], so the caller can tell that some were dropped.
pub fn definition(mut data: &[u8], sequence: &str) -> Result<Vec<Block>> {
    let mut output = Vec::new();
    let mut first_k = true;
    let mut fields = sequence.bytes().peekable();
    loop {
        let (kind, last) = if sequence.is_empty() {
            if data.is_empty() {
                break;
            }
            let k = data[0];
            data = &data[1..];
            (k, false)
        } else {
            let Some(k) = fields.next() else {
                break;
            };
            (k, fields.peek().is_none())
        };
        ensure!(kind.is_ascii_alphabetic(), "Invalid definition field type");
        let (field, remaining) = if last {
            (data, &[][..])
        } else if kind.is_ascii_uppercase() {
            let size = u32::from_be_bytes(data.get(..4).context("Truncated binary field")?.try_into()?) as usize;
            let end = 4usize.checked_add(size).context("Field size overflow")?;
            (data.get(4..end).context("Truncated binary field")?, data.get(end..).context("Truncated field")?)
        } else {
            let end = data.iter().position(|b| *b == 0).context("Unterminated text field")?;
            (&data[..end], &data[end + 1..])
        };
        data = remaining;
        if matches!(kind, b'm' | b't' | b'y' | b'h' | b'x' | b'g') {
            let source = std::str::from_utf8(field)?;
            let blocks = markup::parse_field(source, kind, &mut first_k);
            if !output.is_empty() && !blocks.is_empty() {
                output.push(Block { kind: BlockKind::Gap, ..Block::plain("") });
            }
            output.extend(blocks);
            if output.len() > MAX_BLOCKS {
                output.truncate(MAX_BLOCKS + 1);
                markup::normalize(&mut output);
                return Ok(output);
            }
        }
    }
    ensure!(data.is_empty(), "Trailing definition data");
    if output.is_empty() {
        return Ok(vec![Block::plain("This entry has no supported text definition.")]);
    }
    markup::normalize(&mut output);
    Ok(output)
}
/// Decodes character references. A `&` without a `;` before the next space,
/// `<` or `&` (as in `AT&T`) stays as it is.
pub(crate) fn entities(source: &str) -> Cow<'_, str> {
    if !source.contains('&') {
        return Cow::Borrowed(source);
    }
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest
            .char_indices()
            .skip(1)
            .take_while(|&(i, c)| i < 64 && !c.is_whitespace() && c != '<' && c != '&')
            .find_map(|(i, c)| (c == ';').then_some(i));
        if let Some(end) = end {
            let entity = &rest[..=end];
            match quick_xml::escape::unescape(entity) {
                Ok(decoded) => out.push_str(&decoded),
                Err(_) => out.push_str(super::entities::additional(&entity[1..entity.len() - 1]).unwrap_or(entity)),
            }
            rest = &rest[end + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plain(data: &[u8], sequence: &str) -> Result<String> {
        Ok(definition(data, sequence)?.iter().map(|b| b.text.as_str()).collect::<Vec<_>>().join("\n"))
    }
    #[test]
    fn framing_entities_and_errors() -> Result<()> {
        assert_eq!(plain(b"<p>A &eacute; &amp; &#x416;</p><p>B<br>C</p><script>bad()</script>", "h")?, "A é & Ж\nB\nC");
        assert_eq!(plain(b"a\n\nb &lt;c&gt; &unknown;", "m")?, "a\n\nb <c> &unknown;");
        assert_eq!(plain(b"AT&T &amp; 1 & 2&lt;", "m")?, "AT&T & 1 & 2<");
        assert_eq!(plain(b"mmeaning\0h<p>other</p>\0W\0\0\0\x02ab", "")?, "meaning\n\nother");
        assert_eq!(plain(b"phonetic\0meaning", "tm")?, "phonetic\n\nmeaning");
        assert_eq!(plain(b"\0\0\0\x02abword", "Wm")?, "word");
        assert_eq!(plain(b"W\0\0\0\x02ab", "")?, "This entry has no supported text definition.");
        assert_eq!(plain(b"ab", "W")?, "This entry has no supported text definition.");
        for (data, sequence) in [
            (b"hnot terminated".as_slice(), ""),
            (b"W\xff\xff\xff\xffbad", ""),
            (b"\xff", "m"),
            (b"", "Wm"),
            (b"!", ""),
        ] {
            assert!(definition(data, sequence).is_err(), "{data:?}, {sequence}");
        }
        assert_eq!(plain(b"<k>first</k><blockquote>one</blockquote>\0<k>later</k>two", "xx")?, "one\n\nlater\ntwo");
        Ok(())
    }
}
