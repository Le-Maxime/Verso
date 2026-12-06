#!/usr/bin/env bash
# Signs a packaged release's latest.json with minisign, then checks the
# signature and every archive with the release keys built into Verso
# (crates/verso-update/keys/). A Kobo release in its kobo/ folder
# (scripts/package.sh --kobo) is signed with it, under one password prompt.
#
#   scripts/sign-release.sh            the version in Cargo.toml
#   scripts/sign-release.sh 0.3.0      another packaged version
#
# VERSO_SIGNING_KEY picks the secret key (default ~/.minisign/verso-main.key),
# for example the backup key.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
die() {
    echo "sign-release.sh: $*" >&2
    exit 1
}
VERSION="${1:-$(cargo pkgid -p verso | sed 's/.*[#@]//')}"
OUT="target/package/$VERSION"
KEY="${VERSO_SIGNING_KEY:-$HOME/.minisign/verso-main.key}"
[ -f "$OUT/latest.json" ] || die "no $OUT/latest.json; run scripts/package.sh first"
DIRS=("$OUT")
if [ -d "$OUT/kobo" ]; then
    [ -f "$OUT/kobo/latest.json" ] || die "no $OUT/kobo/latest.json; run scripts/package.sh --kobo again"
    DIRS+=("$OUT/kobo")
fi
[ -f "$KEY" ] || die "no secret key at $KEY"

cargo build --release --locked --quiet -p verso-update --bin verso-release
TOOL=target/release/verso-release
# The signed comment names the version, so the manifest can't be relabelled.
# Both platforms' manifests carry the same version, so one comment signs both.
COMMENT="$("$TOOL" trusted-comment --manifest "$OUT/latest.json")"
MANIFESTS=()
for d in "${DIRS[@]}"; do
    [ "$("$TOOL" trusted-comment --manifest "$d/latest.json")" = "$COMMENT" ] ||
        die "$d/latest.json is for another version than $OUT/latest.json; package both again"
    rm -f "$d/latest.json.minisig"
    MANIFESTS+=("$d/latest.json")
done
# Each file gets its own <file>.minisig.
minisign -S -s "$KEY" -t "$COMMENT" -m "${MANIFESTS[@]}"
for d in "${DIRS[@]}"; do
    "$TOOL" verify --release "$d"
done
