// SPDX-License-Identifier: Apache-2.0
//! The report of a board, a PDF that goes with the manufacturing files for whoever reviews the
//! design: why the board exists, what was decided on the way and why, how it stands now, and
//! what is done with it once it is made.
//!
//! The telling is the person's and the assistant's, and lives in the project's notes: `purpose`
//! notes open the report, `decision`, `warn` and `measure` notes are its middle, `open` ones its
//! unfinished business and `plan` notes its end. What the tool knows by itself it adds: a picture
//! of the board, its size and make-up, what the check finds, the revisions released, the restore
//! points and the files in the manufacturing folder. Nothing is made up: a part of the story that
//! nobody wrote down is said to be missing, in the report and to whoever ran the command.

use crate::board::Board;
use crate::drc;
use crate::fab::FabReport;
use crate::geom::Pt;
use crate::notes::{Note, Notes};
use crate::project::Project;
use crate::proof::{self, Canvas, BLACK, DIM, RED};
use std::path::{Path, PathBuf};

/// The sheet, standing, and the free edge left on it, mm.
const PAGE: (f64, f64) = (210.0, 297.0);
const EDGE: f64 = 18.0;
const TOP: f64 = 16.0;
const FOOT: f64 = 14.0;
/// Body text: the height of a capital, the width of a letter and the step from line to line.
const CAP: f64 = 2.0;
const WIDE: f64 = 1.8;
const STEP: f64 = 4.1;
/// Room for the pictures at the top of the first page.
const PICTURE: (f64, f64) = (104.0, 70.0);

/// What the report was made for: the board as it is to be called, and how it stands.
pub struct Subject<'a> {
    pub name: &'a str,
    pub rev: &'a str,
    /// The board is the released revision itself, not a trial of the next.
    pub released: bool,
    pub date: &'a str,
    /// The folder of the manufacturing files, listed in the report when it is there.
    pub fab_dir: &'a Path,
    /// What the run that made those files said, when the report is made in the same run.
    pub fab: Option<&'a FabReport>,
}

pub struct Made {
    pub pdf: Vec<u8>,
    pub pages: usize,
    /// The words of the report as plain text, headings marked as in Markdown: for a reader that
    /// would rather not open a PDF.
    pub text: String,
    /// How many notes of each kind the report tells: purpose, decision, warn, measure, open, plan.
    pub told: Vec<(&'static str, usize)>,
    /// What a reader will look for in vain, each with the kind of note that would say it.
    pub missing: Vec<(&'static str, &'static str)>,
}

impl Made {
    /// One line for the command that made the report.
    pub fn line(&self) -> String {
        let told: Vec<String> = self.told.iter().filter(|t| t.1 > 0).map(|t| format!("{} {}", t.1, t.0)).collect();
        format!("{} page(s); from the notes: {}", self.pages, if told.is_empty() { "nothing".to_string() } else { told.join(", ") })
    }
}

/// Letters the typewriter face of the PDF does not have, written with those it has.
pub fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\t' | '\u{a0}' | '\u{2009}' | '\u{202f}' => out.push(' '),
            '\u{2192}' | '\u{21d2}' => out.push_str("->"),
            '\u{2190}' => out.push_str("<-"),
            '\u{2194}' => out.push_str("<->"),
            '\u{2265}' => out.push_str(">="),
            '\u{2264}' => out.push_str("<="),
            '\u{2260}' => out.push_str("!="),
            '\u{2248}' => out.push('~'),
            '\u{2212}' | '\u{2010}' | '\u{2011}' => out.push('-'),
            '\u{3a9}' | '\u{2126}' => out.push_str("ohm"),
            '\u{3bc}' => out.push('\u{b5}'),
            '\u{2713}' | '\u{2714}' => out.push_str("ok"),
            ' '..='~' | '\u{a1}'..='\u{ff}' => out.push(c),
            _ if proof::win_ansi(c).is_some() => out.push(c),
            _ => out.push('?'),
        }
    }
    out
}

/// The text of a note as paragraphs: the lines of the notes file are joined, and a new line
/// starts where the note itself starts one (a list item, or the date of how it was settled).
fn paragraphs(text: &str) -> Vec<String> {
    let starts = |l: &str| {
        let b = l.as_bytes();
        l.starts_with("- ") || l.starts_with("* ") || (b.len() >= 10 && b[4] == b'-' && b[7] == b'-' && b[..4].iter().all(|c| c.is_ascii_digit())) || {
            let digits = l.chars().take_while(|c| c.is_ascii_digit()).count();
            digits > 0 && digits <= 2 && (l[digits..].starts_with(". ") || l[digits..].starts_with(") "))
        }
    };
    let mut out: Vec<String> = Vec::new();
    for l in text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()) {
        match out.last_mut() {
            Some(last) if !starts(l) => {
                last.push(' ');
                last.push_str(l);
            }
            _ => out.push(l.to_string()),
        }
    }
    out
}

/// Break a paragraph into lines of at most `width` letters, at the spaces; a word longer than a
/// line is cut.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut n = 0;
    for word in text.split_whitespace() {
        let mut word: Vec<char> = word.chars().collect();
        loop {
            let room = if n == 0 { width } else { width.saturating_sub(n + 1) };
            if word.len() <= room {
                if n > 0 {
                    line.push(' ');
                    n += 1;
                }
                line.extend(word.iter());
                n += word.len();
                break;
            }
            if n > 0 {
                lines.push(std::mem::take(&mut line));
                n = 0;
                continue;
            }
            // Longer than a whole line: as much as fits, the rest goes on.
            line.extend(word.drain(..width));
            lines.push(std::mem::take(&mut line));
        }
    }
    if n > 0 {
        lines.push(line);
    }
    lines
}

/// The pages being written, top to bottom, a new one started when the room runs out.
struct Flow {
    pages: Vec<Canvas>,
    y: f64,
    /// The same words as plain text.
    text: String,
}

impl Flow {
    fn new() -> Flow {
        Flow { pages: vec![Canvas::default()], y: TOP, text: String::new() }
    }

    fn cv(&mut self) -> &mut Canvas {
        self.pages.last_mut().expect("a page")
    }

    /// Make sure `h` mm fit on the page, turning it when they do not.
    fn need(&mut self, h: f64) {
        if self.y + h > PAGE.1 - FOOT {
            self.pages.push(Canvas::default());
            self.y = TOP;
        }
    }

    fn gap(&mut self, h: f64) {
        self.y += h;
    }

    /// The letters that fit across the page from `indent` mm in.
    fn across(indent: f64) -> usize {
        ((PAGE.0 - 2.0 * EDGE - indent) / WIDE).floor() as usize
    }

    /// One line of body text, said in the plain text too.
    fn line(&mut self, s: &str, indent: f64, bold: bool, colour: proof::Rgb) {
        self.text.push_str(s);
        self.text.push('\n');
        self.draw_line(s, indent, bold, colour);
    }

    /// One line of body text on the page.
    fn draw_line(&mut self, s: &str, indent: f64, bold: bool, colour: proof::Rgb) {
        self.need(STEP);
        let at = Pt::new(EDGE + indent, self.y + CAP + 0.6);
        let cv = self.cv();
        cv.rgb(colour);
        cv.text(s, at, CAP, WIDE, 0.0, bold, false);
        self.y += STEP;
    }

    /// A paragraph, wrapped; lines after the first hang `hang` mm further in.
    fn para(&mut self, text: &str, indent: f64, hang: f64, colour: proof::Rgb) {
        let text = plain(text);
        let first = Flow::across(indent);
        let rest = Flow::across(indent + hang);
        // Wrapped to the narrower measure when the lines hang, so that every line fits.
        let lines = wrap(&text, if hang > 0.0 { rest } else { first });
        for (i, l) in lines.iter().enumerate() {
            self.draw_line(l, indent + if i > 0 { hang } else { 0.0 }, false, colour);
        }
    }

    /// The heading of a section, never left alone at the foot of a page.
    fn heading(&mut self, s: &str) {
        self.text.push_str(&format!("\n## {s}\n\n"));
        self.gap(3.2);
        self.need(8.5 + 2.0 * STEP);
        let y = self.y;
        let cv = self.cv();
        cv.rgb(BLACK);
        cv.text(s, Pt::new(EDGE, y + 3.6), 2.7, 2.35, 0.0, true, false);
        cv.rgb(DIM);
        cv.line(Pt::new(EDGE, y + 5.6), Pt::new(PAGE.0 - EDGE, y + 5.6), 0.12);
        self.y = y + 8.5;
    }

    /// A label and what it stands for, on one line or more.
    fn fact(&mut self, label: &str, value: &str) {
        const COL: f64 = 30.0;
        self.text.push_str(&format!("{label}: {value}\n"));
        let lines = wrap(&plain(value), Flow::across(COL));
        for (i, l) in lines.iter().enumerate() {
            self.need(STEP);
            if i == 0 {
                let at = Pt::new(EDGE, self.y + CAP + 0.6);
                let cv = self.cv();
                cv.rgb(DIM);
                cv.text(label, at, CAP, WIDE, 0.0, false, false);
            }
            self.draw_line(l, COL, false, BLACK);
        }
    }

    /// A note with its number, what it is about, and who wrote it when.
    fn note(&mut self, n: &Note) {
        let about: Vec<String> = n.about.iter().map(|a| a.text()).collect();
        let who = [n.date.as_str(), n.by.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ");
        let head = plain(&format!("N{}{}", n.id, if about.is_empty() { String::new() } else { format!("  {}", about.join(" ")) }));
        let paras = paragraphs(&n.text);
        self.text.push_str(&format!("- N{}{} ({who}): {}\n", n.id, if about.is_empty() { String::new() } else { format!(" [{}]", about.join(" ")) }, paras.join("\n  ")));
        // The head and the first line of the note stay on one page.
        self.need(2.0 * STEP);
        let y = self.y;
        let room = Flow::across(0.0);
        let who = plain(&who);
        let head: String = head.chars().take(room.saturating_sub(who.chars().count() + 2)).collect();
        let cv = self.cv();
        cv.rgb(BLACK);
        cv.text(&head, Pt::new(EDGE, y + CAP + 0.6), CAP, WIDE, 0.0, true, false);
        cv.rgb(DIM);
        cv.text(&who, Pt::new(PAGE.0 - EDGE - who.chars().count() as f64 * WIDE, y + CAP + 0.6), CAP, WIDE, 0.0, false, false);
        self.y = y + STEP;
        for p in &paras {
            let item = p.starts_with("- ") || p.starts_with("* ");
            self.para(p, 5.0, if item { 2.0 * WIDE } else { 0.0 }, BLACK);
        }
        self.gap(1.4);
    }

    /// A telling in the person's own words: the notes one after the other as running text, each
    /// signed small.
    fn telling(&mut self, notes: &[&Note]) {
        for n in notes {
            for p in paragraphs(&n.text) {
                let item = p.starts_with("- ") || p.starts_with("* ");
                self.para(&p, 0.0, if item { 2.0 * WIDE } else { 0.0 }, BLACK);
                // Paragraphs stand apart; the items of a list stay together.
                if !item {
                    self.gap(1.2);
                }
            }
            let who = format!("N{}  {}", n.id, [n.date.as_str(), n.by.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" "));
            self.text.push_str(&format!("{}\n({})\n\n", paragraphs(&n.text).join("\n"), who.replace("  ", ", ")));
            let who = plain(&who);
            self.need(3.6);
            let y = self.y;
            let cv = self.cv();
            cv.rgb(DIM);
            cv.text(&who, Pt::new(PAGE.0 - EDGE - who.chars().count() as f64 * 1.5, y + 1.2), 1.6, 1.5, 0.0, false, false);
            self.y = y + 3.6;
        }
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The files of the manufacturing folder, a folder inside it as one line.
fn listing(dir: &Path, skip: &str) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut names: Vec<(String, String)> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == skip {
            continue;
        }
        let path = e.path();
        if path.is_dir() {
            let inside = std::fs::read_dir(&path).map(|r| r.flatten().filter(|f| f.path().is_file()).count()).unwrap_or(0);
            names.push((format!("{name}/"), plural(inside, "file", "files")));
        } else {
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let size = if bytes >= 1_000_000 { format!("{:.1} MB", bytes as f64 / 1e6) } else { format!("{} kB", bytes.div_ceil(1000).max(1)) };
            names.push((name, size));
        }
    }
    names.sort();
    names.into_iter().map(|(n, s)| format!("{n}  ({s})")).collect()
}

/// The name the report has in the manufacturing folder.
pub fn file_name(name: &str, rev: &str) -> String {
    format!("{}-report.pdf", crate::release::stem_of(name, rev))
}

/// Make the report of the board in the file `path`.
pub fn report(board: &Board, path: &Path, sub: &Subject) -> Result<Made, String> {
    let notes = Notes::read(path)?;
    let of = |kind: &str| -> Vec<&Note> { notes.notes.iter().filter(|n| n.kind == kind).collect() };
    let (purpose, decisions, warns, measures, open, plan, other) = (of("purpose"), of("decision"), of("warn"), of("measure"), of("open"), of("plan"), of("note"));
    let settled = of("done").len();
    let check = drc::check_poured(board);
    let proj = Project::of(path);
    let in_workspace = crate::workspace::holds(path);
    let points = if in_workspace { proj.points() } else { vec![] };
    let revs = if in_workspace { proj.revs() } else { vec![] };

    let mut f = Flow::new();
    // The head: what board this is, and in a word how it stands.
    let title = plain(format!("{} {}", sub.name, sub.rev).trim());
    let standing = if sub.released {
        format!("released as {}", sub.rev)
    } else if sub.rev.ends_with("-x") {
        format!("a trial of {}, not released", sub.rev.trim_end_matches("-x"))
    } else {
        "not released".to_string()
    };
    {
        let room = PAGE.0 - 2.0 * EDGE;
        let k = (room / (title.chars().count().max(1) as f64 * 3.9)).min(1.0);
        let cv = f.cv();
        cv.rgb(BLACK);
        cv.text(&title, Pt::new(EDGE, TOP + 4.6), 4.4 * k, 3.9 * k, 0.0, true, false);
        cv.rgb(DIM);
        cv.text(&plain(&format!("Board report   {}   {standing}", sub.date)), Pt::new(EDGE, TOP + 9.6), CAP, WIDE, 0.0, false, false);
        cv.line(Pt::new(EDGE, TOP + 12.2), Pt::new(PAGE.0 - EDGE, TOP + 12.2), 0.25);
    }
    f.y = TOP + 15.5;
    f.text.push_str(&format!("# {} {}\nBoard report, {}, {standing}\n\n", sub.name, sub.rev, sub.date).replace("#  ", "# "));

    // Pictures of the board, and the board in figures beside them or under them. A board much
    // taller than wide lies on its side across the page.
    let band = f.y;
    let bb = board.bbox();
    let backs = board.parts.iter().any(|p| p.back && !p.pads.is_empty());
    let turned = !bb.is_empty() && bb.h() > 1.5 * bb.w();
    let across = PAGE.0 - 2.0 * EDGE;
    let mut low = band;
    let mut right = EDGE;
    let mut at = Pt::new(EDGE, band);
    for back in [false, true].into_iter().take(if backs { 2 } else { 1 }) {
        let room = match (turned, backs) {
            (true, false) => (across, 60.0),
            (true, true) => (across, 40.0),
            (false, false) => PICTURE,
            (false, true) => ((PICTURE.0 - 4.0) / 2.0, PICTURE.1),
        };
        let cv = f.cv();
        if let Some((scale, w, h)) = proof::picture(cv, board, back, turned, at, room) {
            cv.rgb(DIM);
            let size = if (scale - 1.0).abs() < 0.005 { "true size".to_string() } else { format!("{scale:.2} : 1") };
            let what = format!("{}, {size}{}", if back { "Back, seen from the back" } else { "Front" }, if turned { ", lying on its side: the top is on the left" } else { "" });
            cv.text(&what, Pt::new(at.x, at.y + h + 3.2), 1.6, 1.45, 0.0, false, false);
            low = low.max(at.y + h + 5.5);
            right = right.max(at.x + w);
            // The next one beside this, or under it when the board lies across the page.
            at = if turned { Pt::new(EDGE, at.y + h + 7.0) } else { Pt::new(at.x + room.0 + 4.0, band) };
        }
    }
    let (front, back) = (board.parts.iter().filter(|p| !p.back).count(), board.parts.iter().filter(|p| p.back).count());
    let faults = check.violations.iter().filter(|v| v.kind != "dangling").count();
    let mut facts: Vec<(&str, String)> = Vec::new();
    if !bb.is_empty() {
        facts.push(("Size", format!("{:.1} x {:.1} mm", bb.w(), bb.h())));
    }
    facts.push(("Copper", plural(board.layers.len(), "layer", "layers")));
    facts.push(("Parts", if back > 0 { format!("{}: {front} front, {back} back", front + back) } else { format!("{front}, all on the front") }));
    facts.push(("Nets", check.nets_total.to_string()));
    facts.push(("Tracks", format!("{:.0} mm, {}", check.track_length, plural(check.vias, "via", "vias"))));
    facts.push(("Links open", check.missing_links().to_string()));
    facts.push(("Faults", faults.to_string()));
    {
        // Beside the pictures when there is room for a column there, else under them in two.
        let beside = right + 6.0 + 62.0 <= PAGE.0 - EDGE;
        let rows = if beside { facts.len() } else { facts.len().div_ceil(2) };
        let (x0, y0) = if beside { (PAGE.0 - EDGE - 62.0, band + 1.0) } else { (EDGE, low + 1.0) };
        f.text.push_str(&facts.iter().map(|(label, value)| format!("{label}: {value}\n")).collect::<String>());
        let cv = f.cv();
        for (i, (label, value)) in facts.iter().enumerate() {
            let (x, y) = (x0 + (i / rows) as f64 * (across / 2.0), y0 + (i % rows) as f64 * STEP);
            let bad = matches!(*label, "Links open" | "Faults") && value != "0";
            cv.rgb(DIM);
            cv.text(label, Pt::new(x, y + CAP), CAP, WIDE, 0.0, false, false);
            cv.rgb(if bad { RED } else { BLACK });
            cv.text(&plain(value), Pt::new(x + 21.0, y + CAP), CAP, WIDE, 0.0, bad, false);
        }
        low = low.max(y0 + rows as f64 * STEP + 1.0);
    }
    f.y = low;

    let unwritten = "Nobody has written this down yet.";
    f.heading("Why this board exists");
    if purpose.is_empty() {
        f.line(unwritten, 0.0, false, RED);
    } else {
        f.telling(&purpose);
    }

    f.heading("Design decisions");
    if decisions.is_empty() {
        f.line("None are written down.", 0.0, false, RED);
    }
    for n in &decisions {
        f.note(n);
    }
    if !warns.is_empty() {
        f.heading("To look out for");
        for n in &warns {
            f.note(n);
        }
    }
    if !measures.is_empty() {
        f.heading("Measured and worked out");
        for n in &measures {
            f.note(n);
        }
    }

    f.heading("How it stands");
    f.fact(
        "Revision",
        &if sub.released {
            format!("{}, released: the boards made from these files are that revision", sub.rev)
        } else if sub.rev.ends_with("-x") {
            format!("{}: a trial on the way to {}, not released. Boards made from it say so in print", sub.rev, sub.rev.trim_end_matches("-x"))
        } else if sub.rev.is_empty() {
            "none said".to_string()
        } else {
            format!("{}, not released", sub.rev)
        },
    );
    if !revs.is_empty() {
        f.fact("Released", &revs.iter().map(|r| format!("r{r}")).collect::<Vec<_>>().join(", "));
    }
    let mut kinds: Vec<String> = Vec::new();
    for k in ["clearance", "edge", "courtyard", "keepout", "via_pad", "hole_to_hole"] {
        if check.count(k) > 0 {
            kinds.push(format!("{} {}", check.count(k), if k == "via_pad" { "via to pad".to_string() } else { k.replace('_', " ") }));
        }
    }
    f.fact(
        "Check",
        &format!(
            "{}; {}{}{}",
            if check.missing_links() == 0 { "every link is made".to_string() } else { format!("{} still open in {}", plural(check.missing_links(), "link", "links"), plural(check.unconnected.len(), "net", "nets")) },
            if faults == 0 { "no faults".to_string() } else { format!("{}: {}", plural(faults, "fault", "faults"), kinds.join(", ")) },
            if check.count("dangling") > 0 { format!("; {}", plural(check.count("dangling"), "track end leads nowhere", "track ends lead nowhere")) } else { String::new() },
            if check.waiting > 0 { format!("; {} beside the board, not placed", plural(check.waiting, "part waits", "parts wait")) } else { String::new() },
        ),
    );
    if let (Some(first), Some(last)) = (points.first(), points.last()) {
        let day = |t: &str| t.chars().take(10).collect::<String>();
        let (from, to) = (day(&first.time), day(&last.time));
        let when = if from == to { format!("on {from}") } else { format!("from {from} to {to}") };
        f.fact("History", &format!("{} {when}; the last: #{} {}{}", plural(points.len(), "restore point", "restore points"), last.id, last.stage, if last.note.is_empty() { String::new() } else { format!(", {}", last.note) }));
    }
    f.fact("Notes", &format!("{} open, {} settled", plural(open.len(), "question", "questions"), settled));
    if !open.is_empty() {
        f.gap(1.5);
        f.line("Still open", 0.0, true, BLACK);
        f.gap(0.6);
        for n in &open {
            f.note(n);
        }
    }

    f.heading("Once it is made");
    if plan.is_empty() {
        f.line(unwritten, 0.0, false, RED);
    } else {
        f.telling(&plan);
    }

    f.heading("Manufacturing files");
    let own = file_name(sub.name, sub.rev);
    let files = listing(sub.fab_dir, &own);
    if files.is_empty() {
        f.line("Not made yet.", 0.0, false, DIM);
    } else {
        for l in &files {
            f.line(&plain(l), 0.0, false, BLACK);
        }
    }
    if let Some(fab) = sub.fab {
        f.gap(1.0);
        if fab.bom_lines > 0 {
            f.fact("Parts list", &format!("{}, {} placed by the fab", plural(fab.bom_lines, "line", "lines"), plural(fab.placed, "part", "parts")));
        }
        if !fab.no_part_number.is_empty() {
            f.fact("No part number", &fab.no_part_number.join(", "));
        }
        for w in &fab.warnings {
            f.fact("Warning", w);
        }
    }

    if !other.is_empty() {
        f.heading("Other notes");
        for n in &other {
            f.note(n);
        }
    }

    // The foot of every page, now that their number is known.
    let count = f.pages.len();
    let text = std::mem::take(&mut f.text);
    let foot = |i: usize| plain(&format!("{title}   board report   {}   page {} of {count}   PCBCraft {}", sub.date, i + 1, env!("CARGO_PKG_VERSION")));
    let pages: Vec<Vec<u8>> = f
        .pages
        .into_iter()
        .enumerate()
        .map(|(i, mut cv)| {
            cv.rgb(DIM);
            cv.text(&foot(i), Pt::new(EDGE, PAGE.1 - 8.0), 1.6, 1.45, 0.0, false, false);
            cv.out
        })
        .collect();

    let mut missing = Vec::new();
    if purpose.is_empty() {
        missing.push(("why the board exists", "purpose"));
    }
    if decisions.is_empty() {
        missing.push(("what was decided on the way, and why", "decision"));
    }
    if plan.is_empty() {
        missing.push(("what is done with the board once it is made", "plan"));
    }
    Ok(Made {
        pdf: proof::pdf(pages, PAGE.0, PAGE.1, &format!("{title} board report")),
        pages: count,
        text,
        told: vec![("purpose", purpose.len()), ("decision", decisions.len()), ("warn", warns.len()), ("measure", measures.len()), ("open", open.len()), ("plan", plan.len())],
        missing,
    })
}

/// The report written into `sub.fab_dir` under the board's name and revision.
pub fn write(board: &Board, path: &Path, sub: &Subject) -> Result<(PathBuf, Made), String> {
    let made = report(board, path, sub)?;
    std::fs::create_dir_all(sub.fab_dir).map_err(|e| format!("{}: {e}", sub.fab_dir.display()))?;
    let file = sub.fab_dir.join(file_name(sub.name, sub.rev));
    std::fs::write(&file, &made.pdf).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok((file, made))
}
