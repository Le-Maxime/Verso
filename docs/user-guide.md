# Verso User Guide

Verso is a fast, modern e-reader for jailbroken Kindles. This guide covers installing
it, reading, organising your library, looking words up, transferring
books over Wi-Fi, importing from KOReader, updating and reporting problems.
The latest version lives online at [verso-reader.app/guide](https://verso-reader.app/guide),
alongside the [roadmap](https://verso-reader.app/roadmap).

---

## 1. Install, launch and uninstall

**Requirements:** a jailbroken Kindle on firmware **5.16.3+** with the
**Universal Hotfix** (for direct library launch — no KUAL needed), **KPM**
(recommended on 5.19.4+ where KUAL is broken) or **KUAL**. Older models run
on their last firmware and start Verso from the Kindle library (with the
**Universal Hotfix**) or **KUAL**: **5.16.2.1.1** on the Paperwhite 3, Basic 2,
Oasis 1 and Oasis 2, **5.13.6** on the Voyage, and **5.12.2.2** on the
Paperwhite 2 and Basic (2014). The supported-devices list is at
[verso-reader.app/install#devices](https://verso-reader.app/install#devices).

1. Download `verso-<version>.zip` from
   [verso-reader.app/install](https://verso-reader.app/install) and unpack it
   into `/mnt/us/` over USB, adding `verso/`,
   `extensions/verso/` and `documents/Verso.sh`.
2. Eject the Kindle and tap **Verso** in your Kindle library.

**Alternatives:**

- **KPM** (on 5.19.4+ if `.sh` items don't index, or if you prefer a package
  manager): copy `verso-<version>.kpkg` to `/mnt/us/` over USB, eject, run
  `;kpm install file:///mnt/us/verso-<version>.kpkg` in the Kindle search bar
  (without `;` over SSH / kterm), and launch with `;kpm launch verso`.
- **KUAL:** open **KUAL → Verso → Start Verso** (included in the same zip).

While Verso runs, its launcher pauses Amazon's UI and USB drive daemon so your
book storage stays mounted. Exiting (or any crash) always restores Amazon's home
screen. Verso refuses to start if KOReader is already running or the Kindle is
asleep.

- **Connecting USB while reading:** plugging into a computer opens a prompt
  with **Exit to connect to computer** (back to Amazon's UI for USB transfer)
  and **Keep reading** (charges while staying in Verso). Wall chargers charge
  silently.
- **Where files live:** app and logs in `/mnt/us/verso/`, user data in
  `/mnt/us/verso/data/`, reports in `/mnt/us/verso/reports/`, KUAL in
  `/mnt/us/extensions/verso/`, library launcher `/mnt/us/documents/Verso.sh`.
- **First launch:** a short setup (Welcome, Library folders, tap zones, page
  layout, KOReader import when KOReader is installed, gestures) runs over Home.
  Every choice saves at once and can be skipped; **Settings → Help → Run
  setup again** reopens it. Folders holding books are found and ticked for you.
- **Uninstall:** first copy `/mnt/us/verso/data/` to keep your progress,
  highlights, notes and exports. Then delete `/mnt/us/verso`,
  `/mnt/us/extensions/verso`, `/mnt/us/documents/Verso.sh` and
  `/mnt/us/documents/Verso.sh.sdr` over USB (or run
  `;kpm uninstall verso`, which keeps `/mnt/us/verso/data/`). Verso never
  touches system files or your books.

---

## 2. Home and Library

Verso opens on **Home**:

- **Top bar:** battery (tap to open the Top Drawer), **Search**, **Rescan**
  (picks up added, moved or changed books), **Wi-Fi transfer**, **Settings** (a dot means an update is available) and
  **Exit**.
- **Continue reading** (the book in progress you opened last, or being
  re-read) and **Recent books** (up to four more; three in landscape). With
  nothing in progress, **Start reading** offers up to eight unopened books,
  newest first. Turn **Recent books** or **Reading stats** off in **Settings →
  Library → Home** (reading time is still recorded).
- **No books** (after the first scan): **Send books over Wi-Fi** or **Choose
  folders**.
- **Notice bar:** above the bottom cards, for an available update or an
  unexpected crash report. The **Library card** opens the folder browser.

### Reading stats

The **Reading stats** card shows today's or this week's time. Only a page with
nothing over it counts, for 2 seconds to 5 minutes. Its tabs are **Overview**
(week to all-time totals, a chart, streaks and an optional daily **goal**),
**Calendar** (swipe between months; tap a day for its sessions) and **Books**
(**All** or **Finished**, deleted books included). *Details* shows a book's
stats; the **Finished** sheet shows its reading time.

### Folder browser

Verso scans the folders setup found books in (`/mnt/us/documents` until a
folder list is saved), recursively for `.epub`, `.pdf`, `.cbz`, `.cbt`, `.md`
and `.markdown` files (ignoring dotfiles, `.sdr` folders and symlinks).
**Settings → Library → Library folders** lists them and the folders found with
books, each with its book count and a switch; switching one off hides its books
without deleting files or reading progress. Books loose at the top of the
Kindle, outside any folder, aren't shown; setup and Library folders say so.

- **Ordering:** subfolders first, by name (empty ones shown), then books. The
  **Sort** button here and in Search offers **Title** (default; a book's sort
  title when it has one, so *The Hobbit* files under H), **Author**,
  **Series**, **Recently read** and **Recently added** (newest file).
- **View** (bottom of the Sort menu): **Tiles** (covers) or **List** (title,
  author, series, progress; no page flash). Sort and View apply to Library and
  Search and are remembered; Home always shows covers.
- **Series order:** books whose metadata (calibre or EPUB 3) names a series come
  first, by series and number; the rest follow by the first number in the file
  name or title, so check the order where only some have metadata. Covers can
  show numbers (**Settings → Library → Series numbers on covers**).
- **Navigation:** tap a folder to enter it, the back arrow to go up, or the
  current path to see its full location. Swipe or tap the pager arrows to turn
  pages (they wrap: ‹ on the first page goes to the last). Tap the outlined
  page counter (`1 / N`) for a **Go to page** slider.
- **Folder previews** (**Settings → Library → Folder previews**): **Stack**
  (default, three covers, last read in front), **Latest** (that cover under a
  folder tab) or **Icon** (folder icon and book count).
- **Progress bars** show under covers and under List rows, as set in
  **Settings → Library → Progress bars**: **Style** *Solid* (default) or
  *Dotted* (small dots, the read ones larger). **Bar length follows book
  length** (default off) gives longer books longer bars (about a million
  characters fills the width) and shows unopened books' empty bars.
- **Finished & did-not-finish books:** finished covers show a dark check badge
  and a full progress bar; opening one again starts **re-reading** on the first
  forward page turn until you choose **Mark unfinished**. **Did not finish**
  books leave Home and **Reading** while keeping your place; a forward page turn
  or **Mark unfinished** resumes them.

### Browse by

**Browse by** (the button beside Sort) shows your **Folders**, **All books**
(one list, no folders), or the whole library grouped by **Authors**,
**Series**, **Genres** or **Status**
(**Reading**, **Unread**, **Finished**, **Did not finish**). Groups browse
like folders, and Verso remembers the view and your place.

- Authors go by surname, with shared books under each; series books stay in
  series order. Inside an author or genre, two or more books of a series share a
  sub-folder.
- Genres come from the books' own tags, with variants merged and labels such as
  *Retail* dropped. One needs two books.
- Moving, and making or renaming folders, only work in **Folders**. Long-press a
  group for **Open**, **Mark all finished** / **unfinished** or **Search in this
  group**.

### Search and touch keyboard

Tap **Search** (`🔍`) to filter by title, author, series, genre or filename
across **All books** or where you opened it (**This folder**, **This
author**, **This series**…, subfolders included). It starts there, or on All
books from Home and the top of a view. Accents don't matter: `di tim` finds
*Đi tìm*, `елка` finds *Ёлка*.

The touch keyboard types in **English** by default; turn on **Русский** or
**Dansk** in **Settings → Reading → Keyboard layouts**, and the globe key
switches between the layouts that are on. It has Shift (double-tap for Caps
Lock), `123`/`ABC` symbols, cursor arrows (`←`/`→`) and a submit key.

### Book actions, multi-select and moving

Long-press a book or folder for its action menu:

- **Book:** *Open*, *Details* (metadata, series, language, path, status and
  date), *Synopsis* (when present), *Mark finished* / *Mark unfinished*, *Mark
  did not finish* (for books in progress), *Remove from Home* (on Home),
  *Select*, *Move* and *Delete…* (removes the book, reading state, cached cover
  and KOReader `.sdr`).
- **Folder:** *Open*, *Details*, *Search in this folder*, *Mark all finished* /
  *unfinished*, *Select*, *Move*, *New folder…*, *Rename…* and *Delete…*
  (confirms recursive counts). Library root folders can't be selected, moved,
  renamed or deleted.

**Select** ticks several items across pages (**Select all**, **Move**,
**Delete…**). **Move** carries items to another folder: tap **Paste**; name
clashes offer **Skip** or **Keep both** (with **Apply to all**). Moving keeps
the reading position and the `.sdr` folder.

---

## 3. Reading

Verso reads **EPUB** (`.epub`, 2 and 3), **PDF** (`.pdf`), **CBZ/CBT** comics (`.cbz`, `.cbt`) and **Markdown** (`.md`, `.markdown`:
CommonMark with GFM tables, strikethrough, task lists and footnotes). Books
must be DRM-free: a DRM-protected EPUB shows a notice instead of opening, and
Amazon's AZW3, KFX and MOBI books aren't supported.

- **PDFs and comics:** password-protected or unreadable files show a notice
  instead of opening. PDFs support **Contents**, **Search** and page
  **Bookmarks** (no text selection or dictionary lookup yet).
- **Comics:** a `.cbz` (ZIP) or `.cbt` (TAR) of page images, read in page order
  with the PDF **Page view**. Pages may be JPEG, PNG, GIF, TIFF, BMP, JPEG 2000
  or WebP (animated WebP stays blank). Title and writer come from
  `ComicInfo.xml`, else the file name. No Search or Contents, and dark mode
  leaves the pages as drawn; only the bars go dark. CBR and CB7 aren't supported.

- **Markdown frontmatter:** optional YAML at line 1: `title` (else the first
  `#` heading, then filename), `author`/`authors`, `lang`/`language`,
  `description`/`synopsis`, `series`, `series_index`, `tags` (a list or
  comma-separated; its genres) and `cover`.
- **Markdown images and covers:** relative `cover:` paths and `![](image.png)`
  resolve inside the `.md` folder (a single-file Wi-Fi **Books** upload sends
  only the `.md`; copy companion images by USB or **Files**).

### Turning pages and menus

- **Tap zones** (**Settings → Reading → Tap zones**): **Standard** (default: left
  30% goes back, right, top and bottom forward), **Left-handed** (right 30%
  back, the rest forward) or **Halves**. The centre box always opens the
  **Reader Menu**.
- **Swipes:** left for next page, right for previous, up from the bottom edge
  for the **Reader Menu**, down from the top edge for the **Top Drawer**.
- **Page-turn buttons:** on an Oasis the top button goes to the next page and
  the bottom one back; in landscape, right is next and left is back. Held the
  other way up, the buttons trade places and jobs. **Settings → Reading → Swap
  page buttons** turns them round (remotes aren't affected). They also page
  through the library and any list or sheet with pages, such as **Contents**.
- **Remotes:** Verso doesn't pair remotes, but reads the Kindle's. Amazon's
  **Kindle Click** needs no setup; with **HID Passthrough**, a paired remote's
  page, arrow, volume, Enter and Space keys turn pages. To remap buttons, use
  **Button Mapper** (1.6.0+), **Auto** tab, *Next page* / *Previous page* (the
  **Kindle** tab's don't reach Verso, or follow your tap zones).
- **Bookmark corner:** the top-right corner toggles a page bookmark (turn it off
  in **Settings → Reading → Tap zones**).
- **Confirm before exiting** (**Settings → Reading**, off by default): Exit asks
  first, and while SSH runs offers to stop it. Off, SSH keeps running after exit.
- **Back pill:** after a jump (Contents, Notes, arrows, slider or link),
  `← Back to p. N` returns in one tap; it goes once you turn pages again.

### Top Drawer

Pull down from the top edge anywhere (or tap the battery icon on Home/Library,
or `☀` / battery in the Reader Menu) to open the **Top Drawer**:

- **Light** and **Warmth** sliders (0–24; no Warmth without warm LEDs).
- Up to 8 quick tiles, the same everywhere. New installs have **Wi-Fi**,
  **Bluetooth** (Kindles that have it; pair in Amazon's Settings; switching off
  shows at once, though the Kindle may take about 20 s to finish), **Dark
  mode** (covers, pictures and QR codes stay normal; coloured text adjusts to
  stay legible), **Orientation**, **Refresh** (full-screen flash to clear
  ghosting), **Transfer** and **Settings**; installs from before tiles could be
  chosen keep **SSH** too.
- More to add: **SSH**, **Sleep** (like the power button; not during an update
  download or with Keep awake on), **Exit** (to the Kindle's home) and **Report** (saves a [problem report](#problem-reports)).

Choose and order them in **Settings → Display → Top Drawer**: tap a number to
turn a tile off, ▲/▼ to move it, or a tile under **More tiles** to add it.
**Settings** is always last; **Reset to default** restores the new-install set.

**Orientation** (also in Settings → Display) has four arrows: tap the side that
should be the top. Oasis Kindles add **Auto-rotate** (off by default), which
follows the way you hold them. It waits while they lie flat or a menu, sheet or
other screen is open (Settings pages turn unless something is being typed or
switched). An arrow turns it off; the tile reads **Auto** or **Locked**.

**Automatic Wi-Fi** (on by default; **Settings → Wi-Fi & transfer**) keeps
Wi-Fi off while you read. Wikipedia, Translate, Wi-Fi transfer, updates,
downloads and a running SSH server turn it on themselves; it goes off 3 minutes
after the last is done, and when the Kindle sleeps. The tile says **Auto**: tap
it to keep Wi-Fi on until the Kindle sleeps (**On**), tap again to go back.
Leaving Verso, even by a crash, puts Wi-Fi back as it was, unless that would
cut a running SSH server. Bluetooth stays on, but a remote may drop briefly
when Wi-Fi goes off.

### Reader Menu, Contents, Search and Footnotes

- **Reader Menu:** a top bar (back, title, **Bookmark ribbon**, **Search**,
  light, battery) and a bottom panel with progress, a jump slider with chapter
  buttons (`‹` / `›`), and two action pills: **Contents** | **Notes**, and
  **Aa** (opens **Text**, or **Page view** for PDFs and comics) | **Layout**.
- **Contents:** paged, indented by level, opening at the current entry (marked
  with a bar) and showing the current page. Tables longer than two pages open
  folded to the top level except around the current entry: tap `▸` / `▾` to
  open or fold a section, and a title to go there.
- **Search in book:** streams matches with chapter, page and context; tapping
  one shows a bottom bar (Prev / Next / Results / Return / Fold / Close). The
  `⌄` button (or a swipe down) folds it so the whole page shows: the bottom
  bar then shows the query and `‹ 10 of 200 ›` to keep stepping, and
  **Show bar** or a swipe up from the bottom edge brings it back. With the
  bottom bar off, a short line on the bottom edge marks where to tap.
- **Footnotes and links:** a footnote marker opens a paged **Note** sheet (with
  **Go to note** for the full passage). Other internal links jump, with the back
  pill.
- **Image viewer:** long-press any diagram, illustration or inline SVG on a page
  (tiny inline icons and nearby text still select text; tapping a linked image
  follows its link) to open it full screen. Blank margins trim automatically on
  open (tap **Trim** to restore them); **Rotate** turns 90°, **−** / **+** step
  through `Fit`–`4×`, dragging pans on lift, and tapping elsewhere toggles the
  bar.
- **End of book:** turning onto the last page marks the book **Finished**.
  Tapping forward again opens the **Finished** sheet: **Undo**, **Next** (the
  next book in the folder, if any) and **Home**.

---

## 4. Typography and page layout

Typography and layout are **global**, so books reopen instantly from cache.

- **Text** (Reader Menu → **Aa** or **Settings → Reading → Text**, two tabs —
  **Text** and **Format**, tap or swipe between them — with live preview above the sheet):
  - **Text tab:** **Font** (bundled **Literata** default, the Kindle's fonts,
    font packs from [Downloads](#downloads), `/mnt/us/fonts/` `.ttf`/`.otf`
    files, plus **Publisher font** when embedded; **← Font** returns to the
    sheet and **×** closes to the book), **Size** 6–24 pt, **Weight** 300–700
    (400 regular; fonts without that weight are thickened or thinned), **Line
    spacing** 90–200%, **Contrast** (darker or lighter letters, without laying
    the book out again), **Hyphenation** and **Book styles** (off ignores the
    book's own CSS).
  - **Format tab:** **Word spacing** 50–200%, **Alignment** (the book's,
    *Left* or *Justify*) and **Paragraphs** (the book's, *Indent*, *Spaced* or
    *Both*). Hold `−` / `+` on a number to repeat.
- **Page view** (Reader Menu → **Page view** for PDFs and comics, remembered per
  book): **View** (*Page* fits the page, *Width* steps down in overlapping
  screen-high parts, *Columns* steps down the left half then the right),
  **Crop margins** (trims blank margins automatically) and **Contrast** (`-3`
  to `+5`).
- **Layout** (Reader Menu → **Layout** or **Settings → Reading → Page layout**, a full-screen editor):
  - **Top bar** (default Off) and **Bottom bar** (default On: chapter title,
    page / total, percent): three tappable slots each (left, centre, right).
    Pick *Nothing* or any of 14 items: *Chapter title*, *Chapter and pages
    left*, *Book title*, *Author*, *Pages left in chapter*, *Page in chapter*,
    *Time left in chapter*, *Percent*, *Page / total*, *Book page* (publisher
    page numbers when the EPUB has them, else stable ~1,024-character pages),
    *Time left in book*, *Clock (24 h)*, *Clock (12 h)*, *Battery*. Time-left
    estimates learn your reading pace.
  - **Progress line:** Off, Top or Bottom (default), with optional **Chapter
    marks**, in a thin strip between the text and its bar (or alone when the bar
    is off). Bars hug the screen edge, so they take little room from the text.
  - **Margins:** Side (default 3 mm), Top (2 mm) and Bottom (2 mm), each
    2–20 mm, with **Reset** to restore defaults. Landscape centres the text
    column.
- **Refresh interval** (**Settings → Display → Full page refresh**): *Every
  page*, *Every 6*, *Every 12* or *Never* (default). Chapter starts and images
  always flash; rapid flipping defers periodic flashes. Dark mode has its own
  settings (below).
- **Text shaping** (**Settings → Advanced**): *Light* (default, HarfBuzz
  kerning without ligatures), *Full* (HarfBuzz ligatures and complex scripts) or
  *FreeType* (fastest layout, simpler spacing). **Hanging punctuation**
  (default On) lets punctuation at line ends sit in the margin. Both apply from
  the next book open.

---

## 5. Highlights, notes, bookmarks and export

- **Single word:** long-press a word and lift to open the dictionary card
  (which also has *Highlight*, *Note*, *Search* and *Extend*).
- **Passage:** long-press and drag, or adjust the handles after lifting, to
  open the floating bar: **Highlight**, **Note**, **Search**, **Dict**,
  **Wiki**, **Translate**, **Extend**. To cross a page, tap **Extend**, turn
  pages and tap where the passage ends, then **Done**.
- **Editing:** tap a highlight to view it, add, edit or delete its note, or
  remove it. Toggle page bookmarks with the top-right corner or the Reader
  Menu ribbon.
- **Notes screen** (Reader Menu → **Notes**): highlights and bookmarks in
  reading order, with an **All · Highlights · Bookmarks** filter, **Import from
  KOReader** and **Export**.
- **Export:** UTF-8 Markdown in `/mnt/us/verso/data/exports/<Title> (<id>).md`,
  grouped by chapter, with the page in the current layout (*p. 57 of 412*, plus
  the publisher page when the book has one) for entries found in the text. The
  Wi-Fi transfer web app also downloads highlights per book or all at once as a
  zip, without page numbers.

---

## 6. Dictionaries, Wikipedia and Translate

The lookup card has three tabs. **Dictionary** works offline, with **StarDict**
dictionaries (`.ifo`, `.idx`, `.dict`, optional `.syn`, plain or gzipped) in plain
text, HTML, XDXF or Pango formatting.

### Installing dictionaries

- **Get dictionaries** (**Settings → Dictionaries & translation → Get
  dictionaries**, or **Manage dictionaries**): free packs (Wiktionary, WordNet,
  Webster's 1913, Moby Thesaurus) sorted with your books' languages first and
  searchable by English or native language name. Packs download in the
  background (resuming if interrupted), unpack into the fixed **Downloads**
  folder (`/mnt/us/verso/dictionaries/`), and are ready on first lookup.
- **Your own StarDict files:** put unpacked folders in
  `/mnt/us/verso/data/dictionaries/`, or upload `.zip`, `.tar.gz`, `.tar.bz2`
  or loose files in the Wi-Fi transfer web app's **Dictionaries** tab. On the
  Kindle, Verso also includes `/mnt/us/koreader/data/dict`. Add or remove
  folders in **Dictionaries → Folders** and tap **Rescan** after copying by USB.

### Sets, languages and word forms

Open **Settings → Dictionaries & translation → Dictionaries** (or **Manage
dictionaries** from any lookup) to enable, disable and reorder dictionaries,
create language-specific **sets** and assign language codes. Verso picks a
book's set override, its detected language, the word's script or **Default**.

Inflected words are matched back to dictionary headwords automatically:

- **English:** built-in rules and WordNet 3.0 irregular exceptions.
- **Russian:** the OpenCorpora pack from [Downloads](#downloads) (handles
  `ё`/`е` and stress marks). Kindles that had it built in keep it.
- **Other languages:** copy UTF-8 or ISO-8859-1 **Hunspell** `.aff` and `.dic`
  files (named by language, e.g. `de_DE.aff`/`.dic`, up to 16 MiB) into
  `/mnt/us/verso/data/hunspell/` (or one subfolder below it).

### Using the lookup card

Tap the query in the header to edit it; use `‹` / `›` or tap the dictionary name
to switch matches; `⤢` expands the card in portrait. **Tap any word inside a
definition** to look it up (up to 24 levels deep; `←` steps back).

The card opens expanded, then at the size you last left it with `⤢`. The small
card stays at the bottom (right in landscape); turn off **Dictionaries → Lookup
card → Always at the bottom** to have it open away from the word.

### Wikipedia and Translate

Both send the word or passage to Wikipedia or Google only when you open their
tab; if that fails, tap **Retry**. With Automatic Wi-Fi an open tab turns Wi-Fi
on (“Connecting to Wi-Fi…”); otherwise they use Wi-Fi that's already on.

- **Wikipedia** opens a clear match or lists results (**Other matches**
  switches). It uses the book's language, else English, kept per book, and
  takes up to 300 characters (dictionaries take any length).
- **Translate** uses Google Translate (up to 4,000 characters) or an optional
  **DeepL** Free/Pro API key (**Settings → Dictionaries & translation →
  Translate**, or paste it in Wi-Fi transfer's **Translate** tab; `:fx` keys
  select Free, and unsupported languages or an empty key fall back to Google,
  with the line under the translation saying why). With a key saved, the
  **Google ▾ / DeepL ▾** button beside the languages switches the service for
  every book and translates again. It asks for a target language the first time
  and detects the source. Google may refuse some shared or VPN connections as
  busy.

---

## 7. Wi-Fi transfer web app

Start from the **Transfer** (`⇄`) icon on Home/Library, **Top Drawer → Wi-Fi
transfer** or **Settings → Wi-Fi & transfer → Wi-Fi transfer**.

Verso turns Wi-Fi on if needed (and off again if it did: at once with
Automatic Wi-Fi off, else after the 3 minutes), opens port 80 temporarily,
advertises **`http://verso.local`** over mDNS and shows a **4-digit pairing
code** and **QR code** (scanning it signs in; otherwise enter the code at
`http://verso.local` or the shown IP address). The server stops on **Done**,
sleep, USB exit or after 10 minutes idle.

- **Books:** drag and drop EPUB, PDF, CBZ, CBT or Markdown files into any folder
  (**+ New folder**; the library folder with the most books is preselected),
  search (accents don't matter), download or delete books. **Highlights**
  downloads per-book Markdown or **Download all (.zip)**.
- **Dictionaries:** upload StarDict archives or loose files and remove
  installed dictionaries (rescans automatically on **Done**).
- **Files:** browse `/mnt/us` with shortcuts (*Books*, *Fonts*, *Dictionaries*,
  *Exports*, *Sleep pictures*, *Reports*, *Everything*), upload, download,
  rename, move and delete. System paths are hidden; Verso's own app and live
  data and common jailbreak tools (KUAL, MRInstaller, usbnet…) are read-only
  unless developer mode is on, and deleting library or KOReader folders asks
  for a second confirmation.
- **Translate:** pick the service and paste or remove a DeepL key. The page
  isn't encrypted, so do this only on a network you trust.

---

## 8. Importing from KOReader

All KOReader imports are **one-way** (KOReader → Verso); Verso never modifies
KOReader's files.

- **On book open** (on by default; **Settings → Reading → Check KOReader
  progress**): if `Book.sdr/metadata.<ext>.lua` has a newer reading position on
  a different page, Verso offers **Go there** or **Stay here**.
- **Bulk library import** (**Settings → Library → KOReader import**): scans
  every indexed book's `.sdr` sidecar and `/mnt/us/koreader/history.lua`, previews
  how many books will update or be marked finished / did not finish and how many
  new highlights,
  notes and bookmarks it found, and imports them in one pass without
  overwriting newer Verso positions or re-marking books you explicitly
  unmarked. Highlights are placed when each book next opens; a bookmark whose
  page isn't in the book is dropped.
- **One book:** open it and choose **Reader Menu → Notes → Import from
  KOReader** to preview its highlights and bookmarks against the open book.
  Either import skips what the other already brought over, and what you
  removed.

---

## 9. Updates, downloads and rollback

Verso checks `updates.verso-reader.app` (a mirror of the GitHub Releases) over
HTTPS when it starts or the Kindle wakes, at most every 6 hours over Wi-Fi that
is already on (**Settings → Updates & downloads → Check automatically**), or on
demand via **Check for updates**. With Automatic Wi-Fi a check also runs when
Wi-Fi comes on for something else, and when Verso starts or the Kindle wakes a
day after the last check it turns Wi-Fi on itself, at most once a day (not
below 20% battery, unless charging).

- Every manifest is verified with a built-in **minisign** key and every
  component by SHA-256. Downloads need at least 20% battery (or a charger) and
  free space, keep the Kindle awake and resume on retry.
- When ready, the launcher swaps only the changed components using a crash-safe
  journal, keeps the previous version in `/mnt/us/verso/update/previous/` and
  starts the new build on a 2-minute trial. If it crashes, hangs or fails twice
  across power loss, the launcher **automatically rolls back** and explains why.
  If it can't finish switching at all (storage full, say), Verso doesn't start:
  plain text on the screen says *Verso couldn't finish switching versions*
  for 8 seconds and a problem report is saved. Free some space or restart the
  Kindle and try again, or install Verso again from its zip or KPM package.
- The offer shows the release notes, paged when long (swipe or ‹ ›). After an
  update, **What’s new** shows the notes of each version since yours (up to
  five) once; **Settings → Updates & downloads → What’s new** reopens this
  version’s.
- **Settings → Updates & downloads → Go back** undoes the last update; after
  installing or removing a download it's hidden until the next one.

### Downloads

**Settings → Updates & downloads → Downloads** links to **Get dictionaries**
and lists optional extras that updates then keep current: Russian word forms,
serif fonts (Charis, Source Serif 4, EB Garamond), Atkinson Hyperlegible, and
**Scripts** fonts (Thai, Armenian, Georgian, Khmer, Myanmar, Ethiopic, Sinhala,
Gurmukhi, Odia; Arabic, Hebrew, Indic and CJK already use the Kindle's own fonts
in the interface, lookup card and books).

- Where a download helps, Verso offers it while it can be installed: **More
  fonts…** ends Text → Font, **Dictionaries → Word forms** shows Russian word
  forms as *Not installed* with its size, and a Russian lookup that finds
  nothing offers **Download**.
- **Install** and **Remove** restart Verso to Home (the book's page is kept),
  with an update's checks and rollback. Installing needs an up-to-date Verso;
  removing needs no Wi-Fi, and the files are deleted at the next update or
  download.
- After fonts change, books lay out again: recent ones in the background,
  others the next time you open them.

---

## 10. Settings, sleep screen and problem reports

**Settings** (the gear on Home and Library, or the Top Drawer) lists eight
categories with their current values: **Reading**, **Display**, **Library**,
**Dictionaries & translation**, **Wi-Fi & transfer**, **Updates & downloads**
(with a dot while an update is available), **Help** and **Advanced**. Each
opens its own page; this guide names the setting where it matters. **Search**
(`🔍`, top right) finds a setting by its name or a related word (*night* finds
Dark mode); tap a result to open its page with the row marked; Back returns to
the results.

Two pages are worth a note:

- **Display:** orientation, full page refresh, [Sleep screen](#sleep-screen),
  [Top Drawer](#top-drawer) tiles and **Dark mode**, a page with the on/off
  switch and:
  - **Preset:** *Fewer flashes*, *Balanced* (default) or *Less ghosting* (with
    cleaner, more flickery updates where the screen supports them); sets the
    next three rows. Your own mix shows as *Custom*.
  - **Full refresh** (*As light*, *Every 6*, *12*, *24* or *Never*), **Flash
    chapter starts** (default Off) and **Pictures and covers** (*No flash*,
    *Changed area* [default] or *Full flash*). Text sheets never flash.
- **Wi-Fi & transfer:** Wi-Fi, Automatic Wi-Fi, Wi-Fi transfer and the **SSH
  server** (Dropbear + `sftp-server`, port 2222, key-only login via
  `/mnt/us/verso/ssh/authorized_keys`, advertised as `verso.local`). Turning
  Wi-Fi off here stops SSH too; turning it on again doesn't restart it.

**Developer mode:** tap the version line on **Updates & downloads** five times.
It allows live-data edits in Wi-Fi transfer's Files tab and adds **Developer**
to Advanced, with **Keep awake**: no idle sleep, power button or sleep cover
until the Kindle restarts, or you turn it or developer mode off.

### Sleep screen

A sleeping Kindle shows the cover of the book you're reading (or read last), or
its title. For your own pictures, put PNG or JPEG files in `verso/sleep/` (USB,
or Wi-Fi transfer's **Files → Sleep pictures**; no subfolders) and open
**Settings → Display → Sleep screen**:

- **Show:** *Book cover* (default), *Pictures*, or *Cover while reading* (the
  cover if it sleeps in a book, otherwise a picture).
- **Order:** *Shuffle* (default, no repeats until all have shown) or *In order*
  of names. **Fit:** *Fill* (default, crops) or *Fit* (whole picture).
- **Background:** what shows through a PNG's transparent parts and Fit's bars:
  *Transparent* (default, the screen you left, in dark mode too), *White* or
  *Black*.

The page counts pictures ready and skipped: damaged, another format, over 8,192
pixels a side, or over 25 megapixels (16 on 512 MB Kindles).

### Problem reports

**Settings → Help → Create problem report** (if Verso can't start, **KUAL →
Verso → Create problem report**) writes `report-<date>-<time>.txt` in
`/mnt/us/verso/reports/`. Unexpected exits save `crash-*.txt` (newest five kept).

Reports include a summary of recent sessions, version, update state,
non-identifying settings, up to 1,000 log lines and hardware diagnostics. Book
paths, library folders, API keys and the device's name are omitted or replaced
(`<book N>` / `<redacted>`); local network (LAN) IP addresses are kept.
Dictionary names, connected remote names, and names inside a faulty book
(chapter files, fonts) can remain, so review the text file before sharing it
publicly.

---

## 11. Known limitations in 0.2

- **PDFs and comics:** no text selection, highlights or dictionary lookup in
  PDFs; comics and manga read left to right only (no right-to-left mode).
- **Arabic and Indic scripts** need **Settings → Advanced → Text shaping →
  Full** to shape correctly; the default *Light* skips complex-script shaping.
- **Wi-Fi transfer** is plain HTTP on your local network, protected only by the
  pairing code: use it on networks you trust.
