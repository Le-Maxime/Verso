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
| English Wiktionary | <https://kaikki.org/dictionary/raw-wiktextract-data.jsonl.gz> (all languages, about 3 GB) | English, and German, French, Spanish, Italian, Portuguese, Russian, Polish, Dutch, Swedish, Ukrainian, Czech, Greek and Latin explained in English |
| German, French, Spanish, Russian, Italian, Portuguese, Polish and Dutch Wiktionary | `https://kaikki.org/dictionary/downloads/<code>/<code>-extract.jsonl.gz` | Each language explained in itself |

A pack keeps the entries whose `lang_code` is its language. Each headword
becomes one article: part of speech, pronunciation (IPA), numbered senses with
their labels, and, in full packs, up to two examples per sense and the
etymology. Quotations, translations, tables and the rest are left out. Compact
packs also leave out examples and etymology. Inflected forms a lemma lists,
and entries that are only "form of" another headword, become StarDict
synonyms, so looking up a form finds its lemma.

## Rebuilding

```sh
scripts/build-dictionaries.sh                   # every pack
scripts/build-dictionaries.sh de-en-wiktionary  # some packs
```

The script downloads each source into `target/dictionaries/sources/` and
writes `target/dictionaries/<id>-<hash>.tar.gz`, its catalog entry
`<id>.json` and the unpacked files in `<id>/`. Or run the builder on a
source you already have:

```sh
cargo run --release -p verso-dict --bin vdict-build -- \
    --packs dist/dictionaries/packs.toml --id en-wiktionary --input raw-wiktextract-data.jsonl.gz --out out
```

Builds are deterministic: the same source and builder give the same bytes.
A pack's version is a hash of its content, so a rebuild that changes nothing
keeps it.
