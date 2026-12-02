/* See verso_mupdf.h. Every function that calls into MuPDF does so inside
 * fz_try and turns a caught exception into VM_ERROR and a message, so no
 * longjmp ever leaves this file. */
#include "verso_mupdf.h"

#include <mupdf/fitz.h>
#include <mupdf/pdf.h>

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
    int locked = 0;
    vm_doc *d;

    *out = NULL;
    c->error[0] = 0;
    fz_var(doc);
    fz_var(locked);
    fz_try(ctx) {
        doc = (fz_document *)pdf_open_document(ctx, path);
        locked = fz_needs_password(ctx, doc);
        /* Loads (or repairs) the page tree, so a broken file fails here
         * rather than on the first page. */
        if (!locked)
            fz_count_pages(ctx, doc);
    }
    fz_catch(ctx) {
        fz_drop_document(ctx, doc);
        return fail(c);
    }
    if (locked) {
        fz_drop_document(ctx, doc);
        return fail_with(c, VM_PASSWORD, "password-protected");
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

/* A device that only notes whether anything draws an image or a shading. */
typedef struct {
    fz_device super;
    int found;
} image_finder;

static void found_image(fz_context *ctx, fz_device *dev, fz_image *img, fz_matrix ctm, float alpha,
                        fz_color_params params) {
    (void)ctx, (void)img, (void)ctm, (void)alpha, (void)params;
    ((image_finder *)dev)->found = 1;
}

static void found_shade(fz_context *ctx, fz_device *dev, fz_shade *shade, fz_matrix ctm, float alpha,
                        fz_color_params params) {
    (void)ctx, (void)shade, (void)ctm, (void)alpha, (void)params;
    ((image_finder *)dev)->found = 1;
}

/* Makes d->list the display list of page. Throws. */
static void load_list(fz_context *ctx, vm_doc *d, int page) {
    fz_page *p = NULL;
    fz_display_list *list = NULL;
    fz_device *dev = NULL;
    image_finder *finder = NULL;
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
        fz_run_display_list(ctx, list, &finder->super, fz_identity, fz_infinite_rect, NULL);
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

int vm_page_text(vm_ctx *c, vm_doc *d, int page, char **text, size_t *len) {
    fz_context *ctx = c->fz;
    fz_stext_page *t = NULL;
    fz_buffer *buf = NULL;
    unsigned char *data;
    size_t n;

    *text = NULL;
    *len = 0;
    fz_var(t);
    fz_var(buf);
    fz_try(ctx) {
        t = fz_new_stext_page_from_page_number(ctx, d->doc, page, NULL);
        buf = fz_new_buffer_from_stext_page(ctx, t);
    }
    fz_always(ctx)
        fz_drop_stext_page(ctx, t);
    fz_catch(ctx) {
        fz_drop_buffer(ctx, buf);
        return fail(c);
    }
    n = fz_buffer_storage(ctx, buf, &data);
    *text = malloc(n ? n : 1);
    if (!*text) {
        fz_drop_buffer(ctx, buf);
        return fail_with(c, VM_ERROR, "out of memory");
    }
    memcpy(*text, data, n);
    *len = n;
    fz_drop_buffer(ctx, buf);
    return VM_OK;
}

void vm_free(void *p) {
    free(p);
}

int vm_search(vm_ctx *c, vm_doc *d, int page, const char *needle, float *quads, int *marks, int max,
              int *count) {
    fz_context *ctx = c->fz;
    int *starts = marks;
    int n = 0, hit = -1, i;

    *count = 0;
    if (max <= 0)
        return VM_OK;
    if (!starts) {
        starts = malloc(sizeof *starts * (size_t)max);
        if (!starts)
            return fail_with(c, VM_ERROR, "out of memory");
    }
    fz_try(ctx)
        n = fz_search_page_number(ctx, d->doc, page, needle, starts, (fz_quad *)quads, max);
    fz_catch(ctx) {
        if (!marks)
            free(starts);
        return fail(c);
    }
    /* MuPDF marks the first quad of each hit with 1; number the hits. */
    if (marks) {
        for (i = 0; i < n; i++) {
            if (marks[i] || hit < 0)
                hit++;
            marks[i] = hit;
        }
    } else {
        free(starts);
    }
    *count = n;
    return VM_OK;
}
