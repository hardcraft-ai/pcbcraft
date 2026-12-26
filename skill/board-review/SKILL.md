---
name: board-review
description: Have others review a KiCad board before it is ordered, with pcbcraft review - one folder of plain files with the board to turn in 3D and 2D, the schematic, the Gerbers drawn as the fab will make them, every manufacturing file to take and a list of questions to answer and send - choose the questions with the user, decide where the answers go, put the folder where only those given its address find it, and read the answers back into the project's notes. Use when the user wants a design review, a second pair of eyes, to show a board to a colleague, customer or fab, to send a link to a board, or asks how someone without KiCad can look at the Gerbers or the schematic.
---

# A board for others to review

A review is a folder that any web server serves as it is. Whoever opens its address sees the board, turns it in
3D, looks at the schematic beside it (what is picked on one, the other flies to and lights), sees the Gerbers as the board will be
made (from above, from below, layer by layer, with a ruler), takes the manufacturing files, and answers the
questions of the review beside all of it. Nothing needs to be installed on their side, and nothing is fetched
from elsewhere.

The address is the only lock: anyone who has it sees the board. Ask the user who the board belongs to before it
goes anywhere, and put a board that is not theirs to share only where its owner says.

## 1. Before making it

Check what the reviewer would trip over first, and say it to the user:

- `pcbcraft check BOARD`: missing links and clearance faults are better fixed than reviewed.
- `pcbcraft notes BOARD`: the project's notes feed the review. A `purpose` note becomes its introduction, every
  `open` note a question the designer asks, every `warn` note something the reviewer is asked to check. A board
  with no purpose note reaches the reviewer without a word of what it is for: write one with the user
  (`pcbcraft notes BOARD --add "…" --kind purpose`).
- `pcbcraft models BOARD`: parts without a 3D model are drawn as boxes. That is fine for a review; say so.

## 2. A candidate, a time and the reviewers

A review of a board that is to be ordered is best made of a **candidate** of its next revision:
`--rc` commits the project and tags it r2-rc1 (r2-rc2 after changes, the same tag again while the board
is unchanged). The boards of the review say r2-rc1 in print, so a prototype ordered from it is never taken
for r2, and the tag says what every comment was about. Work towards the revision in a branch of its own
(`git switch -c rev/r2`), candidates tagged on it; `pcbcraft release` once the answers are dealt with.

`--days N` keeps the review open for answers N days: the page shows the time left and takes no
answers after it. Agree on the time with the user; a week is usual, two for a busy reviewer.

**Named reviewers** are kept with the project, by name only (no addresses: a project may be public):

```
pcbcraft reviewers BOARD --add "Matti" --required --area Power --area Radio
pcbcraft reviewers BOARD --add "Liisa"
pcbcraft reviewers BOARD            # the list
```

Each review then gives each of them a key of their own: their link is the review's address followed by
`#k=KEY` (printed by `pcbcraft review`, under `reviewers` with `--json`). The page greets them by name,
shows their areas first, and sends the key with their answers; the review keeps only a SHA-256 hash of each
key, so the service taking the answers tells who sent them by hashing the key and finding it among the
`reviewers` of the review's `review.json`. The keys are not kept anywhere: send the links when the review is
made. A link passed on lets the next person answer under the same name: say so to the user.
`--required` means their answer is wanted before the revision is released.

## 3. The questions

Every review carries a short checklist that comes with PCBCraft (fit, parts, circuit, making). Talk through with
the user what else this board needs answered, and write it into a text file of the project:

```
# Power
- Is the input protected against reversed polarity?
- Is @U3 cool enough at 1 A without a heatsink?
# Radio
- Is @net:ANT kept clear of copper on every layer under the antenna?
```

One question a line, `# name` starts a group, `@U3` or `@net:VCC` ties a question to a part or net (the reviewer
clicks it and the board flies there). The name stays a word of the sentence; names listed after its end (`Is the
filter right? @C4 @C5`) are shown beside it only. A name that is not on the board is a warning. `--no-checklist` leaves the checklist out when the user's list covers it.

## 4. Where the answers go

- `--send URL`: the page posts the answers to that address as a form (fields `board`, `revision`, `review`, `link`,
  `name`, `email`, `answers`; with `--rc` also `candidate` and `commit`, with `--days` `deadline`, with an own link
  `key`, and `items`: the answers as JSON, `[{id, group, text, a, remark, refs}]`, `a` one of ok, issue, unsure, na or
  null). The form service decides where they end up: a mailbox, a ticket, a database. A
  service that asks for a proof of work (ALTCHA) takes `--challenge URL` and `--widget URL` too.
- Without `--send`, the reviewer saves the answers as a text file and sends it back by hand. Good enough for one
  colleague; say so to the user.

## 5. Making and publishing

```
pcbcraft review BOARD [-o DIR] [--rc] [--days N] [--variant NAME] [--questions FILE] [--by "NAME"] [--send URL …]
```

A board with design variants (`pcbcraft variant BOARD`) is reviewed one variant at a time: `--variant NAME` shows
the parts as fitted in it and gives its files. One review of the default is often enough; a variant that
changes what the board does (another sensor, no radio) is worth its own.

Without `-o` the review goes into the project's fab folder (`fab/review`). It makes the manufacturing files the
same way as `pcbcraft fab`, so a review shows exactly what would be ordered, and the emc skill comes before it as
before `fab` (the pcbcraft skill: EMC before the fab files). Look at it before it goes out:
`python3 -m http.server -d DIR 8000`, then http://localhost:8000/.

Publish by copying the folder under a name nobody can guess (`--json` prints `id`, 26 random letters and digits,
meant for that): `https://host/<id>/`. Any static host does: a company web server, an internal one, a bucket
with a web front. The folder has a `robots.txt` that keeps it out of search engines and pages that say the same;
the server should not list its folders. To withdraw a review, delete its folder.

## 6. A review service of one's own

Inside a company the reviews often have to stay on its own network. What a service needs is small enough to make
with the user in an afternoon, in whatever the place already runs:

- **Serving**: each review folder under a name nobody can guess (the `id` of `--json`), as static files; no
  listing of folders, `X-Robots-Tag: noindex`. Behind the company's sign-in if it has one: the page needs nothing
  of its own for that.
- **Taking the answers**, at an address of the same host (the page posts to it from the browser, so another host
  would need CORS): an HTTP `POST` of an ordinary form, `application/x-www-form-urlencoded`, with the fields
  `board`, `revision`, `review` (the id), `link`, `name`, `email` and `answers` (plain text, every answered or
  remarked question on its own line, a few kilobytes at most), and `website`, a trap that a person leaves empty:
  drop what has it filled. A candidate's answers carry `candidate` and `commit`; refuse them after `deadline`
  (the page does, but a page can be fooled). With `key`: hash it (SHA-256, lower-case hex), find it among the
  `reviewers` of that review's `review.json`, and take the name from there, not from the form; a later answer
  with the same key replaces the earlier one. Answer with any 2xx status, best with JSON `{"ok": true, "nro": N}` (the number is
  shown to the reviewer); `{"ok": false, "error": "…"}` or a 4xx/5xx shows the reviewer that it failed, and their
  answers stay in their browser to send again.
- **Keeping and telling**: keep each answer (a database row, a file per answer) and tell the owner of the board
  (a mail, a chat message), with the board, revision and link. The service needs no account in the team's git
  and should not have one: the owner turns the answers into issues with their own login (7).
- **Handing them back**: a way for the owner to get the answers of one review, as the fields were sent (`items`
  parsed), the newest per reviewer.
- **Making a review**: a script that runs `pcbcraft review BOARD -o TMP --send /answers --json`, copies the folder
  under its `id` and prints the address; and the opposite, deleting a folder, to withdraw a link.

A proof-of-work check against robots (`--challenge`, `--widget`) is for a service open to the internet; on an
internal network the trap field is enough. Try the whole way once with a made-up board (`pcbcraft synth`) before
a real one goes in.

## 7. When the answers come

Get the answers of the review (from the service as it hands them back) and go through them with the user, the
owner of the board. They decide on each; nothing is filed before they have seen it.

Issues are made with the user's own login, in whatever the project's repository lives in: `gh issue create` for
GitHub, `glab` for GitLab, the API with the user's own token for Forgejo or Gitea. Never with an account of the
review service. Keep it plain:

- one milestone per candidate (`r2-rc1`), due when the review closes, if the place uses milestones;
- one issue for each answer marked Issue or Not sure and each remark that is not an OK, titled with the
  candidate and the question, the body saying who reported it ("Reported by Matti in the review of r2-rc1"), the
  question, the remark, the parts and nets it is tied to, and the link of the review (never a reviewer's key);
- in each body a hidden line `<!-- pcbcraft-review REVIEW-ID REVIEWER QUESTION-ID -->`: before making an issue,
  search for it, and update the one found instead of making a second when a reviewer answers again.

What the user settles at once needs no issue: a fix, or a note of the project (`pcbcraft notes BOARD --add "…"
--kind open --about U3`); a question answered OK that settles an open note closes it (`pcbcraft notes BOARD
--done N --say "…"`).

Then, when the issues of the candidate are dealt with: either a fix and the next candidate (a new review, a new
address; the old one closed: add `"superseded": {"url": "NEW ADDRESS", "revision": "r2-rc2"}` to its
`review.json` and its page points to the new one and takes no more answers), or `pcbcraft release`, the branch
merged and the revision raised. Before releasing, check with the user that the required reviewers
(`pcbcraft reviewers BOARD`) have answered.
