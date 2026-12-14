#!/bin/sh
# The sandbox of pcbcraft.hardcraft.ai: the engine as WebAssembly and the page, into dist/.
#   sh sandbox/rakenna.sh           build dist/ (index.html, worker.js, gplace.js, pcbcraft.wasm)
#   sh sandbox/rakenna.sh serve     and serve it at http://localhost:8791 to try
#   sh sandbox/rakenna.sh test      the sandbox's own test on this machine (made up, placed, routed)
set -e
cd "$(dirname "$0")"
H=/Volumes/HOMEROS/rust
if [ -d "$H/cargo/bin" ]; then
  export RUSTUP_HOME=$H/rustup CARGO_HOME=$H/cargo CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$H/target/sandbox}
  export PATH=$H/cargo/bin:$PATH
fi
t="${CARGO_TARGET_DIR:-$PWD/target}"
case "${1:-build}" in
  test) cargo test --release ;;
  build|serve)
    PCBCRAFT_COMMIT="$(git rev-parse --short HEAD 2>/dev/null || true)" cargo build --release --target wasm32-unknown-unknown
    mkdir -p dist
    cp web/index.html web/worker.js ../app/dist/gplace.js dist/
    cp "$t/wasm32-unknown-unknown/release/pcbcraft_sandbox.wasm" dist/pcbcraft.wasm
    ls -l dist
    if [ "${1:-}" = serve ]; then echo "http://localhost:8791"; cd dist && exec python3 -m http.server 8791 --bind 127.0.0.1; fi ;;
  *) sed -n '2,5p' "$0"; exit 1 ;;
esac
