#!/bin/sh
# Install the pcbcraft command and its skills from the latest release (or PCBCRAFT_VERSION=v0.0.5).
#   curl -fsSL https://raw.githubusercontent.com/hardcraft-ai/pcbcraft/main/install.sh | sh
# The command goes to ~/.local/bin (or PCBCRAFT_BIN), the skills to ~/.local/share/pcbcraft and are linked
# into ~/.claude/skills. Running it again updates both. Nothing else is touched.
set -eu
repo=hardcraft-ai/pcbcraft
ver="${PCBCRAFT_VERSION:-latest}"
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) asset=pcbcraft-macos-arm64.tar.gz ;;
  Darwin-x86_64) asset=pcbcraft-macos-x86_64.tar.gz ;;
  Linux-x86_64) asset=pcbcraft-linux-x86_64.tar.gz ;;
  *) echo "no ready-made pcbcraft for $(uname -s) $(uname -m): build it from the source (README, 'From source')"; exit 1 ;;
esac
if [ -n "${PCBCRAFT_BASE:-}" ]; then base="$PCBCRAFT_BASE"; elif [ "$ver" = latest ]; then base="https://github.com/$repo/releases/latest/download"; else base="https://github.com/$repo/releases/download/$ver"; fi
bin="${PCBCRAFT_BIN:-$HOME/.local/bin}"
share="$HOME/.local/share/pcbcraft"
mkdir -p "$bin" "$share" "$HOME/.claude/skills"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
curl -fsSL "$base/$asset" -o "$tmp/cmd.tar.gz"
curl -fsSL "$base/pcbcraft-skills.tar.gz" -o "$tmp/skills.tar.gz"
tar -xzf "$tmp/cmd.tar.gz" -C "$tmp"
install -m 755 "$tmp/pcbcraft" "$bin/pcbcraft"
# pcbcraft-store speaks to a PostgreSQL database for pcbcraft db and the daemon; releases before 0.0.41 lack it.
if [ -f "$tmp/pcbcraft-store" ]; then install -m 755 "$tmp/pcbcraft-store" "$bin/pcbcraft-store"; fi
# pcbcraft-gpu places on the GPU for pcbcraft place --gpu; releases before 0.1.7 lack it.
if [ -f "$tmp/pcbcraft-gpu" ]; then install -m 755 "$tmp/pcbcraft-gpu" "$bin/pcbcraft-gpu"; fi
rm -rf "$share/skill" "$share/recipes" "$share/page"
tar -xzf "$tmp/skills.tar.gz" -C "$share"
for s in "$share"/skill/*; do
  name="$(basename "$s")"
  dest="$HOME/.claude/skills/$name"
  if [ -e "$dest" ] && [ ! -L "$dest" ]; then echo "  left as it is: $dest is not a link made by this installer"; continue; fi
  ln -sfn "$s" "$dest"
done
echo "installed: $("$bin/pcbcraft" version)"
echo "  command  $bin/pcbcraft"
echo "  skills   $share/skill (linked into ~/.claude/skills), recipes in $share/recipes"
echo "  page     $share/page (the viewers pcbcraft review puts into a review)"
# What pcbcraft on PATH is, followed through links: a link elsewhere on PATH to the installed command is that command.
resolve() {
  p="$1"
  while [ -L "$p" ]; do
    l="$(readlink "$p")"
    case "$l" in /*) p="$l" ;; *) p="$(dirname "$p")/$l" ;; esac
  done
  echo "$(cd -P "$(dirname "$p")" && pwd -P)/$(basename "$p")"
}
found="$(command -v pcbcraft 2>/dev/null || true)"
if [ -z "$found" ]; then
  echo "  note     $bin is not on PATH: add it, or set PCBCRAFT_BIN to a folder that is"
elif [ "$(resolve "$found")" != "$(resolve "$bin/pcbcraft")" ]; then
  echo "  note     pcbcraft on PATH is $found, not the one installed: put $bin before it on PATH, or remove that one"
fi
command -v git >/dev/null || echo "  note     git is needed: restore points are commits"
[ -d /Applications/KiCad ] || command -v kicad-cli >/dev/null || echo "  note     KiCad 9 is needed for schematics, fills, manufacturing files and KiCad's own check"
