#!/bin/sh
# job: rf-line
# line: N5
# expect: open 0, new-errors 0, line-broken 0
#
# A 50 ohm line on the front, laid first and fenced with ground vias, the rest routed around it.
set -e
: "${BOARD:?BOARD: the board or project}"
: "${NET:=N5}"
: "${Z0:=50}"
: "${LAYER:=F.Cu}"
pc() { pcbcraft "$@" || [ $? -eq 1 ]; }
w=$(pcbcraft calc "$BOARD" --z0 "$Z0" --layer "$LAYER" | sed -n "s/^  $LAYER *\([0-9.]*\) mm.*/\1/p" | head -1)
[ -n "$w" ] || { echo "no width for $Z0 ohm on $LAYER"; exit 2; }
pc route "$BOARD" --link "$NET" --width "$w" --on "$LAYER"
pc fence "$BOARD" "$NET" --pitch 1
pc route "$BOARD" --link open
pc line "$BOARD" "$NET"
pc check "$BOARD"
