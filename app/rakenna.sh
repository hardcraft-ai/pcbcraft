#!/bin/sh
# Build the desktop app on this Mac. Rust toolchain and build output live on /Volumes/HOMEROS when
# that disk is there; elsewhere plain cargo is used.
#   sh app/rakenna.sh          PCBCraft.app
#   sh app/rakenna.sh dmg      PCBCraft.app + .dmg
#   sh app/rakenna.sh open [BOARD.kicad_pcb]   start the last build
#   sh app/rakenna.sh vendor   only fetch the viewer's libraries into dist/vendor
set -e
cd "$(dirname "$0")"
H=/Volumes/HOMEROS/rust
if [ -d "$H/cargo/bin" ]; then
  export RUSTUP_HOME=$H/rustup CARGO_HOME=$H/cargo CARGO_TARGET_DIR=$H/target/pcbcraft-app
  export PATH=$H/cargo/bin:$PATH
fi
[ -d "$HOME/.nvm/versions/node/v22.12.0/bin" ] && export PATH=$HOME/.nvm/versions/node/v22.12.0/bin:$PATH
export PATH=/opt/homebrew/bin:$PATH
[ -d node_modules ] || npm install --silent
# three.js is fetched by npm and copied next to the page at build time; it is not kept in the repository.
mkdir -p dist/vendor
cp node_modules/three/build/three.module.js node_modules/three/build/three.core.js dist/vendor/
cp node_modules/three/examples/jsm/controls/OrbitControls.js node_modules/three/examples/jsm/environments/RoomEnvironment.js dist/vendor/
mkdir -p dist/vendor/loaders dist/vendor/libs
cp node_modules/three/examples/jsm/loaders/VRMLLoader.js dist/vendor/loaders/
cp node_modules/three/examples/jsm/libs/chevrotain.module.min.js dist/vendor/libs/
T=${CARGO_TARGET_DIR:-src-tauri/target}
# Without a signing identity every build is a new program to macOS, which then asks again for each
# permission the app was given (files on a removable disk, for one). With a certificate in the keychain
# the builds stay the same program. PCBCRAFT_SIGN names the certificate; "PCBCraft local signing" is
# used when the keychain has one by that name. The README tells how to make it.
ID=${PCBCRAFT_SIGN:-PCBCraft local signing}
if [ -z "$APPLE_SIGNING_IDENTITY" ] && security find-identity -p codesigning 2>/dev/null | grep -q "\"$ID\""; then
  export APPLE_SIGNING_IDENTITY="$ID"
fi
case "${1:-app}" in
  vendor) ;;
  open) shift; open "$T/release/bundle/macos/PCBCraft.app" --args "$@" ;;
  dmg) npx tauri build --bundles app,dmg ;;
  *) npx tauri build --bundles app ;;
esac
