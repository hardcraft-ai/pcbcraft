# A database as the store of the service

By default the service keeps its runs in files: the store's `jobs/` folder, a folder for every run, and
`blobs/`, every file a run read or wrote, named by its SHA-256. That needs nothing installed and is the way to
begin.

The runs can also be kept in a PostgreSQL database. What that adds:

- the runs of every machine in one place (each is kept under the machine's name),
- the page and `pcbcraft queue` ask the database instead of reading the files run by run, so the whole history
  answers as fast as the newest runs,
- the runs can be asked in SQL, beside the parts of SourceCraft when both are in the same database.

The boards, logs and pictures stay in the blobs; the database names them by their SHA-256.

Setting it up, and keeping it up, is the work of the skill `database-setup`: the person's AI makes the server
or uses the organisation's, keeps the password, makes the tables and takes in the files.

## How it works

The engine has no dependencies of its own. Speaking to PostgreSQL takes some (the `postgres` crate, rustls), so
that is a program of its own, `pcbcraft-store`, built from `store/` and shipped beside `pcbcraft`:

- the daemon starts `pcbcraft-store serve` when a database is set, and tells it every change of a run, one line
  of JSON at a time, from a thread of its own: no run waits for the database. A second `pcbcraft-store serve`
  answers the page's questions. When the database does not answer, the runs are kept in the files as ever, and
  the daemon takes them in when it answers again and each time it starts.
- `pcbcraft db …` runs `pcbcraft-store` as a command.

The files stay the daemon's own record: the database is beside them, not instead of them.

## Settings

- `db` in the store's `settings.json`, or `PCBCRAFT_DB`: `postgresql://USER@HOST[:PORT]/DB?…` with `hostaddr`,
  `sslmode` (`disable`, `require`, `verify-ca`, `verify-full`) and `sslrootcert` as libpq reads them. Every
  `sslmode` but `disable` checks the server's certificate against `sslrootcert` (or `~/.postgresql/root.crt`).
  `PCBCRAFT_DB=files` makes one command use the files.
- `schema`, or `PCBCRAFT_DB_SCHEMA`: `pcbcraft` unless said.
- The password: in the address, `PGPASSWORD`, `~/.pgpass`, or on a Mac the Keychain entry `pcbcraft-pg`.
- `PCBCRAFT_STORE` names `pcbcraft-store` when it is neither beside `pcbcraft` nor on the path.

## Commands

```sh
pcbcraft db                              # JSON: where, the server, the tables' version, runs per machine, size
pcbcraft db init                         # the tables; safe to run again, also after an upgrade
pcbcraft db import [--from DIR]          # the runs of a store of files in (only what differs is written)
pcbcraft db export DIR [--host H|--all]  # the runs as files again (this machine's by default)
pcbcraft db log [N] [--json]             # the last runs of every machine
```

## The tables

In the schema `pcbcraft` (version 1):

| table / view | a row is |
|---|---|
| `jobs` | a run: `host` and `id` name it; state, command, board (its file's name), argv, cwd, who, note, version, batch, parent, times, seconds, exit; `job` the run as `job.json` has it, `record` what the command told (`record.json`) |
| `job_files` | a file a run read (`in`) or wrote (`out`): role, path, SHA-256, bytes |
| `results` (view) | each stage a run ended: its parameters and figures |
| `runs` (view) | a run with the figures of its last stage: open links, clearance faults, copper, vias, corners, style |
| `meta` | the version of the tables |

The trials of the work on flagged boards (`pcbcraft optimise`) are many and thrown away at once: they are not
kept in the database. The flagged board's own runs are.

```sql
-- the boards routed on every machine this week, the best run of each
select distinct on (board) board, host, id, open_links, vias, track_mm
from pcbcraft.runs where command = 'route' and queued > now() - interval '7 days'
order by board, open_links, clearance, vias, track_mm;

-- every run that read this board, by its content
select j.host, j.id, j.state, j.queued from pcbcraft.job_files f join pcbcraft.jobs j using (host, id)
where f.side = 'in' and f.role = 'board' and f.sha256 = '45432ec6…';
```

## Testing

`store/` has a test that goes the whole way through a database of its own when `PCBCRAFT_TEST_DB` names one
(or `test_db` in the service's settings.json, for `sh rakenna.sh test` and `ci`): it makes a schema, writes,
asks, imports and exports, and drops the schema. Without one it is left out.

## Next

Releases, BOM snapshots and variants (`release` writes them), where-used across boards with SourceCraft's
catalogue, and a gate that stops a release with a part that is not approved or is no longer made.
