#!/bin/sh
# Put the recipes to the test on their jobs' test boards: sh recipes/check.sh [NAME…]
# PCBCRAFT: the command to use (default: pcbcraft on the PATH). In CI the table goes to the run's summary.
cd "$(dirname "$0")/.." || exit 2
exec "${PCBCRAFT:-pcbcraft}" recipes recipes "$@" ${GITHUB_STEP_SUMMARY:+--summary "$GITHUB_STEP_SUMMARY"}
