#!/bin/sh
# job: small-board
# expect: open 0, new-errors 0
#
# A small board from unplaced parts to routed with FLUVA, the router off the grid, keeping the outline it has.
set -e
: "${BOARD:?BOARD: the board or project}"
# pcbcraft ends with 1 when a step is done but the board is not clean yet, 2 on an error: only 2 stops.
pc() { pcbcraft "$@" || [ $? -eq 1 ]; }
pc place "$BOARD" --quiet
pc probe "$BOARD"
pc route "$BOARD" --router fluva --quiet
pc check "$BOARD"
