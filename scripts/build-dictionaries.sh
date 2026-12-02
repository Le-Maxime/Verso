#!/usr/bin/env bash
# Builds dictionary packs from dist/dictionaries/packs.toml with the host's
# vdict-build: downloads each source once (kept under target/), then builds
# every requested pack of that source (Wiktextract packs in one pass over it).
#
# Output: target/dictionaries/<id>-<hash>.tar.gz, <id>.json (its catalog
# entry) and <id>/ (the unpacked files). Skips a source whose download, the
# builder, packs.toml and this script are unchanged since its last build.
#
#   scripts/build-dictionaries.sh                   build every pack
#   scripts/build-dictionaries.sh de-en-wiktionary  build these packs
#   scripts/build-dictionaries.sh --force           rebuild even if up to date
#   scripts/build-dictionaries.sh --refresh         download the sources again
#
# The English Wiktionary download is about 3 GB; building all its packs at
# once needs several GB of memory.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
PACKS=dist/dictionaries/packs.toml
OUT=target/dictionaries
SOURCES="$OUT/sources"
FORCE=0
REFRESH=0
WANTED=()
while [ $# -gt 0 ]; do
    case "$1" in
    --force) FORCE=1; shift ;;
    --refresh) REFRESH=1; shift ;;
    -*) echo "usage: $0 [--force] [--refresh] [ID…]" >&2; exit 2 ;;
    *) WANTED+=("$1"); shift ;;
    esac
done

# The host build, never cross-compiled: packs are plain data.
cargo build --release --quiet -p verso-dict --bin vdict-build
BUILDER=target/release/vdict-build
mkdir -p "$SOURCES"

# id, format, source and url per pack, filtered to the wanted ids.
LIST="$("$BUILDER" --packs "$PACKS" --list)"
if [ ${#WANTED[@]} -gt 0 ]; then
    for id in "${WANTED[@]}"; do
        grep -q "^$id	" <<<"$LIST" || { echo "no pack $id in $PACKS" >&2; exit 2; }
    done
    LIST="$(grep -F -f <(printf '%s\t\n' "${WANTED[@]}") <<<"$LIST")"
fi

BUILDER_STAMP="$({
    cat "$PACKS" "$0"
    LC_ALL=C find crates/verso-dict/src crates/verso-wordforms/src -type f | sort | xargs cat
} | sha256sum | cut -d' ' -f1)"

for source in $(cut -f3 <<<"$LIST" | sort -u); do
    rows="$(awk -F'\t' -v s="$source" '$3 == s' <<<"$LIST")"
    format="$(head -n1 <<<"$rows" | cut -f2)"
    url="$(head -n1 <<<"$rows" | cut -f4)"
    ids=($(cut -f1 <<<"$rows"))
    file="$SOURCES/$source-$(basename "$url")"
    if [ "$REFRESH" = 1 ] || [ ! -f "$file" ]; then
        echo "==> downloading $url"
        curl -fL --retry 3 --continue-at - -o "$file.part" "$url"
        mv "$file.part" "$file"
    fi
    # The download's size and time stand in for hashing gigabytes.
    stamp="$(printf '%s %s %s\n' "$BUILDER_STAMP" "$(stat -c '%s %Y' "$file")" "${ids[*]}" | sha256sum | cut -d' ' -f1)"
    stamp_file="$OUT/.stamp-$source"
    if [ "$FORCE" = 0 ] && [ "$(cat "$stamp_file" 2>/dev/null)" = "$stamp" ]; then
        echo "==> ${ids[*]} up to date"
        continue
    fi
    echo "==> building ${ids[*]} from $file"
    rm -f "$stamp_file"
    input="$file"
    if [ "$format" = gcide ]; then
        # A release tarball: the builder reads its unpacked CIDE.* files.
        input="$SOURCES/$source"
        rm -rf "$input"
        mkdir -p "$input"
        tar -xJf "$file" -C "$input" --strip-components=1
    fi
    if [ "$format" = kaikki ]; then
        args=()
        for id in "${ids[@]}"; do args+=(--id "$id"); done
        "$BUILDER" --packs "$PACKS" "${args[@]}" --input "$input" --out "$OUT"
    else
        # Other converters build one pack per pass.
        for id in "${ids[@]}"; do
            "$BUILDER" --packs "$PACKS" --id "$id" --input "$input" --out "$OUT"
        done
    fi
    echo "$stamp" >"$stamp_file"
done
