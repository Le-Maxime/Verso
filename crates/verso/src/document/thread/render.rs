//! The open book (`Book`: `doc`, `cre`, `here`, `pdf_view`), drawing
//! a page with its highlights (`render`) and decoding a pressed image
//! (`image_reply`).
use super::*;

/// Decodes the image `request` asks for; None when it was pressed in
/// another layout (its page and rectangles are gone).
pub(in crate::document) fn image_reply(
    doc: Option<&mut CreDocument>,
    generation: u64,
    request: ImageRequest,
    color: ColorMode,
) -> Option<Reply> {
    let d = doc.filter(|_| request.generation == generation)?;
    let result = d.image(request.page, request.image, color).map_err(|e| format!("{e:#}"));
    Some(Reply::Image { request, result })
}
/// The open book: crengine for books, MuPDF for PDFs. Text tools
/// (selection, links, highlights) only work in `Cre`.
pub(super) enum Book {
    Cre(CreDocument),
    Pdf(Box<PdfDocument>),
}
impl Book {
    pub(super) fn doc(&mut self) -> &mut dyn Document {
        match self {
            Book::Cre(d) => d,
            Book::Pdf(d) => d.as_mut(),
        }
    }
    pub(super) fn cre(&mut self) -> Option<&mut CreDocument> {
        match self {
            Book::Cre(d) => Some(d),
            Book::Pdf(_) => None,
        }
    }
    /// The current page and part.
    pub(super) fn here(&mut self) -> (usize, usize) {
        match self {
            Book::Cre(d) => (d.current_page(), 0),
            Book::Pdf(d) => d.here(),
        }
    }
    pub(super) fn pdf_view(&self) -> Option<PdfView> {
        match self {
            Book::Cre(_) => None,
            Book::Pdf(d) => Some(d.view().clone()),
        }
    }
}
/// Draws the page and part `at`, or where the engine is when None (a
/// preview in partial layout, which must not move the engine's anchor).
#[allow(clippy::too_many_arguments)]
pub(super) fn render(
    d: &mut Book,
    generation: u64,
    at: Option<(usize, usize)>,
    (w, h): (u32, u32),
    color: ColorMode,
    pool: &Arc<PixelPool>,
    revision: u64,
    annotations: &[Annotation],
    dark: bool,
) -> Result<Arc<Page>> {
    let started = std::time::Instant::now();
    match (&mut *d, at) {
        (Book::Cre(d), Some((number, _))) => {
            let last = d.page_count().saturating_sub(1);
            d.go_to_page(number.min(last));
        }
        (Book::Pdf(d), Some((number, part))) => d.go_to(number, part),
        (_, None) => {}
    }
    let mut pixels = pool.take();
    match color {
        ColorMode::Gray8 => d.doc().draw(pixels.as_mut_slice(), w as usize, dark)?,
        ColorMode::Color32 => d.doc().draw_rgba(pixels.as_mut_slice(), w as usize * 4, dark)?,
    }
    let info = d.doc().page_info()?;
    let (part, parts) = match d {
        Book::Cre(_) => (0, 1),
        Book::Pdf(d) => d.part(),
    };
    let contrast = d.doc().contrast();
    let (geometry, painted) = match d.cre().filter(|_| !annotations.is_empty()) {
        None => (Vec::new(), Vec::new()),
        Some(d) => {
            let mut geometry = Vec::new();
            let mut styles = Vec::new();
            let mut lines = Vec::new();
            let mut geometry_cache =
                std::collections::HashMap::<(&str, &str, bool), (Vec<Rect>, Vec<Option<TextLine>>)>::new();
            for index in d.annotation_page(info.page) {
                let Some(a) = annotations.get(index).filter(|a| a.kind == Kind::Highlight) else { continue };
                let number = annotations[..index].iter().filter(|a| a.kind == Kind::Highlight).count();
                // Only underlines and strikethroughs need text lines; fills skip
                // that work in crengine.
                let lined = a.style != Style::Highlight;
                let key = (a.range.start.0.as_str(), a.range.end.0.as_str(), lined);
                let (rects, text) = if let Some(cached) = geometry_cache.get(&key) {
                    cached.clone()
                } else {
                    let Some(selection) =
                        d.select(info.page, &SelectionQuery::Geometry(a.range.clone())).ok().flatten()
                    else {
                        continue;
                    };
                    let resolved = (selection.rects, if lined { d.selection_lines() } else { Vec::new() });
                    geometry_cache.insert(key, resolved.clone());
                    resolved
                };
                geometry.push((number, rects));
                styles.push((a.style, a.color));
                lines.push(text);
            }
            let marks = geometry.iter().zip(&styles).zip(&lines).flat_map(|(((_, rects), &key), text)| {
                rects.iter().enumerate().map(move |(i, &r)| (key, r, text.get(i).copied().flatten()))
            });
            let painted = Paint::prepare(marks, &pixels, (w, h), color, dark);
            log::debug!(
                "annotation geometry: page={} revision={} ranges={} rects={}",
                info.page,
                revision,
                geometry.len(),
                geometry.iter().map(|(_, r)| r.len()).sum::<usize>()
            );
            (geometry, painted)
        }
    };
    let page = Page {
        generation,
        number: info.page,
        part,
        parts,
        color,
        pixels,
        position: info.position,
        progress: info.progress,
        offset: info.offset,
        images: info.has_images,
        annotation_revision: revision,
        contrast,
        dark,
        painted,
        annotations: geometry,
        links: info.links,
        image_rects: info.images,
    };
    if parts > 1 {
        log::info!("page {} part {}/{} rendered in {:?}", page.number + 1, part + 1, parts, started.elapsed());
    } else {
        log::info!("page {} rendered in {:?}", page.number + 1, started.elapsed());
    }
    Ok(Arc::new(page))
}
