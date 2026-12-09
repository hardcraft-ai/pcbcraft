---
name: database-setup
description: Set up and look after a PostgreSQL database for PCBCraft's runs, so that the person never installs, configures or maintains a database server themselves - a server on this machine (Homebrew, apt or a container) or one the organisation already has, a user and a password kept in the Keychain or ~/.pgpass, TLS for a server on another machine, pcbcraft db init and import, then health checks, upgrades of the tables, backups and finding what is wrong from the error messages. Use when pcbcraft db says the runs are in files and runs are piling up, more than one machine routes for the same person or team, where-used or other questions across boards are wanted, the person asks for a database, or pcbcraft db, the daemon's log or a command reports a database error.
---

# A database for PCBCraft

The person does not install, configure or look after a database: you do, with this skill, and you tell them in a
line or two what you did. They decide only what is theirs to decide: whether the runs may go to a server the
organisation already has, and who else may read them.

PCBCraft keeps the runs of its service (every `route`, `place` and `explore`, with what went in and what came
out) and its releases (git tags) in files by default; with a database it also keeps both there, every part of
every release included. That is the start, and it stays enough for one person on one machine. Propose a
database when:

- more than one machine routes for the same person or team, and the runs of all are wanted in one place,
- the runs are many (a few thousand: the page's search over the files slows),
- questions across boards and machines are asked (which runs read this board, where-used of a part with
  SourceCraft),
- the person asks for one.

The boards, logs and pictures stay in files (the store's blobs, named by their SHA-256); the database holds the
runs and what they say, and names the files by their SHA-256.

## 1. Look at what there is

```sh
pcbcraft db                       # JSON: where the store is, the database's address, version, size, runs per machine
which pcbcraft-store              # the program that speaks to the database; it comes with pcbcraft
psql --version; pg_isready        # a PostgreSQL here? (also: brew services list, systemctl status postgresql)
```

`pcbcraft db` names the settings file (`settings`) and says `"store": "files"` while there is no database.
When it says `"ok": false`, its `error` and `next` say what to do; go by them before anything else.

## 2. Choose the server

Ask one question only when it matters: does the organisation have a PostgreSQL server the runs may go to? If it
does, use it (step 3b). If not, or for one person on one machine, make one here (step 3a); do not ask about
versions, ports or users, choose them.

- PostgreSQL 14 or newer. One database may hold several things: PCBCraft makes its tables in a schema of its
  own (`pcbcraft`). With SourceCraft in the same database, where-used joins parts and boards in one query, so
  put PCBCraft's schema into SourceCraft's database when there is one.
- A user of its own for PCBCraft (`pcbcraft`), which owns the schema. Read access to the `sourcecraft` schema
  when it is there.

## 3a. A server on this machine

macOS (Homebrew):

```sh
brew install postgresql@17 && brew services start postgresql@17
createuser pcbcraft && createdb -O pcbcraft pcbcraft
```

Linux (apt): `sudo apt install postgresql`, then as the `postgres` user `createuser pcbcraft` and
`createdb -O pcbcraft pcbcraft`. A container (`podman`/`docker run -d --name pcbcraft-pg -e POSTGRES_USER=pcbcraft
-e POSTGRES_PASSWORD=… -v pcbcraft-pg:/var/lib/postgresql/data -p 127.0.0.1:5432:5432 postgres:17`) does as well
where neither is wanted; then it must start with the machine (`--restart unless-stopped`).

On the machine itself the connection needs no TLS: `sslmode=disable` and the address `127.0.0.1`.

## 3b. A server on another machine

The server's keeper (or you, when the person keeps it) makes the user, the schema and the line that lets this
machine in:

```sql
create role pcbcraft login password '…';
create schema pcbcraft authorization pcbcraft;             -- in the database chosen, e.g. sourcecraft
grant usage on schema sourcecraft to pcbcraft;             -- when SourceCraft is there
grant select on all tables in schema sourcecraft to pcbcraft;
alter default privileges for role sourcecraft in schema sourcecraft grant select on tables to pcbcraft;
```

and in `pg_hba.conf` `hostssl DB pcbcraft ADDRESS/32 scram-sha-256`. Over the network always TLS with the
server's certificate checked: `sslmode=verify-full` and `sslrootcert=` the certificate of the authority that
signed the server's (a file on this machine). Address the server by the name in its certificate; `hostaddr=IP`
beside it when that name does not resolve here.

## 4. The password

Never in the settings file. Make one (`openssl rand -base64 32`) and keep it where pcbcraft-store looks:

- on a Mac the Keychain: `security add-generic-password -U -s pcbcraft-pg -a pcbcraft -w "$PW"`,
- elsewhere `~/.pgpass` (mode 600): `HOST:5432:DB:pcbcraft:PASSWORD`,
- `PGPASSWORD` for one command.

## 5. Tell PCBCraft, make the tables, take in the files

Into the store's `settings.json` (the path `pcbcraft db` names), beside what is there:

```json
{ "db": "postgresql://pcbcraft@HOST/DB?sslmode=verify-full&sslrootcert=/path/ca.pem" }
```

(`postgresql://pcbcraft@127.0.0.1/pcbcraft?sslmode=disable` for a server on this machine.)
`PCBCRAFT_DB` in the environment says the same for one command; `PCBCRAFT_DB=files` makes it use the files.
`"schema": "NAME"` when the schema is not `pcbcraft`.

```sh
pcbcraft db init       # the tables; safe to run again, also after an upgrade
pcbcraft db import     # the runs kept in files and the releases of the workspace's projects go in; run again it writes nothing
pcbcraft daemon stop   # the next long command starts the daemon again, and that one keeps its runs in the database
pcbcraft db            # check: "ok": true, the machine and its runs
```

A daemon started by launchd or systemd is restarted by them instead. Tell the person in a line: where the
database is, how many runs went in, and that nothing changes in how they work.

## 6. Looking after it

Do these without being asked whenever you work with PCBCraft on this machine and something looks off, and
say what you found:

- **Health**: `pcbcraft db` (`ok`, `connect_ms`, `tables` against `tables_wanted`, runs per machine, size).
  The daemon writes what goes wrong with the database into `daemon.log` in the store, beginning with
  `database:`. While the database does not answer, the runs are kept in the files, and the daemon takes them
  in when it answers again (also each time it starts); `pcbcraft db import` does it by hand.
- **Upgrades**: after pcbcraft is updated, `pcbcraft db` says when the tables are older than it wants:
  `pcbcraft db init` brings them up (numbered steps, in one transaction, one machine at a time). The server
  itself: the package manager's own upgrade, minor versions without a thought; a major version
  (`pg_upgrade`, or dump and restore) only after a backup and with the person's word.
- **Backups**: a server you made here has none until you make one. Daily
  `pg_dump -Fc -d DB -n pcbcraft -f …/pcbcraft-$(date +%F).dump` (cron or launchd), the last 14 kept, into
  a folder the person's own backup takes. A server of the organisation is backed up by its keeper: ask once
  that the schema is in it. `pcbcraft db export DIR` writes the runs as files again (a copy, or the way back
  to files); the blobs stay where they are.
- **Space**: the runs are small (a few kB each); the blobs in the store's folder grow, not the database.

## What the error messages mean

| says | do |
|---|---|
| `no database is set` | step 5, or leave it: files are fine |
| `pcbcraft-store is neither beside pcbcraft nor on the path` | reinstall pcbcraft (install.sh), or `sh rakenna.sh` from the source |
| `password authentication failed (28P01)` | the password in the Keychain/.pgpass is not the server's: set both anew (step 4) |
| `no pg_hba.conf entry` | the server does not let this machine in: the line of step 3b |
| `Connection refused`, `timed out` | the server is down or out of reach: `pg_isready -h HOST`, start it (`brew services start`, `systemctl start`) |
| certificate errors | `sslrootcert` names the wrong authority, or the address is not the name in the server's certificate |
| `the database has no tables of pcbcraft yet` | `pcbcraft db init` |
| `the tables are of version N and this pcbcraft wants M` | `pcbcraft db init` |
| `newer than this pcbcraft knows` | another machine has a newer pcbcraft: update this one |
| `permission denied for schema` | the user does not own the schema: `alter schema pcbcraft owner to pcbcraft` as the server's admin |

## Never

- Never write a password into settings.json, a repository, a note or a message.
- Never drop or empty the schema, or `pcbcraft db import --from` another machine's store, without the person's word.
- Never open a database server to the network without TLS and a `pg_hba.conf` line for the machines that need it.
- Never put the runs of one organisation into another's database.

## What is not there yet

- Where-used across boards with SourceCraft's catalogue, a release gate on unapproved or ended parts, and variants
  (the releases and their parts are kept already: `pcbcraft db releases`).
- One user sees every machine's runs; separate users for separate teams are the database's own roles.
