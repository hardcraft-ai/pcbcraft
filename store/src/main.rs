//! pcbcraft-store: the service's runs in a PostgreSQL database.
//!
//! The engine has no dependencies of its own, and speaking to PostgreSQL takes some. So the
//! database is spoken to by this program, beside `pcbcraft`: the daemon starts it and keeps it
//! running, and asks it one line of JSON at a time (`serve`); `pcbcraft db …` runs it as a
//! command. Without a database set nothing of this runs and the files are the store, as before.
//!
//! ```text
//! pcbcraft-store serve                  JSON lines on stdin, one answer a line on stdout
//! pcbcraft-store status                 where the database is and what it holds, as JSON
//! pcbcraft-store init                   the tables; safe to run again, also after an upgrade
//! pcbcraft-store import [--from DIR]    the runs kept in files into the database
//! pcbcraft-store export DIR [--host H | --all]   the runs as files again
//! pcbcraft-store log [N] [--json]       the last runs of every machine
//! pcbcraft-store releases [N] [--json]  the last releases
//! ```
//!
//! Where: `PCBCRAFT_DB`, else `db` in the service's settings.json (`PCBCRAFT_SERVICE`, the
//! store folder the daemon passes), as `postgresql://USER@HOST[:PORT]/DB?…` with `hostaddr`,
//! `sslmode` (disable, require, verify-ca, verify-full) and `sslrootcert` as libpq takes them.
//! The password: in the address, `PGPASSWORD`, `~/.pgpass`, or on a Mac the Keychain entry
//! `pcbcraft-pg`. The schema: `PCBCRAFT_DB_SCHEMA`, else `schema` in the settings, else
//! `pcbcraft`. The machine: `PCBCRAFT_HOST` (the daemon passes the name it is known by).

use postgres::{Client, Config, NoTls};
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The version of the tables this program makes; `init` brings older ones up to it.
const SCHEMA_VERSION: i64 = 2;

type Res<T> = Result<T, String>;

// -------------------------------------------------------------------------------------------
// Where the database is
// -------------------------------------------------------------------------------------------

fn service_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("PCBCRAFT_SERVICE").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let home: PathBuf = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into()).into();
    if cfg!(target_os = "macos") {
        return home.join("Library/Application Support/pcbcraft/service");
    }
    if cfg!(windows) {
        if let Ok(d) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(d).join("pcbcraft").join("service");
        }
    }
    match std::env::var("XDG_DATA_HOME") {
        Ok(d) if !d.is_empty() => PathBuf::from(d).join("pcbcraft/service"),
        _ => home.join(".local/share/pcbcraft/service"),
    }
}

fn settings() -> Value {
    std::fs::read_to_string(service_dir().join("settings.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// The address of the database, when one is set.
fn address() -> Option<String> {
    match std::env::var("PCBCRAFT_DB") {
        Ok(a) if a == "files" => None,
        Ok(a) if !a.is_empty() => Some(a),
        _ => settings().get("db").and_then(|v| v.as_str()).filter(|a| !a.is_empty()).map(str::to_string),
    }
}

fn schema() -> Res<String> {
    let s = std::env::var("PCBCRAFT_DB_SCHEMA").ok().filter(|s| !s.is_empty()).or_else(|| settings().get("schema").and_then(|v| v.as_str()).map(str::to_string)).unwrap_or_else(|| "pcbcraft".into());
    // It goes into the statements as a name: letters, digits and _ only.
    if s.is_empty() || s.len() > 60 || !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || s.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(format!("the schema '{s}' is not a plain name (letters, digits, _)"));
    }
    Ok(s)
}

fn host() -> String {
    std::env::var("PCBCRAFT_HOST").ok().filter(|h| !h.is_empty()).unwrap_or_else(|| {
        std::process::Command::new("hostname").arg("-s").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|h| !h.is_empty()).unwrap_or_else(|| "localhost".into())
    })
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The parts of an address as libpq reads them.
#[derive(Debug, Default, Clone)]
struct Addr {
    user: String,
    password: Option<String>,
    host: String,
    port: u16,
    dbname: String,
    hostaddr: Option<String>,
    sslmode: String,
    sslrootcert: Option<String>,
    connect_timeout: Option<u64>,
}

fn parse_addr(a: &str) -> Res<Addr> {
    let rest = a.strip_prefix("postgresql://").or_else(|| a.strip_prefix("postgres://")).ok_or("the database address begins with postgresql://")?;
    let (main, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (auth, hostpart) = match main.rsplit_once('@') {
        Some((a, h)) => (a, h),
        None => ("", main),
    };
    let (hostport, db) = hostpart.split_once('/').unwrap_or((hostpart, ""));
    let mut addr = Addr { port: 5432, sslmode: "prefer".into(), ..Addr::default() };
    if !auth.is_empty() {
        let (u, p) = auth.split_once(':').map(|(u, p)| (u, Some(p))).unwrap_or((auth, None));
        addr.user = unescape(u);
        addr.password = p.map(unescape);
    }
    // [v6]:port or name:port.
    let (h, p) = match hostport.strip_prefix('[').and_then(|r| r.split_once(']')) {
        Some((h, rest)) => (h, rest.strip_prefix(':')),
        None => match hostport.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        },
    };
    addr.host = unescape(h);
    if let Some(p) = p {
        addr.port = p.parse().map_err(|_| format!("the port '{p}' is not a number"))?;
    }
    addr.dbname = unescape(db);
    for kv in query.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        let v = unescape(v);
        match k {
            "hostaddr" => addr.hostaddr = Some(v),
            "sslmode" => addr.sslmode = v,
            "sslrootcert" => addr.sslrootcert = Some(v),
            "user" => addr.user = v,
            "password" => addr.password = Some(v),
            "port" => addr.port = v.parse().map_err(|_| format!("the port '{v}' is not a number"))?,
            "dbname" => addr.dbname = v,
            "host" => addr.host = v,
            "connect_timeout" => addr.connect_timeout = v.parse().ok(),
            "application_name" => {}
            _ => return Err(format!("the database address says {k}=…, which pcbcraft-store does not know")),
        }
    }
    if addr.host.is_empty() {
        addr.host = "localhost".into();
    }
    if addr.user.is_empty() {
        addr.user = std::env::var("PGUSER").or_else(|_| std::env::var("USER")).unwrap_or_default();
    }
    if addr.dbname.is_empty() {
        addr.dbname = addr.user.clone();
    }
    if !matches!(addr.sslmode.as_str(), "disable" | "prefer" | "require" | "verify-ca" | "verify-full") {
        return Err(format!("sslmode={} is not one of disable, require, verify-ca, verify-full", addr.sslmode));
    }
    Ok(addr)
}

/// The address with the password left out, to be shown.
fn shown(a: &Addr) -> String {
    format!("postgresql://{}@{}:{}/{}", a.user, a.host, a.port, a.dbname)
}

/// The password from ~/.pgpass (or PGPASSFILE): host:port:database:user:password, * for any.
fn pgpass(a: &Addr) -> Option<String> {
    let file = std::env::var_os("PGPASSFILE").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".pgpass")))?;
    let text = std::fs::read_to_string(file).ok()?;
    let fields = |line: &str| -> Vec<String> {
        let mut out = vec![String::new()];
        let mut esc = false;
        for c in line.chars() {
            match (esc, c) {
                (true, c) => {
                    out.last_mut().unwrap().push(c);
                    esc = false;
                }
                (false, '\\') => esc = true,
                (false, ':') => out.push(String::new()),
                (false, c) => out.last_mut().unwrap().push(c),
            }
        }
        out
    };
    let port = a.port.to_string();
    text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).map(fields).filter(|f| f.len() == 5).find(|f| {
        let m = |x: &str, want: &str| x == "*" || x == want;
        (m(&f[0], &a.host) || a.hostaddr.as_deref().is_some_and(|h| m(&f[0], h))) && m(&f[1], &port) && m(&f[2], &a.dbname) && m(&f[3], &a.user)
    }).map(|f| f[4].clone())
}

fn keychain() -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let o = std::process::Command::new("security").args(["find-generic-password", "-s", "pcbcraft-pg", "-w"]).stderr(std::process::Stdio::null()).output().ok()?;
    let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (o.status.success() && !p.is_empty()).then_some(p)
}

fn tls(a: &Addr) -> Res<tokio_postgres_rustls::MakeRustlsConnect> {
    use rustls_pki_types::pem::PemObject;
    use rustls_pki_types::CertificateDer;
    let file = a.sslrootcert.clone().map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".postgresql/root.crt")).filter(|p| p.is_file()));
    let Some(file) = file else {
        return Err(format!(
            "sslmode={} wants the certificate of the authority that signed the server's: name it with sslrootcert=FILE in the address (or put it in ~/.postgresql/root.crt), or say sslmode=disable for a server on this machine",
            a.sslmode
        ));
    };
    let mut roots = rustls::RootCertStore::empty();
    for c in CertificateDer::pem_file_iter(&file).map_err(|e| format!("{}: {e}", file.display()))? {
        let c = c.map_err(|e| format!("{}: {e}", file.display()))?;
        roots.add(c).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    if roots.is_empty() {
        return Err(format!("{}: no certificate in it", file.display()));
    }
    // ring: no C toolchain needed to build. Its lack of post-quantum key exchange is no matter
    // between a machine and its own database server.
    #[allow(deprecated)]
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().map_err(|e| e.to_string())?.with_root_certificates(roots).with_no_client_auth();
    Ok(tokio_postgres_rustls::MakeRustlsConnect::new(cfg))
}

fn connect() -> Res<(Client, Addr)> {
    let text = address().ok_or("no database is set: PCBCRAFT_DB, or db in the service's settings.json (pcbcraft db tells where that file is)")?;
    let a = parse_addr(&text)?;
    let mut c = Config::new();
    c.host(&a.host).port(a.port).user(&a.user).dbname(&a.dbname).application_name("pcbcraft-store");
    c.connect_timeout(Duration::from_secs(a.connect_timeout.unwrap_or(10)));
    if let Some(h) = &a.hostaddr {
        c.hostaddr(h.parse().map_err(|_| format!("hostaddr={h} is not an IP address"))?);
    }
    let pw = a.password.clone().or_else(|| std::env::var("PGPASSWORD").ok().filter(|p| !p.is_empty())).or_else(|| pgpass(&a)).or_else(keychain);
    if let Some(p) = &pw {
        c.password(p);
    }
    let why = |e: postgres::Error| {
        let mut s = format!("{}: {e}", shown(&a));
        if let Some(d) = e.as_db_error() {
            s = format!("{}: {} ({})", shown(&a), d.message(), d.code().code());
            if d.code().code() == "28P01" && pw.is_none() {
                s.push_str(": no password was found (PGPASSWORD, ~/.pgpass or the Keychain entry pcbcraft-pg)");
            }
        } else if let Some(src) = std::error::Error::source(&e) {
            s = format!("{}: {e}: {src}", shown(&a));
        }
        s
    };
    if a.sslmode == "disable" {
        c.ssl_mode(postgres::config::SslMode::Disable);
    } else {
        c.ssl_mode(postgres::config::SslMode::Require);
    }
    let tls = if a.sslmode == "disable" { None } else { Some(tls(&a)?) };
    // macOS asks whether the program that started this one may reach the local network: a daemon
    // on a removable volume is a file the asking service may not open, and the first connections
    // are then refused with "No route to host" (EHOSTUNREACH) though the server is there (PCB-378).
    // Such a refusal, and only it, is tried again a few times before it is given up.
    let mut wait = Duration::from_millis(250);
    for left in (0..6).rev() {
        let r = match &tls {
            None => c.connect(NoTls),
            Some(t) => c.connect(t.clone()),
        };
        match r {
            Ok(client) => return Ok((client, a)),
            Err(e) if left > 0 && unreachable(&e) => {
                std::thread::sleep(wait);
                wait = (wait * 2).min(Duration::from_secs(4));
            }
            Err(e) => return Err(why(e)),
        }
    }
    unreachable!()
}

/// Whether a failed connection was refused for want of a route (EHOSTUNREACH, ENETUNREACH).
fn unreachable(e: &postgres::Error) -> bool {
    let mut src: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(e);
    while let Some(x) = src {
        if let Some(io) = x.downcast_ref::<std::io::Error>() {
            return matches!(io.raw_os_error(), Some(65) | Some(51)) || matches!(io.kind(), std::io::ErrorKind::HostUnreachable | std::io::ErrorKind::NetworkUnreachable);
        }
        src = x.source();
    }
    false
}

fn pg(e: postgres::Error) -> String {
    match e.as_db_error() {
        Some(d) => format!("{} ({}){}", d.message(), d.code().code(), d.detail().map(|x| format!(": {x}")).unwrap_or_default()),
        None => e.to_string(),
    }
}

// -------------------------------------------------------------------------------------------
// The tables
// -------------------------------------------------------------------------------------------

/// What each version adds, in order; `{s}` is the schema.
const STEPS: &[&str] = &[
    // 1: the service's runs.
    r#"
    create table {s}.jobs (
        host text not null,
        id bigint not null,
        state text not null,
        command text,
        board text,
        argv text[] not null default '{}',
        cwd text,
        who text,
        note text,
        version text,
        batch bigint,
        parent bigint,
        idle boolean not null default false,
        by_host text,
        queued timestamptz,
        started timestamptz,
        ended timestamptz,
        seconds double precision,
        exit integer,
        job jsonb not null,
        record jsonb,
        changed timestamptz not null default now(),
        primary key (host, id)
    );
    create index jobs_board on {s}.jobs (board, id desc);
    create index jobs_queued on {s}.jobs (queued desc);
    create index jobs_batch on {s}.jobs (host, batch);
    create index jobs_parent on {s}.jobs (host, parent);
    create table {s}.job_files (
        host text not null,
        id bigint not null,
        side text not null check (side in ('in', 'out')),
        role text not null,
        path text not null,
        sha256 text not null,
        bytes bigint,
        primary key (host, id, side, role, path),
        foreign key (host, id) references {s}.jobs on delete cascade
    );
    create index job_files_sha on {s}.job_files (sha256);
    create view {s}.results as
        select j.host, j.id, r.n as step, r.v->>'stage' as stage, r.v->'params' as params, r.v->'metrics' as metrics
        from {s}.jobs j, jsonb_array_elements(coalesce(j.record->'results', '[]'::jsonb)) with ordinality r(v, n);
    create view {s}.runs as
        select j.host, j.id, j.state, j.command, j.board, j.queued, j.seconds, j.version, j.note, j.batch,
               m.stage,
               (m.metrics->>'unconnected_links')::numeric as open_links,
               (m.metrics->>'clearance')::numeric as clearance,
               (m.metrics->>'track_mm')::numeric as track_mm,
               (m.metrics->>'vias')::numeric as vias,
               (m.metrics->>'acute_corners')::numeric as acute_corners,
               (m.metrics->>'right_corners')::numeric as right_corners,
               (m.metrics->>'style')::numeric as style,
               m.metrics
        from {s}.jobs j
        left join lateral (select r.stage, r.metrics from {s}.results r where r.host = j.host and r.id = j.id order by r.step desc limit 1) m on true;
    "#,
    // 2: releases and what was on each, part by part.
    r#"
    create table {s}.releases (
        project text not null,
        board text not null,
        rev text not null,
        org text not null default '',
        name text,
        note text,
        tag text,
        commit text,
        released timestamptz,
        who text,
        host text,
        path text,
        dir text,
        files text[] not null default '{}',
        parts integer,
        fitted integer,
        lines integer,
        metrics jsonb,
        body jsonb not null,
        changed timestamptz not null default now(),
        primary key (project, board, rev)
    );
    create index releases_released on {s}.releases (released desc);
    create table {s}.bom (
        project text not null,
        board text not null,
        rev text not null,
        variant text not null default '',
        ref text not null,
        value text,
        footprint text,
        supplier text,
        number text,
        mpn text,
        fitted boolean not null,
        why text,
        side text,
        primary key (project, board, rev, variant, ref),
        foreign key (project, board, rev) references {s}.releases on delete cascade
    );
    create index bom_mpn on {s}.bom (lower(mpn)) where mpn <> '';
    create index bom_number on {s}.bom (lower(number)) where number <> '';
    create view {s}.bom_lines as
        select project, board, rev, variant, value, footprint, supplier, number, mpn, count(*) as qty,
               array_agg(ref order by regexp_replace(ref, '[0-9]+$', ''), coalesce(substring(ref from '[0-9]+$'), '0')::bigint) as refs
        from {s}.bom where fitted
        group by project, board, rev, variant, value, footprint, supplier, number, mpn;
    "#,
];

fn init(c: &mut Client, s: &str) -> Res<(i64, i64)> {
    // A schema made for this user by the server's keeper needs no right to make schemas: it is
    // made here only when it is not there (create schema if not exists asks for the right anyway).
    let there: bool = c.query_one("select exists (select from pg_namespace where nspname = $1)", &[&s]).map_err(pg)?.get(0);
    if !there {
        c.batch_execute(&format!("create schema {s}")).map_err(|e| format!("{}: the user may not make a schema in this database; the server's keeper makes it (create schema {s} authorization USER)", pg(e)))?;
    }
    c.batch_execute(&format!("create table if not exists {s}.meta (key text primary key, value text not null);")).map_err(pg)?;
    let mut t = c.transaction().map_err(pg)?;
    // One init at a time: two machines upgrading at once wait for each other.
    t.execute("select pg_advisory_xact_lock(hashtext($1))", &[&format!("pcbcraft-store {s}")]).map_err(pg)?;
    let was: i64 = t.query_opt(&format!("select value from {s}.meta where key = 'version'"), &[]).map_err(pg)?.and_then(|r| r.get::<_, String>(0).parse().ok()).unwrap_or(0);
    if was > SCHEMA_VERSION {
        return Err(format!("the tables are of version {was}, newer than this pcbcraft-store knows ({SCHEMA_VERSION}): update pcbcraft"));
    }
    for (i, step) in STEPS.iter().enumerate().skip(was as usize) {
        t.batch_execute(&step.replace("{s}", s)).map_err(|e| format!("step {}: {}", i + 1, pg(e)))?;
    }
    t.execute(&format!("insert into {s}.meta (key, value) values ('version', $1) on conflict (key) do update set value = excluded.value"), &[&SCHEMA_VERSION.to_string()]).map_err(pg)?;
    t.commit().map_err(pg)?;
    Ok((was, SCHEMA_VERSION))
}

fn version(c: &mut Client, s: &str) -> Res<i64> {
    let have: bool = c.query_one("select to_regclass($1) is not null", &[&format!("{s}.meta")]).map_err(pg)?.get(0);
    if !have {
        return Ok(0);
    }
    Ok(c.query_opt(&format!("select value from {s}.meta where key = 'version'"), &[]).map_err(pg)?.and_then(|r| r.get::<_, String>(0).parse().ok()).unwrap_or(0))
}

fn ready(c: &mut Client, s: &str) -> Res<()> {
    match version(c, s)? {
        0 => Err("the database has no tables of pcbcraft yet: pcbcraft db init".into()),
        v if v < SCHEMA_VERSION => Err(format!("the tables are of version {v} and this pcbcraft wants {SCHEMA_VERSION}: pcbcraft db init brings them up")),
        v if v > SCHEMA_VERSION => Err(format!("the tables are of version {v}, newer than this pcbcraft knows ({SCHEMA_VERSION}): update pcbcraft")),
        _ => Ok(()),
    }
}

// -------------------------------------------------------------------------------------------
// Runs
// -------------------------------------------------------------------------------------------

/// The name of the board file a run read: from its record, else the first word after the
/// command that is not an option (the daemon's `board_of`).
fn board_of(job: &Value, record: Option<&Value>) -> String {
    let from_record = record.and_then(|r| r.get("inputs")).and_then(|i| i.as_array()).and_then(|a| a.iter().find(|x| x.get("role").and_then(|r| r.as_str()) == Some("board"))).and_then(|b| b.get("path")).and_then(|p| p.as_str());
    let argv: Vec<&str> = job.get("argv").and_then(|a| a.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
    from_record
        .or_else(|| argv.iter().skip(1).find(|w| !w.starts_with('-')).copied())
        .map(|p| Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string()))
        .unwrap_or_default()
}

/// A trial of the work on a flagged board: many, looked at once and thrown away. The daemon's own
/// test (`job.idle && job.light && !job.background`): the runs of `queue add --idle` are idle and
/// light too, but background, and kept like any other run.
fn trial(job: &Value) -> bool {
    let is = |k: &str| job.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    is("idle") && is("light") && !is("background")
}

/// Keep a run as the daemon has it: the row is written only when something in it changed.
/// Returns whether it was.
fn put(c: &mut Client, s: &str, host: &str, job: &Value, record: Option<&Value>) -> Res<bool> {
    if job.get("id").and_then(|v| v.as_u64()).is_none() || job.get("state").and_then(|v| v.as_str()).is_none() {
        return Err("a run has an id and a state".into());
    }
    let board = board_of(job, record);
    let mut t = c.transaction().map_err(pg)?;
    let sql = format!(
        r#"insert into {s}.jobs as o (host, id, state, command, board, argv, cwd, who, note, version, batch, parent, idle, by_host,
                                 queued, started, ended, seconds, exit, job, record, changed)
           select $1, (j->>'id')::bigint, j->>'state', j->'argv'->>0, $3,
                  coalesce(array(select jsonb_array_elements_text(j->'argv')), '{{}}'),
                  j->>'cwd', j->>'who', nullif(j->>'note', ''), j->>'version',
                  (j->>'batch')::numeric::bigint, (j->>'parent')::numeric::bigint, coalesce((j->>'idle')::boolean, false), j->>'by',
                  nullif(j->>'queued', '')::timestamptz, nullif(j->>'started', '')::timestamptz, nullif(j->>'ended', '')::timestamptz,
                  (j->>'seconds')::double precision, (j->>'exit')::numeric::integer, j, $4, now()
           from (select $2::jsonb as j) x
           on conflict (host, id) do update set
                  state = excluded.state, command = excluded.command, board = excluded.board, argv = excluded.argv, cwd = excluded.cwd,
                  who = excluded.who, note = excluded.note, version = excluded.version, batch = excluded.batch, parent = excluded.parent,
                  idle = excluded.idle, by_host = excluded.by_host, queued = excluded.queued, started = excluded.started,
                  ended = excluded.ended, seconds = excluded.seconds, exit = excluded.exit, job = excluded.job,
                  record = coalesce(excluded.record, o.record), changed = now()
           where o.job is distinct from excluded.job or (excluded.record is not null and o.record is distinct from excluded.record)
           returning (xmax = 0) as fresh"#
    );
    let rec: Option<Value> = record.cloned();
    let row = t.query_opt(&sql, &[&host, job, &board, &rec]).map_err(pg)?;
    if row.is_none() {
        return Ok(false);
    }
    if let Some(r) = record {
        let id = job["id"].as_u64().unwrap() as i64;
        t.execute(&format!("delete from {s}.job_files where host = $1 and id = $2"), &[&host, &id]).map_err(pg)?;
        let ins = format!("insert into {s}.job_files (host, id, side, role, path, sha256, bytes) values ($1, $2, $3, $4, $5, $6, $7) on conflict do nothing");
        for (side, list) in [("in", "inputs"), ("out", "outputs")] {
            for f in r.get(list).and_then(|v| v.as_array()).into_iter().flatten() {
                let (Some(role), Some(path), Some(sha)) = (f.get("role").and_then(|v| v.as_str()), f.get("path").and_then(|v| v.as_str()), f.get("sha256").and_then(|v| v.as_str())) else { continue };
                let bytes = f.get("bytes").and_then(|v| v.as_i64());
                t.execute(&ins, &[&host, &id, &side, &role, &path, &sha, &bytes]).map_err(pg)?;
            }
        }
    }
    t.commit().map_err(pg)?;
    Ok(true)
}

/// The runs of one machine, the newest first, as the daemon's page asks for them.
fn jobs(c: &mut Client, s: &str, host: &str, q: &Value) -> Res<Vec<Value>> {
    let limit = q.get("limit").and_then(|v| v.as_i64()).unwrap_or(50).clamp(1, 1000);
    let batch = q.get("batch").and_then(|v| v.as_f64()).map(|b| b as i64);
    let parent = q.get("parent").and_then(|v| v.as_f64()).map(|b| b as i64);
    let trials = q.get("trials").and_then(|v| v.as_bool()).unwrap_or(true);
    let board = q.get("board").and_then(|v| v.as_str()).filter(|b| !b.is_empty()).map(|b| b.strip_suffix(".kicad_pcb").unwrap_or(b).to_string());
    let below = q.get("below").and_then(|v| v.as_f64()).map(|b| b as i64);
    let sql = format!(
        r#"select job, record from {s}.jobs
           where host = $1
             and ($2::bigint is null or batch = $2)
             and ($3::bigint is null or parent = $3)
             and ($4 or not (idle and parent is not null))
             and ($5::text is null or board = $5 or board = $5 || '.kicad_pcb')
             and ($6::bigint is null or id < $6)
           order by id desc limit $7"#
    );
    let rows = c.query(&sql, &[&host, &batch, &parent, &trials, &board, &below, &limit]).map_err(pg)?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let mut j: Value = r.get(0);
            let rec: Option<Value> = r.get(1);
            if let (Value::Object(m), Some(rec)) = (&mut j, rec) {
                m.insert("record".into(), rec);
            }
            j
        })
        .collect())
}

/// The organisation the releases are kept under: SourceCraft's (`SOURCECRAFT_ORG`, else `org` in
/// ~/SourceCraft/settings.json), so that where-used joins the same catalogue.
fn org() -> String {
    if let Some(o) = std::env::var("SOURCECRAFT_ORG").ok().filter(|o| !o.is_empty()) {
        return o;
    }
    let home = std::env::var_os("SOURCECRAFT_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("SourceCraft")));
    home.and_then(|h| read_json(&h.join("settings.json"))).and_then(|v| v.get("org").and_then(|o| o.as_str()).map(str::to_string)).unwrap_or_default()
}

/// Keep a release and its parts. One the database has already stays as it is unless `replace`:
/// a release does not change, and a second look at its tag finds the same. Returns whether it
/// was written.
fn put_release(c: &mut Client, s: &str, host: &str, r: &Value, replace: bool) -> Res<bool> {
    let text = |k: &str| r.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let (project, board, rev) = (text("project"), text("board"), text("rev"));
    if project.is_empty() || board.is_empty() || rev.is_empty() {
        return Err("a release names its project, board and revision".into());
    }
    let parts: Vec<&Value> = r.get("parts").and_then(|v| v.as_array()).map(|a| a.iter().collect()).unwrap_or_default();
    let mut t = c.transaction().map_err(pg)?;
    let there: bool = t.query_one(&format!("select exists (select from {s}.releases where project = $1 and board = $2 and rev = $3)"), &[&project, &board, &rev]).map_err(pg)?.get(0);
    if there && !replace {
        return Ok(false);
    }
    t.execute(&format!("delete from {s}.releases where project = $1 and board = $2 and rev = $3"), &[&project, &board, &rev]).map_err(pg)?;
    let files: Vec<String> = r.get("files").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let fitted = parts.iter().filter(|p| p.get("fitted").and_then(|v| v.as_bool()).unwrap_or(false)).count() as i32;
    let lines = r.get("lines").and_then(|v| v.as_i64()).map(|n| n as i32);
    let metrics = r.get("metrics").cloned().filter(|m| !m.is_null());
    let who = r.get("who").and_then(|v| v.as_str()).map(str::to_string);
    let org = r.get("org").and_then(|v| v.as_str()).map(str::to_string).unwrap_or_else(org);
    let released = r.get("released").and_then(|v| v.as_str()).filter(|d| !d.is_empty()).map(str::to_string);
    t.execute(
        &format!(
            "insert into {s}.releases (project, board, rev, org, name, note, tag, commit, released, who, host, path, dir, files, parts, fitted, lines, metrics, body)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9::text::timestamptz, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19)"
        ),
        &[&project, &board, &rev, &org, &text("name"), &text("note"), &text("tag"), &text("commit"), &released, &who, &host, &text("path"), &text("dir"), &files, &(parts.len() as i32), &fitted, &lines, &metrics, r],
    )
    .map_err(pg)?;
    let ins = format!(
        "insert into {s}.bom (project, board, rev, variant, ref, value, footprint, supplier, number, mpn, fitted, why, side)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) on conflict do nothing"
    );
    let variant = text("variant");
    for p in parts {
        let f = |k: &str| p.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let why = p.get("why").and_then(|v| v.as_str()).filter(|w| !w.is_empty()).map(str::to_string);
        let fit = p.get("fitted").and_then(|v| v.as_bool()).unwrap_or(false);
        t.execute(&ins, &[&project, &board, &rev, &variant, &f("ref"), &f("value"), &f("footprint"), &f("supplier"), &f("number"), &f("mpn"), &fit, &why, &f("side")]).map_err(pg)?;
    }
    t.commit().map_err(pg)?;
    Ok(true)
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// The runs a store of files keeps: what the database does not have, or has otherwise.
fn import(c: &mut Client, s: &str, host: &str, dir: &Path, say: &mut dyn FnMut(&str)) -> Res<Value> {
    let jobs_dir = dir.join("jobs");
    let mut ids: Vec<u64> = std::fs::read_dir(&jobs_dir).map_err(|e| format!("{}: {e}", jobs_dir.display()))?.filter_map(|e| e.ok()).filter_map(|e| e.file_name().to_string_lossy().parse().ok()).collect();
    ids.sort_unstable();
    // What the database has of this machine, to skip what is the same without asking row by row.
    let have: std::collections::HashMap<i64, (Value, Option<Value>)> = c
        .query(&format!("select id, job, record from {s}.jobs where host = $1"), &[&host])
        .map_err(pg)?
        .into_iter()
        .map(|r| (r.get::<_, i64>(0), (r.get::<_, Value>(1), r.get::<_, Option<Value>>(2))))
        .collect();
    let (mut read, mut written, mut same, mut skipped, mut broken) = (0usize, 0usize, 0usize, 0usize, 0usize);
    for (n, id) in ids.iter().enumerate() {
        let d = jobs_dir.join(format!("{id:06}"));
        let Some(job) = read_json(&d.join("job.json")) else {
            broken += 1;
            continue;
        };
        read += 1;
        if trial(&job) {
            skipped += 1;
            continue;
        }
        let record = read_json(&d.join("record.json"));
        if have.get(&(*id as i64)).is_some_and(|(j, r)| *j == job && (record.is_none() || r.as_ref() == record.as_ref())) {
            same += 1;
            continue;
        }
        if put(c, s, host, &job, record.as_ref())? {
            written += 1;
        } else {
            same += 1;
        }
        if (n + 1) % 500 == 0 {
            say(&format!("{} of {} runs read", n + 1, ids.len()));
        }
    }
    Ok(json!({"host": host, "from": dir.to_string_lossy(), "runs": read, "written": written, "same": same, "trials_left_out": skipped, "unreadable": broken}))
}

fn status(s: &str) -> Value {
    let dir = service_dir();
    let mut out = Map::new();
    out.insert("settings".into(), dir.join("settings.json").to_string_lossy().into());
    out.insert("schema".into(), s.into());
    out.insert("host".into(), host().into());
    let Some(text) = address() else {
        out.insert("store".into(), "files".into());
        out.insert("ok".into(), true.into());
        out.insert("next".into(), "the runs are kept in files; to keep them in PostgreSQL set db in the settings (see the database-setup part of the skill), then pcbcraft db init and pcbcraft db import".into());
        return Value::Object(out);
    };
    out.insert("store".into(), "database".into());
    match parse_addr(&text) {
        Ok(a) => out.insert("db".into(), shown(&a).into()),
        Err(e) => {
            out.insert("ok".into(), false.into());
            out.insert("error".into(), e.into());
            return Value::Object(out);
        }
    };
    let t0 = std::time::Instant::now();
    let (mut c, _) = match connect() {
        Ok(x) => x,
        Err(e) => {
            out.insert("ok".into(), false.into());
            out.insert("error".into(), e.into());
            return Value::Object(out);
        }
    };
    out.insert("connect_ms".into(), (t0.elapsed().as_millis() as u64).into());
    let q = |c: &mut Client, sql: &str| c.query_one(sql, &[]).map_err(pg);
    if let Ok(r) = q(&mut c, "select current_setting('server_version'), current_user, pg_database_size(current_database())") {
        out.insert("server".into(), r.get::<_, String>(0).into());
        out.insert("user".into(), r.get::<_, String>(1).into());
        out.insert("database_bytes".into(), r.get::<_, i64>(2).into());
    }
    let v = version(&mut c, s).unwrap_or(0);
    out.insert("tables".into(), v.into());
    out.insert("tables_wanted".into(), SCHEMA_VERSION.into());
    if v == 0 {
        out.insert("ok".into(), false.into());
        out.insert("error".into(), "no tables yet".into());
        out.insert("next".into(), "pcbcraft db init, then pcbcraft db import".into());
        return Value::Object(out);
    }
    if let Ok(rows) = c.query(&format!("select host, count(*), max(id), max(queued)::text from {s}.jobs group by host order by host"), &[]) {
        let hosts: Vec<Value> = rows.into_iter().map(|r| json!({"host": r.get::<_, String>(0), "runs": r.get::<_, i64>(1), "last_id": r.get::<_, Option<i64>>(2), "last_queued": r.get::<_, Option<String>>(3)})).collect();
        out.insert("machines".into(), Value::Array(hosts));
    }
    if v >= 2 {
        if let Ok(r) = q(&mut c, &format!("select count(*), count(distinct (project, board)), max(released)::text, (select count(*) from {s}.bom) from {s}.releases")) {
            out.insert("releases".into(), json!({"releases": r.get::<_, i64>(0), "boards": r.get::<_, i64>(1), "last": r.get::<_, Option<String>>(2), "bom_rows": r.get::<_, i64>(3)}));
        }
    }
    if let Ok(r) = q(&mut c, &format!("select pg_total_relation_size('{s}.jobs') + pg_total_relation_size('{s}.job_files')")) {
        out.insert("tables_bytes".into(), r.get::<_, i64>(0).into());
    }
    // Whether the sourcecraft schema is there to be read, for where-used.
    if let Ok(r) = q(&mut c, "select to_regclass('sourcecraft.part') is not null and has_table_privilege('sourcecraft.part', 'select')") {
        out.insert("sourcecraft".into(), r.get::<_, bool>(0).into());
    }
    out.insert("ok".into(), (v == SCHEMA_VERSION).into());
    if v < SCHEMA_VERSION {
        out.insert("next".into(), "pcbcraft db init brings the tables up".into());
    }
    out.insert("backup".into(), "not known to pcbcraft: the database's own (pg_dump, restic) is the server's keeper's".into());
    Value::Object(out)
}

fn export(c: &mut Client, s: &str, to: &Path, host: Option<&str>) -> Res<Value> {
    let rows = c.query(&format!("select host, id, job, record from {s}.jobs where $1::text is null or host = $1 order by host, id"), &[&host]).map_err(pg)?;
    let mut n = 0;
    for r in rows {
        let (h, id): (String, i64) = (r.get(0), r.get(1));
        let d = if host.is_some() { to.join("jobs").join(format!("{id:06}")) } else { to.join(&h).join("jobs").join(format!("{id:06}")) };
        std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        let job: Value = r.get(2);
        std::fs::write(d.join("job.json"), serde_json::to_string_pretty(&job).unwrap()).map_err(|e| format!("{}: {e}", d.display()))?;
        if let Some(rec) = r.get::<_, Option<Value>>(3) {
            std::fs::write(d.join("record.json"), serde_json::to_string_pretty(&rec).unwrap()).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        n += 1;
    }
    Ok(json!({"to": to.to_string_lossy(), "runs": n, "note": "the boards and logs stay in the blobs of each machine's store; the runs name them by SHA-256"}))
}

// -------------------------------------------------------------------------------------------
// serve: the daemon's pipe
// -------------------------------------------------------------------------------------------

struct Conn {
    c: Option<Client>,
    s: String,
    host: String,
}

impl Conn {
    fn client(&mut self) -> Res<&mut Client> {
        if self.c.as_mut().is_some_and(|c| c.is_closed()) {
            self.c = None;
        }
        if self.c.is_none() {
            let (mut c, _) = connect()?;
            ready(&mut c, &self.s)?;
            self.c = Some(c);
        }
        Ok(self.c.as_mut().unwrap())
    }

    fn answer(&mut self, req: &Value) -> Res<Value> {
        let op = req.get("op").and_then(|v| v.as_str()).unwrap_or("");
        let (s, host) = (self.s.clone(), req.get("host").and_then(|v| v.as_str()).map(str::to_string).unwrap_or_else(|| self.host.clone()));
        match op {
            "ping" => Ok(json!({"ok": true})),
            "put" => {
                let job = req.get("job").ok_or("put wants a job")?;
                if trial(job) {
                    return Ok(json!({"ok": true, "written": false}));
                }
                let w = put(self.client()?, &s, &host, job, req.get("record").filter(|r| !r.is_null()))?;
                Ok(json!({"ok": true, "written": w}))
            }
            "jobs" => Ok(json!({"ok": true, "jobs": jobs(self.client()?, &s, &host, req)?})),
            "release" => {
                let r = req.get("release").ok_or("release wants a release")?;
                let replace = req.get("replace").and_then(|v| v.as_bool()).unwrap_or(false);
                let w = put_release(self.client()?, &s, &host, r, replace)?;
                Ok(json!({"ok": true, "written": w}))
            }
            "import" => {
                let dir = req.get("from").and_then(|v| v.as_str()).map(PathBuf::from).unwrap_or_else(service_dir);
                let mut r = import(self.client()?, &s, &host, &dir, &mut |_| {})?;
                r["ok"] = true.into();
                Ok(r)
            }
            _ => Err(format!("no such op: '{op}'")),
        }
    }
}

fn serve() -> Res<()> {
    let s = schema()?;
    let mut conn = Conn { c: None, s, host: host() };
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let ans = match serde_json::from_str::<Value>(&line) {
            Ok(req) => {
                let mut a = conn.answer(&req);
                // A connection that broke under the request is made anew once.
                if a.is_err() && conn.c.as_mut().is_some_and(|c| c.is_closed()) {
                    conn.c = None;
                    a = conn.answer(&req);
                }
                a.unwrap_or_else(|e| json!({"ok": false, "error": e}))
            }
            Err(e) => json!({"ok": false, "error": format!("not JSON: {e}")}),
        };
        if writeln!(out, "{ans}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
    Ok(())
}

// -------------------------------------------------------------------------------------------
// The command
// -------------------------------------------------------------------------------------------

const HELP: &str = "pcbcraft db: the service's runs in a PostgreSQL database

  pcbcraft db                          where the store is and what it holds, as JSON
  pcbcraft db init                     the tables; safe to run again, also after an upgrade
  pcbcraft db import [--runs | --releases] [--replace]
                                       the runs kept in files and the releases of the workspace's
                                       projects (their tags) go in; only what is not there yet,
                                       --replace writes the releases again
  pcbcraft db import --from DIR        the runs of another store of files
  pcbcraft db export DIR [--host H | --all]
                                       the runs as files again (this machine's by default)
  pcbcraft db log [N] [--json]         the last N runs (20) of every machine
  pcbcraft db releases [N] [--json]    the last N releases (20) with their parts, every project

The database is named by PCBCRAFT_DB or by db in the service's settings.json:
  postgresql://USER@HOST/DB?sslmode=verify-full&sslrootcert=CA.pem
The password comes from PGPASSWORD, ~/.pgpass or the Keychain entry pcbcraft-pg.
PCBCRAFT_DB=files makes one command use the files all the same.
";

fn print(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap());
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |n: &str| args.iter().any(|a| a == n);
    let opt = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned();
    let words: Vec<&String> = {
        let mut w = Vec::new();
        let mut skip = false;
        for a in args.iter().skip(1) {
            if skip {
                skip = false;
                continue;
            }
            if matches!(a.as_str(), "--from" | "--host") {
                skip = true;
                continue;
            }
            if !a.starts_with('-') {
                w.push(a);
            }
        }
        w
    };
    let run = || -> Res<()> {
        match args.first().map(String::as_str) {
            Some("serve") => serve(),
            None | Some("status") => {
                let v = status(&schema()?);
                print(&v);
                if v.get("ok") == Some(&Value::Bool(false)) {
                    std::process::exit(1);
                }
                Ok(())
            }
            Some("init") => {
                let s = schema()?;
                let (mut c, a) = connect()?;
                let (was, now) = init(&mut c, &s)?;
                let what = if was == now { "already up to date".to_string() } else if was == 0 { "made".to_string() } else { format!("brought up from version {was}") };
                println!("{}: the tables of {s} {what} (version {now})", shown(&a));
                Ok(())
            }
            Some("import") => {
                let s = schema()?;
                let (mut c, _) = connect()?;
                ready(&mut c, &s)?;
                let dir = opt("--from").map(PathBuf::from).unwrap_or_else(service_dir);
                let r = import(&mut c, &s, &host(), &dir, &mut |m| eprintln!("{m}"))?;
                print(&r);
                Ok(())
            }
            Some("export") => {
                let to = words.first().ok_or("pcbcraft db export DIR")?;
                let s = schema()?;
                let (mut c, _) = connect()?;
                ready(&mut c, &s)?;
                let h = if flag("--all") { None } else { Some(opt("--host").unwrap_or_else(host)) };
                print(&export(&mut c, &s, Path::new(to.as_str()), h.as_deref())?);
                Ok(())
            }
            Some("log") => {
                let n: i64 = words.first().and_then(|w| w.parse().ok()).unwrap_or(20).clamp(1, 1000);
                let s = schema()?;
                let (mut c, _) = connect()?;
                ready(&mut c, &s)?;
                let rows = c
                    .query(&format!("select host, id, state, coalesce(command, ''), coalesce(board, ''), queued::text, seconds, open_links, clearance, coalesce(note, '') from {s}.runs order by queued desc nulls last limit $1"), &[&n])
                    .map_err(pg)?;
                if flag("--json") {
                    let v: Vec<Value> = rows.iter().map(|r| json!({"host": r.get::<_, String>(0), "id": r.get::<_, i64>(1), "state": r.get::<_, String>(2), "command": r.get::<_, String>(3), "board": r.get::<_, String>(4), "queued": r.get::<_, Option<String>>(5), "seconds": r.get::<_, Option<f64>>(6), "open_links": r.get::<_, Option<postgres_num::N>>(7).map(|x| x.0), "clearance": r.get::<_, Option<postgres_num::N>>(8).map(|x| x.0), "note": r.get::<_, String>(9)})).collect();
                    print(&Value::Array(v));
                } else {
                    for r in rows {
                        let num = |i: usize| r.get::<_, Option<postgres_num::N>>(i).map(|x| format!("{}", x.0)).unwrap_or_else(|| "-".into());
                        let secs = r.get::<_, Option<f64>>(6).map(|x| format!("{x:.0} s")).unwrap_or_else(|| "-".into());
                        println!("{:<10} {:>6}  {:<9} {:<8} {:<28} {:>7}  open {:>3}  drc {:>3}  {}", r.get::<_, String>(0), r.get::<_, i64>(1), r.get::<_, String>(2), r.get::<_, String>(3), r.get::<_, String>(4), secs, num(7), num(8), r.get::<_, String>(9));
                    }
                }
                Ok(())
            }
            Some("releases") => {
                let n: i64 = words.first().and_then(|w| w.parse().ok()).unwrap_or(20).clamp(1, 1000);
                let s = schema()?;
                let (mut c, _) = connect()?;
                ready(&mut c, &s)?;
                let rows = c
                    .query(&format!("select project, board, rev, coalesce(name, ''), released::text, parts, fitted, lines, coalesce(note, ''), host, commit from {s}.releases order by released desc nulls last limit $1"), &[&n])
                    .map_err(pg)?;
                if flag("--json") {
                    let v: Vec<Value> = rows.iter().map(|r| json!({"project": r.get::<_, String>(0), "board": r.get::<_, String>(1), "rev": r.get::<_, String>(2), "name": r.get::<_, String>(3), "released": r.get::<_, Option<String>>(4), "parts": r.get::<_, Option<i32>>(5), "fitted": r.get::<_, Option<i32>>(6), "lines": r.get::<_, Option<i32>>(7), "note": r.get::<_, String>(8), "host": r.get::<_, Option<String>>(9), "commit": r.get::<_, Option<String>>(10)})).collect();
                    print(&Value::Array(v));
                } else if rows.is_empty() {
                    println!("no releases in the database yet: pcbcraft release makes one, pcbcraft db import takes in those of the workspace");
                } else {
                    for r in rows {
                        let d = r.get::<_, Option<String>>(4).unwrap_or_default();
                        println!("{:<16} {:<5} {:<28} {:<10} {:>3} parts, {:>3} fitted, {:>3} lines  {}", r.get::<_, String>(0), r.get::<_, String>(2), r.get::<_, String>(1), d.get(..10).unwrap_or(&d), r.get::<_, Option<i32>>(5).unwrap_or(0), r.get::<_, Option<i32>>(6).unwrap_or(0), r.get::<_, Option<i32>>(7).unwrap_or(0), r.get::<_, String>(8));
                    }
                }
                Ok(())
            }
            Some("help" | "--help" | "-h") => {
                print!("{HELP}");
                Ok(())
            }
            Some(o) => Err(format!("pcbcraft db {o}: no such command\n\n{HELP}")),
        }
    };
    if let Err(e) = run() {
        eprintln!("pcbcraft db: {e}");
        std::process::exit(1);
    }
}

/// `numeric` as a plain number, without a decimal crate: read from its text form.
mod postgres_num {
    use postgres::types::{FromSql, Type};

    pub struct N(pub f64);

    impl<'a> FromSql<'a> for N {
        fn from_sql(_: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
            // The binary form of numeric: ndigits, weight, sign, dscale, then base-10000 digits.
            if raw.len() < 8 {
                return Err("short numeric".into());
            }
            let rd = |i: usize| i16::from_be_bytes([raw[i], raw[i + 1]]);
            let (n, weight, sign) = (rd(0) as usize, rd(2) as i32, rd(4) as u16);
            if sign == 0xC000 {
                return Ok(N(f64::NAN));
            }
            let mut v = 0f64;
            for k in 0..n {
                let d = u16::from_be_bytes([raw[8 + 2 * k], raw[9 + 2 * k]]) as f64;
                v += d * 10000f64.powi(weight - k as i32);
            }
            Ok(N(if sign == 0x4000 { -v } else { v }))
        }
        fn accepts(ty: &Type) -> bool {
            *ty == Type::NUMERIC
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let a = parse_addr("postgresql://pcbcraft@pg.koti.rt0s.com/sourcecraft?hostaddr=10.10.10.24&sslmode=verify-full&sslrootcert=/x/pg-ca.pem").unwrap();
        assert_eq!((a.user.as_str(), a.host.as_str(), a.port, a.dbname.as_str()), ("pcbcraft", "pg.koti.rt0s.com", 5432, "sourcecraft"));
        assert_eq!(a.hostaddr.as_deref(), Some("10.10.10.24"));
        assert_eq!(a.sslmode, "verify-full");
        assert_eq!(a.sslrootcert.as_deref(), Some("/x/pg-ca.pem"));
        let b = parse_addr("postgres://me:p%40ss@localhost:5433/db?sslmode=disable").unwrap();
        assert_eq!((b.password.as_deref(), b.port), (Some("p@ss"), 5433));
        assert!(parse_addr("postgresql://x@h/db?sslmode=verify-nothing").is_err());
        assert!(parse_addr("mysql://x@h/db").is_err());
        assert!(!shown(&b).contains("p@ss"));
    }

    #[test]
    fn boards() {
        let job = json!({"argv": ["route", "--grid", "0.1", "a/b/x.kicad_pcb"]});
        // The first word that is not an option: the value of --grid reads as one, as in the daemon.
        assert_eq!(board_of(&job, None), "0.1");
        let rec = json!({"inputs": [{"role": "board", "path": "/p/q/y.kicad_pcb"}]});
        assert_eq!(board_of(&job, Some(&rec)), "y.kicad_pcb");
    }

    /// Trials of the work on a flagged board are left out; the runs of `queue add --idle` are not
    /// (PCB-378: they were idle and light, and the database missed them).
    #[test]
    fn trials() {
        assert!(trial(&json!({"idle": true, "light": true})));
        assert!(trial(&json!({"idle": true, "light": true, "background": false})));
        assert!(!trial(&json!({"idle": true, "light": true, "background": true})));
        assert!(!trial(&json!({"idle": true, "light": false})));
        assert!(!trial(&json!({"light": true})));
    }

    /// The whole way through a database of its own, when PCBCRAFT_TEST_DB names one: a schema
    /// is made for the test and dropped after it.
    #[test]
    fn database() {
        let Some(url) = std::env::var("PCBCRAFT_TEST_DB").ok().filter(|u| !u.is_empty()) else {
            eprintln!("PCBCRAFT_TEST_DB is not set: the database test is left out");
            return;
        };
        std::env::set_var("PCBCRAFT_DB", &url);
        let s = format!("t{}", std::process::id());
        let (mut c, _) = connect().unwrap();
        assert_eq!(version(&mut c, &s).unwrap(), 0);
        assert_eq!(init(&mut c, &s).unwrap(), (0, SCHEMA_VERSION));
        assert_eq!(init(&mut c, &s).unwrap(), (SCHEMA_VERSION, SCHEMA_VERSION));
        let run = |id: u64, state: &str| json!({"id": id, "argv": ["route", "/w/demo.kicad_pcb"], "cwd": "/w", "exe": "pcbcraft", "who": "t", "state": state, "queued": "2026-12-09T20:00:00Z", "started": null, "ended": null, "seconds": null, "exit": null, "batch": 1, "parent": null, "idle": false, "light": false, "note": ""});
        let rec = json!({"inputs": [{"role": "board", "path": "/w/demo.kicad_pcb", "sha256": "ab", "bytes": 10}], "outputs": [], "results": [{"stage": "route", "params": {}, "metrics": {"unconnected_links": 2, "clearance": 0, "track_mm": 12.5}}]});
        assert!(put(&mut c, &s, "m1", &run(1, "queued"), None).unwrap());
        assert!(!put(&mut c, &s, "m1", &run(1, "queued"), None).unwrap(), "the same run again writes nothing");
        assert!(put(&mut c, &s, "m1", &run(1, "done"), Some(&rec)).unwrap());
        assert!(put(&mut c, &s, "m1", &run(2, "done"), None).unwrap());
        assert!(put(&mut c, &s, "m2", &run(1, "done"), None).unwrap());
        let got = jobs(&mut c, &s, "m1", &json!({"board": "demo"})).unwrap();
        assert_eq!(got.iter().map(|j| j["id"].as_u64().unwrap()).collect::<Vec<_>>(), vec![2, 1]);
        assert_eq!(got[1]["record"]["results"][0]["metrics"]["unconnected_links"], 2);
        let open: postgres_num::N = c.query_one(&format!("select open_links from {s}.runs where host = 'm1' and id = 1"), &[]).unwrap().get(0);
        assert_eq!(open.0, 2.0);
        let files: i64 = c.query_one(&format!("select count(*) from {s}.job_files where sha256 = 'ab'"), &[]).unwrap().get(0);
        assert_eq!(files, 1);
        // A store of files: one run the database has, two it has not (one of them a run of
        // `queue add --idle`, kept), and a trial left out.
        let dir = std::env::temp_dir().join(format!("pcbcraft-store-test-{}", std::process::id()));
        let mut idle = run(5, "done");
        for k in ["idle", "light", "background"] {
            idle[k] = json!(true);
        }
        for (id, j) in [(1u64, run(1, "done")), (3, run(3, "done")), (4, json!({"id": 4, "argv": ["optimise"], "state": "done", "idle": true, "light": true})), (5, idle)] {
            let d = dir.join("jobs").join(format!("{id:06}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("job.json"), j.to_string()).unwrap();
        }
        let r = import(&mut c, &s, "m1", &dir, &mut |_| {}).unwrap();
        assert_eq!((r["runs"].as_u64(), r["written"].as_u64(), r["trials_left_out"].as_u64()), (Some(4), Some(2), Some(1)));
        let out = dir.join("out");
        let e = export(&mut c, &s, &out, Some("m1")).unwrap();
        assert_eq!(e["runs"].as_u64(), Some(4));
        assert!(out.join("jobs/000001/record.json").is_file());
        let _ = std::fs::remove_dir_all(&dir);
        // A release and its parts; the same again is not written, --replace writes it.
        let rel = json!({"project": "demo", "board": "demo.kicad_pcb", "rev": "r1", "org": "t", "name": "DEMO", "tag": "r1", "commit": "abc", "released": "2026-12-10T01:00:00+02:00", "files": ["demo-r1-bom.csv"], "lines": 2, "metrics": {"vias": 3},
            "parts": [
                {"ref": "R10", "value": "10k", "footprint": "R_0603", "supplier": "JLCPCB", "number": "C25804", "mpn": "0603WAF1002T5E", "fitted": true, "side": "top"},
                {"ref": "R2", "value": "10k", "footprint": "R_0603", "supplier": "JLCPCB", "number": "C25804", "mpn": "0603WAF1002T5E", "fitted": true, "side": "top"},
                {"ref": "U1", "value": "STM32F072", "footprint": "LQFP-48", "supplier": "JLCPCB", "number": "C81720", "mpn": "STM32F072CBT6", "fitted": true, "side": "top"},
                {"ref": "J9", "value": "debug", "footprint": "PinHeader_2x04", "fitted": false, "why": "not fitted", "side": "top"}]});
        assert!(put_release(&mut c, &s, "m1", &rel, false).unwrap());
        assert!(!put_release(&mut c, &s, "m1", &rel, false).unwrap());
        assert!(put_release(&mut c, &s, "m1", &rel, true).unwrap());
        let r = c.query_one(&format!("select parts, fitted, lines, org, released::date::text from {s}.releases"), &[]).unwrap();
        assert_eq!((r.get::<_, i32>(0), r.get::<_, i32>(1), r.get::<_, i32>(2), r.get::<_, String>(3)), (4, 3, 2, "t".to_string()));
        let line = c.query_one(&format!("select qty, refs from {s}.bom_lines where number = 'C25804'"), &[]).unwrap();
        assert_eq!((line.get::<_, i64>(0), line.get::<_, Vec<String>>(1)), (2, vec!["R2".to_string(), "R10".to_string()]));
        let left: Option<String> = c.query_one(&format!("select why from {s}.bom where ref = 'J9'"), &[]).unwrap().get(0);
        assert_eq!(left.as_deref(), Some("not fitted"));
        c.batch_execute(&format!("drop schema {s} cascade")).unwrap();
    }
}
