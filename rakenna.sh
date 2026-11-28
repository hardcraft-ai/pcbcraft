#!/bin/sh
# Build and run the engine on this Mac. Rust toolchain and build output live on /Volumes/HOMEROS when
# that disk is there; elsewhere plain cargo is used.
#   sh rakenna.sh              release build
#   sh rakenna.sh test         unit and pipeline tests
#   sh rakenna.sh run ARGS     run the pcbcraft command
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
  *) cargo build --release ;;
esac
