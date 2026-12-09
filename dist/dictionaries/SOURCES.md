# Dictionary sources

Verso's downloadable dictionaries are built from free sources by
`vdict-build` (`crates/verso-dict`). [`packs.toml`](packs.toml) lists every
pack, its source and its licence. This file says where each source comes from
and how to rebuild a pack from it, which is the source offer share-alike and
GPL data need. Each pack also carries this in its `LICENSE.txt` and
`pack.json`.

## Wiktionary (CC BY-SA 4.0, also GFDL)

Wiktionary text by its contributors, as structured JSON from
[Wiktextract](https://github.com/tatuylonen/wiktextract) on
[kaikki.org](https://kaikki.org/), which publishes it under Wiktionary's
licences.

| Source | Download | Packs |
|---|---|---|
| English Wiktionary | <https://kaikki.org/dictionary/raw-wiktextract-data.jsonl.gz> (all languages, about 3 GB) | English, and German, French, Spanish, Italian, Portuguese, Russian, Polish, Dutch, Swedish, Ukrainian, Czech, Greek, Latin, Vietnamese and Thai explained in English |
| German, French, Spanish, Russian, Italian, Portuguese, Polish and Dutch Wiktionary | `https://kaikki.org/dictionary/downloads/<code>/<code>-extract.jsonl.gz` | Each language explained in itself |

A pack keeps the entries whose `lang_code` is its language. Each headword
becomes one article: part of speech, pronunciation (IPA), numbered senses with
their labels, and, in full packs, up to two examples per sense and the
etymology. Quotations, translations, tables and the rest are left out. Compact
packs also leave out examples and etymology. Inflected forms a lemma lists,
and entries that are only "form of" another headword, become StarDict
synonyms, so looking up a form finds its lemma.

## Open English WordNet (CC BY 4.0)

[Open English WordNet](https://en-word.net/) 2025, by John P. McCrae and its
contributors, based on Princeton WordNet 3.0. Download:
<https://github.com/globalwordnet/english-wordnet/releases> (`english-wordnet-2025.xml.gz`,
WN-LMF XML). Pack: English (WordNet).

Each written form becomes one article: its parts of speech (noun, verb,
adjective, adverb), pronunciations, and its senses with their definitions,
the synset's other words as synonyms, and up to three examples. The irregular
forms WordNet lists become StarDict synonyms.

## GCIDE (GPL 3.0 or later)

[GCIDE](https://gcide.gnu.org.ua/) 0.54, the GNU Collaborative International
Dictionary of English: Webster's Revised Unabridged Dictionary (1913) with
later additions. Download: <https://ftp.gnu.org/gnu/gcide/> (`gcide-0.54.tar.xz`;
the builder reads the unpacked `CIDE.A`…`CIDE.Z`). Pack: English (classic,
Webster's 1913). Its `LICENSE.txt` carries the GPL in full.

Each headword becomes one article, its entries in source order:
pronunciation in Webster's respelling, part of speech, etymology (Greek
restored from GCIDE's transliteration), senses, quotations with their
authors, notes and collocations. Headword lines and source notes such as
`[1913 Webster]` are left out. Inflections, derived words and other
spellings become StarDict synonyms.

## CC-CEDICT (CC BY-SA 4.0)

[CC-CEDICT](https://cc-cedict.org/wiki/), the community Chinese–English
dictionary published by MDBG, based on CEDICT by Paul Andrew Denisowski.
Download: <https://www.mdbg.net/chinese/export/cedict/cedict_1_0_ts_utf-8_mdbg.txt.gz>.
Pack: Chinese–English (CC-CEDICT).

Each Simplified headword becomes one article: its readings in pinyin with
tone marks, each with its numbered English senses and, when it differs, its
Traditional form. A Traditional form that maps one to one onto a
Simplified word becomes a StarDict synonym of it. One that shares its Simplified form
with other Traditional words (`髮` and `發` are both `发`) gets an article
of its own readings, so looking it up shows only the words it can be.

## Moby Thesaurus (public domain)

Grady Ward's Moby Thesaurus, from [Project Gutenberg](https://www.gutenberg.org/ebooks/3202)
(`mthesaur.txt`). Pack: English thesaurus (Moby). Each root word becomes
an article listing its synonyms and related words.

## Rebuilding

```sh
scripts/build-dictionaries.sh                   # every pack
scripts/build-dictionaries.sh de-en-wiktionary  # some packs
```

The script downloads each source into `target/dictionaries/sources/` (and
unpacks GCIDE there) and
writes `target/dictionaries/<id>-<hash>.tar.gz`, its catalog entry
`<id>.json` and the unpacked files in `<id>/`. Or run the builder on a
source you already have:

```sh
cargo run --release -p verso-dict --bin vdict-build -- \
    --packs dist/dictionaries/packs.toml --id en-wiktionary --input raw-wiktextract-data.jsonl.gz --out out
```

`--input` is the downloaded file, except for GCIDE: its unpacked folder.
Packs of other sources than Wiktionary build one at a time.

Builds are deterministic: the same source and builder give the same bytes.
A pack's version is a hash of its content, so a rebuild that changes nothing
keeps it.

The published packs come from `.github/workflows/dictionaries.yml`, which
runs this script monthly, uploads the archives that changed and publishes the
signed catalog.
