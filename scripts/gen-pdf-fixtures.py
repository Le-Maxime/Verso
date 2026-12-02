#!/usr/bin/env python3
"""Writes the PDF and comic test fixtures in crates/verso/tests/fixtures/ (or
with --perf DIR, larger pages for render timings). PDFs need no library;
comics need Pillow (with WebP) for their JPEG and WebP pages.

The text is original, generated from a word list; fonts are the standard 14
(not embedded), so MuPDF draws them with its built-in copies.

  text.pdf       8 pages, wide even margins, outline, title and author
  odd-even.pdf   6 pages whose odd and even pages have mirrored margins
  columns.pdf    3 pages of a two-column paper
  image.pdf      one page that is a single full-bleed image
  locked.pdf     one page, user password "verso" (RC4, 40 bits)
  truncated.pdf  text.pdf cut off inside its last page, so it has no catalog
                 or cross-reference table
  comic.cbz      JPEG and PNG pages with white margins and a two-page spread,
                 stored out of order (page-1, -2, -3 spread, -10), and a
                 ComicInfo.xml with a title, two writers and a language
  comic.cbt      the same pages in a TAR, with a series and number but no title
  webp.cbz       a lossy WebP page and a lossless one with transparency
  no-images.cbz  a ZIP with only a text file

  --perf DIR: perf-text.pdf (a dense book page), perf-columns.pdf (a
  10-point two-column paper) and perf-scan.pdf (a 300 dpi bilevel scan), five
  pages each.
  --perf DIR N: perf-text-N.pdf and perf-scan-N.pdf with N pages (the scan
  cycles five distinct pages), for first-open and memory measurements.
"""
import hashlib
import math
import os
import random
import sys
import zlib

LETTER = (612, 792)

WORDS = (
    "quiet reader page light morning river window paper margin line lamp "
    "evening story chapter garden letter winter harbour stone bridge field "
    "small calm slow bright gentle narrow open distant early late warm cold "
    "walks reads turns carries keeps finds holds leaves follows waits writes "
    "through across beside under over along toward before after between "
    "the a an and of to in on with by from for as at"
).split()


def prose(rng, words):
    out, sentence = [], 0
    for _ in range(words):
        w = rng.choice(WORDS)
        if sentence == 0:
            w = w.capitalize()
        sentence += 1
        if sentence > rng.randint(7, 16):
            w += "."
            sentence = 0
        out.append(w)
    return " ".join(out).rstrip(".") + "."


def wrap(text, width_pt, size):
    # Times-Roman averages under half an em per character in this text.
    per_line = max(1, int(width_pt / (size * 0.47)))
    lines, line = [], ""
    for word in text.split():
        if line and len(line) + 1 + len(word) > per_line:
            lines.append(line)
            line = word
        else:
            line = f"{line} {word}" if line else word
    if line:
        lines.append(line)
    return lines


def pdf_string(s):
    return b"(" + s.encode("latin-1").replace(b"\\", b"\\\\").replace(b"(", b"\\(").replace(b")", b"\\)") + b")"


class Pdf:
    def __init__(self):
        self.objs = []

    def reserve(self):
        self.objs.append(None)
        return len(self.objs)

    def set(self, n, body):
        self.objs[n - 1] = body

    def add(self, body):
        n = self.reserve()
        self.set(n, body)
        return n

    def stream(self, data, extra=b"", compress=True):
        if compress:
            data = zlib.compress(data, 9)
            extra += b" /Filter /FlateDecode"
        return self.add((b"<< /Length %d" % len(data)) + extra + b" >>\nstream\n" + data + b"\nendstream")

    def save(self, path, root, info=None, encrypt=None):
        out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
        offsets = []
        file_id = hashlib.md5(os.path.basename(path).encode()).digest()
        crypt = None
        enc_num = None
        if encrypt:
            crypt = Rc4Security(encrypt[0], encrypt[1], file_id)
            enc_num = self.add(crypt.dictionary())
        for i, body in enumerate(self.objs, 1):
            if crypt and i != enc_num:
                body = crypt.encrypt_object(i, body)
            offsets.append(len(out))
            out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
        xref = len(out)
        out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(self.objs) + 1)
        for off in offsets:
            out += b"%010d 00000 n \n" % off
        trailer = b"<< /Size %d /Root %d 0 R" % (len(self.objs) + 1, root)
        if info:
            trailer += b" /Info %d 0 R" % info
        if enc_num:
            trailer += b" /Encrypt %d 0 R" % enc_num
        trailer += b" /ID [<%s> <%s>] >>" % (file_id.hex().encode(), file_id.hex().encode())
        out += b"trailer\n" + trailer + b"\nstartxref\n%d\n%%%%EOF\n" % xref
        with open(path, "wb") as f:
            f.write(out)
        return bytes(out)


def rc4(key, data):
    s = list(range(256))
    j = 0
    for i in range(256):
        j = (j + s[i] + key[i % len(key)]) % 256
        s[i], s[j] = s[j], s[i]
    out = bytearray()
    i = j = 0
    for b in data:
        i = (i + 1) % 256
        j = (j + s[i]) % 256
        s[i], s[j] = s[j], s[i]
        out.append(b ^ s[(s[i] + s[j]) % 256])
    return bytes(out)


PAD = bytes.fromhex("28bf4e5e4e758a4164004e56fffa01082e2e00b6d0683e802f0ca9fe6453697a")


class Rc4Security:
    """The standard security handler, revision 2 (PDF 1.7, 7.6.3)."""

    P = -44  # print and copy allowed

    def __init__(self, user, owner, file_id):
        pad = lambda pw: (pw.encode() + PAD)[:32]
        self.o = rc4(hashlib.md5(pad(owner)).digest()[:5], pad(user))
        self.key = hashlib.md5(pad(user) + self.o + self.P.to_bytes(4, "little", signed=True) + file_id).digest()[:5]
        self.u = rc4(self.key, PAD)

    def dictionary(self):
        return b"<< /Filter /Standard /V 1 /R 2 /O <%s> /U <%s> /P %d >>" % (self.o.hex().encode(), self.u.hex().encode(), self.P)

    def encrypt_object(self, num, body):
        # Only stream data is encrypted here: these fixtures put no strings in
        # encrypted files.
        if b"\nstream\n" not in body:
            return body
        head, rest = body.split(b"\nstream\n", 1)
        data = rest[: -len(b"\nendstream")]
        key = hashlib.md5(self.key + num.to_bytes(3, "little") + b"\0\0").digest()[:10]
        return head + b"\nstream\n" + rc4(key, data) + b"\nendstream"


def text_ops(lines, x, y, size, leading, font=b"/F1"):
    ops = [b"BT %s %g Tf %g TL %g %g Td" % (font, size, leading, x, y)]
    for line in lines:
        ops.append(pdf_string(line) + b" Tj T*")
    ops.append(b"ET")
    return b"\n".join(ops)


FONTS = b"<< /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >> /F2 << /Type /Font /Subtype /Type1 /BaseFont /Times-Bold >> >> >>"


class Book:
    """Pages with text, an optional outline and Info."""

    def __init__(self, size=LETTER):
        self.pdf = Pdf()
        self.size = size
        self.pages_num = self.pdf.reserve()
        self.pages = []
        self.resources = self.pdf.add(FONTS)

    def page(self, content, resources=None):
        stream = self.pdf.stream(content)
        num = self.pdf.add(
            b"<< /Type /Page /Parent %d 0 R /MediaBox [0 0 %g %g] /Resources %d 0 R /Contents %d 0 R >>"
            % (self.pages_num, self.size[0], self.size[1], resources or self.resources, stream)
        )
        self.pages.append(num)
        return num

    def finish(self, path, outline=None, info=None, encrypt=None):
        kids = b" ".join(b"%d 0 R" % p for p in self.pages)
        self.pdf.set(self.pages_num, b"<< /Type /Pages /Kids [%s] /Count %d >>" % (kids, len(self.pages)))
        catalog = b"<< /Type /Catalog /Pages %d 0 R" % self.pages_num
        if outline:
            catalog += b" /Outlines %d 0 R /PageMode /UseOutlines" % self.outline(outline)
        info_num = None
        if info:
            info_num = self.pdf.add(b"<< " + b" ".join(b"/%s %s" % (k.encode(), pdf_string(v)) for k, v in info.items()) + b" >>")
        root = self.pdf.add(catalog + b" >>")
        return self.pdf.save(path, root, info_num, encrypt)

    def outline(self, items):
        """items: [(title, page_index, [children...])]."""
        root = self.pdf.reserve()

        def level(parent, entries):
            nums = [self.pdf.reserve() for _ in entries]
            total = 0
            for i, (title, page, children) in enumerate(entries):
                d = b"<< /Title %s /Parent %d 0 R /Dest [%d 0 R /XYZ null null null]" % (pdf_string(title), parent, self.pages[page])
                if i > 0:
                    d += b" /Prev %d 0 R" % nums[i - 1]
                if i + 1 < len(nums):
                    d += b" /Next %d 0 R" % nums[i + 1]
                if children:
                    first, last, count = level(nums[i], children)
                    d += b" /First %d 0 R /Last %d 0 R /Count %d" % (first, last, count)
                    total += count
                self.pdf.set(nums[i], d + b" >>")
                total += 1
            return nums[0], nums[-1], total

        first, last, count = level(root, items)
        self.pdf.set(root, b"<< /Type /Outlines /First %d 0 R /Last %d 0 R /Count %d >>" % (first, last, count))
        return root


def body_page(rng, size, left, right, top, bottom, font_size, number=None, words=None):
    w, h = size
    leading = font_size * 1.3
    rows = int((h - top - bottom - (2 * leading if number else 0)) / leading)
    lines = []
    while len(lines) < rows:
        lines += wrap(prose(rng, words or 60), w - left - right, font_size) + [""]
    ops = [text_ops(lines[:rows], left, h - top - font_size, font_size, leading)]
    if number is not None:
        ops.append(text_ops([str(number)], w / 2 - 4, bottom, font_size, leading))
    return b"\n".join(ops)


def columns_page(rng, size, margin, gutter, font_size, title=None, words=None):
    w, h = size
    leading = font_size * 1.2
    col_w = (w - 2 * margin - gutter) / 2
    ops, top = [], h - margin
    if title:
        ops.append(text_ops([title], margin + 40, top - 18, 18, 22, b"/F2"))
        ops.append(text_ops(wrap(prose(rng, 50), w - 2 * margin - 80, font_size), margin + 40, top - 48, font_size, leading))
        top -= 120
    rows = int((top - margin) / leading)
    for col in range(2):
        lines = []
        while len(lines) < rows:
            lines += wrap(prose(rng, words or 50), col_w, font_size)
        ops.append(text_ops(lines[:rows], margin + col * (col_w + gutter), top - font_size, font_size, leading))
    return b"\n".join(ops)


def image_page(book, width, height, bpc, data):
    image = book.pdf.stream(data, b" /Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace /DeviceGray /BitsPerComponent %d" % (width, height, bpc))
    resources = book.pdf.add(b"<< /XObject << /Im1 %d 0 R >> >>" % image)
    w, h = book.size
    return book.page(b"q %g 0 0 %g 0 0 cm /Im1 Do Q" % (w, h), resources)


def photo(width, height):
    """A full-bleed gray picture: a gradient with soft rings."""
    rows = bytearray()
    for y in range(height):
        for x in range(width):
            d = math.hypot(x - width * 0.4, y - height * 0.45)
            v = 60 + 120 * y / height + 50 * math.sin(d / 18)
            rows.append(max(0, min(255, int(v))))
    return bytes(rows)


def scan(rng, width, height, dpi):
    """A bilevel page of a scanned book: text-like strokes in a block with a
    page number, some specks, packed 8 pixels per byte (1 = white)."""
    px = [[1] * width for _ in range(height)]
    left, right, top = int(1.1 * dpi), int(0.9 * dpi), int(1.0 * dpi)
    line_h, x_h = int(dpi * 0.19), int(dpi * 0.07)
    y = top
    while y + line_h < height - int(1.2 * dpi):
        x = left + (int(0.3 * dpi) if rng.random() < 0.15 else 0)
        end = width - right - (rng.randint(0, width // 3) if rng.random() < 0.15 else 0)
        while x < end:
            word = rng.randint(int(dpi * 0.12), int(dpi * 0.6))
            for cx in range(x, min(x + word, end)):
                if (cx - x) % 9 < 6:
                    tall = x_h * (2 if (cx // 9) % 5 == 0 else 1)
                    for cy in range(y + line_h - tall, y + line_h):
                        px[cy][cx] = 0
            x += word + int(dpi * 0.06)
        y += line_h
    for _ in range(40):
        sx, sy = rng.randrange(width - 3), rng.randrange(height - 3)
        px[sy][sx] = px[sy + 1][sx] = 0
    out = bytearray()
    for row in px:
        for i in range(0, width, 8):
            byte = 0
            for b in range(8):
                byte = byte << 1 | (row[i + b] if i + b < width else 1)
            out.append(byte)
    return bytes(out)


def fixtures(out):
    rng = random.Random(1)

    book = Book()
    book.page(text_ops(["A Quiet Test Book"], 160, 520, 32, 40, b"/F2") + b"\n" + text_ops(["Verso"], 280, 460, 16, 20))
    for i in range(1, 8):
        book.page(body_page(rng, LETTER, 108, 108, 108, 108, 12, number=i + 1))
    text = book.finish(
        f"{out}/text.pdf",
        outline=[
            ("Chapter One", 1, [("The River", 2, []), ("The Bridge", 3, [])]),
            ("Chapter Two", 4, [("Winter", 5, [("Late Evening", 6, [])])]),
            ("Afterword", 7, []),
        ],
        info={"Title": "A Quiet Test Book", "Author": "Verso Fixtures"},
    )
    # Objects are written in number order and the catalog comes last.
    with open(f"{out}/truncated.pdf", "wb") as f:
        f.write(text[: text.rindex(b"/Type /Page ")])

    book = Book()
    for i in range(6):
        inner, outer = (126, 54) if i % 2 == 0 else (54, 126)
        book.page(body_page(rng, LETTER, inner, outer, 72, 90, 11, number=i + 1))
    book.finish(f"{out}/odd-even.pdf", info={"Title": "Odd and Even"})

    book = Book()
    book.page(columns_page(rng, LETTER, 54, 18, 9, title="On Margins and Columns"))
    for _ in range(2):
        book.page(columns_page(rng, LETTER, 54, 18, 9))
    book.finish(f"{out}/columns.pdf")

    book = Book()
    image_page(book, 153, 198, 8, photo(153, 198))
    book.finish(f"{out}/image.pdf")

    book = Book()
    book.page(body_page(rng, LETTER, 72, 72, 72, 72, 12, words=40))
    book.finish(f"{out}/locked.pdf", encrypt=("verso", "verso-owner"))


def comic_page(width, height, panels, seed):
    """A page with white margins and gray panels with black borders; panels
    is a list of (x0, y0, x1, y1) fractions of the area inside the margins."""
    from PIL import Image, ImageDraw

    rng = random.Random(seed)
    img = Image.new("RGB", (width, height), "white")
    d = ImageDraw.Draw(img)
    m = width // 12
    iw, ih = width - 2 * m, height - 2 * m
    for x0, y0, x1, y1 in panels:
        box = (m + x0 * iw, m + y0 * ih, m + x1 * iw - 4, m + y1 * ih - 4)
        shade = rng.randint(120, 220)
        d.rectangle(box, fill=(shade, shade, shade), outline="black", width=3)
        cx, cy = (box[0] + box[2]) / 2, (box[1] + box[3]) / 2
        r = min(box[2] - box[0], box[3] - box[1]) / 4
        d.ellipse((cx - r, cy - r, cx + r, cy + r), fill=(40, 40, 40))
    return img


def spread(left, right):
    """Two pages side by side in one image."""
    from PIL import Image

    img = Image.new("RGB", (left.width + right.width, left.height), "white")
    img.paste(left, (0, 0))
    img.paste(right, (left.width, 0))
    return img


def encode(img, fmt, **opts):
    import io

    buf = io.BytesIO()
    img.save(buf, fmt, **opts)
    return buf.getvalue()


def comic_info(**fields):
    body = "".join(f"  <{k}>{v}</{k}>\n" for k, v in fields.items())
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<ComicInfo xmlns:xsd="http://www.w3.org/2001/XMLSchema" '
        'xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">\n' + body + "</ComicInfo>\n"
    ).encode()


def write_zip(path, entries):
    import zipfile

    with zipfile.ZipFile(path, "w", zipfile.ZIP_STORED) as z:
        for name, data in entries:
            info = zipfile.ZipInfo(name, date_time=(2026, 1, 1, 0, 0, 0))
            z.writestr(info, data)


def write_tar(path, entries):
    import io
    import tarfile

    with tarfile.open(path, "w", format=tarfile.USTAR_FORMAT) as t:
        for name, data in entries:
            info = tarfile.TarInfo(name)
            info.size, info.mtime, info.mode = len(data), 1767225600, 0o644
            t.addfile(info, io.BytesIO(data))


def comics(out):
    whole = [(0, 0, 1, 0.45), (0, 0.5, 0.48, 1), (0.52, 0.5, 1, 1)]
    # Each page a different width, so tests can tell the order apart.
    pages = {
        "page-1.jpg": encode(comic_page(300, 450, [(0, 0, 1, 1)], 1), "JPEG", quality=80),
        "page-2.png": encode(comic_page(320, 450, whole, 2).convert("L"), "PNG", optimize=True),
        "page-3.jpg": encode(spread(comic_page(300, 450, whole, 3), comic_page(300, 450, whole[::-1], 6)), "JPEG", quality=80),
        "page-10.png": encode(comic_page(280, 450, whole, 4).convert("L"), "PNG", optimize=True),
    }
    # Out of order, and out of plain string order (10 before 2).
    order = ["page-10.png", "page-3.jpg", "page-1.jpg", "page-2.png"]
    info = comic_info(Title="The Lighthouse Keeper", Writer="Ana Writer, Ben Writer", LanguageISO="en")
    write_zip(f"{out}/comic.cbz", [(order[0], pages[order[0]]), ("ComicInfo.xml", info)] + [(n, pages[n]) for n in order[1:]])
    info = comic_info(Series="Harbour Lights", Number="3", Writer="Ana Writer")
    write_tar(f"{out}/comic.cbt", [(n, pages[n]) for n in order] + [("ComicInfo.xml", info)])

    from PIL import Image, ImageDraw

    lossy = comic_page(400, 600, whole, 5)
    # A black disc on a transparent page: white around it once drawn.
    alpha = Image.new("RGBA", (400, 600), (0, 0, 0, 0))
    ImageDraw.Draw(alpha).ellipse((100, 200, 300, 400), fill=(0, 0, 0, 255))
    write_zip(
        f"{out}/webp.cbz",
        [
            ("01.webp", encode(lossy, "WEBP", quality=80)),
            ("02.webp", encode(alpha, "WEBP", lossless=True)),
        ],
    )
    write_zip(f"{out}/no-images.cbz", [("readme.txt", b"No pages here.\n")])


def perf(out):
    rng = random.Random(2)
    book = Book()
    for i in range(5):
        book.page(body_page(rng, LETTER, 72, 72, 72, 72, 11, number=i + 1))
    book.finish(f"{out}/perf-text.pdf")

    book = Book()
    for i in range(5):
        book.page(columns_page(rng, LETTER, 54, 18, 10, title="Measured Pages" if i == 0 else None))
    book.finish(f"{out}/perf-columns.pdf")

    book = Book()
    dpi = 300
    w, h = int(8.5 * dpi), int(11 * dpi)
    for _ in range(5):
        image_page(book, w, h, 1, scan(rng, w, h, dpi))
    book.finish(f"{out}/perf-scan.pdf")


def perf_long(out, pages):
    rng = random.Random(3)
    book = Book()
    for i in range(pages):
        book.page(body_page(rng, LETTER, 72, 72, 72, 72, 11, number=i + 1))
    book.finish(f"{out}/perf-text-{pages}.pdf")

    dpi = 300
    w, h = int(8.5 * dpi), int(11 * dpi)
    scans = [scan(rng, w, h, dpi) for _ in range(5)]
    book = Book()
    for i in range(pages):
        image_page(book, w, h, 1, scans[i % 5])
    book.finish(f"{out}/perf-scan-{pages}.pdf")


if __name__ == "__main__":
    here = os.path.dirname(os.path.abspath(__file__))
    if len(sys.argv) == 4 and sys.argv[1] == "--perf":
        os.makedirs(sys.argv[2], exist_ok=True)
        perf_long(sys.argv[2], int(sys.argv[3]))
    elif len(sys.argv) == 3 and sys.argv[1] == "--perf":
        os.makedirs(sys.argv[2], exist_ok=True)
        perf(sys.argv[2])
    else:
        out = os.path.join(here, "../crates/verso/tests/fixtures")
        fixtures(out)
        comics(out)
