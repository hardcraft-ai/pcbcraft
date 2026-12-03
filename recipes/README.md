# Recipes

A recipe is a way of doing a job with the `pcbcraft` command, written down so that it can be run again and
checked: the microcode of the job, in the words of the command line. The ready-made runs are recipes too; a
person's or an assistant's own way of doing a job is one more.

Each recipe is a folder:

- `recipe.sh`: the commands, as a shell script that works on the board in `$BOARD` (a file or a project of the
  workspace). Any other inputs are variables with defaults at the top. It stops at the first error (`set -e`).
- `README.md`: what it is for, when to use it and when not, what it decides on its own, and what it gave on the
  boards it was checked on.

The first lines of `recipe.sh` say which job it does and what it promises:

```sh
# job: missing-links                                   the kind of work; its test boards are in jobs/
# expect: open 0, new-errors 0, same-copper-except open
```

`expect` knows `open N` (at most N links open, by `pcbcraft check`), `errors N` (at most N clearance, edge,
courtyard and keep-out faults), `new-errors N` (at most N more than the test board had) and `same-copper-except
NET NET` (every other net's copper as it was; `same-copper-except open`: only the nets that were open before may
change).

pcbcraft ends with 0 when the board is clean, 1 when a step is done but something is still open or wrong, and 2 on
an error. A recipe stops on 2 only: `pc() { pcbcraft "$@" || [ $? -eq 1 ]; }` and `pc` for every step.

## Test boards, records and the verdict

Every job has its test boards in `jobs/JOB.targets`, a board a line: a name, how `pcbcraft synth` makes it, and
what is done to it first (`;` between the steps, the board as `$BOARD`). All recipes of a job meet the same boards.

`pcbcraft recipes recipes [NAME…]` (or `sh recipes/check.sh`) runs each recipe on each of its job's boards in a
workspace of its own, and measures what it left: links open, rule errors, nets that were whole and whose copper it
touched, copper that was there and it took up, copper used (track length, a via counted as 2 mm), time. It holds
the recipe to its `expect` line, and sets it against the job's record (`jobs/JOB.record.json`, the best so far on
each board) in that order: a recipe that leaves fewer links open is better, whatever copper it uses; with the same
open and errors, the one that touched less of the rest is better; and so on. Copper within half a percent is the
same; time counts only when it doubles and by a second or more (machines differ). Each recipe gets a verdict: BETTER, the same, WORSE or MIXED, board by board.

The continuous integration runs every recipe and writes the table to the run's summary; a recipe that breaks or
misses its promise fails it. When a better recipe is merged, `pcbcraft recipes recipes NAME --record` writes the
new record.

A recipe starts well from a session that worked: `pcbcraft session widget --script recipes/name/recipe.sh`, then
the board-specific names taken out. How to send one in: [CONTRIBUTING.md](../CONTRIBUTING.md#from-an-ai-assistant).
