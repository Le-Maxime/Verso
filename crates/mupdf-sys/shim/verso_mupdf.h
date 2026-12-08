/* A small C interface over MuPDF, so Rust can call it without bindgen and
 * without MuPDF's exceptions crossing Rust frames: every fz_try/fz_catch
 * (setjmp/longjmp) stays inside verso_mupdf.c, and every call that can fail
 * returns VM_OK or an error code, with the message in vm_error().
 *
 * One vm_ctx per thread. A document, and everything got from it, belongs to
 * the context that opened it and is used only on that thread. All contexts
 * share one set of process-wide locks: MuPDF's JPEG 2000 decoder keeps its
 * allocation context in a static, guarded by FZ_LOCK_ALLOC. */
#ifndef VERSO_MUPDF_H
#define VERSO_MUPDF_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct vm_ctx vm_ctx;
typedef struct vm_doc vm_doc;

enum {
    VM_OK = 0,
    /* Any failure; the message says what. */
    VM_ERROR = 1,
    /* The PDF is encrypted with a password other than the empty one. */
    VM_PASSWORD = 2,
};

/* A context whose resource store (decoded images, fonts, glyphs) is capped at
 * max_store bytes. NULL when out of memory. */
vm_ctx *vm_ctx_new(size_t max_store);
void vm_ctx_drop(vm_ctx *ctx);
/* The message of the last failed call on ctx ("" if none). Valid until the
 * next call. */
const char *vm_error(vm_ctx *ctx);
/* Frees everything in the resource store that nothing holds. */
void vm_empty_store(vm_ctx *ctx);

/* Opens the PDF or comic (a ZIP or TAR archive of images: CBZ, CBT) at path
 * (UTF-8); the format is recognized by content, then by extension. Comic
 * pages are the images in natural name order ("2.jpg" before "10.jpg"), at
 * 96 dpi when they don't say. VM_PASSWORD for a password-protected PDF, which
 * is not opened; VM_ERROR for a document with no pages. */
int vm_open(vm_ctx *ctx, const char *path, vm_doc **out);
void vm_doc_drop(vm_ctx *ctx, vm_doc *doc);

int vm_page_count(vm_ctx *ctx, vm_doc *doc, int *count);
/* The page's size in points, after its rotation and crop box: the page spans
 * (0, 0)-(width, height) in the coordinates the other calls use. */
int vm_page_size(vm_ctx *ctx, vm_doc *doc, int page, float *width, float *height);

/* Renders page "page" scaled by "scale" (pixels per point) into samples: the
 * w x h pixel rectangle whose top-left corner is pixel (x, y) of the whole
 * scaled page. n is 1 (gray), 3 (RGB) or 4 (RGB and an opaque alpha byte);
 * stride is bytes per row. The page is drawn on white. *has_images is set to
 * 1 when the page draws an image or a shading anywhere, else 0 (may be NULL).
 * The last page's display list is kept, so rendering parts of one page
 * interprets it once. */
int vm_render(vm_ctx *ctx, vm_doc *doc, int page, float scale, int x, int y, int w, int h, int n,
              unsigned char *samples, int stride, int *has_images);

/* Calls cb once per outline entry, depth first: its depth (0 for the top
 * level), title (UTF-8, "" if none) and 0-based page (-1 if it points
 * nowhere in the document). Returns VM_OK with no calls when there is no
 * outline. cb must not unwind. */
typedef void (*vm_outline_cb)(void *user, int depth, const char *title, int page);
int vm_outline(vm_ctx *ctx, vm_doc *doc, vm_outline_cb cb, void *user);

/* Copies metadata "key" ("info:Title", "info:Author", "format", ...) as a
 * NUL-terminated UTF-8 string into buf, truncated to size bytes. Returns the
 * size the whole value needs including the NUL, or -1 when the key is
 * missing. */
int vm_metadata(vm_ctx *ctx, vm_doc *doc, const char *key, char *buf, int size);

/* The page's text, UTF-8 (not NUL-terminated), malloc'ed into *text; free
 * it with vm_free. The lines of a paragraph are joined (words hyphenated
 * across lines too), and paragraphs end with a newline. */
int vm_page_text(vm_ctx *ctx, vm_doc *doc, int page, char **text, size_t *len);
void vm_free(void *p);

/* Finds needle on the page, ignoring case. Stores up to max quads (8 floats
 * each: upper-left, upper-right, lower-left, lower-right x,y in page points)
 * and, in marks, the number of the hit each quad belongs to (a hit across
 * lines has several quads; marks may be NULL). *count gets the number of
 * quads stored. When there are any and text isn't NULL, the page's text from
 * the same pass goes in *text and *len as vm_page_text gives it, except that
 * a word hyphenated across lines is joined without its hyphen, as the search
 * sees it (else *text is NULL). */
int vm_search(vm_ctx *ctx, vm_doc *doc, int page, const char *needle, float *quads, int *marks, int max,
              int *count, char **text, size_t *len);

/* Reads the entry called name from the ZIP or TAR archive at path (UTF-8),
 * matching its name without regard to case, into a malloc'ed buffer in *data
 * (free it with vm_free) and its size in *len. *data is NULL when the archive
 * has no such entry or it is larger than limit bytes. */
int vm_archive_entry(vm_ctx *ctx, const char *path, const char *name, size_t limit, unsigned char **data,
                     size_t *len);

/* The pixel size of the last WebP image decoded on this thread (0 x 0 if
 * none), to check that small pages decode scaled down. For tests. */
void vm_last_webp_decode(int *w, int *h);

#ifdef __cplusplus
}
#endif

#endif
