#!/bin/sh
# The sandbox of pcbcraft.hardcraft.ai: the engine as WebAssembly and the page, into dist/.
#   sh sandbox/rakenna.sh           build dist/ (index.html, worker.js, gplace.js, pcbcraft.wasm, app/ the board viewer)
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
    rm -rf dist && mkdir -p dist
    cp web/index.html web/worker.js ../app/dist/gplace.js dist/
    cp "$t/wasm32-unknown-unknown/release/pcbcraft_sandbox.wasm" dist/pcbcraft.wasm
    # The board drawn by the app's own page (as in a review): app/board.html with the sandbox's
    # backend (web/board.js) before app.js; the 3D view needs three.js (sh app/rakenna.sh vendor).
    [ -f ../app/dist/vendor/three.module.js ] || (cd ../app && sh rakenna.sh vendor)
    mkdir -p dist/app
    (cd ../app/dist && tar --exclude demo --exclude 'review*' --exclude 'sch*' -cf - .) | (cd dist/app && tar -xf -)
    rm -f dist/app/index.html
    cp web/board.js dist/app/
    sed 's|<head>|<head>\
<meta name="robots" content="noindex">\
<script src="./board.js"></script>|' ../app/dist/index.html > dist/app/board.html
    ls -l dist
    if [ "${1:-}" = serve ]; then echo "http://localhost:8791"; cd dist && exec python3 -m http.server 8791 --bind 127.0.0.1; fi ;;
  *) sed -n '2,5p' "$0"; exit 1 ;;
esac
