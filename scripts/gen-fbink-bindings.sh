#!/usr/bin/env bash
# Regenerates crates/fbink-sys/src/bindings.rs from FBInk's header.
# Generated for 32-bit ARM, since struct layouts differ from x86_64.
# The Kindle and Kobo builds share the file: it is generated for both
# platforms, and the script fails if they differ.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/crates/fbink-sys/src/bindings.rs"
ZIG_LIB="$(zig env | sed -n 's/.*"lib_dir": *"\([^"]*\)".*/\1/p; s/.*\.lib_dir = "\([^"]*\)".*/\1/p' | head -1)"
generate() {
  bindgen "$ROOT/third_party/FBInk/fbink.h" \
    --allowlist-function 'fbink_.*' \
    --allowlist-type 'FBInk.*|.*_E|.*_T' \
    --allowlist-var 'FBINK_.*|WFM_.*|HWD_.*|NIGHTMODE_.*|INPUT_.*' \
    --no-layout-tests \
    --use-core \
    -- --target=arm-linux-gnueabihf \
       -D"$1" \
       -isystem "$ZIG_LIB/include" \
       -isystem "$ZIG_LIB/libc/include/arm-linux-gnu" \
       -isystem "$ZIG_LIB/libc/include/generic-glibc" \
       -isystem "$ZIG_LIB/libc/include/arm-linux-any" \
       -isystem "$ZIG_LIB/libc/include/any-linux-any"
}
KOBO="$(mktemp)"
trap 'rm -f "$KOBO"' EXIT
generate FBINK_FOR_KINDLE > "$OUT"
generate FBINK_FOR_KOBO > "$KOBO"
if ! cmp -s "$OUT" "$KOBO"; then
  echo "FBInk's header gives different bindings for Kindle and Kobo; fbink-sys needs one file per platform:" >&2
  diff "$OUT" "$KOBO" >&2 || true
  exit 1
fi
echo "wrote crates/fbink-sys/src/bindings.rs ($(wc -l < "$OUT") lines, the same for Kindle and Kobo)"
