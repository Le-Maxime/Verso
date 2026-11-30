# Verso User Guide

Verso is a calm e-reader for jailbroken Kindles. This guide covers installing
it, reading, organising your library, looking words up, transferring
books over Wi-Fi, importing from KOReader, updating and reporting problems.
The latest version lives online at [verso-reader.app/guide](https://verso-reader.app/guide),
alongside the [roadmap](https://verso-reader.app/roadmap).

---

## 1. Install, launch and uninstall

**Requirements:** a jailbroken Kindle on firmware **5.16.3+** with the
**Universal Hotfix** (for direct library launch — no KUAL needed), **KPM**
(recommended on 5.19.4+ where KUAL is broken) or **KUAL**. Older models run
on their last firmware and start Verso from **KUAL**: **5.16.2.1.1** on the
Paperwhite 3, Basic 2, Oasis 1 and Oasis 2, **5.13.6** on the Voyage, and
**5.12.2.2** on the Paperwhite 2 and Basic (2014). The supported-devices list is at
[verso-reader.app/install#devices](https://verso-reader.app/install#devices).

1. Download `verso-<version>.zip` from
   [verso-reader.app/install](https://verso-reader.app/install) and unpack it
   into `/mnt/us/` over USB, adding `verso/`,
   `extensions/verso/` and `documents/Verso.sh`.
2. Eject the Kindle and tap **Verso** in your Kindle library.

**Optional alternatives:**

- **KPM** (useful on firmware 5.19.4+ if `.sh` items don't index, or if you
  prefer a package manager): copy `verso-<version>.kpkg` to `/mnt/us/` over USB,
  eject, run `;kpm install file:///mnt/us/verso-<version>.kpkg` in the Kindle
  search bar (or without `;` over SSH / kterm), and launch with `;kpm launch verso`.
- **KUAL:** open **KUAL → Verso → Start Verso** (included in the same zip).

While Verso runs, its launcher pauses Amazon's UI and USB drive daemon so your
book storage stays mounted. Exiting (or any crash) always restores Amazon's home
screen. Verso refuses to start if KOReader is already running or the Kindle is
asleep.

- **Connecting USB while reading:** plugging into a computer opens a prompt
  with **Exit to connect to computer** (returns to Amazon's UI for USB transfer)
  and **Keep reading** (charges while staying in Verso). Wall chargers charge
  silently without prompting.
- **Where files live:** app and logs in `/mnt/us/verso/`, user data in
  `/mnt/us/verso/data/`, library launcher in `/mnt/us/documents/Verso.sh`, KUAL
  in `/mnt/us/extensions/verso/`, reports in `/mnt/us/verso/reports/`.
- **First launch:** a short setup (Welcome, Library folders, tap zones, page
  layout, KOReader import when KOReader is installed, gestures) runs over Home.
  Every choice saves at once and can be skipped; **Settings → Help → Run
  setup again** reopens it. Folders holding books are found and ticked for you.
- **Uninstall:** first copy `/mnt/us/verso/data/` to your computer to keep your
  progress, highlights, notes and exports. Then delete `/mnt/us/verso`,
  `/mnt/us/extensions/verso` and `/mnt/us/documents/Verso.sh` over USB (or run
  `;kpm uninstall verso`, which keeps `/mnt/us/verso/data/`). Verso never touches
  system files or your books.

---

## 2. Home and Library

Verso opens on **Home**:

- **Top bar:** Battery indicator (tap to open the Top Drawer), **Search**,
  **Rescan**, **Wi-Fi transfer**, **Settings** (shows a dot when an update is
  available) and **Exit**.
- **Continue reading:** the most recently opened book that is in progress (or
  being re-read), with cover, title, author, progress bar and percentage.
- **Recent books:** up to four recently opened books in progress or being
  re-read (three beside Continue reading in landscape).
- **Start reading:** when there are no other books in progress, up to eight
  unopened books to start with, newest files first (one row under Continue
  reading).
- **No books** (after the first scan): **Send books over Wi-Fi** or **Choose folders**.
- **Notice bar:** appears above the Library card for an available update or an
  unexpected crash report.
- **Library card:** tap to open the folder browser.

### Folder browser

By default, Verso scans `/mnt/us/documents`, plus any folders setup found books
in, recursively for `.epub`, `.md` and `.markdown` files (ignoring dotfiles, `.sdr` folders and symlinks).
Manage scanned folders in **Settings → Library → Add folder**; removing a folder
hides its books without deleting any files or reading progress.

- **Ordering:** subfolders come first, by name (empty ones are shown), then
  books. The **Sort** button here and in Search offers **Title** (default),
  **Author**, **Series**, **Recently read** and **Recently added** (newest file);
  one choice applies to both and is remembered.
- **Series order:** books whose metadata (calibre or EPUB 3) names a series come
  first, by series and number. The rest follow by the first number in the file
  name or title, so in a folder where only some books have metadata, check
  them if the order looks wrong.
  Covers show series numbers (**Settings → Display → Series numbers on covers**).
- **Navigation:** tap a folder to enter it, tap the back arrow to go up, or tap
  the current path to see its full location. Swipe left/right or tap the pager
  arrows to turn pages; the arrows wrap around, so ‹ on the first page goes to
  the last. Tap the outlined page counter (`1 / N`) for a **Go to page** slider.
- **Folder previews** (**Settings → Display → Folder previews**): **Stack**
  (default, three stacked covers with the most recently read in front),
  **Latest** (most recent cover under a folder tab), or **Icon** (folder icon
  and book count).
- **Finished books:** finished covers display a dark check badge and a full
  progress bar. Finishing a book is sticky — opening it again keeps the badge
  and starts **re-reading** with live progress until you choose **Mark
  unfinished**.
- **Rescan (`↻`):** picks up added, moved or changed books.

### Search and touch keyboard

Tap **Search** (`🔍`) on Home or inside any folder to filter by title, author or
filename across **All books** or **This folder** (including subfolders). Accents
don't matter: `di tim` finds *Đi tìm* and `елка` finds *Ёлка*.

The touch keyboard provides **English**, **Русский** and **Dansk** layouts
(cycle with the globe key), Shift (double-tap for Caps Lock), `123`/`ABC`
symbols, cursor arrows (`←`/`→`) and a submit key.

### Book actions, multi-select and moving

Long-press any book or folder to open its action menu:

- **Book:** *Open*, *Details* (metadata and series, language, path, reading
  status and finished date), *Synopsis* (when present), *Mark finished* /
  *Mark unfinished*, *Remove from continue reading* (on Home), *Select*,
  *Move* and *Delete…* (removes the book, reading state, cached cover and its
  KOReader `.sdr` metadata).
- **Folder:** *Open*, *Details*, *Search in this folder*, *Mark all finished* /
  *Mark all unfinished*, *Select*, *Move*, *New folder…*, *Rename…* and
  *Delete…* (confirms recursive book and other-file counts). Configured library
  root folders cannot be selected, moved, renamed or deleted.

Choose **Select** to tick multiple items across pages (**Select all**, **Move**,
**Delete…**). Choose **Move** to carry items to another folder and tap
**Paste**; name clashes offer **Skip** or **Keep both** (with **Apply to all**).
Moving a book preserves its reading position and KOReader `.sdr` folder.

---

## 3. Reading

Verso reads **EPUB** (`.epub`, EPUB 2 and 3) and **Markdown** (`.md`, `.markdown`:
CommonMark with GFM tables, strikethrough, task lists and footnotes).

- **Markdown frontmatter:** optional YAML at line 1 supports `title` (falls back
  to the first `#` heading, then filename), `author`/`authors`, `lang`/`language`,
  `description`/`synopsis`, `series`, `series_index` and `cover`.
- **Markdown images & covers:** relative `cover:` paths and `![](image.png)`
  images resolve inside the `.md` folder (single-file Wi-Fi **Books** upload
  sends the `.md` only; copy companion images via USB or **Files**).

### Turning pages and menus

- **Tap zones** (**Settings → Reading → Tap zones**):
  - **Standard** (default): left 30% goes back, right/top/bottom goes forward.
  - **Left-handed:** right 30% goes back, the rest goes forward.
  - **Halves:** left half back, right half forward.
  - The centre box always opens the **Reader Menu**.
- **Swipes:** swipe left for next page, right for previous page, up from the
  bottom edge for the **Reader Menu**, or down from the top edge for the **Top
  Drawer**.
- **Page-turn buttons:** on an Oasis, the top button goes to the next page and the
  bottom one back; in landscape, right is next and left is back. Turned the other
  way up, the buttons trade places and jobs. **Settings → Reading → Swap page
  buttons** turns them round (remotes aren't affected).
- **Remotes:** Verso doesn't pair remotes, but reads the Kindle's. Amazon's
  **Kindle Click** needs no setup; with **HID Passthrough**, a paired remote's
  page, arrow, volume, Enter and Space keys turn pages. To remap buttons, use
  **Button Mapper** (1.6.0+), **Auto** tab, *Next page* / *Previous page* (the
  **Kindle** tab's don't reach Verso, or follow your tap zones).
- **Bookmark corner:** tapping the top-right corner toggles a page bookmark
  (configurable in **Settings → Reading**).
- **Back pill:** after a jump (Contents, Notes, arrows, slider or link),
  `← Back to p. N` returns in one tap; it goes once you turn pages again.

### Top Drawer

Pull down from the top edge anywhere (or tap the battery icon on Home/Library,
or `☀` / battery in the Reader Menu) to open the **Top Drawer**:

- **Light** and **Warmth** sliders (0–24; no Warmth without warm LEDs).
- Up to 8 quick tiles, the same everywhere. New installs have **Wi-Fi**,
  **Bluetooth** (Kindles that have it; pair devices in Amazon's Settings;
  switching off shows at once, though the Kindle may take about 20 s to finish),
  **Dark mode** (covers, book pictures and QR codes stay normal; colored text
  adjusts luminance to remain legible), **Orientation**, **Refresh**
  (full-screen flash to clear ghosting), **Transfer** and **Settings**; installs
  from before tiles could be chosen keep **SSH** too.
- More to add: **SSH**, **Sleep** (like the power button; not during an update
  download or with Keep awake on), **Exit** (to the Kindle's home; asks first if
  SSH is running) and **Report** (saves a [problem report](#problem-reports)).

Choose and order them in **Settings → Display → Top Drawer**: tap a number to
turn a tile off, ▲/▼ to move it, or a tile under **More tiles** to add it.
**Settings** is always last. **Reset to default** restores the new-install set.

**Orientation** (also in Settings → Display) has four arrows: tap the side that
should be the top. Oasis Kindles add **Auto-rotate** (off by default), which
follows the way you hold them. It waits while they lie flat, or while a menu,
sheet or other screen is open (Settings pages turn unless something is being
typed or switched). An arrow turns it off, and the tile reads **Auto** or
**Locked**.

**Automatic Wi-Fi** (on by default; **Settings → Wi-Fi & transfer**) keeps
Wi-Fi off while you read. Wikipedia, Translate, Wi-Fi transfer, updates,
downloads and a running SSH server turn it on themselves; it goes off 3 minutes after the last is done,
and when the Kindle sleeps. The tile says **Auto**: tap it to keep Wi-Fi on
until the Kindle sleeps (**On**), tap again to go back. Leaving Verso, even by a
crash, puts Wi-Fi back as it was, unless that would cut a running SSH server. Bluetooth
stays on, but a remote may drop briefly when Wi-Fi goes off. Right after an
update from 0.1.0-beta.16 or older made inside Verso, Automatic Wi-Fi starts the
next time you open Verso.

### Reader Menu, Contents, Search and Footnotes

- **Reader Menu:** top bar has back (`←`), book title, **Bookmark ribbon**,
  **Search**, light shortcut and battery. Bottom panel shows chapter title,
  progress, a jump slider with previous/next chapter buttons (`‹` / `›`), and
  four buttons: **Contents**, **Notes**, **Text** and **Layout**.
- **Contents:** paged table of contents indented by level, opening at the
  current chapter (`•`).
- **Search in book:** streams matches with chapter, page and context snippet;
  tapping a result shows a bottom bar (Prev / Next / Results / Return / Close).
- **Footnotes & links:** tapping a footnote marker opens a paged **Note** sheet
  (with a **Go to note** button to jump to the full passage). Other internal
  links jump directly with the back pill.
- **End of book:** turning onto the last page marks the book **Finished**.
  Tapping forward again opens the **Finished** sheet with **Undo**, **Next**
  (the next book in the same folder, if any) and **Home**.

---

## 4. Typography and page layout

Typography and page layout are **global** across your library so books reopen
instantly from cache.

- **Text** (Reader Menu → **Text**, two pages, live preview above the sheet):
  - **Font:** bundled **Literata** (default), the Kindle's built-in fonts
    (Bookerly, Caecilia, Baskerville, Palatino, etc.), the font packs from
    [Downloads](#downloads), and any `.ttf`/`.otf` files you drop into
    `/mnt/us/fonts/`. Books with embedded fonts also list
    **Publisher font** first.
  - **Size** 6–24 pt, **Weight** 300–700 (400 regular; fonts without that
    weight are thickened or thinned), **Line spacing** 90–200% and
    **Hyphenation**.
  - On the second page: **Contrast** (darker or lighter letters, without
    laying the book out again), **Word spacing** 50–200%, **Paragraphs** (the
    book's, *Indent*, *Spaced*, or *Both* for a gap and an indent), **Alignment**
    (the book's, *Left* or *Justify*), and **Book styles** (off ignores the book's own CSS). Hold a
    side of a number to repeat.
- **Layout** (Reader Menu → **Layout**, full-screen editor applied on close):
  - **Top bar** (default Off) and **Bottom bar** (default On: chapter title,
    page / total, percent): three tappable slots each (left, centre, right).
    Pick *Nothing* or any of 13 items: *Chapter title*, *Chapter and pages
    left*, *Book title*, *Author*, *Pages left in chapter*, *Page in chapter*,
    *Time left in chapter*, *Percent*, *Page / total*, *Time left in book*,
    *Clock (24 h)*, *Clock (12 h)*, *Battery*. Time-left estimates learn your reading pace automatically.
  - **Progress line:** Off, Top or Bottom (default), with optional **Chapter marks**.
    It sits on its bar, or with that bar off, alone in a thin strip that
    leaves more room for text.
  - **Margins:** Side (default 3 mm), Top (2 mm) and Bottom (2 mm), each
    2–20 mm. Landscape centres the text column to keep line length comfortable.
- **Refresh interval** (**Settings → Display → Full page refresh**): *Every
  page*, *Every 6*, *Every 12* or *Never* (default). Chapter starts and images
  always flash; rapid flipping defers periodic flashes. Dark mode has its own
  settings (below).
- **Text shaping** (**Settings → Advanced**): *Light* (default, HarfBuzz
  kerning without ligatures), *Full* (full HarfBuzz ligatures and complex
  scripts) or *FreeType* (fastest layout, simpler spacing). **Hanging
  punctuation** (default On) lets punctuation at line ends sit in the margin.
  Both apply from the next book open.

---

## 5. Highlights, notes, bookmarks and export

- **Single word:** long-press a word and lift to open the dictionary card
  (which also has *Highlight*, *Note*, *Search* and *Extend* buttons along the
  bottom).
- **Passage:** long-press and drag — or adjust the start/end handles after
  lifting — to open the floating bar: **Highlight**, **Note**, **Search**,
  **Dict**, **Wiki**, **Translate**, **Extend**.
- **Cross-page passage:** tap **Extend** to turn pages forward or back and
  tap where the passage ends, then **Done** for the passage bar.
- **Editing:** tap any highlight on the page to view, add/edit/delete its note
  or remove the highlight. Toggle page bookmarks with the top-right corner or
  the Reader Menu ribbon.
- **Notes screen** (Reader Menu → **Notes**): lists highlights and bookmarks in
  reading order with an **All · Highlights · Bookmarks** filter, **Import from
  KOReader** and **Export**.
- **Export:** writes UTF-8 Markdown to
  `/mnt/us/verso/data/exports/<Title> (<id>).md` grouped by chapter. Entries
  found in the text have their page in the current layout (*p. 57 of 412*). Highlights are also
  downloadable per book or all at once as a zip from the Wi-Fi Transfer web app,
  without page numbers.

---

## 6. Dictionaries, Wikipedia and Translate

The lookup card has three tabs. **Dictionary** works offline, with **StarDict**
dictionaries (`.ifo`/`.ifo.gz`, `.idx`/`.idx.gz`, `.dict`/`.dict.dz`, optional
`.syn`) in plain text, HTML, XDXF or Pango formatting.

### Installing dictionaries

- Put unpacked StarDict folders in `/mnt/us/verso/data/dictionaries/`, or
  upload `.zip`, `.tar.gz`, `.tar.bz2` or loose files in the Wi-Fi Transfer web
  app's **Dictionaries** tab.
- On the Kindle, Verso also includes `/mnt/us/koreader/data/dict` by default so
  existing KOReader dictionaries work immediately. Add or remove folders in
  **Settings → Dictionaries & translation → Dictionaries →
  Folders** and tap **Rescan** after copying files by USB.

### Sets, languages and word forms

Open **Settings → Dictionaries & translation → Dictionaries** (or **Manage
dictionaries** from any lookup) to enable, disable and reorder dictionaries,
create language-specific **sets** and assign language codes. Verso automatically picks a book's set
override, its detected language, the word's script or **Default**.

Inflected words are matched back to dictionary headwords automatically:

- **English:** built-in rules and WordNet 3.0 irregular exceptions.
- **Russian:** the OpenCorpora pack from [Downloads](#downloads) (handles
  `ё`/`е` and stress marks). Kindles that had it built in keep it.
- **Other languages:** copy UTF-8 or ISO-8859-1 **Hunspell** `.aff` and `.dic`
  files (named by language, e.g. `de_DE.aff`/`.dic`, up to 16 MiB) into
  `/mnt/us/verso/data/hunspell/` (or one subfolder below it).

### Using the lookup card

Tap the query in the header to edit or type a word; use `‹` / `›` or tap the
dictionary name to switch matches; tap `⤢` to expand in portrait. **Tap any
word inside a definition** to look it up recursively (up to 24 levels deep;
`←` steps back).

The card opens expanded, then at the size you last left it with `⤢`. The small
card stays at the bottom (right in landscape); turn off **Dictionaries → Lookup
card → Always at the bottom** to have it open away from the word.

### Wikipedia and Translate

Both send the word or passage to Wikipedia or Google only when you open their
tab; if that fails, tap **Retry**. With Automatic Wi-Fi an open tab turns Wi-Fi
on (“Connecting to Wi-Fi…”); otherwise they use Wi-Fi that's already on.

- **Wikipedia** opens a clear match or lists the results (**Other matches**
  switches). It uses the book's language, else English; a choice is kept per book.
  It takes up to 300 characters; dictionaries take any length.
- **Translate** uses Google Translate by default (up to 4,000 characters), or an
  optional **DeepL** Free/Pro API key (**Settings → Dictionaries & translation →
  Translate**, or paste it in Wi-Fi transfer's **Translate** tab — `:fx` keys select Free
  automatically, and unsupported languages or an empty key fall back to Google;
  the line under the translation then says why). With a key saved, the
  **Google ▾ / DeepL ▾** button beside the languages switches the service for
  every book and translates again.
  It asks for a target language the first time and detects the source. Google
  may refuse some shared or VPN connections as busy.

---

## 7. Wi-Fi transfer web app

Start from the **Transfer** (`⇄`) icon on Home/Library, **Top Drawer → Wi-Fi transfer**
or **Settings → Wi-Fi & transfer → Wi-Fi transfer**.

Verso turns Wi-Fi on if needed (and off again if it turned it on: at once with
Automatic Wi-Fi off, else after the 3 minutes), opens port 80 temporarily, advertises **`http://verso.local`** over
mDNS and shows a **4-digit pairing code** and **QR code** (scanning the QR code
signs in automatically; otherwise enter the code at `http://verso.local` or the
shown IP address). The server stops on **Done**, sleep, USB exit or after 10
minutes idle.

- **Books:** drag-and-drop EPUB or Markdown files into any folder (with **+ New folder**; the
  library folder with the most books is preselected), search (accents don't matter), download or delete books. Switch to **Highlights** to download
  per-book Markdown or **Download all (.zip)**.
- **Dictionaries:** upload StarDict archives or loose files and remove
  installed dictionaries (rescans automatically on **Done**).
- **Files:** browse `/mnt/us` with shortcuts (*Books*, *Fonts*, *Dictionaries*,
  *Exports*, *Sleep pictures*, *Reports*, *Everything*), upload, download, rename, move and delete. System
  and jailbreak paths are hidden, Verso's own app and live data are read-only
  unless developer mode is on, and deleting library or KOReader folders asks
  for a second confirmation.
- **Translate:** pick the service and paste or remove a DeepL key.

---

## 8. Importing from KOReader

All KOReader imports are **one-way** (KOReader → Verso); Verso never modifies
KOReader's files.

- **On book open** (on by default; **Settings → Reading → Check KOReader
  progress**): if `Book.sdr/metadata.epub.lua` has a newer reading position on
  a different page, Verso offers a card with **Go there** and **Stay here**.
- **Bulk library import** (**Settings → Library → KOReader import**):
  scans every indexed book's `.sdr` sidecar and
  `/mnt/us/koreader/history.lua`, previews how many books will update or be
  marked finished and how many new highlights, notes and bookmarks it found,
  and imports them in one pass without overwriting newer Verso positions or
  re-marking books you explicitly unmarked. Highlights are placed when each
  book next opens; a bookmark whose page isn't in the book is dropped.
- **One book:** open it and choose **Reader Menu → Notes → Import from
  KOReader** to preview its highlights and bookmarks against the open book.
  Either import skips what the other already brought over, and what you
  removed.

---

## 9. Updates, downloads and rollback

Verso checks `updates.verso-reader.app` (a mirror of the GitHub Releases) over
HTTPS when it starts or the Kindle wakes, at most every 6 hours over Wi-Fi that
is already on (**Settings → Updates & downloads → Check automatically**), or on demand via
**Check for updates**. With Automatic Wi-Fi a check also runs when Wi-Fi comes
on for something else. When Verso starts or the Kindle wakes a day after the
last one, it turns Wi-Fi on itself, at most once a day (not below 20% battery,
unless charging).

- Every manifest is verified with a built-in **minisign** key before parsing,
  and every component by SHA-256. Downloads need at least 20% battery (or a
  charger) and free space, keep the Kindle awake and resume on retry.
- When ready, the launcher swaps only the changed components using a crash-safe
  journal, keeps the previous version in `/mnt/us/verso/update/previous/` and
  starts the new build on a 2-minute trial. If it crashes, hangs or fails twice
  across power loss, the launcher **automatically rolls back** and explains why.
- The offer shows the release notes, paged when long (swipe or ‹ ›). After an
  update, **What’s new** shows the notes of each version since yours (up to five)
  once; **Settings → Updates & downloads → What’s new** reopens this version’s.
- **Settings → Updates & downloads → Go back** undoes the last update; after installing or
  removing a download it's hidden until the next one.

### Downloads

**Settings → Updates & downloads → Downloads** lists optional extras that updates then keep
current: Russian word forms, serif fonts (Charis, Source Serif 4, EB Garamond)
and Atkinson Hyperlegible.

- **Install** and **Remove** restart Verso, with an update's checks and rollback.
  Installing needs an up-to-date Verso; removing needs no Wi-Fi, and the files
  are deleted at the next update or download.
- After fonts change, books lay out again: recent ones in the background, others
  the next time you open them.

---

## 10. Settings, sleep screen and problem reports

**Settings** (the gear on Home and Library, or the Top Drawer) lists eight
categories with their current values; each opens its own page. A dot on Updates
means an update is available.

- **Reading:** tap zones, swap page buttons, bookmark corner, KOReader progress.
- **Display:** orientation, full page refresh, [Sleep screen](#sleep-screen),
  [Top Drawer](#top-drawer) tiles and **Dark mode**, a page with the on/off
  switch and:
  - **Preset:** *Fewer flashes*, *Balanced* (default) or *Less ghosting* (with
    cleaner, more flickery updates where the screen supports them); sets the
    next three rows. Your own mix shows as *Custom*.
  - **Full refresh** (*As light*, *Every 6*, *12*, *24* or *Never*), **Flash
    chapter starts** (default Off) and **Pictures and covers** (*No flash*,
    *Changed area* [default] or *Full flash*). Text sheets never flash.
- **Library:** library folders, folder previews, series numbers, KOReader import.
- **Dictionaries & translation:** dictionaries and Translate.
- **Wi-Fi & transfer:** Wi-Fi, Automatic Wi-Fi, Wi-Fi transfer and the **SSH
  server** (Dropbear + `sftp-server`, port 2222, key-only login via
  `/mnt/us/verso/ssh/authorized_keys`, advertised as `verso.local`). Turning
  Wi-Fi off here stops SSH too; turning it on again doesn't restart it.
- **Updates & downloads:** check for updates, What’s new, Go back and
  [Downloads](#downloads).
- **Help:** run setup again, create a [problem report](#problem-reports).
- **Advanced:** text shaping and hanging punctuation.

**Search** (`🔍`, top of the list) finds a setting by its name or a related word
(*night* finds Dark mode). Tap a result to open its page, with the row marked in
the margin; Back returns to the results.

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
non-identifying settings, up to 1,000 log lines and hardware diagnostics.
Book paths, library folders, API keys, the device's name and network addresses
are automatically omitted or replaced (`<book N>` / `<redacted>`). Dictionary
names, connected remote names, and names inside a faulty book (chapter files,
fonts) can remain, so review the text file before sharing it publicly.
