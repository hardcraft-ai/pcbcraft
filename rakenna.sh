#!/bin/sh
# Build and run the engine on this Mac. Rust toolchain and build output live on /Volumes/HOMEROS when
# that disk is there; elsewhere plain cargo is used.
#   sh rakenna.sh              release build
#   sh rakenna.sh test         unit and pipeline tests
#   sh rakenna.sh run ARGS     run the pcbcraft command
#   sh rakenna.sh ci           what the continuous integration does: build, tests, clippy, a made-up board
#                              through the whole chain, every recipe on its test boards, the app checked
#                              against the engine
#   sh rakenna.sh mac-release vX.Y.Z
#                              build the command on this Mac from the tag and add it to that GitHub release,
#                              for when GitHub's Mac runners were not to be had; for Intel Macs too, where
#                              rustup has the target x86_64-apple-darwin
#   sh rakenna.sh vscode [X.Y.Z]
#                              the VS Code extension as vscode/pcbcraft-X.Y.Z.vsix, the app's page packed in it;
#                              with a version, that one (a release gives its tag's), else package.json's
#   sh rakenna.sh merge wip/NAME ["message"]
#                              the branch merged into main the one safe way: main fetched, the branch merged
#                              onto it in a worktree of its own, ci run on what came out, pushed, the branch
#                              deleted; again from the start (three times at most) when main moved meanwhile
#
# ci, test, clippy and merge take one lock on the machine (PCBCRAFT_LOCK, by default beside the
# toolchain): several sessions building and testing at once slow each other down until tests that
# keep time fail, and a merge checked while another lands is checked on the wrong main. The one that
# waits says every minute who holds the lock; a lock whose holder has ended is taken over. After
# PCBCRAFT_LOCK_WAIT minutes (30) it gives up and names the holder: `sh rakenna.sh lock` says who has
# it, `sh rakenna.sh lock --break` takes it from a holder that hangs.
set -e
cd "$(dirname "$0")/engine"
H=/Volumes/HOMEROS/rust
if [ -d "$H/cargo/bin" ]; then
  export RUSTUP_HOME=$H/rustup CARGO_HOME=$H/cargo CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$H/target/pcbcraft}
  export PATH=$H/cargo/bin:$PATH
fi
# Builds made here are for trying a change at once: only what changed is compiled again (a change of
# a line: some seconds, not half a minute), and the command runs as fast. CARGO_INCREMENTAL=0 turns
# it off; the hosted machines and mac-release build everything from nothing.
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-1}"
# A Mac takes every fresh build for a new program, as the linker signs it by its content, and asks
# again for the permissions the last one had: a daemon started by launchd then waits for an answer
# on the screen. A command named here (PCBCRAFT_SIGN, or sign.sh beside the toolchain) is run on the
# built binary to sign it with an identity that stays.
signed() {
  s="${PCBCRAFT_SIGN:-$H/sign.sh}"
  if [ -x "$s" ]; then
    "$s" "${CARGO_TARGET_DIR:-$PWD/target}/release/pcbcraft" || echo "the build was not signed: $s failed"
    st="${CARGO_TARGET_DIR:-$PWD/target}/release/pcbcraft-store"
    if [ -f "$st" ]; then "$s" "$st" || echo "pcbcraft-store was not signed: $s failed"; fi
    gp="${CARGO_TARGET_DIR:-$PWD/target}/release/pcbcraft-gpu"
    if [ -f "$gp" ]; then "$s" "$gp" || echo "pcbcraft-gpu was not signed: $s failed"; fi
  fi
}
# Every build says which commit it was made from, and whether the source had changes beside it
# (the version reads 0.1.0+abc1234-dirty then): a run the queue keeps names the build that made it, so
# that it can be made again from the same source and compared with later ones.
stamp() {
  PCBCRAFT_COMMIT="$(git rev-parse HEAD 2>/dev/null || true)"
  if git diff --quiet HEAD 2>/dev/null; then PCBCRAFT_DIRTY=; else PCBCRAFT_DIRTY=1; fi
  export PCBCRAFT_COMMIT PCBCRAFT_DIRTY
}
# The tests run the command itself, and cargo links it anew for them, signed by the linker alone: macOS
# would take it for a program it has not seen and ask again for the removable volume, at every run of
# the tests. So the tests are built first, the command signed, and only then run.
tests() {
  cargo test --release --no-run
  signed
  cargo test --release
}
# The command in use on this machine is a copy of the build, put in place whole once it is signed: cargo
# writes its output where it stands, and a daemon that started in the seconds between the link and the
# signature ran a program the machine had not seen, and asked for the removable volume again. Only the
# build of the usual target folder is installed.
# The copy is on the machine's own disk (PCBCRAFT_BIN, by default ~/.local/bin), not beside the build
# on the removable volume: macOS asks whether the daemon may reach the local network by reading the
# daemon's program, and the service that asks (nehelper) may not open a file on a removable volume;
# pcbcraft-store's connections to the database were refused then with "No route to host" (PCB-378).
install() {
  [ -d "$H/cargo/bin" ] && [ "${CARGO_TARGET_DIR:-}" = "$H/target/pcbcraft" ] || return 0
  b="${PCBCRAFT_BIN:-$HOME/.local/bin}"; mkdir -p "$b"
  for n in pcbcraft pcbcraft-store pcbcraft-gpu; do
    f="$CARGO_TARGET_DIR/release/$n"
    [ -f "$f" ] && { [ -L "$b/$n" ] || ! cmp -s "$f" "$b/$n"; } || continue
    if [ -x "${PCBCRAFT_SIGN:-$H/sign.sh}" ] && codesign -dv "$f" 2>&1 | grep -q '^Signature=adhoc'; then
      echo "$n was not installed: the build is not signed"; continue
    fi
    cp -p "$f" "$b/.$n.new" && mv -f "$b/.$n.new" "$b/$n"
  done
  skills
  page
}
# The page pcbcraft review puts into a review goes with the command too (app/dist in
# ~/.local/share/pcbcraft/page, as install.sh puts a release's): left behind, it was a page that knew
# nothing of what the newer command wrote into the review (PCB-525). The viewer's libraries are fetched
# once into a source tree; where they cannot be, those installed before stay.
page() {
  s="$HOME/.local/share/pcbcraft/page"; d=../app/dist
  if [ ! -f "$d/vendor/three.module.js" ]; then
    (sh ../app/rakenna.sh vendor) >/dev/null 2>&1 || echo "the viewer's libraries were not fetched (sh app/rakenna.sh vendor)"
  fi
  mkdir -p "$s" || return 0
  if [ -f "$d/vendor/three.module.js" ]; then rsync -a --delete --exclude demo "$d/" "$s/"
  else rsync -a --delete --exclude demo --exclude vendor "$d/" "$s/"; fi || echo "the review page was not installed in $s"
}
# The skills go with the command they describe: a copy of skill/ in ~/.local/share/pcbcraft/skill, linked
# into ~/.claude/skills as install.sh links a release's. A skill folder there that is not a link is left as it
# is and named: a copy made by hand fell behind the command it was written for.
skills() {
  s="$HOME/.local/share/pcbcraft/skill"; c="$HOME/.claude/skills"
  mkdir -p "$s" "$c" && rsync -a --delete ../skill/ "$s/" || return 0
  for d in "$s"/*/; do
    n="$(basename "$d")"
    if [ -e "$c/$n" ] && [ ! -L "$c/$n" ]; then echo "skill $n not linked: $c/$n is not a link"; continue; fi
    ln -sfn "${d%/}" "$c/$n"
  done
}
# pcbcraft-store, the program that speaks to a PostgreSQL database (pcbcraft db, the daemon's runs):
# a crate of its own, so that the engine keeps no dependencies. Built into the engine's target folder,
# it lands beside pcbcraft, where the daemon and pcbcraft db look for it.
store() {
  sub="${1:-build}"; [ $# -eq 0 ] || shift
  (t="${CARGO_TARGET_DIR:-$PWD/target}"; cd ../store && CARGO_TARGET_DIR="$t" cargo "$sub" --release "$@")
}
# pcbcraft-gpu, the program behind pcbcraft place --gpu (wgpu), a crate of its own for the same reason.
gpu() {
  sub="${1:-build}"; [ $# -eq 0 ] || shift
  (t="${CARGO_TARGET_DIR:-$PWD/target}"; cd ../gplace && CARGO_TARGET_DIR="$t" cargo "$sub" --release "$@")
}
# The database test of pcbcraft-store runs when PCBCRAFT_TEST_DB names a database, or test_db in
# the service's settings.json does; without one it is left out.
test_db() {
  f="${PCBCRAFT_SERVICE:-$HOME/Library/Application Support/pcbcraft/service}/settings.json"
  [ -n "${PCBCRAFT_TEST_DB:-}" ] || [ ! -f "$f" ] || export PCBCRAFT_TEST_DB="$(sed -n 's/.*"test_db": *"\([^"]*\)".*/\1/p' "$f" | head -1)"
}
LOCK="${PCBCRAFT_LOCK:-$([ -d "$H" ] && echo "$H" || echo "${TMPDIR:-/tmp}")/pcbcraft-ci.lock}"
# A process is known by its number and the moment it started: a number may be given again.
started() { ps -o lstart= -p "$1" 2>/dev/null | tr -s ' '; }
# The holder of the lock, alive or not, and for how long.
holder() {
  [ -d "$LOCK" ] || { echo "free"; return; }
  pid="$(sed -n 's/^pid //p' "$LOCK/owner" 2>/dev/null)"
  alive=ended; [ -n "$pid" ] && [ "$(started "$pid")" = "$(sed -n 's/^start //p' "$LOCK/owner")" ] && alive=running
  echo "$(sed -n 's/^what //p' "$LOCK/owner") from $(sed -n 's/^dir //p' "$LOCK/owner"), pid $pid ($alive), since $(sed -n 's/^since //p' "$LOCK/owner")"
}
lock() {
  [ "${PCBCRAFT_LOCK_HELD:-}" = "$LOCK" ] && return 0
  said=0; t0=$(date +%s); limit=$(( ${PCBCRAFT_LOCK_WAIT:-30} * 60 ))
  while ! mkdir "$LOCK" 2>/dev/null; do
    pid="$(sed -n 's/^pid //p' "$LOCK/owner" 2>/dev/null)"
    if [ -n "$pid" ] && [ "$(started "$pid")" != "$(sed -n 's/^start //p' "$LOCK/owner" 2>/dev/null)" ]; then
      echo "lock     the holder has ended ($(holder)): taken over"
      rm -rf "$LOCK"; continue
    fi
    # Made but its owner not yet written: a holder that died at once leaves it so.
    if [ -z "$pid" ] && [ -n "$(find "$LOCK" -maxdepth 0 -mmin +2 2>/dev/null)" ]; then rm -rf "$LOCK"; continue; fi
    now=$(date +%s)
    if [ $((now - t0)) -ge "$limit" ]; then
      echo "lock     waited $((limit / 60)) min for $(holder); nothing done. If it hangs: sh rakenna.sh lock --break"
      exit 75
    fi
    if [ $((now - said)) -ge 60 ]; then echo "waiting  for the build lock: $(holder)"; said=$now; fi
    sleep 5
  done
  printf 'pid %s\nstart %s\nwhat %s\ndir %s\nsince %s\n' $$ "$(started $$)" "$1" "$(cd .. && pwd)" "$(date '+%Y-%m-%d %H:%M:%S')" > "$LOCK/owner"
  export PCBCRAFT_LOCK_HELD="$LOCK"
  trap 'rm -rf "$LOCK"' EXIT
  trap 'exit 130' INT TERM HUP
}
case "${1:-build}" in
  test|clippy|ci) lock "$1" ;;
esac
case "${1:-build}" in
  lock)
    echo "lock     $LOCK: $(holder)"
    if [ "${2:-}" = "--break" ] && [ -d "$LOCK" ]; then rm -rf "$LOCK"; echo "lock     broken"; fi
    ;;
  merge)
    br="${2:?the branch to merge, as wip/NAME}"
    msg="${3:-Merge $br}"
    lock "merge $br"
    root="$(cd .. && pwd)"
    tries=0
    while :; do
      tries=$((tries + 1))
      sed -i '' "s|^what .*|what merge $br, try $tries|" "$LOCK/owner" 2>/dev/null || true
      git -C "$root" fetch -q origin
      w="$(mktemp -d)"
      git -C "$root" worktree add -q --detach "$w" origin/main
      gone() { git -C "$root" worktree remove --force "$w"; }
      if ! (cd "$w" && git merge --no-ff -q -m "$msg" "origin/$br"); then
        gone; echo "merge    $br does not merge cleanly onto main: rebase it on origin/main first"; exit 1
      fi
      # Checked in a target folder of its own: the command in use here is not the one being checked.
      if ! (cd "$w" && CARGO_TARGET_DIR="${CARGO_TARGET_DIR:+$CARGO_TARGET_DIR-merge}" sh rakenna.sh ci); then
        gone; echo "merge    ci failed on main with $br merged: nothing pushed"; exit 1
      fi
      if git -C "$w" push -q origin HEAD:main; then
        echo "merge    $br is in main: $(git -C "$w" log --oneline -1)"
        gone; break
      fi
      gone
      [ $tries -lt 3 ] || { echo "merge    main moved three times while it was checked: nothing pushed"; exit 1; }
      echo "merge    main moved while the merge was checked: once more"
    done
    git -C "$root" push -q origin --delete "$br" || true
    [ "$(git -C "$root" branch --show-current)" = "$br" ] || git -C "$root" branch -D -q "$br" 2>/dev/null || true
    echo "merge    next: sh rakenna.sh (this machine's command), the helpers and the app"
    ;;
  test) tests; test_db; store test; signed ;;
  clippy) cargo clippy --release -- -D warnings; store clippy -- -D warnings; gpu clippy --all-targets -- -D warnings ;;
  run) shift; stamp; cargo build --release --quiet; store build --quiet; gpu build --quiet; signed; install; "${CARGO_TARGET_DIR:-target}/release/pcbcraft" "$@" ;;
  ci)
    # The runs are made here, each alone, so that the figures can be compared; the service is
    # tried on its own below.
    export PCBCRAFT_NO_DAEMON=1
    stamp
    cargo build --release
    store
    gpu
    signed
    tests
    cargo clippy --release -- -D warnings
    test_db
    store test
    store clippy -- -D warnings
    gpu clippy --all-targets -- -D warnings
    # The sandbox's own test (made up, placed, routed, and the GPU's way without a GPU): its crate
    # is not in the engine's, and a change of the engine can break it unseen.
    (cd ../sandbox && cargo test --release --quiet)
    exe="${CARGO_TARGET_DIR:-target}/release/pcbcraft"
    out="$(mktemp -d)"
    "$exe" synth -o "$out/demo.kicad_pcb" --parts 80 >/dev/null
    "$exe" place "$out/demo.kicad_pcb" -o "$out/placed.kicad_pcb" --quiet >/dev/null
    # On the GPU too, where this machine has one.
    if "$(dirname "$exe")/pcbcraft-gpu" info; then
      "$exe" place "$out/demo.kicad_pcb" --gpu --cands 64 --gens 2 -o "$out/gpu.kicad_pcb" --quiet | grep -E "^(place|legal|check)"
    fi
    "$exe" route "$out/placed.kicad_pcb" -o "$out/routed.kicad_pcb" --quiet >/dev/null
    "$exe" check "$out/routed.kicad_pcb"
    # The same route through a daemon of its own: started by the command, the run kept, stopped.
    (
      unset PCBCRAFT_NO_DAEMON
      export PCBCRAFT_SERVICE="$out/service" PCBCRAFT_DAEMON=127.0.0.1:7391
      "$exe" route "$out/placed.kicad_pcb" -o "$out/routed2.kicad_pcb" --quiet >/dev/null 2>&1
      "$exe" queue show 1 | grep -E "^  (read|wrote) +board" >/dev/null || { echo "the service kept no record of the run"; "$exe" queue show 1; exit 1; }
      "$exe" queue
      "$exe" daemon stop
    )
    # The box tab's solids (vscode/pcbox.mjs), where node is: a box for the made-up board, checked.
    if command -v node >/dev/null; then
      # The extension's fetcher of the program: the release file of each machine, which version is older.
      node -e 'const i=require("../vscode/install.js"),a=require("assert");a.equal(i.asset("darwin","x64"),"pcbcraft-macos-x86_64.tar.gz");a.equal(i.asset("win32","x64"),"pcbcraft-windows-x86_64.zip");a.equal(i.asset("linux","arm64"),null);a.ok(i.older("0.0.43","0.1.0")&&!i.older("0.10.0","0.9.9")&&!i.older("0.1.0","0.1.0"))'
      (cd ../vscode && npm install --silent --no-save manifold-3d@3.5.5)
      export PCBCRAFT="$(cd "$(dirname "$exe")" && pwd)/pcbcraft"
      node ../vscode/pcbox.mjs --new "$out/placed.kicad_pcb" 2>/dev/null
      # With markings on every face, sunk and raised: the parts must stay one closed piece each.
      node -e 'const f=process.argv[1],fs=require("fs"),b=JSON.parse(fs.readFileSync(f));b.texts=["top","bottom","front","back","left","right"].map((on,i)=>({text:"PCB "+i,on,size:4,style:i>1&&i%2?"raised":"sunk"}));fs.writeFileSync(f,JSON.stringify(b))' "$out/placed.pc_box"
      node ../vscode/pcbox.mjs "$out/placed.pc_box" 2>/dev/null
      "$exe" enclosure "$out/placed.kicad_pcb" "$out/placed-base.stl" "$out/placed-lid.stl" >"$out/box.txt" || { cat "$out/box.txt"; exit 1; }
      grep -E "^(  solid|fit)" "$out/box.txt"
    fi
    rm -rf "$out"
    cd .. && PCBCRAFT="$(cd engine && cd "$(dirname "$exe")" && pwd)/pcbcraft" sh recipes/check.sh
    # The app uses the engine as a library: it must still build against it.
    (cd app/src-tauri && CARGO_TARGET_DIR="${CARGO_TARGET_DIR:+$CARGO_TARGET_DIR-app}" cargo check --quiet)
    ;;
  mac-release)
    tag="${2:?the tag, as vX.Y.Z}"
    [ "$(uname -sm)" = "Darwin arm64" ] || { echo "this is for a Mac on Apple silicon"; exit 2; }
    w="$(mktemp -d)"
    git -C .. worktree add -q --detach "$w" "$tag"
    # Built beside the usual output, not over it: the command in use here stays the one built from
    # the working tree.
    [ -z "${CARGO_TARGET_DIR:-}" ] || export CARGO_TARGET_DIR="$CARGO_TARGET_DIR-tag"
    (cd "$w/engine" && PCBCRAFT_COMMIT="$(git rev-parse --short HEAD)" CARGO_INCREMENTAL=0 cargo build --release)
    exe="${CARGO_TARGET_DIR:-$w/engine/target}/release/pcbcraft"
    "$exe" version
    if [ -d "$w/store" ]; then
      (cd "$w/store" && CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$(cd "$(dirname "$exe")/.." && pwd)" cargo build --release)
      (cd "$w/gplace" && CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$(cd "$(dirname "$exe")/.." && pwd)" cargo build --release)
      tar -czf "$w/pcbcraft-macos-arm64.tar.gz" -C "$(dirname "$exe")" pcbcraft pcbcraft-store pcbcraft-gpu
    else
      tar -czf "$w/pcbcraft-macos-arm64.tar.gz" -C "$(dirname "$exe")" pcbcraft
    fi
    gh release upload "$tag" "$w/pcbcraft-macos-arm64.tar.gz" --clobber -R hardcraft-ai/pcbcraft
    # The same for Macs with an Intel processor, built across where the toolchain can.
    if rustup target list --installed 2>/dev/null | grep -qx x86_64-apple-darwin; then
      t="$(cd "$(dirname "$exe")/.." && pwd)"
      (cd "$w/engine" && PCBCRAFT_COMMIT="$(git rev-parse --short HEAD)" CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$t" cargo build --release --target x86_64-apple-darwin)
      (cd "$w/store" && CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$t" cargo build --release --target x86_64-apple-darwin)
      (cd "$w/gplace" && CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$t" cargo build --release --target x86_64-apple-darwin)
      tar -czf "$w/pcbcraft-macos-x86_64.tar.gz" -C "$t/x86_64-apple-darwin/release" pcbcraft pcbcraft-store pcbcraft-gpu
      gh release upload "$tag" "$w/pcbcraft-macos-x86_64.tar.gz" --clobber -R hardcraft-ai/pcbcraft
    fi
    git -C .. worktree remove --force "$w"
    ;;
  vscode)
    cd ../app && sh rakenna.sh vendor >/dev/null && cd ../vscode
    rm -rf media && cp -R ../app/dist media && rm -rf media/demo && cp -R ../skill media/skills
    # The engine this page was made beside: the extension offers an update to an older pcbcraft.
    sed -n 's/^version = "\(.*\)"/\1/p' ../engine/Cargo.toml | head -1 > media/needs
    # Manifold makes the boxes' solids (pcbox.mjs): fetched by npm, packed beside the page.
    npm install --silent --no-save manifold-3d@3.5.5
    mkdir -p media/vendor/manifold && cp node_modules/manifold-3d/manifold.js node_modules/manifold-3d/manifold.wasm node_modules/manifold-3d/LICENSE media/vendor/manifold/
    echo '{ "type": "module" }' > media/vendor/manifold/package.json
    cp ../LICENSE LICENSE
    cp ../NOTICE NOTICE
    cp ../app/src-tauri/icons/128x128@2x.png icon.png
    # The README is shown by the marketplaces: what it links to beside itself is found in the repository.
    # A version given is the package's alone; package.json keeps its own.
    npx --yes @vscode/vsce@4.1.1 package ${2:+"$2" --no-git-tag-version --no-update-package-json} --no-dependencies \
      --baseContentUrl https://github.com/hardcraft-ai/pcbcraft/blob/main/vscode \
      --baseImagesUrl https://raw.githubusercontent.com/hardcraft-ai/pcbcraft/main/vscode
    rm -rf media LICENSE NOTICE icon.png
    ;;
  *) stamp; cargo build --release; store; gpu; signed; install ;;
esac
