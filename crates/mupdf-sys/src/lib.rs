//! Raw bindings to Verso's C interface over MuPDF (`shim/verso_mupdf.h`).
//! Hand-written: the interface is small. See that header for what each
//! function does. One `VmCtx` per thread; a document stays on the thread
//! (and context) that opened it.

use std::os::raw::{c_char, c_float, c_int, c_void};

// MuPDF links against crengine-sys's zlib, FreeType, HarfBuzz and
// libjpeg-turbo. Naming the crate makes rustc link it after this one.
use crengine_sys as _;

#[repr(C)]
pub struct VmCtx {
    _private: [u8; 0],
}

#[repr(C)]
pub struct VmDoc {
    _private: [u8; 0],
}

pub const VM_OK: c_int = 0;
pub const VM_ERROR: c_int = 1;
pub const VM_PASSWORD: c_int = 2;

pub type VmOutlineCb = extern "C" fn(user: *mut c_void, depth: c_int, title: *const c_char, page: c_int);

unsafe extern "C" {
    pub fn vm_ctx_new(max_store: usize) -> *mut VmCtx;
    pub fn vm_ctx_drop(ctx: *mut VmCtx);
    pub fn vm_error(ctx: *mut VmCtx) -> *const c_char;
    pub fn vm_empty_store(ctx: *mut VmCtx);

    pub fn vm_open(ctx: *mut VmCtx, path: *const c_char, out: *mut *mut VmDoc) -> c_int;
    pub fn vm_doc_drop(ctx: *mut VmCtx, doc: *mut VmDoc);
    pub fn vm_page_count(ctx: *mut VmCtx, doc: *mut VmDoc, count: *mut c_int) -> c_int;
    pub fn vm_page_size(
        ctx: *mut VmCtx,
        doc: *mut VmDoc,
        page: c_int,
        width: *mut c_float,
        height: *mut c_float,
    ) -> c_int;
    pub fn vm_render(
        ctx: *mut VmCtx,
        doc: *mut VmDoc,
        page: c_int,
        scale: c_float,
        x: c_int,
        y: c_int,
        w: c_int,
        h: c_int,
        n: c_int,
        samples: *mut u8,
        stride: c_int,
        has_images: *mut c_int,
    ) -> c_int;
    pub fn vm_outline(ctx: *mut VmCtx, doc: *mut VmDoc, cb: VmOutlineCb, user: *mut c_void) -> c_int;
    pub fn vm_metadata(ctx: *mut VmCtx, doc: *mut VmDoc, key: *const c_char, buf: *mut c_char, size: c_int) -> c_int;
    pub fn vm_page_text(
        ctx: *mut VmCtx,
        doc: *mut VmDoc,
        page: c_int,
        text: *mut *mut c_char,
        len: *mut usize,
    ) -> c_int;
    pub fn vm_free(p: *mut c_void);
    pub fn vm_archive_entry(
        ctx: *mut VmCtx,
        path: *const c_char,
        name: *const c_char,
        limit: usize,
        data: *mut *mut u8,
        len: *mut usize,
    ) -> c_int;
    pub fn vm_last_webp_decode(w: *mut c_int, h: *mut c_int);
    pub fn vm_search(
        ctx: *mut VmCtx,
        doc: *mut VmDoc,
        page: c_int,
        needle: *const c_char,
        quads: *mut c_float,
        marks: *mut c_int,
        max: c_int,
        count: *mut c_int,
        text: *mut *mut c_char,
        len: *mut usize,
    ) -> c_int;
}
