#!/usr/bin/env bash
# Packages test Kindle and Kobo releases from the builds already in target/
# (as CI's build job leaves them) and checks what package.sh produced:
# - the licenses component is in each manifest, so OTA updates install
#   verso/licenses/ too, and in each first-install zip;
# - the two releases fit in one GitHub Release (scripts/release-assets.sh);
# - the five Kindle binaries and the four Kobo ones, as staged, pass
#   stage.sh's ELF guard, and the guard refuses a binary built for this
#   computer.
#
#   scripts/test-package.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
W="$(mktemp -d "${TMPDIR:-/tmp}/verso-package-test.XXXXXX")"
trap 'rm -rf "$W"' EXIT
fail() {
    echo "test-package.sh: FAIL: $*" >&2
    exit 1
}

printf 'Test package.\n' >"$W/notes.txt"
scripts/package.sh --allow-dirty --no-build --notes "$W/notes.txt" --out "$W/out" >"$W/package.log" 2>&1 ||
    { cat "$W/package.log" >&2; fail "package.sh failed"; }
scripts/package.sh --allow-dirty --no-build --kobo --notes "$W/notes.txt" --out "$W/out" >"$W/package.log" 2>&1 ||
    { cat "$W/package.log" >&2; fail "package.sh --kobo failed"; }

python3 -I - "$W/out" <<'PY' || fail "licenses are not packaged as expected"
import glob, json, sys, zipfile

want = {
    "GPL-2.0.txt", "GPL-3.0.txt", "FreeType-FTL.txt", "FriBidi-LGPL-2.1.txt", "plutovg-FTL.txt", "LunaSVG-LICENSE.txt",
    "Inter-LICENSE.txt", "NotoSans-LICENSE.txt", "MuPDF-URW-OFL.txt", "WordNet-LICENSE.txt",
    "Lucide-LICENSE.txt",
}
# (release folder, first-install zip, where the zip puts the components)
for out, zip_glob, root in [
    (sys.argv[1], "verso-*[0-9].zip", ""),
    (f"{sys.argv[1]}/kobo", "verso-*-kobo.zip", ".adds/"),
]:
    manifest = json.load(open(f"{out}/latest.json"))
    comp = {c["id"]: c for c in manifest["components"]}.get("licenses")
    if comp is None:
        sys.exit(f"{out}/latest.json has no licenses component")
    if not comp["required"] or comp["install"] != "verso/licenses":
        sys.exit(f"{out} licenses component: required={comp['required']} install={comp['install']!r}")
    files = {f["path"] for f in comp["files"]}
    if want - files:
        sys.exit(f"{out} licenses component lacks {sorted(want - files)}")
    (first,) = glob.glob(f"{out}/{zip_glob}")
    names = set(zipfile.ZipFile(first).namelist())
    missing = sorted(f for f in files if f"{root}verso/licenses/{f}" not in names)
    if missing:
        sys.exit(f"{first} lacks {root}verso/licenses/{missing}")
    print(f"ok: {len(files)} license files in {out}/latest.json and the first-install zip")
PY

scripts/release-assets.sh flat "$W/out" "$W/assets" || fail "the Kindle and Kobo releases don't fit one GitHub Release"
echo "ok: the Kindle and Kobo releases fit one GitHub Release"

S=target/package/stage
scripts/stage.sh --check-elf "$S/app/verso" "$S/tools/verso-mdns" "$S/tools/verso-titlebar" \
    "$S/tools/dropbear" "$S/tools/sftp-server" || fail "a staged Kindle binary fails the ELF guard"
echo "ok: the five staged Kindle binaries pass the ELF guard"
K=target/package/stage-kobo
scripts/stage.sh --check-elf "$K/app/verso" "$K/tools/verso-mdns" "$K/tools/dropbear" "$K/tools/sftp-server" ||
    fail "a staged Kobo binary fails the ELF guard"
echo "ok: the four staged Kobo binaries pass the ELF guard"
if out="$(scripts/stage.sh --check-elf target/debug/verso-release 2>&1)"; then
    fail "the ELF guard accepted a binary built for this computer"
fi
# Rejected for being the wrong kind of binary, not for being missing.
grep -q "expected ELF32 binary" <<<"$out" || fail "the ELF guard failed for another reason: $out"
echo "ok: the ELF guard refuses a host binary"
