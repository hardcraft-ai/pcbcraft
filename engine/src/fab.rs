// SPDX-License-Identifier: Apache-2.0
//! Manufacturing files in the form JLCPCB takes them: Gerbers and drill files in a zip, a bill of
//! materials and a placement list. Gerbers and drill files are plotted by KiCad itself.

use crate::board::*;
use crate::kicad;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
pub struct FabReport {
    pub files: Vec<PathBuf>,
    pub bom_lines: usize,
    pub placed: usize,
    /// Parts in the bill of materials without a supplier part number.
    pub no_part_number: Vec<String>,
    pub warnings: Vec<String>,
    /// Parts turned or moved to the zero of JLCPCB's library, and those to look at in its preview.
    pub zeros: crate::zero::Zeros,
    /// What the report of the board could not tell, since nobody had written it down: what is
    /// missing, and the kind of note that would say it.
    pub untold: Vec<(String, String)>,
}

/// KiCad's own Python, which carries the board editor's library.
pub(crate) fn kicad_python() -> Option<PathBuf> {
    let mut tries: Vec<PathBuf> = Vec::new();
    if let Ok(v) = std::env::var("KICAD_PYTHON") {
        tries.push(v.into());
    }
    tries.push("/Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/Current/bin/python3".into());
    tries.push("python3".into());
    tries.into_iter().find(|p| Command::new(p).args(["-c", "import pcbnew"]).output().map(|o| o.status.success()).unwrap_or(false))
}

const FILL: &str = "import pcbnew, sys\nb = pcbnew.LoadBoard(sys.argv[1])\npcbnew.ZONE_FILLER(b).Fill(b.Zones())\npcbnew.SaveBoard(sys.argv[2], b, sys.argv[3] == 'keep')\n";

/// Whether KiCad is to leave the project beside `out` alone when it saves the board there. It
/// writes the project anew otherwise: with its own default for every rule the project does not
/// say, and on a board of KiCad 5 or before with the classes of the board file in place of the
/// project's, so that a board routed by one set of rules was checked by another (PCB-511).
/// Without a project there it writes one, which carries an old board's classes on.
fn project_word(out: &Path) -> &'static Path {
    Path::new(if out.with_extension("kicad_pro").exists() { "keep" } else { "write" })
}

/// Fill the zones of a board file into a copy. Routing leaves zones unfilled, because only KiCad
/// knows how to pour them.
pub fn fill_zones(board_file: &Path, out: &Path) -> Result<(), String> {
    let py = kicad_python().ok_or("KiCad's Python was not found: fill the zones in KiCad (press B) and save")?;
    // KiCad's library now and then falls over in wxApp while it starts, and the same call then
    // passes (GitHub #11, #21): three tries before the fault is the user's.
    let mut o = run_python(&py, FILL, &[board_file, out, project_word(out)], python_limit()).map_err(|e| format!("zone fill failed: {e}"))?;
    for _ in 0..2 {
        if o.ok && out.exists() || !o.err.contains("wxApp") {
            break;
        }
        o = run_python(&py, FILL, &[board_file, out, project_word(out)], python_limit()).map_err(|e| format!("zone fill failed: {e}"))?;
    }
    if !o.ok || !out.exists() {
        return Err(format!("zone fill failed: {}", if o.err.is_empty() { "KiCad's Python stopped without saying why: does KiCad open the board?" } else { o.err.as_str() }));
    }
    Ok(())
}

/// What a run of KiCad's Python left: whether it ended well, what it printed, and the last
/// thing it said on its way down.
pub(crate) struct PythonRun {
    pub ok: bool,
    pub out: String,
    pub err: String,
}

/// How long KiCad's Python gets for one piece of work (`PCBCRAFT_KICAD_SECONDS`, 600 s).
pub(crate) fn python_limit() -> Duration {
    Duration::from_secs(std::env::var("PCBCRAFT_KICAD_SECONDS").ok().and_then(|v| v.parse().ok()).filter(|s| *s > 0).unwrap_or(600))
}

/// Run a script in KiCad's Python and come back, whatever becomes of it. KiCad's library can
/// fall over while it loads a board, and the process may then stand for ever without ending:
/// the run has a time limit, what it printed goes to files, and a process that neither ends
/// nor dies is left behind with the reason told.
pub(crate) fn run_python(py: &Path, script: &str, args: &[&Path], limit: Duration) -> Result<PythonRun, String> {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let tag = format!("pcbcraft-py-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let (out_file, err_file) = (std::env::temp_dir().join(format!("{tag}.out")), std::env::temp_dir().join(format!("{tag}.err")));
    let sink = |f: &Path| std::fs::File::create(f).map_err(|e| format!("{}: {e}", f.display()));
    let mut child = Command::new(py).args(["-c", script]).args(args).stdin(Stdio::null()).stdout(sink(&out_file)?).stderr(sink(&err_file)?).spawn().map_err(|e| format!("{}: {e}", py.display()))?;
    let started = Instant::now();
    let mut killed: Option<Instant> = None;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            // Told to end and still there after a while: it is not waited for any longer.
            Ok(None) if killed.is_some_and(|k| k.elapsed() > Duration::from_secs(3)) => break None,
            Ok(None) if killed.is_none() && started.elapsed() > limit => {
                let _ = child.kill();
                killed = Some(Instant::now());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let out = std::fs::read_to_string(&out_file).unwrap_or_default();
    // The last thing said on the way down, past the chatter of the window system.
    let err = std::fs::read_to_string(&err_file).unwrap_or_default().lines().rev().find(|l| !l.trim().is_empty() && !["Debug:", "IMK"].iter().any(|n| l.contains(n))).unwrap_or("").trim().to_string();
    let _ = (std::fs::remove_file(&out_file), std::fs::remove_file(&err_file));
    if killed.is_some() {
        let said = if err.is_empty() { String::new() } else { format!(" (it said: {err})") };
        return Err(format!("KiCad's Python did not finish in {} s and was stopped{said}: it may have fallen over reading the board. Does KiCad open the file? pcbcraft check BOARD --kicad tells", limit.as_secs()));
    }
    Ok(PythonRun { ok: status.is_some_and(|s| s.success()), out, err })
}

const TO_FRONT: &str = "import pcbnew, sys
b = pcbnew.LoadBoard(sys.argv[1])
n = 0
for f in b.GetFootprints():
    if f.IsFlipped() and not f.IsLocked() and not (f.GetAttributes() & pcbnew.FP_BOARD_ONLY):
        try:
            f.Flip(f.GetPosition(), pcbnew.FLIP_DIRECTION_LEFT_RIGHT)
        except Exception:
            f.Flip(f.GetPosition(), True)
        n += 1
pcbnew.SaveBoard(sys.argv[2], b, sys.argv[3] == 'keep')
print('flipped', n)
";

/// Bring the unlocked parts on the back of the board to the front, for a board that is to be
/// assembled from one side. KiCad does the mirroring of each footprint. Parts that exist only on
/// the board (test points, logos) stay where they are. Returns how many parts were turned.
pub fn parts_to_front(board_file: &Path, out: &Path) -> Result<usize, String> {
    let py = kicad_python().ok_or("KiCad's Python was not found: flip the parts in KiCad")?;
    let o = run_python(&py, TO_FRONT, &[board_file, out, project_word(out)], python_limit()).map_err(|e| format!("turning the parts to the front failed: {e}"))?;
    let n = o.out.lines().find_map(|l| l.strip_prefix("flipped ")).and_then(|n| n.trim().parse().ok());
    match n {
        Some(n) if out.exists() => Ok(n),
        _ => Err(format!("turning the parts to the front failed: {}", o.err)),
    }
}

/// A value in letters every reader of a CSV file knows: a fab's order form reads the file in the
/// code page of its own country, where the two bytes of `µ` are another letter (2.2µF came out as
/// 2.2碌F at JLCPCB's, PCB-506).
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'µ' | 'μ' => out.push('u'),
            '\u{3a9}' | '\u{2126}' => out.push_str("ohm"),
            '±' => out.push_str("+/-"),
            '°' => out.push_str("deg"),
            '×' => out.push('x'),
            '–' | '—' | '−' => out.push('-'),
            '\u{a0}' | '\u{202f}' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// One field of a CSV file: in plain letters ([`plain`]), quoted where it must be.
pub fn csv(s: &str) -> String {
    let s = &plain(s);
    if s.contains([',', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// The supplier part number of a part, whatever the schematic calls the field.
pub fn part_number(p: &Part) -> Option<&str> {
    ["LCSC", "LCSC Part", "LCSC Part #", "LCSC#", "JLCPCB Part", "JLCPCB", "JLC"].iter().find_map(|f| p.field(f))
}

/// Is the part fitted at assembly: one with pads that the bill of materials holds?
pub fn fitted(p: &Part) -> bool {
    in_bom(p)
}

fn in_bom(p: &Part) -> bool {
    !p.pads.is_empty() && !p.has_attr("exclude_from_bom") && !p.has_attr("dnp") && !p.has_attr("board_only")
}

/// Who a part is bought from and under which number: (supplier, supplier's part number).
/// The maker's own number wins; a DigiKey number is the second source.
pub fn source(p: &Part) -> (String, String) {
    if let Some(n) = part_number(p) {
        return ("JLCPCB".into(), n.to_string());
    }
    if let Some(n) = crate::parts::digikey::number(p) {
        return ("DigiKey".into(), n.to_string());
    }
    (p.field("Supplier").unwrap_or("").to_string(), String::new())
}

/// One line of the bill of materials: the parts that are the same thing to buy.
#[derive(Clone, Debug, PartialEq)]
pub struct BomLine {
    pub value: String,
    pub footprint: String,
    pub supplier: String,
    pub number: String,
    pub mpn: String,
    pub refs: Vec<String>,
}

/// The board's bill of materials, grouped by value, footprint and source, references in natural
/// order; and the parts that have no supplier's number.
pub fn bom_lines(board: &Board) -> (Vec<BomLine>, Vec<String>) {
    let mut groups: Vec<BomLine> = Vec::new();
    let mut none = Vec::new();
    for p in board.parts.iter().filter(|p| in_bom(p)) {
        let (supplier, number) = source(p);
        if number.is_empty() {
            none.push(p.refdes.clone());
        }
        let fp = p.footprint.rsplit(':').next().unwrap_or("").to_string();
        let mpn = crate::parts::manufacturer_number(p).unwrap_or("").to_string();
        match groups.iter_mut().find(|g| g.value == p.value && g.footprint == fp && g.number == number && g.mpn == mpn) {
            Some(g) => g.refs.push(p.refdes.clone()),
            None => groups.push(BomLine { value: p.value.clone(), footprint: fp, supplier, number, mpn, refs: vec![p.refdes.clone()] }),
        }
    }
    for g in groups.iter_mut() {
        g.refs.sort_by_key(|r| ref_key(r));
    }
    groups.sort_by_key(|g| ref_key(&g.refs[0]));
    none.sort_by_key(|r| ref_key(r));
    (groups, none)
}

/// A reference in natural order: R2 before R10.
pub fn ref_key(r: &str) -> (String, u64) {
    (r.trim_end_matches(|c: char| c.is_ascii_digit()).to_string(), r.chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse::<u64>().unwrap_or(0))
}

/// Parts the bill of materials leaves out, and why: not fitted, or on the board only.
pub fn left_out(board: &Board) -> Vec<(String, &'static str)> {
    let mut v: Vec<(String, &'static str)> = board
        .parts
        .iter()
        .filter(|p| !p.pads.is_empty() && !in_bom(p))
        .map(|p| (p.refdes.clone(), if p.has_attr("dnp") { "not fitted" } else if p.has_attr("board_only") { "board only" } else { "kept out of the BOM" }))
        .collect();
    v.sort_by_key(|x| ref_key(&x.0));
    v
}

pub fn bom(board: &Board) -> (String, usize, Vec<String>) {
    let (groups, none) = bom_lines(board);
    // The first four columns are what JLCPCB reads; the rest say where everything else comes from.
    let mut s = String::from("Comment,Designator,Footprint,LCSC Part #,Supplier,Supplier Part #,Manufacturer Part #\n");
    for g in &groups {
        let lcsc = if g.supplier == "JLCPCB" { g.number.as_str() } else { "" };
        s.push_str(&format!("{},{},{},{},{},{},{}\n", csv(&g.value), csv(&g.refs.join(",")), csv(&g.footprint), csv(lcsc), csv(&g.supplier), csv(&g.number), csv(&g.mpn)));
    }
    (s, groups.len(), none)
}

/// The parts the placement list holds.
pub fn placed(board: &Board) -> impl Iterator<Item = &Part> {
    board.parts.iter().filter(|p| in_bom(p) && !p.has_attr("exclude_from_pos_files"))
}

/// Placement list: angles and places as JLCPCB's library counts them (`fixed`, from
/// [`crate::zero`]). Y runs upwards, as in KiCad's own position files.
pub fn placement(board: &Board, fixed: &[(String, crate::zero::Zero)]) -> (String, usize) {
    let mut s = String::from("Designator,Val,Package,Mid X,Mid Y,Rotation,Layer\n");
    let mut n = 0;
    for p in placed(board) {
        let z = fixed.iter().find(|f| f.0 == p.refdes).map(|f| f.1).unwrap_or_default();
        let (sin, cos) = p.rot.to_radians().sin_cos();
        let fp = p.footprint.rsplit(':').next().unwrap_or("");
        s.push_str(&format!(
            "{},{},{},{:.4},{:.4},{:.2},{}\n",
            csv(&p.refdes),
            csv(&p.value),
            csv(fp),
            p.pos.x + z.x * cos - z.y * sin,
            -p.pos.y + z.x * sin + z.y * cos,
            (p.rot + z.turn).rem_euclid(360.0),
            if p.back { "Bottom" } else { "Top" }
        ));
        n += 1;
    }
    (s, n)
}

/// Write everything a board house and an assembly line need into `out_dir`.
pub fn fab(board_file: &Path, out_dir: &Path) -> Result<FabReport, String> {
    fab_with(board_file, out_dir, "", None)
}

/// The same for a board fitted as the design variant `variant` ("" for the board itself), with
/// `base`, the board without it, to tell the assembly drawing which values the variant changes.
pub fn fab_with(board_file: &Path, out_dir: &Path, variant: &str, base: Option<&Board>) -> Result<FabReport, String> {
    let (board, _) = kicad::load(board_file)?;
    let name = board_file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "board".into());
    let gerber_dir = out_dir.join("gerber");
    std::fs::create_dir_all(&gerber_dir).map_err(|e| format!("{}: {e}", gerber_dir.display()))?;
    let mut rep = FabReport::default();

    // Plot from a copy with filled zones, with the project file next to it for the settings.
    let mut plot_from = board_file.to_path_buf();
    let work = out_dir.join(format!("{name}-filled.kicad_pcb"));
    if !board.zones.is_empty() {
        match fill_zones(board_file, &work) {
            Ok(()) => {
                let pro = board_file.with_extension("kicad_pro");
                if pro.exists() {
                    let _ = std::fs::copy(&pro, work.with_extension("kicad_pro"));
                }
                plot_from = work.clone();
                // What is plotted is this pour, and no check has seen it before.
                let (poured, _) = kicad::load(&work)?;
                let open = crate::drc::check_poured(&poured).unconnected;
                if !open.is_empty() {
                    let names: Vec<&str> = open.iter().take(5).map(|u| poured.net_name(u.0)).collect();
                    rep.warnings.push(format!("{} net(s) are open in the copper as poured: {}{} (pcbcraft fill BOARD, then pcbcraft check)", open.len(), names.join(", "), if open.len() > 5 { " …" } else { "" }));
                }
            }
            Err(e) => rep.warnings.push(e),
        }
    }

    let mut layers: Vec<String> = board.layers.clone();
    for l in ["F.SilkS", "B.SilkS", "F.Mask", "B.Mask", "F.Paste", "B.Paste", "Edge.Cuts"] {
        layers.push(l.to_string());
    }
    let gd = format!("{}/", gerber_dir.to_string_lossy());
    let src = plot_from.to_string_lossy().to_string();
    kicad::run_cli(&["pcb", "export", "gerbers", "-o", &gd, "-l", &layers.join(","), "--no-x2", "--subtract-soldermask", &src])?;
    kicad::run_cli(&["pcb", "export", "drill", "-o", &gd, "--format", "excellon", "--drill-origin", "absolute", "--excellon-separate-th", &src])?;
    for f in [work.clone(), work.with_extension("kicad_pro"), work.with_extension("kicad_prl")] {
        let _ = std::fs::remove_file(f);
    }

    let zip = out_dir.join(format!("{name}-gerbers.zip"));
    let _ = std::fs::remove_file(&zip);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&gerber_dir).map_err(|e| e.to_string())?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    files.sort();
    let zipped = Command::new("zip").arg("-j").arg("-q").arg(&zip).args(&files).status().map(|s| s.success()).unwrap_or(false);
    if zipped {
        rep.files.push(zip);
    } else {
        rep.warnings.push("no zip tool found: the Gerber files are in the gerber folder, zip them by hand".into());
        rep.files.extend(files);
    }

    let (bom_csv, lines, none) = bom(&board);
    let bom_file = out_dir.join(format!("{name}-bom.csv"));
    std::fs::write(&bom_file, bom_csv).map_err(|e| e.to_string())?;
    rep.zeros = crate::zero::of_board(&board);
    let (cpl_csv, placed) = placement(&board, &rep.zeros.fixed);
    let cpl_file = out_dir.join(format!("{name}-cpl.csv"));
    std::fs::write(&cpl_file, cpl_csv).map_err(|e| e.to_string())?;
    rep.files.push(bom_file);
    rep.files.push(cpl_file);
    // A drawing that cannot be made (a KiCad before 9 has no crossed-out parts) is a warning.
    match crate::assembly::write(board_file, &board, out_dir, &name, variant, base) {
        Ok(f) => rep.files.extend(f),
        Err(e) => rep.warnings.push(format!("no assembly drawing: {e}")),
    }
    match crate::fabdrawing::write(board_file, out_dir, &name) {
        Ok(f) => rep.files.push(f),
        Err(e) => rep.warnings.push(format!("no fabrication drawing: {e}")),
    }
    rep.bom_lines = lines;
    rep.placed = placed;
    rep.no_part_number = none;
    Ok(rep)
}
