#!/bin/sh
# Check the recipes on made-up boards: sh recipes/check.sh [NAME…]
# PCBCRAFT: the command to use (default: pcbcraft on the PATH).
set -u
cd "$(dirname "$0")"
PCB="${PCBCRAFT:-pcbcraft}"
names="${*:-$(ls -d */ | tr -d /)}"
failed=0
for name in $names; do
  r="$name/recipe.sh"
  [ -f "$r" ] || { echo "recipe $name: no $r"; failed=1; continue; }
  tmp="$(mktemp -d)"
  export PCBCRAFT_HOME="$tmp/home"
  mkdir -p "$tmp/src"
  synth="$(sed -n 's/^# check: synth //p' "$r" | head -1 | sed 's/  .*//')"
  # shellcheck disable=SC2086
  "$PCB" synth -o "$tmp/src/board.kicad_pcb" $synth >/dev/null || { echo "recipe $name: synth failed"; failed=1; continue; }
  "$PCB" adopt "$tmp/src" --name check >/dev/null 2>&1 || { echo "recipe $name: adopt failed"; failed=1; continue; }
  export BOARD=check
  sed -n 's/^# setup: //p' "$r" | sed 's/  .*//' | while read -r line; do
    # Exit 1 is pcbcraft's "done, not clean": only 2 is a failure.
    eval "\"$PCB\" $line" >/dev/null 2>&1; [ $? -le 1 ] || echo "  setup failed: $line"
  done
  board="$PCBCRAFT_HOME/check/kicad/board.kicad_pcb"
  cp "$board" "$tmp/before.kicad_pcb"
  cp "$PCBCRAFT_HOME/check/kicad/board.kicad_pro" "$tmp/before.kicad_pro" 2>/dev/null || true
  # The nets open before the recipe: what `same-copper-except open` lets change.
  open_before="$("$PCB" check "$board" --json | tr -d '\n' | grep -o '"open": *\[[^]]*\]' | grep -o '"net": *"[^"]*"' | sed 's/.*"\([^"]*\)"$/\1/' | sort -u | tr '\n' ',')"
  start=$(date +%s)
  if ! PATH="$(dirname "$(command -v "$PCB")"):$PATH" sh "$r" >"$tmp/run.log" 2>&1; then
    echo "recipe $name: FAILED to run"; tail -5 "$tmp/run.log" | sed 's/^/  /'; failed=1; continue
  fi
  secs=$(( $(date +%s) - start ))
  json="$("$PCB" check "$board" --json)"
  open=$(printf '%s' "$json" | sed -n 's/.*"unconnected_links": *\([0-9]*\).*/\1/p' | head -1)
  errs=$(printf '%s' "$json" | grep -o '"kind": *"\(clearance\|edge\|courtyard\|keepout\)"' | wc -l | tr -d ' ')
  ok=1; why=""
  expect="$(sed -n 's/^# expect: //p' "$r" | head -1 | sed 's/  .*//')"
  for e in $(printf '%s' "$expect" | tr ',' '\n' | sed 's/^ *//;s/ /=/'); do
    k="${e%%=*}"; v="${e#*=}"
    case "$k" in
      open) [ "${open:-0}" -le "$v" ] || { ok=0; why="$why open ${open} > $v;"; } ;;
      errors) [ "$errs" -le "$v" ] || { ok=0; why="$why errors $errs > $v;"; } ;;
      same-copper-except)
        [ "$v" = open ] && v="$open_before"
        # One line per net whose copper differs: "  net   NAME (CLASS): before → after; pieces …".
        changed="$("$PCB" diff "$tmp/before.kicad_pcb" "$board" | sed -n 's/^  net   \(.*\): .* → .*/\1/p' | sed 's/ ([^)]*)$//')"
        for n in $changed; do
          printf '%s' ",$v," | grep -q ",${n#/}," || printf '%s' ",$v," | grep -q ",$n," || { ok=0; why="$why copper of $n changed;"; }
        done ;;
      *) ok=0; why="$why unknown expectation $k;" ;;
    esac
  done
  if [ $ok = 1 ]; then echo "recipe $name: ok (open ${open:-0}, errors $errs, ${secs} s)"; else echo "recipe $name: NOT AS EXPECTED:$why"; failed=1; fi
  rm -rf "$tmp"
done
exit $failed
