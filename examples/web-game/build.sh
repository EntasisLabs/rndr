#!/usr/bin/env bash
# Make a folder with a game that plays in a browser, for any web server.
#
#   examples/web-game/build.sh SCENE.motion.json FOLDER [TITLE]
set -euo pipefail

if [ $# -lt 2 ]; then
  echo "usage: $0 SCENE.motion.json FOLDER [TITLE]" >&2
  exit 2
fi
# Below, this is another folder. A Mac has no `realpath` that takes what isn't there yet.
whole() { case "$1" in /*) echo "$1" ;; *) echo "$PWD/$1" ;; esac; }
scene="$(whole "$1")"
out="$(whole "$2")"
title="${3:-$(basename "$scene" .motion.json)}"
if [ ! -f "$scene" ]; then
  echo "There is no $scene." >&2
  exit 1
fi
if [ -e "$out" ] && [ ! -f "$out/web_game_bg.wasm" ]; then
  echo "$out is there already, and isn't a game that was made here." >&2
  exit 1
fi
cd "$(dirname "$0")/../.."

need="$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/^version = "\(.*\)"$/\1/p' | head -n1)"
have="$(wasm-bindgen --version 2>/dev/null | awk '{print $2}' || true)"
if [ "$have" != "$need" ]; then
  echo "wasm-bindgen $need is required (found: ${have:-none})." >&2
  echo "Install it with: cargo install wasm-bindgen-cli --version $need --locked" >&2
  exit 1
fi

# The one C library, which reads FBX files, needs a clang that can make wasm.
# src/libc.rs has what it calls.
export CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-clang}"
export AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-llvm-ar}"
export CFLAGS_wasm32_unknown_unknown="-ffreestanding -DUFBX_NO_LIBC -DUFBX_NO_STDIO"
# It is downloaded each time someone plays, so it should be small.
export CARGO_PROFILE_RELEASE_LTO=true CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
export CARGO_PROFILE_RELEASE_PANIC=abort CARGO_PROFILE_RELEASE_STRIP=true
target="${CARGO_TARGET_DIR:-target}/web-game"
cargo build --release -p web-game --target wasm32-unknown-unknown --target-dir "$target"
wasm-bindgen --target web --no-typescript --out-dir "$out" \
  "$target/wasm32-unknown-unknown/release/web_game.wasm"
cp examples/web-game/index.html "$out/index.html"
cp "$scene" "$out/game.motion.json"
printf '%s' "$title" > "$out/title.txt"
echo "Made $out. Try it with: python3 -m http.server -d '$out' 8000"
