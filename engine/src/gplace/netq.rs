// SPDX-License-Identifier: Apache-2.0
//! A charge factor for each net (a trial, GitHub #34). With the charge on (`Run::charge`), two pins
//! of different nets push each other apart with the charge times the factors of both their nets:
//! a net with a factor above 1 gets more room round its pins, one with 0 pushes nothing.
//!
//! A file gives the factors, a net on a line:
//!
//!   NET FACTOR
//!
//! the net's name as the board has it, blanks, a number of 0 or more. The name ends at the last
//! blanks of the line, for a name may hold blanks itself. A net the file does not name has 1.
//! Empty lines count for nothing. `PCBCRAFT_GPLACE_NETQ=FILE` names the file (the option
//! `--net-charge`).
//!
//! The file is made by routing: `route --raise-open FILE` raises the factor of every net it left
//! open (`raised`), and the next `place --gpu --charge … --net-charge FILE` gives those nets room.

use crate::board::Board;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The file of the factors, when the environment names one.
pub const ENV: &str = "PCBCRAFT_GPLACE_NETQ";

/// What `route --raise-open` multiplies an open net's factor by, unless told another. Doubling
/// was too much on a large board: the parts pushed apart ran into others (GitHub #34).
pub const RAISE: f32 = 1.5;

/// A line as its net and its factor.
fn line_of(line: &str) -> Result<(&str, f32), String> {
    let (name, f) = line.rsplit_once(char::is_whitespace).ok_or("is not NET FACTOR")?;
    let f = f.parse::<f32>().ok().filter(|f| f.is_finite() && *f >= 0.0).ok_or_else(|| format!("has no factor of 0 or more ('{f}')"))?;
    Ok((name.trim_end(), f))
}

/// The factors a text gives, in its order. A line that is not a net and a number of 0 or more, or
/// names a net a second time, is refused by its number.
pub fn parse(text: &str) -> Result<Vec<(String, f32)>, String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (i, line) in text.lines().enumerate().map(|(i, l)| (i + 1, l.trim())).filter(|(_, l)| !l.is_empty()) {
        let (name, f) = line_of(line).map_err(|why| format!("line {i}: '{line}' {why}"))?;
        if !seen.insert(name) {
            return Err(format!("line {i}: '{line}' names {name} a second time"));
        }
        out.push((name.to_string(), f));
    }
    Ok(out)
}

/// The factors a file gives.
pub fn read(path: &Path) -> Result<Vec<(String, f32)>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&text).map_err(|e| format!("{}, {e}", path.display()))
}

/// The factors of the file the environment names; None when it names none.
pub fn from_env() -> Result<Option<Vec<(String, f32)>>, String> {
    match std::env::var_os(ENV).filter(|f| !f.is_empty()) {
        Some(f) => read(Path::new(&f)).map(Some),
        None => Ok(None),
    }
}

/// The factor of each of the board's nets: what the table says of it, or 1.
pub fn of_board(board: &Board, table: &[(String, f32)]) -> Vec<f32> {
    let want: HashMap<&str, f32> = table.iter().map(|(n, f)| (n.as_str(), *f)).collect();
    board.nets.iter().map(|n| want.get(n.as_str()).copied().unwrap_or(1.0)).collect()
}

/// The names in the table that are no nets of the board: a factor that changes nothing.
pub fn strangers<'a>(board: &Board, table: &'a [(String, f32)]) -> Vec<&'a str> {
    let nets: HashSet<&str> = board.nets.iter().map(|n| n.as_str()).collect();
    table.iter().map(|(n, _)| n.as_str()).filter(|n| !nets.contains(n)).collect()
}

/// The text with the factor of each of `nets` raised `by` times: the line of such a net is written
/// again, a net without a line gets one at the end (1 raised), and every other line stays as it
/// is. With it the largest factor the text then holds.
pub fn raised(text: &str, nets: &[&str], by: f32) -> Result<(String, f32), String> {
    let had: HashMap<String, f32> = parse(text)?.into_iter().collect();
    let up: HashSet<&str> = nets.iter().copied().collect();
    let mut out = String::new();
    let mut most = 0f32;
    for line in text.lines() {
        match line_of(line.trim()) {
            Ok((name, f)) if up.contains(name) => {
                most = most.max(f * by);
                out.push_str(&format!("{name} {}\n", f * by));
            }
            Ok((_, f)) => {
                most = most.max(f);
                out.push_str(line);
                out.push('\n');
            }
            Err(_) => out.push_str(&format!("{line}\n")),
        }
    }
    let mut seen = HashSet::new();
    for name in nets.iter().filter(|n| !had.contains_key(**n)) {
        if seen.insert(*name) {
            most = most.max(by);
            out.push_str(&format!("{name} {by}\n"));
        }
    }
    Ok((out, most))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A net's name ends at the last blanks of its line; nets not named have 1.
    #[test]
    fn a_text_gives_the_factors() {
        let t = parse("/CLK 1.5\n\nNet-(U1 pad 3)   2\n  GND\t0\n").unwrap();
        assert_eq!(t, vec![("/CLK".to_string(), 1.5), ("Net-(U1 pad 3)".to_string(), 2.0), ("GND".to_string(), 0.0)]);
        let text = crate::synth::board(&crate::synth::SynthParams { parts: 12, seed: 3, ..Default::default() });
        let (board, _) = crate::kicad::parse(&text).unwrap();
        let name = board.nets.iter().rfind(|n| !n.is_empty()).unwrap().clone();
        let table = vec![(name.clone(), 2.5), ("no such net".to_string(), 3.0)];
        let q = of_board(&board, &table);
        assert_eq!(q.len(), board.nets.len());
        assert_eq!(q.iter().filter(|f| **f != 1.0).count(), 1);
        assert_eq!(q[board.net_id(&name).unwrap()], 2.5);
        assert_eq!(strangers(&board, &table), vec!["no such net"]);
    }

    /// A line that is no net and number is refused, and the refusal names the line.
    #[test]
    fn a_bad_line_is_refused_by_its_number() {
        for (bad, line) in [("/CLK 1.5\n/DATA\n", 2), ("/CLK x\n", 1), ("\n\n/CLK -1\n", 3), ("/CLK inf\n", 1), ("/CLK NaN\n", 1), ("/A 1\n/B 2\n/A 3\n", 3)] {
            let e = parse(bad).unwrap_err();
            assert!(e.starts_with(&format!("line {line}: ")), "{bad:?}: {e}");
        }
        let dir = std::env::temp_dir().join(format!("pcbcraft-netq-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("q.txt");
        std::fs::write(&file, "/CLK 1.5\n/DATA much\n").unwrap();
        let e = read(&file).unwrap_err();
        assert!(e.contains("q.txt") && e.contains("line 2") && e.contains("/DATA much"), "{e}");
        assert!(read(&dir.join("none.txt")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Raising: the nets named go up, a new one starts from 1, the other lines stay as written.
    #[test]
    fn open_nets_are_raised_and_the_rest_left_alone() {
        let (text, most) = raised("/CLK 1.5\n/DATA   2.000\n", &["/CLK", "/NEW", "/NEW"], 1.5).unwrap();
        assert_eq!(text, "/CLK 2.25\n/DATA   2.000\n/NEW 1.5\n");
        assert_eq!(most, 2.25);
        let (text, most) = raised("", &["Net-(U1 pad 3)"], 2.0).unwrap();
        assert_eq!((text.as_str(), most), ("Net-(U1 pad 3) 2\n", 2.0));
        assert_eq!(parse(&text).unwrap(), vec![("Net-(U1 pad 3)".to_string(), 2.0)]);
        // Nothing open: the text as it was.
        assert_eq!(raised("/CLK 1.5\n", &[], 1.5).unwrap(), ("/CLK 1.5\n".to_string(), 1.5));
        assert!(raised("/CLK\n", &["/CLK"], 1.5).is_err());
    }
}
