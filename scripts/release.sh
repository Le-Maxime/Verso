#!/usr/bin/env bash
# Cuts and publishes Verso releases (paired with .github/workflows/release.yml).
#
#   scripts/release.sh tag                     tag & push v<Cargo.toml version> to trigger CI
#   scripts/release.sh publish [VERSION]       download CI draft, sign locally, verify & publish
#   scripts/release.sh publish-local [VERSION] verify local target/package/<V>/ & publish directly
#
# A pre-release version (0.3.0-beta.1) publishes only with --prerelease after
# publish or publish-local: a GitHub pre-release, not "latest", which the
# update mirror skips. Without the flag it is refused, so a beta can't become
# every device's update by accident.
#
# Signing always stays local via scripts/sign-release.sh (~/.minisign/).
set -euo pipefail
cd "$(dirname "$0")/.."

die() { echo "release.sh: $*" >&2; exit 1; }
crate_version() { cargo pkgid -p verso | sed 's/.*[#@]//'; }
# check_channel VERSION PRERELEASE(0|1): a version with a "-" is a pre-release,
# and only the explicit --prerelease path may publish one (and only one).
# Sets CHANNEL, the gh release flags for it.
check_channel() {
    case "$1" in
    *-*) [ "$2" = 1 ] || die "$1 is a pre-release version; publish it with --prerelease (not as the latest release)" ;;
    *) [ "$2" = 0 ] || die "$1 is not a pre-release version; publish it without --prerelease" ;;
    esac
    if [ "$2" = 1 ]; then CHANNEL=(--prerelease --latest=false); else CHANNEL=(--prerelease=false --latest); fi
}
need_gh() {
    command -v gh >/dev/null 2>&1 || die "gh CLI is required (https://cli.github.com/)"
    gh auth status >/dev/null 2>&1 || die "gh is not logged in; run 'gh auth login'"
}

watch_mirror() {
    local tag="$1" run_id="" i
    echo "==> waiting for Mirror release to R2 ($tag)"
    for i in $(seq 1 15); do
        run_id="$(gh run list --workflow=updates-mirror.yml --event=release --limit 5 \
            --json databaseId,headBranch \
            -q ".[] | select(.headBranch == \"$tag\") | .databaseId" | head -n 1 || true)"
        [ -n "$run_id" ] && break
        sleep 2
    done
    [ -n "$run_id" ] || die "Mirror release to R2 did not start for $tag; run: gh workflow run updates-mirror.yml -f tag=$tag"
    gh run watch "$run_id" --exit-status \
        || die "Mirror release to R2 failed (run $run_id); rerun with: gh run rerun $run_id"
}

cmd_tag() {
    local version tag branch
    version="$(crate_version)"
    tag="v$version"
    branch="$(git rev-parse --abbrev-ref HEAD)"
    [ "$branch" = "master" ] || die "switch to 'master' before tagging (on '$branch')"
    [ -z "$(git status --porcelain --ignore-submodules=none)" ] || die "uncommitted changes; commit first"
    [ -s "dist/release-notes/$version.txt" ] || die "write dist/release-notes/$version.txt first"
    git rev-parse -q --verify "refs/tags/$tag" >/dev/null && die "tag $tag already exists locally"
    git ls-remote --exit-code --tags origin "refs/tags/$tag" >/dev/null 2>&1 && die "tag $tag already exists on origin"
    git tag -a "$tag" -m "Verso $version"
    git push origin master
    git push origin "$tag"
    echo "==> pushed $tag; GitHub Actions is building the draft release"
    echo "    watch:   gh run watch"
    echo "    publish: scripts/release.sh publish $version"
}

cmd_publish() {
    local pre="$1" version tag out draft
    version="${2:-$(crate_version)}" # not in the local line: that would hide a cargo failure
    check_channel "$version" "$pre"
    need_gh
    tag="v$version"
    out="target/package/$version"
    draft="$(gh release view "$tag" --json isDraft -q .isDraft 2>/dev/null || true)"
    [ -n "$draft" ] || die "no GitHub release found for $tag yet (check: gh run list --workflow=release.yml)"
    [ "$draft" = "true" ] || die "release $tag is already published"
    echo "==> downloading draft release $tag into $out"
    rm -rf "$out" && mkdir -p "$out"
    gh release download "$tag" --dir "$out"
    [ -f "$out/latest.json" ] || die "downloaded draft has no latest.json"
    echo "==> signing and verifying $version"
    scripts/sign-release.sh "$version"
    echo "==> uploading signature and publishing $tag"
    gh release upload "$tag" "$out/latest.json.minisig" --clobber
    gh release edit "$tag" --draft=false "${CHANNEL[@]}"
    echo "==> published $tag: $(gh release view "$tag" --json url -q .url)"
    [ "$pre" = 1 ] || watch_mirror "$tag"
}

cmd_publish_local() {
    local pre="$1" version tag out notes
    version="${2:-$(crate_version)}"
    check_channel "$version" "$pre"
    need_gh
    tag="v$version"
    out="target/package/$version"
    notes="dist/release-notes/$version.txt"
    [ -f "$out/latest.json" ] || die "no $out/latest.json; run scripts/package.sh first"
    [ -s "$notes" ] || die "missing release notes: $notes"
    gh release view "$tag" >/dev/null 2>&1 && die "GitHub release $tag already exists"
    if [ ! -f "$out/latest.json.minisig" ]; then
        scripts/sign-release.sh "$version"
    else
        cargo build --release --locked --quiet -p verso-update --bin verso-release
        target/release/verso-release verify --release "$out"
    fi
    git rev-parse -q --verify "refs/tags/$tag" >/dev/null || git tag -a "$tag" -m "Verso $version"
    git push origin master
    echo "==> creating and publishing $tag from $out"
    # The GitHub page also links the install guide and adds the optional <version>.github.md
    # (thanks to reporters); the notes file is shown on the Kindle.
    local body; body="$(mktemp)"
    { cat "$notes"; [ ! -s "${notes%.txt}.github.md" ] || { echo; cat "${notes%.txt}.github.md"; }; printf '\nInstall guide: https://verso-reader.app/install\n'; } > "$body"
    gh release create "$tag" "$out"/* \
        --target "$(git rev-parse "$tag^{commit}")" \
        --title "Verso $version" \
        --notes-file "$body" \
        "${CHANNEL[@]}"
    rm -f "$body"
    git fetch origin tag "$tag" >/dev/null 2>&1 || true
    echo "==> published $tag: $(gh release view "$tag" --json url -q .url)"
    [ "$pre" = 1 ] || watch_mirror "$tag"
}

cmd="${1:-}"
[ $# -eq 0 ] || shift
pre=0
if [ "${1:-}" = "--prerelease" ]; then pre=1; shift; fi
case "$cmd" in
tag) [ $# -eq 0 ] && [ "$pre" = 0 ] || die "usage: $0 tag"; cmd_tag ;;
publish) [ $# -le 1 ] || die "usage: $0 publish [--prerelease] [VERSION]"; cmd_publish "$pre" "${1:-}" ;;
publish-local) [ $# -le 1 ] || die "usage: $0 publish-local [--prerelease] [VERSION]"; cmd_publish_local "$pre" "${1:-}" ;;
*) echo "usage: $0 tag | publish [--prerelease] [VERSION] | publish-local [--prerelease] [VERSION]" >&2; exit 2 ;;
esac
