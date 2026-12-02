//! Opening PDFs through the shim: what a fixture reports, and failures as
//! errors rather than crashes.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::ptr::null_mut;

use mupdf_sys::*;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../verso/tests/fixtures");

struct Ctx(*mut VmCtx);

impl Ctx {
    fn new() -> Self {
        let ctx = unsafe { vm_ctx_new(8 << 20) };
        assert!(!ctx.is_null());
        Ctx(ctx)
    }

    /// The document, or the error code and message.
    fn open(&self, path: &Path) -> Result<Doc<'_>, (c_int, String)> {
        let path = CString::new(path.to_str().unwrap()).unwrap();
        let mut doc = null_mut();
        match unsafe { vm_open(self.0, path.as_ptr(), &mut doc) } {
            VM_OK => Ok(Doc { ctx: self, doc }),
            code => Err((code, self.error())),
        }
    }

    fn error(&self) -> String {
        unsafe { CStr::from_ptr(vm_error(self.0)) }.to_string_lossy().into_owned()
    }
}

impl Drop for Ctx {
    fn drop(&mut self) {
        unsafe { vm_ctx_drop(self.0) }
    }
}

struct Doc<'a> {
    ctx: &'a Ctx,
    doc: *mut VmDoc,
}

impl Doc<'_> {
    fn pages(&self) -> i32 {
        let mut n = 0;
        assert_eq!(unsafe { vm_page_count(self.ctx.0, self.doc, &mut n) }, VM_OK);
        n
    }

    fn metadata(&self, key: &str) -> Option<String> {
        let key = CString::new(key).unwrap();
        let mut buf = [0 as c_char; 256];
        let n = unsafe { vm_metadata(self.ctx.0, self.doc, key.as_ptr(), buf.as_mut_ptr(), buf.len() as c_int) };
        (n >= 0).then(|| unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned())
    }

    fn outline(&self) -> Vec<(i32, String, i32)> {
        extern "C" fn entry(user: *mut c_void, depth: c_int, title: *const c_char, page: c_int) {
            let out = unsafe { &mut *(user as *mut Vec<(i32, String, i32)>) };
            out.push((depth, unsafe { CStr::from_ptr(title) }.to_string_lossy().into_owned(), page));
        }
        let mut out = Vec::new();
        let code = unsafe { vm_outline(self.ctx.0, self.doc, entry, &mut out as *mut _ as *mut c_void) };
        assert_eq!(code, VM_OK);
        out
    }

    /// The w x h pixels at (x, y) of the page drawn `width` pixels across,
    /// in gray, and whether the page has images.
    fn render(&self, page: i32, width: i32, (x, y, w, h): (i32, i32, i32, i32)) -> (Vec<u8>, bool) {
        let (mut pw, mut ph) = (0.0, 0.0);
        assert_eq!(unsafe { vm_page_size(self.ctx.0, self.doc, page, &mut pw, &mut ph) }, VM_OK);
        let mut buf = vec![0u8; (w * h) as usize];
        let mut images = 0;
        let scale = width as f32 / pw;
        let code =
            unsafe { vm_render(self.ctx.0, self.doc, page, scale, x, y, w, h, 1, buf.as_mut_ptr(), w, &mut images) };
        assert_eq!(code, VM_OK, "{}", self.ctx.error());
        (buf, images != 0)
    }
}

impl Drop for Doc<'_> {
    fn drop(&mut self) {
        unsafe { vm_doc_drop(self.ctx.0, self.doc) }
    }
}

#[test]
fn reads_page_count_title_and_outline() {
    let ctx = Ctx::new();
    let doc = ctx.open(&Path::new(FIXTURES).join("text.pdf")).unwrap();
    assert_eq!(doc.pages(), 8);
    assert_eq!(doc.metadata("info:Title").as_deref(), Some("A Quiet Test Book"));
    assert_eq!(doc.metadata("info:Author").as_deref(), Some("Verso Fixtures"));
    assert_eq!(doc.metadata("info:Subject"), None);
    let outline = doc.outline();
    let expected = [
        (0, "Chapter One", 1),
        (1, "The River", 2),
        (1, "The Bridge", 3),
        (0, "Chapter Two", 4),
        (1, "Winter", 5),
        (2, "Late Evening", 6),
        (0, "Afterword", 7),
    ];
    assert_eq!(outline, expected.map(|(d, t, p)| (d, t.to_string(), p)));
    // No outline: no entries, no error.
    assert!(ctx.open(&Path::new(FIXTURES).join("columns.pdf")).unwrap().outline().is_empty());
}

#[test]
fn password_protected_and_broken_files_fail_with_an_error() {
    let ctx = Ctx::new();
    let fixtures = Path::new(FIXTURES);
    assert_eq!(ctx.open(&fixtures.join("locked.pdf")).err().map(|e| e.0), Some(VM_PASSWORD));

    let dir = tempfile::tempdir().unwrap();
    let garbage = dir.path().join("garbage.pdf");
    std::fs::write(&garbage, b"%PDF-1.7\nnot really a PDF\n").unwrap();
    for path in [fixtures.join("truncated.pdf"), garbage, dir.path().join("missing.pdf")] {
        let (code, message) = ctx.open(&path).err().unwrap_or_else(|| panic!("{} opened", path.display()));
        assert_eq!(code, VM_ERROR, "{}", path.display());
        assert!(!message.is_empty(), "{}", path.display());
    }
    // The context still works after the failures.
    assert_eq!(ctx.open(&fixtures.join("text.pdf")).unwrap().pages(), 8);
}

#[test]
fn renders_any_rectangle_of_the_scaled_page() {
    let ctx = Ctx::new();
    let doc = ctx.open(&Path::new(FIXTURES).join("text.pdf")).unwrap();
    let (whole, images) = doc.render(1, 600, (0, 0, 600, 776));
    assert!(!images);
    assert!(whole.iter().any(|&p| p < 128), "the page has text");
    // A part drawn on its own matches the same pixels of the whole page.
    let (x, y, w, h) = (150, 300, 200, 120);
    let (part, _) = doc.render(1, 600, (x, y, w, h));
    for row in 0..h {
        let at = ((y + row) * 600 + x) as usize;
        assert_eq!(&part[(row * w) as usize..][..w as usize], &whole[at..at + w as usize], "row {row}");
    }
    let image = ctx.open(&Path::new(FIXTURES).join("image.pdf")).unwrap();
    assert!(image.render(0, 100, (0, 0, 100, 129)).1);
}
