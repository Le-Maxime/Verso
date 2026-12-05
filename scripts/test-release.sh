#!/usr/bin/env bash
# Checks scripts/release.sh's channel guard with a fake gh that records its
# calls and fails (nothing is published): a pre-release version publishes
# only with --prerelease, and --prerelease only a pre-release version.
#
#   scripts/test-release.sh
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
W="$(mktemp -d "${TMPDIR:-/tmp}/verso-release-test.XXXXXX")" || exit 1 # an empty $W would put the fake gh in /bin
trap 'rm -rf "$W"' EXIT
mkdir -p "$W/bin"
printf '#!/bin/sh\necho "gh $*" >>"%s/gh.log"\nexit 1\n' "$W" >"$W/bin/gh"
chmod +x "$W/bin/gh"
FAILED=0

# expect NAME OUTPUT-PATTERN GH-CALLED(yes|no) ARGS...
expect() {
    local name="$1" pattern="$2" called="$3" out
    shift 3
    rm -f "$W/gh.log"
    if out="$(PATH="$W/bin:$PATH" "$ROOT/scripts/release.sh" "$@" 2>&1)"; then
        echo "FAIL $name: release.sh succeeded"; FAILED=1; return
    fi
    if ! grep -q -- "$pattern" <<<"$out"; then
        echo "FAIL $name: expected '$pattern' in: $out"; FAILED=1; return
    fi
    if [ "$called" = no ] && [ -e "$W/gh.log" ]; then
        echo "FAIL $name: gh was called: $(cat "$W/gh.log")"; FAILED=1; return
    fi
    if [ "$called" = yes ] && [ ! -e "$W/gh.log" ]; then
        echo "FAIL $name: stopped before gh: $out"; FAILED=1; return
    fi
    echo "ok   $name"
}

expect "publish refuses a pre-release" "is a pre-release version" no publish 0.3.0-beta.1
expect "publish-local refuses a pre-release" "is a pre-release version" no publish-local 0.3.0-rc.2
expect "--prerelease refuses a release" "is not a pre-release version" no publish --prerelease 0.3.0
expect "--prerelease publishes a pre-release" "gh is not logged in" yes publish --prerelease 0.3.0-beta.1
expect "publish takes a release" "gh is not logged in" yes publish-local 0.3.0
expect "tag takes no --prerelease" "usage" no tag --prerelease
exit "$FAILED"
