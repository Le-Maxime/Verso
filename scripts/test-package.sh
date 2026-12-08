#!/usr/bin/env bash
# Packages a test release from the Kindle builds already in target/ (as CI's
# Kindle job leaves them) and checks what package.sh produced:
# - the licenses component is in the manifest, so OTA updates install
#   verso/licenses/ too, and in the first-install zip;
# - the five Kindle binaries, as staged, pass stage.sh's ELF guard, and the
#   guard refuses a binary built for this computer.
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

python3 -I - "$W/out" <<'PY' || fail "licenses are not packaged as expected"
import glob, json, sys, zipfile

out = sys.argv[1]
manifest = json.load(open(f"{out}/latest.json"))
comp = {c["id"]: c for c in manifest["components"]}.get("licenses")
if comp is None:
    sys.exit("latest.json has no licenses component")
if not comp["required"] or comp["install"] != "verso/licenses":
    sys.exit(f"licenses component: required={comp['required']} install={comp['install']!r}")
files = {f["path"] for f in comp["files"]}
want = {
    "GPL-2.0.txt", "GPL-3.0.txt", "FreeType-FTL.txt", "FriBidi-LGPL-2.1.txt", "plutovg-FTL.txt", "LunaSVG-LICENSE.txt",
    "Inter-LICENSE.txt", "NotoSans-LICENSE.txt", "MuPDF-URW-OFL.txt", "WordNet-LICENSE.txt",
    "Lucide-LICENSE.txt",
}
if want - files:
    sys.exit(f"licenses component lacks {sorted(want - files)}")
(first,) = glob.glob(f"{out}/verso-*.zip")
names = set(zipfile.ZipFile(first).namelist())
missing = sorted(f for f in files if f"verso/licenses/{f}" not in names)
if missing:
    sys.exit(f"{first} lacks verso/licenses/{missing}")
print(f"ok: {len(files)} license files in latest.json and the first-install zip")
PY

S=target/package/stage
scripts/stage.sh --check-elf "$S/app/verso" "$S/tools/verso-mdns" "$S/tools/verso-titlebar" \
    "$S/tools/dropbear" "$S/tools/sftp-server" || fail "a staged Kindle binary fails the ELF guard"
echo "ok: the five staged Kindle binaries pass the ELF guard"
if out="$(scripts/stage.sh --check-elf target/debug/verso-release 2>&1)"; then
    fail "the ELF guard accepted a binary built for this computer"
fi
# Rejected for being the wrong kind of binary, not for being missing.
grep -q "expected ELF32 binary" <<<"$out" || fail "the ELF guard failed for another reason: $out"
echo "ok: the ELF guard refuses a host binary"
