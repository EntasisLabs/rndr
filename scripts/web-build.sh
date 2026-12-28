#!/usr/bin/env bash
# Build examples/web for the browser: compile for wasm32, then run
# wasm-bindgen into examples/web/pkg. Serve examples/web over HTTP and open it
# in a browser. The default build is WebGPU, into examples/web/pkg. `WEBGL=1`
# builds the one that also links WebGL2 (it tries WebGPU first), into
# examples/web/pkg/webgl; index.html loads it when the browser has no WebGPU
# adapter, or for `?backend=webgl`.
#
#   scripts/web-build.sh            # release, WebGPU
#   WEBGL=1 scripts/web-build.sh    # WebGPU, then WebGL2
#   PROFILE=debug scripts/web-build.sh
#
# scripts/web-snap.mjs loads the page in headless Chromium and saves PNGs.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
profile="${PROFILE:-release}"
cd "$root"

need="$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/^version = "\(.*\)"$/\1/p' | head -n1)"
have="$(wasm-bindgen --version 2>/dev/null | awk '{print $2}' || true)"
if [ "$have" != "$need" ]; then
  echo "wasm-bindgen $need is required (found: ${have:-none})." >&2
  echo "Install it with: cargo install wasm-bindgen-cli --version $need --locked" >&2
  exit 1
fi

flags=()
out=examples/web/pkg
if [ "$profile" = release ]; then
  flags+=(--release)
fi
if [ "${WEBGL:-}" = 1 ]; then
  flags+=(--features webgl)
  out=examples/web/pkg/webgl
fi
cargo build -p web-hello --lib --target wasm32-unknown-unknown "${flags[@]}"
wasm-bindgen --target web --no-typescript \
  --out-dir "$out" \
  "target/wasm32-unknown-unknown/$profile/web_hello.wasm"
echo "Built $out. Serve with: python3 -m http.server -d examples/web 8000"
