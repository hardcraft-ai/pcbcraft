# Recipes

A recipe is a way of doing a job with the `pcbcraft` command, written down so that it can be run again and
checked: the microcode of the job, in the words of the command line. The ready-made runs are recipes too; a
person's or an assistant's own way of doing a job is one more.

Each recipe is a folder:

- `recipe.sh`: the commands, as a shell script that works on the board in `$BOARD` (a file or a project of the
  workspace). Any other inputs are variables with defaults at the top. It stops at the first error (`set -e`).
- `README.md`: what it is for, when to use it and when not, what it decides on its own, and what it gave on the
  boards it was checked on.

The first lines of `recipe.sh` tell `check.sh` how to check it on made-up boards:

```sh
# check: synth --parts 40 --seed 7 --layers 2 --placed      a board for the check, as pcbcraft synth takes it
# setup: route "$BOARD" --quiet                            what is done to it first (one or more lines)
# expect: open 0, errors 0                                  what the board must be after the recipe
```

`expect` knows `open N` (at most N links open, by `pcbcraft check`), `errors N` (at most N clearance, edge,
courtyard and keep-out faults) and `same-copper-except NET,NET` (every other net's copper as it was before the
recipe, by `pcbcraft diff`; `same-copper-except open`: only the nets that were open before may change).

pcbcraft ends with 0 when the board is clean, 1 when a step is done but something is still open or wrong, and 2 on
an error. A recipe stops on 2 only: `pc() { pcbcraft "$@" || [ $? -eq 1 ]; }` and `pc` for every step.

`sh recipes/check.sh` checks every recipe; `sh recipes/check.sh missing-links` one. The continuous integration
runs it on every push.

A recipe starts well from a session that worked: `pcbcraft session widget --script recipes/name/recipe.sh`, then
the board-specific names taken out. How to send one in: [CONTRIBUTING.md](../CONTRIBUTING.md#from-an-ai-assistant).
