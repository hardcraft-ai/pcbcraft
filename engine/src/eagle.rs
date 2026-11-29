// SPDX-License-Identifier: Apache-2.0
//! Boards drawn in Eagle. KiCad reads them, so the conversion is KiCad's own: its board editor's
//! library loads the Eagle file and saves a KiCad board with its project file beside it. What is
//! done here is telling an Eagle file from other files of the same ending, running that
//! conversion, and counting on both sides to see that everything came across.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long KiCad may take over one board.
const LIMIT: Duration = Duration::from_secs(180);

/// Is this an Eagle file of the kind KiCad reads (XML, Eagle 6 and later)?
pub fn is_eagle(path: &Path) -> bool {
    let mut head = [0u8; 2048];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    let head = String::from_utf8_lossy(&head[..n]);
    head.contains("<eagle") || head.contains("<!DOCTYPE eagle")
}

/// An Eagle file from before version 6: a binary form that KiCad does not read.
pub fn is_old_eagle(path: &Path) -> bool {
    let mut head = [0u8; 2];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && head[0] == 0x10 && matches!(head[1], 0x00 | 0x80)
}

/// What a board holds, counted the same way on both sides of a conversion.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Counts {
    pub parts: usize,
    pub nets: usize,
}

/// The parts and signals of an Eagle board, counted from its file. A hole drilled straight into
/// the board counts as a part: KiCad makes a footprint of each.
pub fn counts(board: &Path) -> Counts {
    let txt = std::fs::read_to_string(board).unwrap_or_default();
    let plain = txt.split_once("<plain>").and_then(|(_, rest)| rest.split_once("</plain>")).map(|(p, _)| p).unwrap_or("");
    Counts { parts: txt.matches("<element ").count() + plain.matches("<hole ").count(), nets: txt.matches("<signal ").count() }
}

#[derive(Clone, Debug, Default)]
pub struct Conversion {
    /// The KiCad that did the work.
    pub tool: String,
    pub eagle: Counts,
    pub kicad: Counts,
    pub tracks: usize,
    pub zones: usize,
    /// Drawings from Eagle layers KiCad has no counterpart for, put on the layer Eco2.User.
    pub stray: usize,
}

// The Eagle reader asks for things only a running application has, so one is made first.
// Drawings on Eagle layers that KiCad has no counterpart for (test marks, measures) come out of
// the reader on no layer at all, and a board saved like that KiCad itself refuses to open again:
// they are put on a spare user layer instead. The zones are poured, as they were in Eagle: a
// ground pour is part of what connects the board. The saved board is read back to make sure it
// opens.
// A file that is not whole, or holds no board, is turned away before KiCad sees it: KiCad's
// reader does not report such a file, it falls over.
const CONVERT: &str = "import sys
try:
    import xml.etree.ElementTree as ET
    root = ET.parse(sys.argv[1]).getroot()
except Exception as e:
    print('failed the file is broken or cut short (' + str(e) + ')')
    sys.exit(0)
if root.tag != 'eagle' or root.find('drawing/board') is None:
    print('failed the file holds no board: it is an Eagle schematic or library under the name of a board')
    sys.exit(0)
import pcbnew
try:
    import wx
    app = wx.App(False)
except Exception:
    pass
mgr = getattr(pcbnew, 'PCB_IO_MGR', None) or pcbnew.IO_MGR
b = pcbnew.LoadBoard(sys.argv[1], mgr.EAGLE)
spare = pcbnew.Eco2_User
stray = 0
def fix(item):
    global stray
    try:
        if item.GetLayer() < 0:
            item.SetLayer(spare)
            stray += 1
    except Exception:
        pass
for d in b.GetDrawings():
    fix(d)
for f in b.GetFootprints():
    for g in f.GraphicalItems():
        fix(g)
    for fld in f.GetFields():
        fix(fld)
if stray:
    on = b.GetEnabledLayers()
    on.AddLayer(spare)
    b.SetEnabledLayers(on)
try:
    pcbnew.ZONE_FILLER(b).Fill(b.Zones())
except Exception:
    pass
pcbnew.SaveBoard(sys.argv[2], b)
back = pcbnew.LoadBoard(sys.argv[2])
print('converted', len(b.GetFootprints()), b.GetNetCount() - 1, len(b.GetTracks()), b.GetAreaCount(), stray, 1 if back else 0, pcbnew.GetBuildVersion())
";

/// Convert an Eagle board to a KiCad board with KiCad's own reader. KiCad writes the project
/// file, with the design rules it found in the Eagle board, next to the new board.
pub fn convert(eagle_board: &Path, out: &Path) -> Result<Conversion, String> {
    if !is_eagle(eagle_board) {
        return Err(format!("{} is not an Eagle board KiCad can read: boards older than Eagle 6 must be opened in Eagle and saved again first", eagle_board.display()));
    }
    let py = crate::fab::kicad_python().ok_or("KiCad's Python was not found: an Eagle board is converted by KiCad, which must be installed")?;
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    // What KiCad prints goes to files, and the run has a time limit: a reader that falls over or
    // waits for an answer nobody gives must not take the take-in with it.
    let tag = format!("pcbcraft-eagle-{}", std::process::id());
    let (out_file, err_file) = (std::env::temp_dir().join(format!("{tag}.out")), std::env::temp_dir().join(format!("{tag}.err")));
    let sink = |f: &Path| std::fs::File::create(f).map_err(|e| format!("{}: {e}", f.display()));
    let mut child = Command::new(py).args(["-c", CONVERT]).arg(eagle_board).arg(out).stdin(Stdio::null()).stdout(sink(&out_file)?).stderr(sink(&err_file)?).spawn().map_err(|e| e.to_string())?;
    let started = Instant::now();
    let finished = loop {
        match child.try_wait() {
            Ok(Some(_)) => break true,
            Ok(None) if started.elapsed() > LIMIT => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let text = std::fs::read_to_string(&out_file).unwrap_or_default();
    // The last thing said on the way down, past the chatter of the window system.
    let last = std::fs::read_to_string(&err_file).unwrap_or_default().lines().rev().find(|l| !l.trim().is_empty() && !["Debug:", "IMK", "assert"].iter().any(|n| l.contains(n))).unwrap_or("").trim().to_string();
    let _ = (std::fs::remove_file(&out_file), std::fs::remove_file(&err_file));
    let gone = |why: String| {
        let _ = std::fs::remove_file(out);
        let _ = std::fs::remove_file(out.with_extension("kicad_pro"));
        let _ = std::fs::remove_file(out.with_extension("kicad_prl"));
        Err(format!("{} cannot be converted: {why}", eagle_board.display()))
    };
    if !finished {
        return gone(format!("KiCad did not finish reading it in {} s", LIMIT.as_secs()));
    }
    if let Some(why) = text.lines().find_map(|l| l.strip_prefix("failed ")) {
        return gone(why.to_string());
    }
    let line = text.lines().find_map(|l| l.strip_prefix("converted "));
    let (Some(line), true) = (line, out.exists()) else {
        return gone(if last.is_empty() { "KiCad's reader stopped on it without saying why; the file is likely damaged".to_string() } else { format!("KiCad's reader stopped on it ({last})") });
    };
    let mut it = line.split_whitespace();
    let mut num = || it.next().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
    let kicad = Counts { parts: num(), nets: num() };
    let (tracks, zones, stray, opens) = (num(), num(), num(), num());
    let tool = format!("KiCad {}", it.collect::<Vec<_>>().join(" "));
    if opens == 0 {
        return gone("KiCad converted it but cannot open its own result".into());
    }
    if kicad.parts == 0 && tracks == 0 {
        return gone("the board in it is empty: no parts and no tracks".into());
    }
    // KiCad leaves the state of its own windows beside the board; that is nobody's design.
    let _ = std::fs::remove_file(out.with_extension("kicad_prl"));
    Ok(Conversion { tool, eagle: counts(eagle_board), kicad, tracks, zones, stray })
}
