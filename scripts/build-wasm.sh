#!/bin/sh
# Builds the WebAssembly module for the web front-end into web/src/pkg/ (git-ignored).
#
# Needs: the wasm32-unknown-unknown Rust target, wasm-pack, and wasm-opt (binaryen, recent
# enough to know the --enable-* flags below; CI downloads a release, Homebrew's is fine).
#
#   ./scripts/build-wasm.sh
set -eu
cd "$(dirname "$0")/.."

out=web/src/pkg

# Size-optimized cargo profile `wasm-release` (root Cargo.toml). wasm-pack's own optimizer is
# skipped (--no-opt) because it would not pass the feature flags newer rustc output needs.
wasm-pack build crates/plungle-wasm --target web --profile wasm-release \
  --no-opt --no-pack --no-gitignore --out-dir "../../$out" --out-name plungle_wasm

wasm="$out/plungle_wasm_bg.wasm"
before=$(wc -c < "$wasm")
wasm-opt -Oz \
  --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
  --enable-mutable-globals --enable-reference-types \
  -o "$wasm" "$wasm"
after=$(wc -c < "$wasm")
gzipped=$(gzip -9 -c "$wasm" | wc -c)
echo "plungle_wasm_bg.wasm: $before bytes -> $after bytes with wasm-opt ($gzipped bytes gzipped)"
