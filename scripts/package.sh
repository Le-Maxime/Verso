#!/usr/bin/env bash
# Builds a Verso release in target/package/<version>/: one archive per
# component, latest.json (the manifest), verso-<version>.zip (the first
# install) and verso-<version>.kpkg (the KPM package). Sign it afterwards
# with scripts/sign-release.sh.
#
#   scripts/package.sh                   package the version in Cargo.toml
#   scripts/package.sh --allow-dirty     package uncommitted changes, for testing
#   scripts/package.sh --notes FILE      release notes from FILE instead of
#                                        dist/release-notes/<version>.txt
#   scripts/package.sh --no-build        reuse the Kindle builds already in
#                                        target/ (scripts/test-package.sh)
#   scripts/package.sh --out DIR         write the release to DIR
#   scripts/package.sh --kobo            the Kobo release instead, in DIR/kobo/:
#                                        its archives, latest.json and
#                                        verso-<version>-kobo.zip (no KPM);
#                                        run it after the Kindle's, which
#                                        replaces DIR, kobo/ included
#
# VERSO_RELEASED=YYYY-MM-DD sets the release date (default: today, UTC), for
# rebuilding an earlier release byte for byte.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
die() {
    echo "package.sh: $*" >&2
    exit 1
}

ALLOW_DIRTY=0
BUILD=1
KOBO=0
NOTES=""
OUT=""
while [ $# -gt 0 ]; do
    case "$1" in
    --allow-dirty) ALLOW_DIRTY=1; shift ;;
    --no-build) BUILD=0; shift ;;
    --kobo) KOBO=1; shift ;;
    --notes) NOTES="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    *) echo "usage: $0 [--allow-dirty] [--no-build] [--kobo] [--notes FILE] [--out DIR]" >&2; exit 2 ;;
    esac
done

VERSION="$(cargo pkgid -p verso | sed 's/.*[#@]//')"
OUT="${OUT:-target/package/$VERSION}"
[ "$KOBO" = 0 ] || OUT="$OUT/kobo"
# OUT is deleted below: never the checkout, target/, or the staged files.
out_abs="$(realpath -m "$OUT")"
for staged in "$ROOT/target/package/stage/" "$ROOT/target/package/stage-kobo/"; do
    case "$staged" in
    "$out_abs"/*) die "refusing to replace $OUT: it holds the checkout or the staged files" ;;
    esac
done
NOTES="${NOTES:-dist/release-notes/$VERSION.txt}"
[ -f "$NOTES" ] || die "write the release notes for $VERSION in $NOTES first"
if [ "$ALLOW_DIRTY" = 0 ] && [ -n "$(git status --porcelain --ignore-submodules=none)" ]; then
    die "there are uncommitted changes; commit them, or use --allow-dirty for a test package"
fi
RELEASED="${VERSO_RELEASED:-$(date -u +%F)}"

if [ "$BUILD" = 1 ]; then
    echo "==> building"
    if [ "$KOBO" = 1 ]; then cargo kobo-build --locked; else cargo kindle-build --locked; fi
    if [ "$KOBO" = 1 ]; then scripts/build-ssh.sh --kobo; else scripts/build-ssh.sh; fi
    scripts/build-wordforms.sh
fi
# The packaging tool runs on this computer. Dev profile already compiles its
# compression/hashing deps at -O2 (Cargo.toml) without paying release LTO.
cargo build --locked --quiet -p verso-update --bin verso-release
if [ "$KOBO" = 1 ]; then
    scripts/stage.sh --kobo
    set -- --components dist/kobo/components.json --stage target/package/stage-kobo --kobo --root-file dist/kobo/Verso.png
else
    scripts/stage.sh
    set -- --components dist/components.json --stage target/package/stage --kpm dist/kindle/kpm
fi

echo "==> packaging Verso $VERSION ($RELEASED) in $OUT"
rm -rf "$OUT"
target/debug/verso-release pack "$@" --out "$OUT" --version "$VERSION" --released "$RELEASED" --notes "$NOTES"
ls -l "$OUT"
echo "==> next: scripts/sign-release.sh, then publish"
