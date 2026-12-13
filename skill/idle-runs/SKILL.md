---
name: idle-runs
description: Plan a batch of runs for the machine's spare time - in the evening, with the user, what the night and the next working day should try (boards or a test collection, routers, stack-ups, parameters), queued with pcbcraft queue add --idle so that they run one core each at the lowest priority while the cores are free, on the build of that evening, and read the next day. Use when the user says to keep the machine busy overnight, to try permutations in idle time, to plan the night's runs, or asks what last night's runs found.
---

# Runs for the machine's spare time

A machine that builds and routes by day stands half idle at night and between the day's work. `pcbcraft queue
add --idle` leaves runs for that time: one core each, the lowest priority, only while the hour's share of the
cores is free of everything else (settings `optimise` in the store's `settings.json`: `night` "22-7",
`night_share` 0.8, `day_share` 0.25, the machine's own load taken off; `away_min` 10: nothing while a key or the
mouse was touched in the last ten minutes, so a person at the machine has it all). Every other run goes first; nobody waits for these. They are kept as every run is,
with their build, and they run a copy of the build that queued them, so a build made meanwhile changes nothing.

## 1. In the evening: the plan, with the user

Ask what the night is for, then write the plan down before queuing anything:

- **What**: a frozen test collection (skill levykorpus, for anything compared with earlier runs), or the user's
  own boards and placements.
- **Which permutations**: routers (`--router`, where there is more than one), stack-ups (`--layers …`, copies made with `pcbcraft layers N -o`),
  parameters (effort, seeds, grid). One batch per permutation, so that each can be ranked on its own.
- **How much**: a run takes a minute or two on one core. Count the runs, multiply by the minutes, divide by the
  cores of the night share (8 of 10 at night, 2 by day, less what else runs): that is when the last one ends.
  Plan for the night and the morning, not for a week: what was learnt tonight changes tomorrow's plan.

Show the plan as a table (batch, what, runs, hours) and queue it when the user agrees.

## 2. Queue it, from a committed build

```sh
git status --short            # nothing changed in the source: a -dirty build cannot be made again
pcbcraft version              # names the commit the runs will keep
pcbcraft queue add DIR --idle --note "night 13.12: stack-up B on collection nelja" -- route --link open --layers h,plane,any,v
```

The note says what the batch is for; the batches are listed on the queue's page with it.

## 3. The next day: what they found

```sh
pcbcraft queue --all | grep "night 13.12"     # the batches, and how far they got
pcbcraft queue --rank --batch N               # each batch, best first
```

A batch not finished by morning goes on in the day's spare time. Compare each batch with the same collection's
earlier batches, not with other collections. A permutation that won clearly on a few boards and lost on the rest
is worth a look of its own: what those boards share is what it is good at.
