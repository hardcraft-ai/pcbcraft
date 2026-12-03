#!/bin/sh
# check: synth --parts 40 --seed 7 --layers 2 --placed
# setup: route "$BOARD" --quiet
# setup: move "$BOARD" U2 --by 0,0 --no-route
# expect: open 0, errors 0, same-copper-except open
#
# Links missing on a routed board: join them up and touch nothing else.
set -e
: "${BOARD:?BOARD: the board or project}"
# pcbcraft ends with 1 when a step is done but the board is not clean yet, 2 on an error: only 2 stops.
pc() { pcbcraft "$@" || [ $? -eq 1 ]; }
pc route "$BOARD" --link open
pc check "$BOARD"
