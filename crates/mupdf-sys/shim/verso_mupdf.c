/* See verso_mupdf.h. Every function that calls into MuPDF does so inside
 * fz_try and turns a caught exception into VM_ERROR and a message, so no
 * longjmp ever leaves this file.
 *
 * Comics: CBZ/CBT open through MuPDF's CBZ handler; ComicInfo.xml is read
 * with vm_archive_entry. WebP pages have no MuPDF decoder: build.rs's
 * MUPDF_FIXES hand them to vm_new_webp_image, a custom fz_image that keeps
 * the compressed bytes and decodes with libwebp on demand, scaled by the
 * l2factor MuPDF asks for (alpha flattened onto white). */
#include "verso_mupdf.h"

#include <mupdf/fitz.h>
#include <webp/decode.h>

#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct vm_ctx {
    fz_context *fz;
    char error[256];
};

struct vm_doc {
    fz_document *doc;
    /* The display list of page list_page (-1: none), its bounds, and whether
     * it draws an image or a shading. */
    int list_page;
    fz_display_list *list;
    fz_rect bounds;
    int has_images;
};

/* ---- Contexts ---- */

_Static_assert(FZ_LOCK_MAX == 3, "update the lock table for FZ_LOCK_MAX");
static pthread_mutex_t locks[FZ_LOCK_MAX] = {
    PTHREAD_MUTEX_INITIALIZER,
    PTHREAD_MUTEX_INITIALIZER,
    PTHREAD_MUTEX_INITIALIZER,
};

static void lock(void *user, int n) {
    (void)user;
    pthread_mutex_lock(&locks[n]);
}

static void unlock(void *user, int n) {
    (void)user;
    pthread_mutex_unlock(&locks[n]);
}

static const fz_locks_context locks_context = { NULL, lock, unlock };

/* MuPDF prints warnings and errors to stderr by default. Errors reach Rust
 * through vm_error(); warnings (repaired files, odd fonts) are dropped. */
static void quiet(void *user, const char *message) {
    (void)user;
    (void)message;
}

static int fail(vm_ctx *c) {
    snprintf(c->error, sizeof c->error, "%s", fz_caught_message(c->fz));
    fz_report_error(c->fz);
    return VM_ERROR;
}

static int fail_with(vm_ctx *c, int code, const char *message) {
    snprintf(c->error, sizeof c->error, "%s", message);
    return code;
}

vm_ctx *vm_ctx_new(size_t max_store) {
    vm_ctx *c = calloc(1, sizeof *c);
    if (!c)
        return NULL;
    c->fz = fz_new_context(NULL, &locks_context, max_store);
    if (!c->fz) {
        free(c);
        return NULL;
    }
    fz_set_warning_callback(c->fz, quiet, NULL);
    fz_set_error_callback(c->fz, quiet, NULL);
    fz_try(c->fz)
        fz_register_document_handlers(c->fz);
    fz_catch(c->fz) {
        fz_drop_context(c->fz);
        free(c);
        return NULL;
    }
    return c;
}

void vm_ctx_drop(vm_ctx *c) {
    if (!c)
        return;
    fz_drop_context(c->fz);
    free(c);
}

const char *vm_error(vm_ctx *c) {
    return c->error;
}

void vm_empty_store(vm_ctx *c) {
    fz_empty_store(c->fz);
}

/* ---- Documents ---- */

int vm_open(vm_ctx *c, const char *path, vm_doc **out) {
    fz_context *ctx = c->fz;
    fz_document *doc = NULL;
    int locked = 0, pages = 0;
    vm_doc *d;

    *out = NULL;
    c->error[0] = 0;
    fz_var(doc);
    fz_var(locked);
    fz_var(pages);
    fz_try(ctx) {
        /* The handler is picked by content, then by extension. */
        doc = fz_open_document(ctx, path);
        locked = fz_needs_password(ctx, doc);
        /* Loads (or repairs) the page tree, so a broken file fails here
         * rather than on the first page. */
        if (!locked)
            pages = fz_count_pages(ctx, doc);
    }
    fz_catch(ctx) {
        fz_drop_document(ctx, doc);
        return fail(c);
    }
    if (locked) {
        fz_drop_document(ctx, doc);
        return fail_with(c, VM_PASSWORD, "password-protected");
    }
    if (pages <= 0) {
        /* An archive with no images in it, say. */
        fz_drop_document(ctx, doc);
        return fail_with(c, VM_ERROR, "no pages");
    }
    d = calloc(1, sizeof *d);
    if (!d) {
        fz_drop_document(ctx, doc);
        return fail_with(c, VM_ERROR, "out of memory");
    }
    d->doc = doc;
    d->list_page = -1;
    *out = d;
    return VM_OK;
}

void vm_doc_drop(vm_ctx *c, vm_doc *d) {
    if (!d)
        return;
    fz_drop_display_list(c->fz, d->list);
    fz_drop_document(c->fz, d->doc);
    free(d);
}

int vm_page_count(vm_ctx *c, vm_doc *d, int *count) {
    fz_context *ctx = c->fz;
    int n = 0;
    fz_try(ctx)
        n = fz_count_pages(ctx, d->doc);
    fz_catch(ctx)
        return fail(c);
    *count = n;
    return VM_OK;
}

int vm_page_size(vm_ctx *c, vm_doc *d, int page, float *width, float *height) {
    fz_context *ctx = c->fz;
    fz_page *p = NULL;
    fz_rect b = fz_empty_rect;
    if (d->list && d->list_page == page) {
        b = d->bounds;
    } else {
        fz_var(p);
        fz_try(ctx) {
            p = fz_load_page(ctx, d->doc, page);
            b = fz_bound_page(ctx, p);
        }
        fz_always(ctx)
            fz_drop_page(ctx, p);
        fz_catch(ctx)
            return fail(c);
    }
    *width = b.x1 - b.x0;
    *height = b.y1 - b.y0;
    return VM_OK;
}

/* ---- Rendering ---- */

/* A device that only notes whether anything draws an image or a shading,
 * and stops the run at the first one through its cookie. */
typedef struct {
    fz_device super;
    int found;
    fz_cookie *cookie;
} image_finder;

static void found(fz_device *dev) {
    image_finder *finder = (image_finder *)dev;
    finder->found = 1;
    finder->cookie->abort = 1;
}

static void found_image(fz_context *ctx, fz_device *dev, fz_image *img, fz_matrix ctm, float alpha,
                        fz_color_params params) {
    (void)ctx, (void)img, (void)ctm, (void)alpha, (void)params;
    found(dev);
}

static void found_shade(fz_context *ctx, fz_device *dev, fz_shade *shade, fz_matrix ctm, float alpha,
                        fz_color_params params) {
    (void)ctx, (void)shade, (void)ctm, (void)alpha, (void)params;
    found(dev);
}

/* Makes d->list the display list of page. Throws. */
static void load_list(fz_context *ctx, vm_doc *d, int page) {
    fz_page *p = NULL;
    fz_display_list *list = NULL;
    fz_device *dev = NULL;
    image_finder *finder = NULL;
    fz_cookie cookie = { 0 };
    fz_rect bounds;

    if (d->list && d->list_page == page)
        return;
    fz_drop_display_list(ctx, d->list);
    d->list = NULL;
    d->list_page = -1;

    fz_var(p);
    fz_var(list);
    fz_var(dev);
    fz_var(finder);
    fz_try(ctx) {
        p = fz_load_page(ctx, d->doc, page);
        bounds = fz_bound_page(ctx, p);
        list = fz_new_display_list(ctx, bounds);
        dev = fz_new_list_device(ctx, list);
        fz_run_page(ctx, p, dev, fz_identity, NULL);
        fz_close_device(ctx, dev);
        finder = fz_new_derived_device(ctx, image_finder);
        finder->super.fill_image = found_image;
        finder->super.fill_shade = found_shade;
        finder->cookie = &cookie;
        /* Ends at the first image: has_images is all it tells. */
        fz_run_display_list(ctx, list, &finder->super, fz_identity, fz_infinite_rect, &cookie);
        fz_close_device(ctx, &finder->super);
    }
    fz_always(ctx) {
        fz_drop_device(ctx, dev);
        fz_drop_page(ctx, p);
    }
    fz_catch(ctx) {
        if (finder)
            fz_drop_device(ctx, &finder->super);
        fz_drop_display_list(ctx, list);
        fz_rethrow(ctx);
    }
    d->list = list;
    d->list_page = page;
    d->bounds = bounds;
    d->has_images = finder->found;
    fz_drop_device(ctx, &finder->super);
}

int vm_render(vm_ctx *c, vm_doc *d, int page, float scale, int x, int y, int w, int h, int n,
              unsigned char *samples, int stride, int *has_images) {
    fz_context *ctx = c->fz;
    fz_pixmap *pix = NULL;
    fz_device *dev = NULL;

    if ((n != 1 && n != 3 && n != 4) || w <= 0 || h <= 0 || stride < w * n || !(scale > 0))
        return fail_with(c, VM_ERROR, "bad render arguments");
    fz_var(pix);
    fz_var(dev);
    fz_try(ctx) {
        fz_matrix ctm;
        load_list(ctx, d, page);
        pix = fz_new_pixmap_with_data(ctx, n == 1 ? fz_device_gray(ctx) : fz_device_rgb(ctx), w, h, NULL,
                                      n == 4, stride, samples);
        pix->x = x;
        pix->y = y;
        fz_clear_pixmap_with_value(ctx, pix, 255);
        ctm = fz_pre_translate(fz_scale(scale, scale), -d->bounds.x0, -d->bounds.y0);
        dev = fz_new_draw_device(ctx, fz_identity, pix);
        fz_run_display_list(ctx, d->list, dev, ctm, fz_rect_from_irect(fz_pixmap_bbox(ctx, pix)), NULL);
        fz_close_device(ctx, dev);
    }
    fz_always(ctx) {
        fz_drop_device(ctx, dev);
        fz_drop_pixmap(ctx, pix);
    }
    fz_catch(ctx)
        return fail(c);
    if (has_images)
        *has_images = d->has_images;
    return VM_OK;
}

/* ---- WebP ---- */

/* A WebP image, for comics: MuPDF has no WebP decoder, so MUPDF_FIXES in
 * build.rs makes fz_new_image_from_buffer() hand WebP files to
 * vm_new_webp_image(). Like MuPDF's own compressed images, it keeps the file
 * and decodes on demand, scaled down by the power of two MuPDF asks for, and
 * MuPDF keeps the decoded pixmap in its capped store. */
typedef struct {
    fz_image super;
    fz_buffer *buffer;
} webp_image;

static _Thread_local int last_webp_w, last_webp_h;

void vm_last_webp_decode(int *w, int *h) {
    *w = last_webp_w;
    *h = last_webp_h;
}

static void webp_drop(fz_context *ctx, fz_image *image) {
    fz_drop_buffer(ctx, ((webp_image *)image)->buffer);
}

static size_t webp_size(fz_context *ctx, fz_image *image) {
    webp_image *im = (webp_image *)image;
    (void)ctx;
    return sizeof *im + im->buffer->len;
}

/* RGB, with any alpha flattened onto white. An animated WebP is not decoded:
 * the error leaves the page blank. */
static fz_pixmap *webp_get_pixmap(fz_context *ctx, fz_image *image, fz_irect *subarea, int w, int h,
                                  int *l2factor) {
    webp_image *im = (webp_image *)image;
    const uint8_t *data = im->buffer->data;
    size_t len = im->buffer->len;
    int f = l2factor ? *l2factor : 0;
    int dw = (image->w + (1 << f) - 1) >> f, dh = (image->h + (1 << f) - 1) >> f;
    WebPDecoderConfig config;
    fz_pixmap *pix = NULL;
    unsigned char *rgba = NULL;

    (void)w, (void)h;
    if (!WebPInitDecoderConfig(&config))
        fz_throw(ctx, FZ_ERROR_LIBRARY, "libwebp version mismatch");
    if (WebPGetFeatures(data, len, &config.input) != VP8_STATUS_OK)
        fz_throw(ctx, FZ_ERROR_FORMAT, "cannot read WebP image");
    if (config.input.has_animation)
        fz_throw(ctx, FZ_ERROR_UNSUPPORTED, "animated WebP");
    if (f > 0) {
        config.options.use_scaling = 1;
        config.options.scaled_width = dw;
        config.options.scaled_height = dh;
    }
    pix = fz_new_pixmap(ctx, fz_device_rgb(ctx), dw, dh, NULL, 0);
    fz_var(rgba);
    fz_try(ctx) {
        config.output.is_external_memory = 1;
        if (config.input.has_alpha) {
            /* Premultiplied, so flattening onto white is c + 255 - a. */
            size_t stride = (size_t)dw * 4;
            rgba = fz_malloc(ctx, stride * (size_t)dh);
            config.output.colorspace = MODE_rgbA;
            config.output.u.RGBA.rgba = rgba;
            config.output.u.RGBA.stride = (int)stride;
            config.output.u.RGBA.size = stride * (size_t)dh;
        } else {
            config.output.colorspace = MODE_RGB;
            config.output.u.RGBA.rgba = pix->samples;
            config.output.u.RGBA.stride = (int)pix->stride;
            config.output.u.RGBA.size = (size_t)pix->stride * (size_t)dh;
        }
        if (WebPDecode(data, len, &config) != VP8_STATUS_OK)
            fz_throw(ctx, FZ_ERROR_FORMAT, "cannot decode WebP image");
        if (rgba) {
            size_t i, n = (size_t)dw * (size_t)dh;
            unsigned char *s = rgba, *o = pix->samples;
            for (i = 0; i < n; i++, s += 4, o += 3) {
                int white = 255 - s[3];
                o[0] = (unsigned char)(s[0] + white);
                o[1] = (unsigned char)(s[1] + white);
                o[2] = (unsigned char)(s[2] + white);
            }
        }
    }
    fz_always(ctx) {
        WebPFreeDecBuffer(&config.output);
        fz_free(ctx, rgba);
    }
    fz_catch(ctx) {
        fz_drop_pixmap(ctx, pix);
        fz_rethrow(ctx);
    }
    last_webp_w = dw;
    last_webp_h = dh;
    /* All of the image, all of the scaling. */
    if (subarea) {
        subarea->x0 = subarea->y0 = 0;
        subarea->x1 = image->w;
        subarea->y1 = image->h;
    }
    if (l2factor)
        *l2factor = 0;
    return pix;
}

/* Called by MuPDF's (fixed) fz_new_image_from_buffer for a RIFF....WEBP file.
 * Throws. */
fz_image *vm_new_webp_image(fz_context *ctx, fz_buffer *buffer);
fz_image *vm_new_webp_image(fz_context *ctx, fz_buffer *buffer) {
    webp_image *im;
    int w, h;
    if (!WebPGetInfo(buffer->data, buffer->len, &w, &h))
        fz_throw(ctx, FZ_ERROR_FORMAT, "cannot read WebP image");
    /* 96 dpi, as MuPDF assumes for PNG and JPEG files that don't say. */
    im = fz_new_derived_image(ctx, w, h, 8, fz_device_rgb(ctx), 96, 96, 0, 0, NULL, NULL, NULL, webp_image,
                              webp_get_pixmap, webp_size, NULL, webp_drop);
    im->buffer = fz_keep_buffer(ctx, buffer);
    return &im->super;
}

/* ---- Outline, metadata, text ---- */

int vm_outline(vm_ctx *c, vm_doc *d, vm_outline_cb cb, void *user) {
    fz_context *ctx = c->fz;
    fz_outline *root = NULL;
    fz_outline *stack[64];
    fz_outline *o;
    int depth = 0, count = 0;

    fz_var(root);
    fz_try(ctx) {
        root = fz_load_outline(ctx, d->doc);
        count = fz_count_pages(ctx, d->doc);
    }
    fz_catch(ctx) {
        fz_drop_outline(ctx, root);
        return fail(c);
    }
    /* Depth first, without recursion; entries nested deeper than the stack
     * are skipped. A PDF has one chapter, so page.page is the page index. */
    for (o = root; o;) {
        int page = o->page.page;
        cb(user, depth, o->title ? o->title : "", page >= 0 && page < count ? page : -1);
        if (o->down && depth < (int)(sizeof stack / sizeof stack[0])) {
            stack[depth++] = o;
            o = o->down;
            continue;
        }
        while (!o->next && depth > 0)
            o = stack[--depth];
        o = o->next;
    }
    fz_drop_outline(ctx, root);
    return VM_OK;
}

int vm_metadata(vm_ctx *c, vm_doc *d, const char *key, char *buf, int size) {
    fz_context *ctx = c->fz;
    int n = -1;
    fz_try(ctx)
        n = fz_lookup_metadata(ctx, d->doc, key, buf, size > 0 ? (size_t)size : 0);
    fz_catch(ctx) {
        fail(c);
        return -1;
    }
    return n;
}

/* Copies t's text, flattened as vm_page_text says, into a malloc'ed *text.
 * Throws. */
static void flatten_text(fz_context *ctx, fz_stext_page *t, char **text, size_t *len) {
    fz_buffer *buf = fz_new_buffer_from_stext_page(ctx, t);
    fz_try(ctx) {
        unsigned char *data;
        size_t n = fz_buffer_storage(ctx, buf, &data);
        char *copy = malloc(n ? n : 1);
        if (!copy)
            fz_throw(ctx, FZ_ERROR_SYSTEM, "out of memory");
        memcpy(copy, data, n);
        *text = copy;
        *len = n;
    }
    fz_always(ctx)
        fz_drop_buffer(ctx, buf);
    fz_catch(ctx)
        fz_rethrow(ctx);
}

int vm_page_text(vm_ctx *c, vm_doc *d, int page, char **text, size_t *len) {
    fz_context *ctx = c->fz;
    fz_stext_page *t = NULL;

    *text = NULL;
    *len = 0;
    fz_var(t);
    fz_try(ctx) {
        t = fz_new_stext_page_from_page_number(ctx, d->doc, page, NULL);
        flatten_text(ctx, t, text, len);
    }
    fz_always(ctx)
        fz_drop_stext_page(ctx, t);
    fz_catch(ctx)
        return fail(c);
    return VM_OK;
}

int vm_archive_entry(vm_ctx *c, const char *path, const char *name, size_t limit, unsigned char **data,
                     size_t *len) {
    fz_context *ctx = c->fz;
    fz_archive *arch = NULL;
    fz_stream *stm = NULL;
    unsigned char *out = NULL;
    size_t used = 0, n = 0;
    int i, count;

    *data = NULL;
    *len = 0;
    c->error[0] = 0;
    fz_var(arch);
    fz_var(stm);
    fz_var(out);
    fz_var(used);
    fz_try(ctx) {
        arch = fz_open_archive(ctx, path);
        count = fz_count_archive_entries(ctx, arch);
        for (i = 0; i < count; i++) {
            const char *entry = fz_list_archive_entry(ctx, arch, i);
            if (!entry || fz_strcasecmp(entry, name) != 0)
                continue;
            stm = fz_open_archive_entry(ctx, arch, entry);
            out = fz_malloc(ctx, limit + 1);
            while (used <= limit && (n = fz_read(ctx, stm, out + used, limit + 1 - used)) > 0)
                used += n;
            break;
        }
    }
    fz_always(ctx) {
        fz_drop_stream(ctx, stm);
        fz_drop_archive(ctx, arch);
    }
    fz_catch(ctx) {
        fz_free(ctx, out);
        return fail(c);
    }
    if (out && used > limit) {
        fz_free(ctx, out);
        out = NULL;
    }
    if (out) {
        /* fz_malloc and malloc share an allocator unless the context sets
         * one, which vm_ctx_new doesn't; copy anyway so vm_free is right. */
        unsigned char *copy = malloc(used ? used : 1);
        if (!copy) {
            fz_free(ctx, out);
            return fail_with(c, VM_ERROR, "out of memory");
        }
        memcpy(copy, out, used);
        fz_free(ctx, out);
        *data = copy;
        *len = used;
    }
    return VM_OK;
}

void vm_free(void *p) {
    free(p);
}

int vm_search(vm_ctx *c, vm_doc *d, int page, const char *needle, float *quads, int *marks, int max,
              int *count, char **text, size_t *len) {
    fz_context *ctx = c->fz;
    /* As fz_search_page_number builds it. */
    fz_stext_options opts = { FZ_STEXT_DEHYPHENATE };
    fz_stext_page *t = NULL;
    int *starts = marks;
    int n = 0;

    *count = 0;
    if (text) {
        *text = NULL;
        *len = 0;
    }
    if (max <= 0)
        return VM_OK;
    if (!starts) {
        starts = malloc(sizeof *starts * (size_t)max);
        if (!starts)
            return fail_with(c, VM_ERROR, "out of memory");
    }
    fz_var(t);
    fz_var(n);
    fz_try(ctx) {
        t = fz_new_stext_page_from_page_number(ctx, d->doc, page, &opts);
        n = fz_search_stext_page(ctx, t, needle, starts, (fz_quad *)quads, max);
        if (n > 0 && text)
            flatten_text(ctx, t, text, len);
    }
    fz_always(ctx) {
        fz_drop_stext_page(ctx, t);
        if (!marks)
            free(starts);
    }
    fz_catch(ctx)
        return fail(c);
    /* MuPDF already numbers each quad with its hit (0, 0, 1, …), so a hit
     * broken across lines keeps one number. */
    *count = n;
    return VM_OK;
}
