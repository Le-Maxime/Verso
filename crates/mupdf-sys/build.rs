//! Builds MuPDF from the third_party/mupdf submodule with the cc crate, PDF
//! and CBZ (comics) only, plus Verso's C interface over it (shim/), and
//! libwebp's decoder from third_party/libwebp for WebP comic pages.
//!
//! One copy of each shared library: zlib, FreeType, HarfBuzz and
//! libjpeg-turbo come from crengine-sys (which exports their include paths as
//! DEP_CRENGINE_INCLUDE), the way MuPDF's USE_SYSTEM_* builds use a system's.
//! Only jbig2dec and openjpeg, which crengine lacks, come from MuPDF's own
//! thirdparty/. MUPDF_FIXES patches copies of a few MuPDF files in OUT_DIR,
//! compiled instead of the originals. Everything else MuPDF can include (lcms2, mujs, gumbo,
//! brotli, OCR, barcodes, the other document formats and writers, CJK and
//! Noto fonts) is configured out by the defines in config().

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const LIBS: &[&str] =
    &["verso_mupdf_shim", "verso_mupdf", "verso_mupdf_jbig2", "verso_mupdf_openjpeg", "verso_mupdf_webp"];

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let mu = manifest.join("../../third_party/mupdf").canonicalize().expect("third_party/mupdf missing");
    let webp = manifest.join("../../third_party/libwebp").canonicalize().expect("third_party/libwebp missing");
    let arm = env::var("CARGO_CFG_TARGET_ARCH").unwrap() == "arm";
    let shared: Vec<PathBuf> =
        env::split_paths(&env::var_os("DEP_CRENGINE_INCLUDE").expect("crengine-sys exports its include paths"))
            .collect();
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());

    println!("cargo:rerun-if-env-changed=VERSO_NATIVE_CACHE");
    println!("cargo:rerun-if-changed=shim");
    for dir in ["", "thirdparty/jbig2dec", "thirdparty/openjpeg"] {
        // Rebuild when a submodule moves to another commit.
        println!("cargo:rerun-if-changed={}", mu.join(dir).join(".git").display());
    }
    println!("cargo:rerun-if-changed={}", webp.join(".git").display());
    assert!(
        webp.join("src/dec/webp_dec.c").is_file(),
        "third_party/libwebp is missing; run `git submodule update --init --depth 1 third_party/libwebp`"
    );
    for (what, probe) in [
        ("third_party/mupdf", "source/fitz/context.c"),
        ("MuPDF's thirdparty/jbig2dec", "thirdparty/jbig2dec/jbig2.c"),
        ("MuPDF's thirdparty/openjpeg", "thirdparty/openjpeg/src/lib/openjp2/j2k.c"),
    ] {
        assert!(
            mu.join(probe).is_file(),
            "{what} is missing; run `git -C third_party/mupdf submodule update --init --depth 1 thirdparty/jbig2dec thirdparty/openjpeg`"
        );
    }

    // -Os: on the PW6, pages drew as fast as at -O3 (the hot loops are mostly
    // in crengine-sys's zlib and FreeType) and the binary is 218 KB smaller.
    // Cache the shim separately from MuPDF and its codecs so shim edits don't
    // rebuild the whole library.
    let shim_cache = native_cache_entry("shim-v1", &manifest, &mu, &webp, &shared, arm, &["build.rs", "shim"]);
    let mupdf_cache = native_cache_entry("mupdf-v2", &manifest, &mu, &webp, &shared, arm, &["build.rs"]);
    let shim_hit = shim_cache.as_ref().is_some_and(|e| restore_cached_libs(e, &out, &LIBS[..1]));
    let mupdf_hit = mupdf_cache.as_ref().is_some_and(|e| restore_cached_libs(e, &out, &LIBS[1..]));
    if shim_hit && mupdf_hit {
        emit_link_directives(&out);
        return;
    }

    let c = |b: &mut cc::Build| {
        b.warnings(false)
            .opt_level_str("s")
            .cargo_metadata(false)
            .define("NDEBUG", None)
            .flag_if_supported("-fvisibility=hidden");
        if arm {
            b.flag("-mcpu=cortex-a9");
        }
    };

    let mupdf_build = || {
        let mut b = cc::Build::new();
        c(&mut b);
        config(&mut b);
        b.include(manifest.join("shim")).include(mu.join("include")).include(mu.join("thirdparty/jbig2dec"));
        b.include(mu.join("thirdparty/openjpeg/src/lib/openjp2")).include(webp.join("src"));
        for dir in &shared {
            b.include(dir);
        }
        b
    };

    if !shim_hit {
        let mut b = mupdf_build();
        b.file(manifest.join("shim/verso_mupdf.c"));
        b.compile("verso_mupdf_shim");
        if let Some(ref entry) = shim_cache {
            save_cached_libs(entry, &out, &LIBS[..1]);
        }
    }

    if !mupdf_hit {
        let mut b = mupdf_build();
        let fixed = apply_fixes(&mu, &out.join("mupdf-fixes"));
        for (original, _) in &fixed {
            // The copy's own #include "x-imp.h" still finds the original's neighbours.
            b.flag(format!("-iquote{}", original.parent().unwrap().display()));
        }
        for dir in ["source/fitz", "source/pdf", "source/cbz"] {
            for file in sources(&mu.join(dir), "c") {
                // muimg.c is the single-image document handler (FZ_ENABLE_IMG, off).
                if file.ends_with("muimg.c") {
                    continue;
                }
                b.file(fixed.iter().find(|(o, _)| *o == file).map_or(&file, |(_, copy)| copy));
            }
        }
        // The base 14 fonts, as C arrays checked into MuPDF's repository.
        b.files(sources(&mu.join("generated/resources/fonts/urw"), "c"));
        b.compile("verso_mupdf");

        // jbig2dec and openjpeg, with the settings MuPDF's Makelists uses.
        let mut t = cc::Build::new();
        c(&mut t);
        config(&mut t);
        let jbig2 = mu.join("thirdparty/jbig2dec");
        t.files(JBIG2DEC.iter().map(|f| jbig2.join(f)))
            .include(mu.join("include"))
            .include(&jbig2)
            .define("HAVE_STDINT_H", None)
            .define("JBIG_EXTERNAL_MEMENTO_H", "\"mupdf/memento.h\"");
        t.compile("verso_mupdf_jbig2");

        let mut o = cc::Build::new();
        c(&mut o);
        config(&mut o);
        let opj = mu.join("thirdparty/openjpeg/src/lib/openjp2");
        // No opj_malloc.c: MuPDF's load-jpx.c provides the allocator.
        o.files(OPENJPEG.iter().map(|f| opj.join(f))).include(&opj).define("MUTEX_pthread", "0");
        o.compile("verso_mupdf_openjpeg");

        // libwebp's decoder, at -O2: unlike MuPDF's own code it is a hot loop.
        // WEBP_USE_THREAD only makes its one-time DSP setup thread-safe (decoding
        // stays on the calling thread); NEON comes from -mcpu=cortex-a9.
        let mut w = cc::Build::new();
        c(&mut w);
        w.opt_level(2).include(&webp).define("WEBP_USE_THREAD", None);
        w.files(WEBP.iter().map(|f| webp.join("src").join(f)));
        w.compile("verso_mupdf_webp");

        if let Some(ref entry) = mupdf_cache {
            save_cached_libs(entry, &out, &LIBS[1..]);
        }
    }
    emit_link_directives(&out);
}

fn emit_link_directives(out: &Path) {
    println!("cargo:rustc-link-search=native={}", out.display());
    // A library comes before the ones it uses; crengine-sys's come after these.
    for lib in LIBS {
        println!("cargo:rustc-link-lib=static={lib}");
    }
}

/// MuPDF's configuration (include/mupdf/fitz/config.h), the same for every
/// file that includes its headers: some structs depend on it.
fn config(b: &mut cc::Build) {
    for d in [
        // PDF and CBZ (comics: ZIP and TAR archives of images) only: no other
        // document formats, no HTML engine.
        "FZ_ENABLE_XPS",
        "FZ_ENABLE_SVG",
        "FZ_ENABLE_IMG",
        "FZ_ENABLE_HTML",
        "FZ_ENABLE_MD",
        "FZ_ENABLE_EPUB",
        "FZ_ENABLE_FB2",
        "FZ_ENABLE_MOBI",
        "FZ_ENABLE_TXT",
        "FZ_ENABLE_OFFICE",
        "FZ_ENABLE_HTML_ENGINE",
        "FZ_ENABLE_HYPHEN",
        // No writers beyond what PDF itself needs.
        "FZ_ENABLE_OCR_OUTPUT",
        "FZ_ENABLE_DOCX_OUTPUT",
        "FZ_ENABLE_ODT_OUTPUT",
        // No lcms2, mujs, brotli, barcodes; no overprint simulation.
        "FZ_ENABLE_ICC",
        "FZ_ENABLE_JS",
        "FZ_ENABLE_BROTLI",
        "FZ_ENABLE_BARCODE",
        "FZ_ENABLE_SPOT_RENDERING",
    ] {
        b.define(d, "0");
    }
    // Fonts: the base 14 only. NO_CJK also leaves out the CJK CMaps.
    for d in ["TOFU", "TOFU_CJK", "TOFU_SIL", "NO_CJK"] {
        b.define(d, None);
    }
    // libjpeg-turbo from crengine-sys, with its own allocator.
    b.define("SHARE_JPEG", None);
    b.define("OPJ_STATIC", None).define("OPJ_HAVE_INTTYPES_H", None).define("OPJ_HAVE_STDINT_H", None);
}

/// Small fixes to MuPDF: (file, text to find, replacement). Each must match
/// exactly once.
const MUPDF_FIXES: &[(&str, &str, &str)] = &[
    // WebP pages in comics: MuPDF has no WebP decoder; the shim's
    // vm_new_webp_image() wraps libwebp in a custom fz_image.
    ("source/cbz/mucbz.c", "\t\".wdp\",\n", "\t\".wdp\",\n\t\".webp\",\n"),
    (
        "source/fitz/image.c",
        "fz_image *\nfz_new_image_from_buffer(fz_context *ctx, fz_buffer *buffer)\n{",
        "fz_image *vm_new_webp_image(fz_context *ctx, fz_buffer *buffer);\n\nfz_image *\nfz_new_image_from_buffer(fz_context *ctx, fz_buffer *buffer)\n{",
    ),
    (
        "source/fitz/image.c",
        "\ttype = fz_recognize_image_format(ctx, buf);\n",
        "\tif (len >= 12 && !memcmp(buf, \"RIFF\", 4) && !memcmp(buf + 8, \"WEBP\", 4))\n\t\treturn vm_new_webp_image(ctx, buffer);\n\ttype = fz_recognize_image_format(ctx, buf);\n",
    ),
];

/// Writes the files MUPDF_FIXES changes, fixed, under dir; returns each
/// (original, fixed copy).
fn apply_fixes(mu: &Path, dir: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (file, from, to) in MUPDF_FIXES {
        let original = mu.join(file);
        let copy = dir.join(file);
        let text = match done.iter().find(|(o, _)| *o == original) {
            Some((_, c)) => fs::read_to_string(c).unwrap(),
            None => {
                done.push((original.clone(), copy.clone()));
                fs::read_to_string(&original).unwrap()
            }
        };
        assert_eq!(text.matches(from).count(), 1, "MuPDF fix no longer applies to {file}: {from:?}");
        fs::create_dir_all(copy.parent().unwrap()).unwrap();
        fs::write(&copy, text.replace(from, to)).unwrap();
    }
    done
}

/// Every file in dir with extension ext, sorted (how MuPDF's Makefile picks
/// its sources).
fn sources(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == ext))
        .collect();
    v.sort();
    v
}

const JBIG2DEC: &[&str] = &[
    "jbig2.c",
    "jbig2_arith.c",
    "jbig2_arith_iaid.c",
    "jbig2_arith_int.c",
    "jbig2_generic.c",
    "jbig2_halftone.c",
    "jbig2_huffman.c",
    "jbig2_hufftab.c",
    "jbig2_image.c",
    "jbig2_mmr.c",
    "jbig2_page.c",
    "jbig2_refinement.c",
    "jbig2_segment.c",
    "jbig2_symbol_dict.c",
    "jbig2_text.c",
];

/// libwebp's decoder (makefile.unix's LIBWEBPDECODER_OBJS, without the MIPS
/// files), under src/.
const WEBP: &[&str] = &[
    "dec/alpha_dec.c",
    "dec/buffer_dec.c",
    "dec/frame_dec.c",
    "dec/idec_dec.c",
    "dec/io_dec.c",
    "dec/quant_dec.c",
    "dec/tree_dec.c",
    "dec/vp8_dec.c",
    "dec/vp8l_dec.c",
    "dec/webp_dec.c",
    "dsp/alpha_processing.c",
    "dsp/alpha_processing_neon.c",
    "dsp/alpha_processing_sse2.c",
    "dsp/alpha_processing_sse41.c",
    "dsp/cpu.c",
    "dsp/dec.c",
    "dsp/dec_clip_tables.c",
    "dsp/dec_neon.c",
    "dsp/dec_sse2.c",
    "dsp/dec_sse41.c",
    "dsp/filters.c",
    "dsp/filters_neon.c",
    "dsp/filters_sse2.c",
    "dsp/lossless.c",
    "dsp/lossless_neon.c",
    "dsp/lossless_sse2.c",
    "dsp/lossless_sse41.c",
    "dsp/rescaler.c",
    "dsp/rescaler_neon.c",
    "dsp/rescaler_sse2.c",
    "dsp/upsampling.c",
    "dsp/upsampling_neon.c",
    "dsp/upsampling_sse2.c",
    "dsp/upsampling_sse41.c",
    "dsp/yuv.c",
    "dsp/yuv_neon.c",
    "dsp/yuv_sse2.c",
    "dsp/yuv_sse41.c",
    "utils/bit_reader_utils.c",
    "utils/color_cache_utils.c",
    "utils/filters_utils.c",
    "utils/huffman_utils.c",
    "utils/palette.c",
    "utils/quant_levels_dec_utils.c",
    "utils/random_utils.c",
    "utils/rescaler_utils.c",
    "utils/thread_utils.c",
    "utils/utils.c",
];

const OPENJPEG: &[&str] = &[
    "bio.c",
    "cio.c",
    "dwt.c",
    "event.c",
    "function_list.c",
    "ht_dec.c",
    "image.c",
    "invert.c",
    "j2k.c",
    "jp2.c",
    "mct.c",
    "mqc.c",
    "openjpeg.c",
    "pi.c",
    "sparse_array.c",
    "t1.c",
    "t2.c",
    "tcd.c",
    "tgt.c",
    "thread.c",
];

/// Content-addressed cache directory under VERSO_NATIVE_CACHE so CI can reuse
/// the compiled archives when the submodules and build inputs are unchanged
/// (as in crengine-sys).
fn native_cache_entry(
    kind: &str,
    manifest: &Path,
    mu: &Path,
    webp: &Path,
    shared: &[PathBuf],
    arm: bool,
    trees: &[&str],
) -> Option<PathBuf> {
    let root = env::var_os("VERSO_NATIVE_CACHE").filter(|v| !v.is_empty())?;
    let target = env::var("TARGET").ok()?;
    let opt = env::var("OPT_LEVEL").ok()?;
    let debug = env::var("DEBUG").ok()?;

    let mut h = Fnv128::new();
    h.field(kind.as_bytes());
    h.field(target.as_bytes());
    h.field(opt.as_bytes());
    h.field(debug.as_bytes());
    h.field(env::var("PROFILE").unwrap_or_default().as_bytes());
    for var in ["CFLAGS", "TARGET_CFLAGS", "ZIG_VERSION"] {
        h.field(var.as_bytes());
        h.field(env::var(var).unwrap_or_default().as_bytes());
    }
    let compiler = cc::Build::new().get_compiler();
    if let Some(name) = compiler.path().file_name() {
        h.field(name.to_string_lossy().as_bytes());
    }
    let ver = compiler.to_command().arg("--version").output().ok()?;
    if !ver.status.success() {
        return None;
    }
    h.field(&ver.stdout);
    h.field(&ver.stderr);
    if arm && let Ok(out) = Command::new("zig").arg("version").output() {
        h.field(&out.stdout);
    }
    // MuPDF, its two libraries, libwebp, and the headers of crengine-sys's.
    let repos = [mu.to_path_buf(), mu.join("thirdparty/jbig2dec"), mu.join("thirdparty/openjpeg"), webp.to_path_buf()];
    let third_party = mu.parent()?;
    for dir in repos.iter().chain(shared) {
        // In a submodule: its commit. Elsewhere (crengine-sys's config): its files.
        if dir.starts_with(third_party) {
            let head = Command::new("git").args(["-C", dir.to_str()?, "rev-parse", "HEAD"]).output().ok()?;
            if !head.status.success() {
                return None;
            }
            h.field(&head.stdout);
        } else {
            hash_tree(&mut h, dir, dir)?;
        }
    }
    for rel in trees {
        hash_tree(&mut h, manifest, &manifest.join(rel))?;
    }
    Some(PathBuf::from(root).join("mupdf-sys").join(kind).join(format!("{target}-O{opt}-d{debug}-{}", h.finish_hex())))
}

fn restore_cached_libs(entry: &Path, out: &Path, libs: &[&str]) -> bool {
    if !entry.join(".complete").is_file() || libs.iter().any(|lib| !entry.join(format!("lib{lib}.a")).is_file()) {
        return false;
    }
    libs.iter().all(|lib| {
        let name = format!("lib{lib}.a");
        let (src, dst) = (entry.join(&name), out.join(&name));
        let _ = fs::remove_file(&dst);
        fs::hard_link(&src, &dst).is_ok() || fs::copy(&src, &dst).is_ok()
    })
}

fn save_cached_libs(entry: &Path, out: &Path, libs: &[&str]) {
    if fs::create_dir_all(entry).is_err() {
        return;
    }
    let pid = std::process::id();
    for lib in libs {
        let name = format!("lib{lib}.a");
        let tmp = entry.join(format!("{name}.tmp.{pid}"));
        if fs::copy(out.join(&name), &tmp).is_err() || fs::rename(&tmp, entry.join(&name)).is_err() {
            let _ = fs::remove_file(&tmp);
            return;
        }
    }
    let tmp = entry.join(format!(".complete.tmp.{pid}"));
    if fs::write(&tmp, b"ok\n").is_ok() {
        if fs::rename(&tmp, entry.join(".complete")).is_ok() {
            prune_stale_entries(entry);
        } else {
            let _ = fs::remove_file(&tmp);
        }
    }
}

/// Keeps at most one cached entry per `(target, opt, debug)` under `entry`'s
/// parent so fallback cache restores in CI don't accumulate dead archives.
fn prune_stale_entries(entry: &Path) {
    let Some(name) = entry.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let Some(parent) = entry.parent() else {
        return;
    };
    let Some(dash) = name.rfind('-') else {
        return;
    };
    let prefix = &name[..=dash];
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for sibling in entries.flatten() {
        let sib_name = sibling.file_name();
        if let Some(s) = sib_name.to_str()
            && s != name
            && s.starts_with(prefix)
        {
            let _ = fs::remove_dir_all(sibling.path());
        }
    }
}

fn hash_tree(h: &mut Fnv128, base: &Path, path: &Path) -> Option<()> {
    if path.is_file() {
        let rel = path.strip_prefix(base).ok()?;
        h.field(rel.to_string_lossy().replace('\\', "/").as_bytes());
        h.field(&fs::read(path).ok()?);
        return Some(());
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(path).ok()?.filter_map(|e| Some(e.ok()?.path())).collect();
    entries.sort();
    for entry in entries {
        hash_tree(h, base, &entry)?;
    }
    Some(())
}

struct Fnv128(u128);

impl Fnv128 {
    fn new() -> Self {
        Self(0x6c62272e07bb014262b821756295c58d)
    }

    fn field(&mut self, bytes: &[u8]) {
        self.update(&(bytes.len() as u64).to_le_bytes());
        self.update(bytes);
    }

    fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u128::from(b);
            self.0 = self.0.wrapping_mul(0x0000000001000000000000000000013b);
        }
    }

    fn finish_hex(&self) -> String {
        format!("{:032x}", self.0)
    }
}
