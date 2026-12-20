// SPDX-License-Identifier: Apache-2.0

use super::*;

/// A corridor kept by name with its project (PCB-434): the words of the `route --link …
/// --corridor …` run that laid it, so that a whole routing of the board lays it again first.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub name: String,
    pub args: Vec<String>,
}

/// Where a board's corridors are kept: beside it.
pub fn saved_file(board: &std::path::Path) -> std::path::PathBuf {
    board.with_extension("corridors.json")
}

/// The corridors kept for a board, in the order they were named.
pub fn saved(board: &std::path::Path) -> Result<Vec<Saved>, String> {
    let f = saved_file(board);
    let Ok(text) = std::fs::read_to_string(&f) else { return Ok(Vec::new()) };
    let j = crate::json::Json::parse(&text).map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(j.get("corridors")
        .map(|c| c.as_arr())
        .unwrap_or(&[])
        .iter()
        .filter_map(|c| Some(Saved { name: c.get("name")?.as_str()?.to_string(), args: c.get("args")?.as_arr().iter().filter_map(|w| w.as_str().map(String::from)).collect() }))
        .collect())
}

/// Write the corridors kept for a board; none left: the file goes.
pub fn save(board: &std::path::Path, list: &[Saved]) -> Result<(), String> {
    use crate::json::Json;
    let f = saved_file(board);
    if list.is_empty() {
        let _ = std::fs::remove_file(&f);
        return Ok(());
    }
    let j = Json::obj(vec![("corridors", Json::Arr(list.iter().map(|c| Json::obj(vec![("name", c.name.as_str().into()), ("args", Json::Arr(c.args.iter().map(|w| w.as_str().into()).collect()))])).collect()))]);
    std::fs::write(&f, j.pretty() + "\n").map_err(|e| format!("{}: {e}", f.display()))
}

/// Keep a corridor by name, in place of one of that name.
pub fn keep(board: &std::path::Path, c: Saved) -> Result<bool, String> {
    let mut list = saved(board)?;
    let had = match list.iter_mut().find(|x| x.name == c.name) {
        Some(x) => {
            *x = c;
            true
        }
        None => {
            list.push(c);
            false
        }
    };
    save(board, &list)?;
    Ok(had)
}

/// The nets a kept corridor's run named with `--link`.
pub fn link_words(args: &[String]) -> Vec<String> {
    args.windows(2).filter(|w| w[0] == "--link" || w[0] == "--pair").flat_map(|w| w[1].split(',').map(|s| s.trim().to_string()).collect::<Vec<_>>()).filter(|s| !s.is_empty()).collect()
}

/// A kept corridor as it is drawn: its path and the width of its strip, mm (the width given, or
/// twice the bundle's as a routing takes it). None when its words no longer read.
pub fn drawn(b: &Board, c: &Saved) -> Option<(Vec<Pt>, f64)> {
    let at = |flag: &str| c.args.iter().position(|w| w == flag).and_then(|i| c.args.get(i + 1));
    let path = parse(at("--corridor")?).ok()?;
    let width = match at("--corridor-width").and_then(|w| w.parse::<f64>().ok()) {
        Some(w) => w,
        None => {
            let nets = crate::link::nets_named(b, &link_words(&c.args)).ok()?;
            walls(b, &nets, &path, None).ok()?.width
        }
    };
    Some((path, width))
}

/// The strips the corridors kept for a board hold for their bundles, as fences for a run of other
/// nets: tracks and vias of those nets stay out of each strip, a bundle wide along its path, on
/// the layers the corridor was given (PCB-477). A corridor that shares a net with `nets` holds
/// nothing for this run. Each with the corridor's name.
pub fn reserved(b: &Board, kept: &[Saved], nets: &[usize]) -> Vec<(String, Vec<crate::board::Keepout>)> {
    let mut out = Vec::new();
    for c in kept {
        let Ok(own) = crate::link::nets_named(b, &link_words(&c.args)) else { continue };
        if own.is_empty() || own.iter().any(|n| nets.contains(n)) {
            continue;
        }
        let at = |flag: &str| c.args.iter().position(|w| w == flag).and_then(|i| c.args.get(i + 1));
        let Some(Ok(path)) = at("--corridor").map(|s| parse(s)) else { continue };
        let layers = match at("--on") {
            Some(on) => match crate::link::on_layers(b, on) {
                Ok(l) => l,
                Err(_) => continue,
            },
            None => b.all_layers(),
        };
        let h = bundle_width(b, &own) / 2.0;
        // In a ball field the lines go each its own way to its ball, not as a bundle: the strip is
        // held from the field's edge, as the corridor lays it.
        let (path, _, _) = out_of_fields(b, &path, 0.8, h);
        if path.len() < 2 {
            continue;
        }
        let fence = |poly: Vec<Pt>| crate::board::Keepout { poly, layers, no_tracks: true, no_vias: true, no_pour: false, no_parts: false };
        let mut f: Vec<crate::board::Keepout> = Vec::new();
        for w in path.windows(2) {
            let d = w[1] - w[0];
            if d.len() < 1e-9 {
                continue;
            }
            let n = Pt::new(-d.y, d.x) * (h / d.len());
            f.push(fence(turned(vec![w[0] + n, w[1] + n, w[1] - n, w[0] - n])));
        }
        // The bends: a round joint where two legs meet (the ends are left to the pads).
        let r = h / (std::f64::consts::PI / JOINT as f64).cos();
        for &p in &path[1..path.len() - 1] {
            f.push(fence(turned((0..JOINT).map(|k| p + crate::geom::rot(Pt::new(r, 0.0), 360.0 * k as f64 / JOINT as f64)).collect())));
        }
        out.push((c.name.clone(), f));
    }
    out
}
