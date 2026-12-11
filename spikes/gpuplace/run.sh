#!/bin/sh
# Build if needed and run: sh run.sh --view, sh run.sh --cands 1000, ...
# On minix Rust lives on the HOMEROS disk (as in rakenna.sh); elsewhere plain cargo is used.
set -e
cd "$(dirname "$0")"
H=/Volumes/HOMEROS/rust
if [ -d "$H/cargo/bin" ]; then
  export RUSTUP_HOME=$H/rustup CARGO_HOME=$H/cargo CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$H/target/gpuplace}
  export PATH=$H/cargo/bin:$PATH
fi
exec cargo run --release --quiet -- "$@"
