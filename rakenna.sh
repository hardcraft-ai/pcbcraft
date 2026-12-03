#!/bin/sh
# Build and run the engine on this Mac. Rust toolchain and build output live on /Volumes/HOMEROS when
# that disk is there; elsewhere plain cargo is used.
#   sh rakenna.sh              release build
#   sh rakenna.sh test         unit and pipeline tests
#   sh rakenna.sh run ARGS     run the pcbcraft command
#   sh rakenna.sh ci           what the continuous integration does: build, tests, clippy, a made-up board
#                              through the whole chain, every recipe on its test boards
set -e
cd "$(dirname "$0")/engine"
H=/Volumes/HOMEROS/rust
if [ -d "$H/cargo/bin" ]; then
  export RUSTUP_HOME=$H/rustup CARGO_HOME=$H/cargo CARGO_TARGET_DIR=$H/target/pcbcraft
  export PATH=$H/cargo/bin:$PATH
fi
case "${1:-build}" in
  test) cargo test --release ;;
  clippy) cargo clippy --release -- -D warnings ;;
  run) shift; cargo run --release --quiet -- "$@" ;;
  ci)
    cargo build --release
    cargo test --release
    cargo clippy --release -- -D warnings
    exe="${CARGO_TARGET_DIR:-target}/release/pcbcraft"
    out="$(mktemp -d)"
    "$exe" synth -o "$out/demo.kicad_pcb" --parts 80 >/dev/null
    "$exe" place "$out/demo.kicad_pcb" -o "$out/placed.kicad_pcb" --quiet >/dev/null
    "$exe" route "$out/placed.kicad_pcb" -o "$out/routed.kicad_pcb" --quiet >/dev/null
    "$exe" check "$out/routed.kicad_pcb"
    rm -rf "$out"
    cd .. && PCBCRAFT="$(cd engine && cd "$(dirname "$exe")" && pwd)/pcbcraft" sh recipes/check.sh
    ;;
  *) cargo build --release ;;
esac
