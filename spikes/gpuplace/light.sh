#!/bin/sh
# run.sh at about half power, for a machine in use: the GPU rests as long as it works, the engine's
# runs on half the cores, and all of it at background priority (the efficiency cores on Apple silicon).
cd "$(dirname "$0")"
GP_CORES=${GP_CORES:-5} exec taskpolicy -b sh run.sh --duty ${DUTY:-0.5} "$@"
