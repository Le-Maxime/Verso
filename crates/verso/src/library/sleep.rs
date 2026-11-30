//! Sleep pictures: the user's PNG and JPEG files in `verso/sleep/` (top
//! level only, dotfiles ignored), prepared once by the library worker into
//! `cache/sleep/<key>.png` at the panel's portrait size, colour mode and fit,
//! so going to sleep loads one small PNG and never decodes a photo.
//!
//! The key hashes the file's name, size and mtime with the size, fit and
//! colour mode it was made for: a change to any of them never matches an old
//! entry, and entries no picture needs are pruned at the end of a pass.
//! Pictures are decoded one at a time and resized before any colour or alpha
//! conversion, so the peak stays near one decoded picture. A picture that
//! fails is skipped, counted and logged once a session. Nothing happens while
//! Show is Book cover, and the cache is kept then.

use super::Stamp;
use super::covers::{self, CoverImage};
use super::sort::Natural;
use crate::gfx::{ColorMode, luma};
use crate::store::{SleepFit, SleepShow, Store};
use anyhow::{Context, Result, ensure};
use image::metadata::Orientation;
use image::{DynamicImage, GrayImage, ImageDecoder, ImageReader, RgbImage};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const VERSION: u8 = 1;
/// Photos are bigger than covers: up to this many pixels a side...
const MAX_SIDE: u32 = 8192;
/// ...and this many in all (a 24 MP phone photo).
const MAX_PIXELS: u64 = 24_000_000;
/// A decoded RGBA picture at the pixel limit, with room to spare.
const MAX_ALLOC: u64 = MAX_PIXELS * 4 + (4 << 20);

/// A picture ready to show: its file name and its prepared PNG.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ready {
    pub name: String,
    pub path: PathBuf,
}

/// What a pass found: the ready pictures in natural name order, and how many
/// files couldn't be used.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pictures {
    pub ready: Vec<Ready>,
    pub skipped: usize,
}

/// How a pass ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Show is Book cover, or the panel size is unknown: nothing was done.
    Off,
    /// Stopped before a picture, for other work; nothing was pruned.
    Interrupted,
    Done(Pictures),
}

/// The size, fit and colour mode pictures are prepared for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub width: u32,
    pub height: u32,
    pub fit: SleepFit,
    pub color: ColorMode,
}

/// The cache key of a picture file prepared for `target`.
pub fn key(name: &str, stamp: &Stamp, target: Target) -> String {
    let color = match target.color {
        ColorMode::Gray8 => "gray",
        ColorMode::Color32 => "color",
    };
    let value = (VERSION, name, stamp, target.width, target.height, target.fit, color);
    let bytes = serde_json::to_vec(&value).expect("serializable sleep picture key");
    format!("{:x}", Sha256::digest(bytes))
}

/// The worker's side: remembers the pictures that failed, so each is tried
/// and logged once a session.
#[derive(Default)]
pub struct Sleep {
    failed: HashSet<String>,
    /// Pictures decoded and written, for the log and tests.
    pub prepared: usize,
}

impl Sleep {
    /// Lists the folder, prepares new pictures and prunes unused entries.
    /// `interrupted` is asked before each picture is decoded.
    pub fn pass(&mut self, store: &Store, interrupted: &dyn Fn() -> bool) -> Outcome {
        let settings = store.settings();
        let (width, height) = store.panel();
        if settings.sleep_show == SleepShow::BookCover || width == 0 || height == 0 {
            return Outcome::Off;
        }
        let target = Target { width, height, fit: settings.sleep_fit, color: store.color_mode() };
        let cache = store.sleep_cache_dir();
        let mut pictures = Pictures::default();
        let mut keep = HashSet::new();
        for (name, path, stamp) in list(&store.sleep_dir()) {
            let key = key(&name, &stamp, target);
            let out = cache.join(format!("{key}.png"));
            keep.insert(format!("{key}.png"));
            if std::fs::metadata(&out).is_ok_and(|m| m.is_file() && m.len() > 0) {
                pictures.ready.push(Ready { name, path: out });
                continue;
            }
            if self.failed.contains(&key) {
                pictures.skipped += 1;
                continue;
            }
            if interrupted() {
                return Outcome::Interrupted;
            }
            let image = match prepare(&path, target) {
                Ok(image) => image,
                Err(e) => {
                    log::warn!("sleep picture {name:?} skipped: {e:#}");
                    self.failed.insert(key);
                    pictures.skipped += 1;
                    continue;
                }
            };
            if let Err(e) = covers::write_png(&out, &image) {
                // Not the picture's fault: tried again next pass.
                log::warn!("saving sleep picture {name:?}: {e:#}");
                pictures.skipped += 1;
                continue;
            }
            self.prepared += 1;
            pictures.ready.push(Ready { name, path: out });
        }
        prune(&cache, &keep);
        Outcome::Done(pictures)
    }
}

/// The folder's files, top level only and without dotfiles, in natural
/// order. A missing folder has none.
fn list(dir: &Path) -> Vec<(String, PathBuf, Stamp)> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let path = entry.path();
            let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
            let stamp = super::worker::stamp(&meta).ok()?;
            Some((name, path, stamp))
        })
        .collect();
    files.sort_by_cached_key(|(name, ..)| (Natural::new(name), name.clone()));
    files
}

/// Deletes prepared pictures (and interrupted writes) that `keep` doesn't
/// name; other files in the folder stay.
fn prune(cache: &Path, keep: &HashSet<String>) {
    for entry in std::fs::read_dir(cache).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if (name.ends_with(".png") || name.ends_with(".tmp"))
            && !keep.contains(&name)
            && let Err(e) = std::fs::remove_file(entry.path())
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("removing an unused sleep picture: {e}");
        }
    }
}

/// Decodes the picture at `path` and makes it `target`'s size and colour
/// mode: filling and cropped centred, or whole and centred on black.
pub fn prepare(path: &Path, target: Target) -> Result<CoverImage> {
    let file = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut reader = ImageReader::new(file).with_guessed_format()?;
    ensure!(
        matches!(reader.format(), Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)),
        "not a PNG or JPEG picture"
    );
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().context("picture too large or unreadable")?;
    let (w, h) = decoder.dimensions();
    ensure!(w > 0 && h > 0 && w as u64 * h as u64 <= MAX_PIXELS, "picture too large ({w}x{h})");
    // Phone photos are often stored sideways with an EXIF turn.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let image = DynamicImage::from_decoder(decoder)?;
    let turned = matches!(
        orientation,
        Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH
    );
    // Sizes as shown, after the turn.
    let (sw, sh) = if turned { (h, w) } else { (w, h) };
    let (tw, th) = match target.fit {
        SleepFit::Fill => covers::fill_size(sw, sh, target.width, target.height),
        SleepFit::Fit => fit_size(sw, sh, target.width, target.height),
    };
    let scaled = scale(image, if turned { (th, tw) } else { (tw, th) });
    let scaled = turn(scaled, orientation);
    let scaled = convert(scaled, target.color);
    Ok(match target.fit {
        SleepFit::Fill => crop_centred(scaled, target.width, target.height),
        SleepFit::Fit => letterbox(scaled, target.width, target.height),
    })
}

/// The size an `iw × ih` picture scales to so it fits inside `w × h`.
fn fit_size(iw: u32, ih: u32, w: u32, h: u32) -> (u32, u32) {
    let (iw, ih, w64, h64) = (iw as u64, ih as u64, w as u64, h as u64);
    if w64 * ih <= h64 * iw {
        (w, ((ih * w64 + iw / 2) / iw).clamp(1, h64) as u32)
    } else {
        (((iw * h64 + ih / 2) / ih).clamp(1, w64) as u32, h)
    }
}

/// The decoded picture at `(w, h)`. Gray and RGB pictures are resized as
/// they are; others go through RGBA and are put on black once small.
fn scale(image: DynamicImage, (w, h): (u32, u32)) -> CoverImage {
    match image {
        DynamicImage::ImageLuma8(img) => covers::resize(&CoverImage::Gray(img), w, h),
        DynamicImage::ImageRgb8(img) => covers::resize(&CoverImage::Rgb(img), w, h),
        other => {
            let rgba = match other {
                DynamicImage::ImageRgba8(img) => img,
                other => other.to_rgba8(),
            };
            let small = covers::resample_rgba(rgba.as_raw(), rgba.width(), rgba.height(), w, h);
            drop(rgba);
            let rgb = small
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| {
                    let a = p[3] as u32;
                    [p[0], p[1], p[2]].map(|c| ((c as u32 * a + 127) / 255) as u8)
                })
                .collect();
            CoverImage::Rgb(RgbImage::from_raw(w, h, rgb).expect("sized"))
        }
    }
}

/// Applies the EXIF turn to the small picture.
fn turn(image: CoverImage, orientation: Orientation) -> CoverImage {
    if orientation == Orientation::NoTransforms {
        return image;
    }
    let mut dynamic = match image {
        CoverImage::Gray(img) => DynamicImage::ImageLuma8(img),
        CoverImage::Rgb(img) => DynamicImage::ImageRgb8(img),
    };
    dynamic.apply_orientation(orientation);
    match dynamic {
        DynamicImage::ImageLuma8(img) => CoverImage::Gray(img),
        other => CoverImage::Rgb(other.into_rgb8()),
    }
}

fn convert(image: CoverImage, color: ColorMode) -> CoverImage {
    match (image, color) {
        (CoverImage::Rgb(img), ColorMode::Gray8) => {
            let (w, h) = img.dimensions();
            let gray = img.as_raw().as_chunks::<3>().0.iter().map(|p| luma(p[0], p[1], p[2])).collect();
            CoverImage::Gray(GrayImage::from_raw(w, h, gray).expect("sized"))
        }
        (CoverImage::Gray(img), ColorMode::Color32) => {
            let (w, h) = img.dimensions();
            let rgb = img.as_raw().iter().flat_map(|&g| [g, g, g]).collect();
            CoverImage::Rgb(RgbImage::from_raw(w, h, rgb).expect("sized"))
        }
        (image, _) => image,
    }
}

/// The centred `w × h` part of a picture that covers it.
fn crop_centred(image: CoverImage, w: u32, h: u32) -> CoverImage {
    if image.dimensions() == (w, h) {
        return image;
    }
    let (x, y) = ((image.width() - w) / 2, (image.height() - h) / 2);
    match image {
        CoverImage::Gray(img) => CoverImage::Gray(image::imageops::crop_imm(&img, x, y, w, h).to_image()),
        CoverImage::Rgb(img) => CoverImage::Rgb(image::imageops::crop_imm(&img, x, y, w, h).to_image()),
    }
}

/// The picture centred on a black `w × h` screen.
fn letterbox(image: CoverImage, w: u32, h: u32) -> CoverImage {
    if image.dimensions() == (w, h) {
        return image;
    }
    let (x, y) = ((w - image.width()) / 2, (h - image.height()) / 2);
    match image {
        CoverImage::Gray(img) => {
            let mut out = GrayImage::new(w, h);
            image::imageops::replace(&mut out, &img, x.into(), y.into());
            CoverImage::Gray(out)
        }
        CoverImage::Rgb(img) => {
            let mut out = RgbImage::new(w, h);
            image::imageops::replace(&mut out, &img, x.into(), y.into());
            CoverImage::Rgb(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::GenericImageView;

    const W: u32 = 30;
    const H: u32 = 40;

    fn store(dir: &Path, show: SleepShow) -> Store {
        let store = Store::at(dir.join("data")).with_panel((W, H));
        store.update_settings(|s| s.sleep_show = show).unwrap();
        std::fs::create_dir_all(store.sleep_dir()).unwrap();
        store
    }

    fn picture(store: &Store, name: &str, w: u32, h: u32) {
        GrayImage::from_pixel(w, h, image::Luma([255])).save(store.sleep_dir().join(name)).unwrap();
    }

    fn cached(store: &Store) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(store.sleep_cache_dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn done(outcome: Outcome) -> Pictures {
        match outcome {
            Outcome::Done(pictures) => pictures,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn fill_crops_to_the_screen_and_fit_letterboxes_on_black() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wide.png");
        // White, with a black stripe down the middle.
        GrayImage::from_fn(80, 20, |x, _| image::Luma([if (38..42).contains(&x) { 0 } else { 255 }]))
            .save(&path)
            .unwrap();
        for color in [ColorMode::Gray8, ColorMode::Color32] {
            let target = |fit| Target { width: W, height: H, fit, color };
            let gray = |image: &CoverImage, x, y| match image {
                CoverImage::Gray(img) => img.get_pixel(x, y)[0],
                CoverImage::Rgb(img) => luma(img.get_pixel(x, y)[0], img.get_pixel(x, y)[1], img.get_pixel(x, y)[2]),
            };
            let fill = prepare(&path, target(SleepFit::Fill)).unwrap();
            assert_eq!(fill.dimensions(), (W, H));
            assert_eq!(matches!(fill, CoverImage::Rgb(_)), color == ColorMode::Color32);
            // Scaled to 160x40 and cropped centred: the stripe stays in the middle.
            assert!(gray(&fill, W / 2, H / 2) < 64, "{color:?}");
            assert_eq!((gray(&fill, 0, 0), gray(&fill, W - 1, H - 1)), (255, 255));
            let fit = prepare(&path, target(SleepFit::Fit)).unwrap();
            assert_eq!(fit.dimensions(), (W, H));
            // 30x8, centred: black above and below, white beside the stripe.
            assert_eq!((gray(&fit, 0, 0), gray(&fit, W - 1, H - 1)), (0, 0));
            assert_eq!(gray(&fit, 2, H / 2), 255);
        }
    }

    #[test]
    fn changes_get_new_keys_old_entries_go_and_unchanged_passes_decode_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path(), SleepShow::Pictures);
        picture(&store, "10.png", 20, 20);
        picture(&store, "2.png", 20, 20);
        let mut sleep = Sleep::default();
        let first = done(sleep.pass(&store, &|| false));
        let names: Vec<_> = first.ready.iter().map(|r| r.name.as_str()).collect();
        assert_eq!((names, first.skipped, sleep.prepared), (vec!["2.png", "10.png"], 0, 2));
        assert_eq!(image::open(&first.ready[0].path).unwrap().dimensions(), (W, H));
        let before = cached(&store);
        assert_eq!(before.len(), 2);

        // Nothing changed: nothing decoded, nothing removed.
        let again = done(sleep.pass(&store, &|| false));
        assert_eq!((again, sleep.prepared, cached(&store)), (first.clone(), 2, before.clone()));

        // A changed picture.
        picture(&store, "2.png", 24, 20);
        done(sleep.pass(&store, &|| false));
        let after = cached(&store);
        assert_eq!((sleep.prepared, after.len()), (3, 2));
        assert!(after.contains(&before[0]) != after.contains(&before[1]), "one old entry went: {after:?}");

        // A changed fit, then colour mode: every entry is new.
        store.update_settings(|s| s.sleep_fit = SleepFit::Fit).unwrap();
        for store in [store.clone(), store.clone().with_color(ColorMode::Color32)] {
            let before = cached(&store);
            let prepared = sleep.prepared;
            done(sleep.pass(&store, &|| false));
            let after = cached(&store);
            assert_eq!((sleep.prepared - prepared, after.len()), (2, 2));
            assert!(after.iter().all(|k| !before.contains(k)), "{before:?} {after:?}");
        }
    }

    #[test]
    fn bad_files_are_skipped_and_counted_and_dotfiles_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path(), SleepShow::CoverWhileReading);
        let folder = store.sleep_dir();
        picture(&store, "good.jpg", 10, 10);
        picture(&store, "huge.png", MAX_SIDE + 1, 1);
        std::fs::write(folder.join("corrupt.jpg"), b"\xff\xd8\xff\xe0 not really a jpeg").unwrap();
        std::fs::write(folder.join("notes.txt"), "not a picture").unwrap();
        // macOS leaves these beside every copied file.
        std::fs::write(folder.join("._good.jpg"), "resource fork").unwrap();
        picture(&store, ".hidden.png", 10, 10);
        std::fs::create_dir(folder.join("nested")).unwrap();
        picture(&store, "nested/inside.png", 10, 10);
        let mut sleep = Sleep::default();
        let pictures = done(sleep.pass(&store, &|| false));
        assert_eq!(pictures.ready.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["good.jpg"]);
        assert_eq!((pictures.skipped, sleep.prepared), (3, 1));
        // Failures aren't tried again this session, but still count.
        let failed = sleep.failed.len();
        assert_eq!(done(sleep.pass(&store, &|| false)).skipped, 3);
        assert_eq!(sleep.failed.len(), failed);
    }

    #[test]
    fn book_cover_does_nothing_and_keeps_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path(), SleepShow::Pictures);
        picture(&store, "a.png", 10, 10);
        let mut sleep = Sleep::default();
        done(sleep.pass(&store, &|| false));
        let before = cached(&store);
        store.update_settings(|s| s.sleep_show = SleepShow::BookCover).unwrap();
        picture(&store, "b.png", 10, 10);
        std::fs::remove_file(store.sleep_dir().join("a.png")).unwrap();
        assert_eq!(sleep.pass(&store, &|| false), Outcome::Off);
        assert_eq!((sleep.prepared, cached(&store)), (1, before));
        // An interrupted pass prunes nothing either.
        store.update_settings(|s| s.sleep_show = SleepShow::Pictures).unwrap();
        assert_eq!(sleep.pass(&store, &|| true), Outcome::Interrupted);
        assert_eq!(cached(&store).len(), 1);
    }
}
