#!/bin/sh
# Build the wasm packages (release, size-optimised). Usage: ./build.sh [cargo args, e.g. --no-default-features]
set -e
cd "$(dirname "$0")"
for t in nodejs:pkg-node web:web/src/pkg; do
  target=${t%%:*}; out=${t#*:}
  (cd plungle-spike && wasm-pack build --release --target "$target" --out-dir "../$out" --no-opt -- "$@")
  wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
    --enable-mutable-globals --enable-reference-types -o "$out/plungle_spike_bg.wasm" "$out/plungle_spike_bg.wasm"
done
