// SPDX-License-Identifier: Apache-2.0
//! A changed schematic taken into a board that is placed and routed already, as KiCad's "Update
//! PCB from Schematic" does, but as a command: what differs is listed in the board's terms (a
//! value, a footprint, a pad's net, a net renamed, a part new or gone), then written, and only the
//! copper that ended in a changed pad is taken up, with what is left of its way and leads nowhere,
//! and the copper of a net that no longer joins two pads. Those nets are left open for `route --link`.

use crate::board::{Board, NO_NET};
use crate::drc;
use crate::import;
use crate::kicad::{self, Doc};
use crate::rng::Rng;
use crate::sexpr::Sx;
use std::collections::HashMap;
use std::path::Path;

/// One difference between the schematic and the board.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Value { part: String, from: String, to: String },
    Footprint { part: String, from: String, to: String },
    /// A pad onto another net; an empty name is no net.
    PadNet { part: String, pad: String, from: String, to: String },
    /// Most pads of a net go to one new name that the board does not have: the net is renamed and
    /// its copper stays. The pads that do not go along are changes of their own.
    Rename { from: String, to: String },
    Added { part: String, footprint: String },
    Removed { part: String },
    /// What the symbol says of fitting the part: `dnp` (not fitted) comes and goes with the
    /// symbol, `exclude_from_bom` only comes (a footprint may keep itself out of the bill of
    /// materials on its own: a test point, a hole).
    Attr { part: String, attr: &'static str, on: bool },
    /// The symbol moved to another sheet: the footprint's link to it (path, sheet name and file)
    /// follows. Its place and copper stay.
    Sheet { part: String, from: String, to: String },
}

impl Change {
    pub fn line(&self) -> String {
        let none = |n: &str| if n.is_empty() { "no net".to_string() } else { n.to_string() };
        match self {
            Change::Value { part, from, to } => format!("value      {part}: {from} → {to}"),
            Change::Footprint { part, from, to } => format!("footprint  {part}: {from} → {to}"),
            Change::PadNet { part, pad, from, to } => format!("pad net    {part}.{pad}: {} → {}", none(from), none(to)),
            Change::Rename { from, to } => format!("net name   {from} → {to} (its copper stays)"),
            Change::Added { part, footprint } => format!("new part   {part} ({footprint}): beside the board, to be placed"),
            Change::Removed { part } => format!("gone       {part}: no symbol has it any more"),
            Change::Attr { part, attr: "dnp", on: true } => format!("not fitted {part}: the symbol says it is not populated (out of the BOM and the placement list)"),
            Change::Attr { part, attr: "dnp", .. } => format!("fitted     {part}: the symbol no longer says it is not populated"),
            Change::Attr { part, attr, .. } => format!("off BOM    {part}: the symbol is kept out of the bill of materials ({attr})"),
            Change::Sheet { part, from, to } => format!("sheet      {part}: {from} → {to} (its place and copper stay)"),
        }
    }
}

/// What the schematic says of one part.
struct Symbol {
    value: String,
    footprint: String,
    comp: Sx,
}

/// What was found, and what could not be done.
#[derive(Default, Debug)]
pub struct Plan {
    pub changes: Vec<Change>,
    /// Said, not done: a footprint not in the libraries, a part on the back to exchange, a part
    /// without a symbol that has no nets (kept, as a hole or a logo is).
    pub notes: Vec<String>,
    /// Changes that could not be written (a footprint in no library, a part on the back): the
    /// part stays as it was, and so does its copper.
    pub skipped: Vec<Change>,
    /// Of the renamed nets, the old names the schematic still has for another net.
    pub living: Vec<String>,
}

/// What writing the plan did to the copper.
#[derive(Default, Debug)]
pub struct Done {
    pub tracks: usize,
    pub vias: usize,
    /// The nets left with links open, by name, for `route --link`.
    pub open: Vec<String>,
}

fn symbols(netlist: &Sx) -> (HashMap<String, Symbol>, HashMap<(String, String), String>) {
    let mut syms = HashMap::new();
    for comp in netlist.child("components").map(|c| c.children("comp").collect::<Vec<_>>()).unwrap_or_default() {
        let r = comp.child("ref").and_then(|x| x.text(1)).unwrap_or("").to_string();
        if r.is_empty() || r.starts_with('#') {
            continue;
        }
        let value = comp.child("value").and_then(|x| x.text(1)).unwrap_or("").to_string();
        let footprint = comp.child("footprint").and_then(|x| x.text(1)).unwrap_or("").to_string();
        syms.insert(r, Symbol { value, footprint, comp: comp.clone() });
    }
    let mut pins = HashMap::new();
    if let Some(nets) = netlist.child("nets") {
        for n in nets.children("net") {
            let name = n.child("name").and_then(|x| x.text(1)).unwrap_or("").to_string();
            for node in n.children("node") {
                if let (Some(r), Some(p)) = (node.child("ref").and_then(|x| x.text(1)), node.child("pin").and_then(|x| x.text(1))) {
                    pins.insert((r.to_string(), p.to_string()), name.clone());
                }
            }
        }
    }
    (syms, pins)
}

/// What differs between the schematic's netlist and the board.
pub fn plan(board: &Board, netlist: &Sx) -> Plan {
    let (syms, pins) = symbols(netlist);
    let mut p = Plan::default();
    let mut pad_changes: Vec<Change> = Vec::new();
    for part in &board.parts {
        let r = &part.refdes;
        let Some(s) = syms.get(r) else {
            if part.has_attr("board_only") || part.refdes.is_empty() {
                continue;
            }
            if part.pads.iter().any(|pd| pd.net != NO_NET) {
                p.changes.push(Change::Removed { part: r.clone() });
            } else {
                p.notes.push(format!("{r} has no symbol and no nets: kept (mark it board only in KiCad to say so)"));
            }
            continue;
        };
        let sheet = s.comp.child("sheetpath").and_then(|x| x.child("names")).and_then(|t| t.text(1)).unwrap_or("/");
        if !part.sheet.is_empty() && part.sheet != sheet {
            p.changes.push(Change::Sheet { part: r.clone(), from: part.sheet.clone(), to: sheet.to_string() });
        }
        if s.value != part.value {
            p.changes.push(Change::Value { part: r.clone(), from: part.value.clone(), to: s.value.clone() });
        }
        let says = |n: &str| s.comp.children("property").any(|x| x.child("name").and_then(|v| v.text(1)) == Some(n));
        if says("dnp") != part.has_attr("dnp") {
            p.changes.push(Change::Attr { part: r.clone(), attr: "dnp", on: says("dnp") });
        }
        if says("exclude_from_bom") && !part.has_attr("exclude_from_bom") {
            p.changes.push(Change::Attr { part: r.clone(), attr: "exclude_from_bom", on: true });
        }
        if !s.footprint.is_empty() && s.footprint != part.footprint {
            p.changes.push(Change::Footprint { part: r.clone(), from: part.footprint.clone(), to: s.footprint.clone() });
            // Its pads are the new footprint's, netted from the schematic as it is put in.
            continue;
        }
        for pd in &part.pads {
            if pd.name.is_empty() {
                continue;
            }
            let want = pins.get(&(r.clone(), pd.name.clone())).cloned().unwrap_or_default();
            let have = board.net_name(pd.net).to_string();
            if want != have {
                pad_changes.push(Change::PadNet { part: r.clone(), pad: pd.name.clone(), from: have, to: want });
            }
        }
    }
    // A net most of whose pads go to one new name the board does not have is renamed: a rail that
    // got another name while one pin left it is still that rail, and its copper stays (PCB-545).
    // Each pad has a say by what the schematic wants of it, those of an exchanged footprint too.
    let mut says: Vec<HashMap<&str, usize>> = vec![HashMap::new(); board.nets.len()];
    for part in board.parts.iter().filter(|q| syms.contains_key(&q.refdes)) {
        for pd in part.pads.iter().filter(|pd| !pd.name.is_empty() && pd.net != NO_NET) {
            let want = pins.get(&(part.refdes.clone(), pd.name.clone())).map(String::as_str).unwrap_or("");
            if let Some(v) = says.get_mut(pd.net) {
                *v.entry(want).or_default() += 1;
            }
        }
    }
    // A name the table still holds, with nothing on it, is free to take.
    let used = |n: usize| board.parts.iter().any(|q| q.pads.iter().any(|d| d.net == n)) || board.tracks.iter().any(|t| t.net == n) || board.vias.iter().any(|v| v.net == n) || board.zones.iter().any(|z| z.net == n);
    let mut wishes: Vec<(usize, usize, &str)> = Vec::new(); // (pads, net, new name)
    for (net, votes) in says.iter().enumerate().skip(1) {
        let all: usize = votes.values().sum();
        let Some((&to, &n)) = votes.iter().find(|(_, n)| 2 * **n > all) else { continue };
        if !to.is_empty() && to != board.net_name(net) && !board.net_id(to).is_some_and(used) {
            wishes.push((n, net, to));
        }
    }
    // Two nets that become one: the larger keeps its copper under the new name.
    wishes.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut renamed: Vec<(String, String)> = Vec::new();
    for (_, net, to) in wishes {
        if !renamed.iter().any(|x| x.1 == to) {
            renamed.push((board.net_name(net).to_string(), to.to_string()));
        }
    }
    renamed.sort_by_key(|x| board.net_id(&x.0));
    pad_changes.retain(|c| !matches!(c, Change::PadNet { from, to, .. } if renamed.iter().any(|x| &x.0 == from && &x.1 == to)));
    for c in pad_changes.iter_mut() {
        if let Change::PadNet { from, .. } = c {
            if let Some(x) = renamed.iter().find(|x| &x.0 == from) {
                *from = x.1.clone();
            }
        }
    }
    // The pads that stay on the old name leave the renamed net.
    let exchanged: Vec<&String> = p.changes.iter().filter_map(|c| if let Change::Footprint { part, .. } = c { Some(part) } else { None }).collect();
    for part in board.parts.iter().filter(|q| syms.contains_key(&q.refdes) && !exchanged.contains(&&q.refdes)) {
        for pd in part.pads.iter().filter(|pd| !pd.name.is_empty()) {
            let have = board.net_name(pd.net);
            if let Some(x) = renamed.iter().find(|x| x.0 == have) {
                if pins.get(&(part.refdes.clone(), pd.name.clone())).is_some_and(|w| w == have) {
                    pad_changes.push(Change::PadNet { part: part.refdes.clone(), pad: pd.name.clone(), from: x.1.clone(), to: have.to_string() });
                }
            }
        }
    }
    p.living = renamed.iter().map(|x| x.0.clone()).filter(|from| pins.values().any(|n| n == from)).collect();
    p.changes.extend(renamed.into_iter().map(|(from, to)| Change::Rename { from, to }));
    p.changes.extend(pad_changes);
    let mut new: Vec<&String> = syms.keys().filter(|r| !board.parts.iter().any(|q| &q.refdes == *r)).collect();
    new.sort();
    for r in new {
        let s = &syms[r];
        if s.footprint.is_empty() {
            p.notes.push(format!("{r}: the symbol has no footprint, left out"));
        } else {
            p.changes.push(Change::Added { part: r.clone(), footprint: s.footprint.clone() });
            // What its symbol says of fitting comes with it, not at the next update.
            for attr in ["dnp", "exclude_from_bom"] {
                if s.comp.children("property").any(|x| x.child("name").and_then(|v| v.text(1)) == Some(attr)) {
                    p.changes.push(Change::Attr { part: r.clone(), attr, on: true });
                }
            }
        }
    }
    p
}

/// The number of a net in the document's table, added at the end when the table has none by
/// that name.
fn net_number(root: &mut Sx, name: &str) -> f64 {
    if let Some(n) = root.children("net").find(|n| n.text(2) == Some(name)).and_then(|n| n.f64(1)) {
        return n;
    }
    let next = root.children("net").filter_map(|n| n.f64(1)).fold(0.0, f64::max) + 1.0;
    if let Some(items) = root.items_mut() {
        let at = items.iter().rposition(|c| c.head() == "net").map_or(items.len(), |i| i + 1);
        items.insert(at, Sx::list("net", vec![Sx::num(next), Sx::str(name)]));
    }
    next
}

fn set_pad_net(pad: &mut Sx, net: Option<(f64, &str)>) {
    if let Some(list) = pad.items_mut() {
        list.retain(|x| x.head() != "net");
        if let Some((n, name)) = net {
            list.push(Sx::list("net", vec![Sx::num(n), Sx::str(name)]));
        }
    }
}

fn reference(fp: &Sx) -> Option<&str> {
    fp.children("property").find(|p| p.text(1) == Some("Reference")).and_then(|p| p.text(2)).or_else(|| fp.children("fp_text").find(|t| t.text(1) == Some("reference")).and_then(|t| t.text(2)))
}

/// Write the plan into the document of the board at `path` (its project folder for the
/// footprint libraries). The changed pads' copper is not touched here: `take_up` does that on the
/// board read again.
pub fn write(doc: &mut Doc, board: &Board, plan: &mut Plan, netlist: &Sx, path: &Path) -> Result<(), String> {
    let (syms, pins) = symbols(netlist);
    let libs = import::library_dirs(path.parent().unwrap_or(Path::new("")));
    let mut rng = Rng::new(0x5550_4454);
    let bb = board.bbox();
    let mut beside = 0usize;
    let mut notes = Vec::new();
    let mut skipped: Vec<Change> = Vec::new();
    let changes = plan.changes.clone();
    // Renames first, in the table and on every pad: tracks and vias carry the number only.
    for c in &changes {
        if let Change::Rename { from, to } = c {
            fn rename(node: &mut Sx, from: &str, to: &str) {
                if node.head() == "net" && node.text(2) == Some(from) {
                    if let Some(v) = node.items_mut() {
                        v[2] = Sx::str(to);
                    }
                    return;
                }
                if node.head() == "net_name" && node.text(1) == Some(from) {
                    if let Some(v) = node.items_mut() {
                        v[1] = Sx::str(to);
                    }
                    return;
                }
                if let Some(v) = node.items_mut() {
                    for c in v.iter_mut() {
                        rename(c, from, to);
                    }
                }
            }
            // The new name may stand in the table with nothing on it.
            if let Some(v) = doc.root.items_mut() {
                v.retain(|n| !(n.head() == "net" && n.text(2) == Some(to.as_str())));
            }
            rename(&mut doc.root, from, to);
        }
    }
    for c in &changes {
        match c {
            Change::PadNet { part, pad, to, .. } => {
                let num = if to.is_empty() { None } else { Some(net_number(&mut doc.root, to)) };
                let items = doc.root.items_mut().ok_or("bad board file")?;
                if let Some(fp) = items.iter_mut().find(|f| f.head() == "footprint" && reference(f) == Some(part.as_str())) {
                    if let Some(v) = fp.items_mut() {
                        for pd in v.iter_mut().filter(|x| x.head() == "pad" && x.text(1) == Some(pad.as_str())) {
                            set_pad_net(pd, num.map(|n| (n, to.as_str())));
                        }
                    }
                }
            }
            Change::Footprint { part, to, .. } => {
                let Some(lib) = import::find_footprint(to, &libs) else {
                    notes.push(format!("{part}: footprint {to} is in no library found: kept as it was, its copper too"));
                    skipped.push(c.clone());
                    continue;
                };
                let i = board.parts.iter().position(|q| &q.refdes == part).ok_or("part gone")?;
                if board.parts[i].back {
                    notes.push(format!("{part} is on the back: its footprint is exchanged in KiCad (or flip it to the front first)"));
                    skipped.push(c.clone());
                    continue;
                }
                let items = doc.root.items_mut().ok_or("bad board file")?;
                let Some(k) = items.iter().position(|f| f.head() == "footprint" && reference(f) == Some(part.as_str())) else { continue };
                let mut new = import::exchange_footprint(&items[k], lib, to);
                // Its pads' nets as the schematic says, by the new footprint's pad numbers.
                let wanted: Vec<(String, String)> = new.children("pad").filter_map(|pd| pd.text(1).map(|n| (n.to_string(), pins.get(&(part.clone(), n.to_string())).cloned().unwrap_or_default()))).collect();
                let numbers: Vec<Option<f64>> = wanted.iter().map(|(_, net)| if net.is_empty() { None } else { Some(net_number(&mut doc.root, net)) }).collect();
                if let Some(v) = new.items_mut() {
                    let mut k2 = 0;
                    for pd in v.iter_mut().filter(|x| x.head() == "pad") {
                        if pd.text(1).is_some() {
                            let net = &wanted[k2].1;
                            set_pad_net(pd, numbers[k2].map(|n| (n, net.as_str())));
                            k2 += 1;
                        }
                    }
                }
                // Looked for again: a net new to the table stands before the footprints and moved it.
                let items = doc.root.items_mut().ok_or("bad board file")?;
                let Some(k) = items.iter().position(|f| f.head() == "footprint" && reference(f) == Some(part.as_str())) else { continue };
                items[k] = new;
            }
            Change::Removed { part } => {
                let items = doc.root.items_mut().ok_or("bad board file")?;
                items.retain(|f| !(f.head() == "footprint" && reference(f) == Some(part.as_str())));
            }
            Change::Added { part, footprint } => {
                let Some(mut fp) = import::find_footprint(footprint, &libs) else {
                    notes.push(format!("{part}: footprint {footprint} is in no library found: not added"));
                    skipped.push(c.clone());
                    continue;
                };
                let s = &syms[part];
                // Beside the board on the right, in a column, for the placer or the person.
                let (x, y) = (bb.hi.x + 8.0 + 8.0 * (beside / 12) as f64, bb.lo.y + 6.0 * (beside % 12) as f64);
                beside += 1;
                import::zones_onto_board(&mut fp, x, y, 0.0);
                let pad_nets: Vec<(String, Option<f64>)> = fp
                    .children("pad")
                    .map(|pd| {
                        let net = pd.text(1).and_then(|n| pins.get(&(part.clone(), n.to_string()))).cloned().unwrap_or_default();
                        let num = if net.is_empty() { None } else { Some(net_number(&mut doc.root, &net)) };
                        (net, num)
                    })
                    .collect();
                let v = fp.items_mut().ok_or("bad footprint file")?;
                v[0] = Sx::atom("footprint");
                v[1] = Sx::str(footprint.clone());
                v.retain(|c| !matches!(c.head(), "version" | "generator" | "generator_version" | "at" | "uuid" | "path" | "sheetname" | "sheetfile"));
                let after = v.iter().position(|c| c.head() == "layer").map(|i| i + 1).unwrap_or(2);
                v.insert(after, Sx::list("at", vec![Sx::num(x), Sx::num(y)]));
                v.insert(after, Sx::list("uuid", vec![Sx::str(rng.uuid())]));
                let mut k2 = 0;
                for c in v.iter_mut() {
                    match c.head() {
                        "property" => {
                            let new = match c.text(1) {
                                Some("Reference") => Some(part.clone()),
                                Some("Value") => Some(s.value.clone()),
                                _ => None,
                            };
                            if let (Some(val), Some(list)) = (new, c.items_mut()) {
                                list[2] = Sx::str(val);
                            }
                        }
                        "fp_text" => {
                            let new = match c.text(1) {
                                Some("reference") => Some(part.clone()),
                                Some("value") => Some(s.value.clone()),
                                _ => None,
                            };
                            if let (Some(val), Some(list)) = (new, c.items_mut()) {
                                list[2] = Sx::str(val);
                            }
                        }
                        "pad" => {
                            let (net, num) = &pad_nets[k2];
                            set_pad_net(c, num.map(|n| (n, net.as_str())));
                            k2 += 1;
                        }
                        _ => {}
                    }
                }
                let sheet = s.comp.child("sheetpath");
                let stamps = sheet.and_then(|x| x.child("tstamps")).and_then(|t| t.text(1)).unwrap_or("/");
                let stamp = s.comp.child("tstamps").and_then(|t| t.text(1)).unwrap_or("");
                v.push(Sx::list("path", vec![Sx::str(format!("{stamps}{stamp}"))]));
                v.push(Sx::list("sheetname", vec![Sx::str(sheet.and_then(|x| x.child("names")).and_then(|t| t.text(1)).unwrap_or("/"))]));
                let items = doc.root.items_mut().ok_or("bad board file")?;
                let at = items.iter().rposition(|c| c.head() == "footprint").map_or(items.len(), |i| i + 1);
                items.insert(at, fp);
            }
            Change::Sheet { part, to, .. } => {
                let s = &syms[part];
                let stamps = s.comp.child("sheetpath").and_then(|x| x.child("tstamps")).and_then(|t| t.text(1)).unwrap_or("/");
                let stamp = s.comp.child("tstamps").and_then(|t| t.text(1)).unwrap_or("");
                let file = s.comp.children("property").find(|x| x.child("name").and_then(|v| v.text(1)) == Some("Sheetfile")).and_then(|x| x.child("value")).and_then(|v| v.text(1)).map(String::from);
                let items = doc.root.items_mut().ok_or("bad board file")?;
                let Some(v) = items.iter_mut().find(|f| f.head() == "footprint" && reference(f) == Some(part.as_str())).and_then(|f| f.items_mut()) else { continue };
                let mut set = |head: &str, val: String| match v.iter_mut().find(|x| x.head() == head).and_then(|x| x.items_mut()) {
                    Some(list) => list[1] = Sx::str(val),
                    None => {
                        let at = v.iter().position(|x| matches!(x.head(), "attr" | "property" | "pad" | "fp_line" | "fp_text" | "model")).unwrap_or(v.len());
                        v.insert(at, Sx::list(head, vec![Sx::str(val)]));
                    }
                };
                if !stamp.is_empty() {
                    set("path", format!("{stamps}{stamp}"));
                }
                set("sheetname", to.clone());
                if let Some(f) = file {
                    set("sheetfile", f);
                }
            }
            Change::Value { .. } | Change::Rename { .. } | Change::Attr { .. } => {}
        }
    }
    // What the symbols say of fitting, last: a footprint exchanged above gets it too.
    for c in &changes {
        let Change::Attr { part, attr, on } = c else { continue };
        let items = doc.root.items_mut().ok_or("bad board file")?;
        let Some(v) = items.iter_mut().find(|f| f.head() == "footprint" && reference(f) == Some(part.as_str())).and_then(|f| f.items_mut()) else {
            // A new part that could not be added: what its symbol says waits with it.
            skipped.push(c.clone());
            continue;
        };
        match v.iter_mut().find(|x| x.head() == "attr").and_then(|x| x.items_mut()) {
            Some(list) => {
                list.retain(|x| !matches!(x, Sx::Atom(a) if a == attr));
                if *on {
                    list.push(Sx::atom(*attr));
                }
            }
            None if *on => {
                // Where KiCad writes it: before the first pad or drawing of the footprint.
                let at = v.iter().position(|x| matches!(x.head(), "pad" | "fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_poly" | "fp_text" | "zone" | "model")).unwrap_or(v.len());
                v.insert(at, Sx::list("attr", vec![Sx::atom(*attr)]));
            }
            None => {}
        }
    }
    plan.notes.extend(notes);
    // What was not written is not taken as done: its copper stays.
    plan.changes.retain(|c| !skipped.contains(c));
    plan.skipped = skipped;
    Ok(())
}

/// Take up the copper of `now` (the board read again after `write`) that ended in a pad the plan
/// changed, as the pads stood on `before`, and the stubs left of those nets. Returns what went
/// and the nets now open.
pub fn take_up(before: &Board, now: &mut Board, plan: &Plan) -> Done {
    let pads = before.abs_pads();
    let whole: Vec<&str> = plan
        .changes
        .iter()
        .filter_map(|c| match c {
            Change::Footprint { part, .. } | Change::Removed { part } => Some(part.as_str()),
            _ => None,
        })
        .collect();
    let mut nets: Vec<String> = Vec::new();
    let hit: Vec<&crate::board::AbsPad> = pads
        .iter()
        .filter(|ap| {
            let part = &before.parts[ap.part];
            let pad = &part.pads[ap.pad].name;
            whole.contains(&part.refdes.as_str()) || plan.changes.iter().any(|c| matches!(c, Change::PadNet { part: p, pad: n, .. } if p == &part.refdes && n == pad))
        })
        .collect();
    for ap in &hit {
        // By the name its copper has now.
        let name = before.net_name(ap.net);
        nets.push(plan.changes.iter().find_map(|c| if let Change::Rename { from, to } = c { (from == name).then(|| to.clone()) } else { None }).unwrap_or(name.to_string()));
    }
    for c in &plan.changes {
        if let Change::PadNet { to, .. } = c {
            nets.push(to.clone());
        }
    }
    let mut done = Done::default();
    let (before_tracks, before_vias) = (now.tracks.len(), now.vias.len());
    let ids: Vec<usize> = nets.iter().filter(|n| !n.is_empty()).filter_map(|n| now.net_id(n)).collect();
    // A via of a pad's own net so near a new or changed pad that its paste would run in (as
    // `check` counts "via by pad") goes too: the router sets it again where it belongs.
    let changed: Vec<crate::board::AbsPad> = now
        .abs_pads()
        .into_iter()
        .filter(|ap| {
            let part = &now.parts[ap.part];
            let pad = &part.pads[ap.pad].name;
            whole.contains(&part.refdes.as_str()) || plan.changes.iter().any(|c| matches!(c, Change::PadNet { part: p, pad: n, .. } if p == &part.refdes && n == pad))
        })
        .collect();
    let all_pads = now.abs_pads();
    let near_pad: Vec<bool> = now.vias.iter().map(|v| !v.locked && !drc::via_in_a_pad(&all_pads, v, now.layers.len()) && changed.iter().any(|ap| {
        // As `check` counts it: beside a surface pad, not in it (a via in a pad is meant).
        let d = ap.shape.sdf(v.pos);
        ap.net == v.net && ap.kind == crate::board::PadKind::Smd && d > 0.0 && d - v.dia / 2.0 < drc::via_pad_gap(now, ap.layers)
    })).collect();
    let mut k = near_pad.iter();
    now.vias.retain(|_| !*k.next().unwrap());
    // The copper of any net that ends in the hit pads, and the vias in them, taken up as far as
    // the nearest via or junction. A via at the end of a run that went, left joining nothing but
    // its net's zone, goes too: it was the changed pad's way down to the plane, and would stand in
    // its new track's way. What is left of that way and leads nowhere goes below.
    let hit: Vec<crate::board::AbsPad> = hit.into_iter().cloned().collect();
    drc::take_up_runs(now, &drc::TakeUp { pads: &hit, any_net: true, nets: &ids, orphan_vias: true, ..Default::default() });
    // What ran past or over a changed pad as copper of its own net is another net's now, and may
    // stand too near it.
    let near: Vec<usize> = (0..now.tracks.len())
        .filter(|&i| {
            let t = &now.tracks[i];
            !t.locked && ids.contains(&t.net) && changed.iter().any(|ap| ap.net != t.net && ap.layers & (1 << t.layer) != 0 && ap.shape.dist_seg(t.a, t.b) - t.width / 2.0 < now.pad_gap(t.net, ap) - 1e-6)
        })
        .collect();
    let mut k = 0..now.tracks.len();
    now.tracks.retain(|_| !k.next().is_some_and(|i| near.contains(&i)));
    // A net that no longer has two pads joins nothing: its copper goes, unless a zone of it is
    // there (GitHub #21). And what is left of the nets touched and leads nowhere goes too, the
    // whole way back, not only the piece at the pad.
    let mut pads_of = vec![0usize; now.nets.len().max(1)];
    for ap in now.abs_pads() {
        if let Some(c) = pads_of.get_mut(ap.net) {
            *c += 1;
        }
    }
    let gone: Vec<usize> = ids.iter().copied().filter(|&n| pads_of.get(n).copied().unwrap_or(0) < 2 && !now.zones.iter().any(|z| z.net == n)).collect();
    now.tracks.retain(|t| t.locked || !gone.contains(&t.net));
    now.vias.retain(|v| v.locked || !gone.contains(&v.net));
    drc::drop_dangling(now, &ids);
    done.tracks = before_tracks - now.tracks.len();
    done.vias = before_vias - now.vias.len();
    // The nets this change opened, not every net open on the board (a plane net counted open
    // where its area is not filled, say).
    let rep = drc::check(now);
    let mut open: Vec<String> = rep.unconnected.iter().filter(|u| ids.contains(&u.0)).map(|u| now.net_name(u.0).to_string()).collect();
    open.sort();
    open.dedup();
    done.open = open;
    done
}

/// The whole of it on a board file: plan, write, read again, take up. `apply` false: the plan only.
pub fn update(path: &Path, schematic: &Path, apply: bool) -> Result<(Board, Doc, Plan, Done), String> {
    let (board, mut doc) = kicad::load(path)?;
    let netlist = import::netlist(schematic)?;
    let mut p = plan(&board, &netlist);
    if !apply || p.changes.is_empty() {
        return Ok((board, doc, p, Done::default()));
    }
    // The project whose footprint libraries count: the board's own, or the schematic's for a board
    // that stands somewhere without one (a copy to try on).
    let has_table = |f: &Path| f.with_file_name("fp-lib-table").exists();
    let home = if !has_table(path) && has_table(schematic) { schematic } else { path };
    write(&mut doc, &board, &mut p, &netlist, home)?;
    // The fields of the symbols too (values among them), as KiCad's update brings them.
    import::sync_fields(&mut doc.root, schematic, &[])?;
    // And the design variants, which the schematic holds for KiCad (and the footprints a new
    // footprint took the place of would lose).
    crate::variant::from_schematic(&mut doc.root, schematic)?;
    let (mut now, ndoc) = kicad::reparse(&doc, path)?;
    let done = take_up(&board, &mut now, &p);
    Ok((now, ndoc, p, done))
}

/// A net class pattern under the sheet a net went into, when the net only moved under a sheet:
/// /EC_* for /EC_FORCE → /EC/EC_FORCE is /EC/EC_*.
fn under_sheet(pat: &str, from: &str, to: &str) -> Option<String> {
    from.strip_prefix('/').and_then(|rest| to.strip_suffix(rest)).filter(|p| p.ends_with('/')).map(|p| format!("{p}{}", pat.trim_start_matches('/')))
}

/// The project's own files after nets were renamed: the net class patterns in the .kicad_pro
/// (a pattern of the old name alone is written for the new one; a wider pattern that no longer
/// takes the net gets the new name beside it), the classes assigned outright, and every JSON file
/// beside the board that names nets (classes.json, measuring points, logic analyser headers).
/// An old name in `living` is another net's now: there the new name goes beside it in the classes,
/// and the other files are only told of, since either net may be meant.
/// With `write` false only what would change is said. One line each.
pub fn carry_names(board: &Path, renames: &[(String, String)], living: &[String], write: bool) -> Result<Vec<String>, String> {
    use crate::json::Json;
    use crate::kicad::class_match;
    let mut out = Vec::new();
    if renames.is_empty() {
        return Ok(out);
    }
    let pro = board.with_extension("kicad_pro");
    if let Ok(text) = std::fs::read_to_string(&pro) {
        let mut j = Json::parse(&text).map_err(|e| format!("{}: {e}", pro.display()))?;
        let mut settings = j.get("net_settings").cloned().unwrap_or(Json::obj(vec![]));
        let mut pats: Vec<Json> = settings.get("netclass_patterns").map(|p| p.as_arr().to_vec()).unwrap_or_default();
        let field = |p: &Json, k: &str| p.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let mut changed = false;
        let mut add: Vec<Json> = Vec::new();
        for (from, to) in renames {
            // A pattern added for an earlier name may take this one too.
            if add.iter().any(|x| class_match(&field(x, "pattern"), to)) {
                continue;
            }
            for p in pats.iter_mut() {
                let (pat, class) = (field(p, "pattern"), field(p, "netclass"));
                if !class_match(&pat, from) || class_match(&pat, to) {
                    continue;
                }
                if !living.contains(from) && (pat == *from || pat == crate::classes::exact(from)) {
                    *p = Json::obj(vec![("netclass", class.as_str().into()), ("pattern", crate::classes::exact(to).into())]);
                    out.push(format!("class      {class}: {from} → {to}"));
                } else {
                    // The same pattern under the sheet the net went into, when it takes the new
                    // name: /EC_* becomes /EC/EC_* once for all the nets it took; else the name.
                    let new = match under_sheet(&pat, from, to) {
                        Some(u) if class_match(&u, to) => u,
                        _ => crate::classes::exact(to),
                    };
                    if add.iter().any(|x| field(x, "netclass") == class && field(x, "pattern") == new) {
                        continue;
                    }
                    if new == crate::classes::exact(to) {
                        out.push(format!("class      {class}: {to} added, the pattern {pat} took {from} but not its new name"));
                    } else {
                        out.push(format!("class      {class}: {new} added beside {pat}, for the nets now in that sheet"));
                    }
                    add.push(Json::obj(vec![("netclass", class.as_str().into()), ("pattern", new.into())]));
                }
                changed = true;
            }
        }
        pats.extend(add);
        if let Some(Json::Obj(v)) = settings.get("netclass_assignments").cloned() {
            let mut v2 = v.clone();
            let mut beside: Vec<(String, Json)> = Vec::new();
            for (k, class) in v2.iter_mut() {
                if let Some((_, to)) = renames.iter().find(|(f, _)| f == k) {
                    if living.contains(k) {
                        out.push(format!("class      assigned outright: {to} as {k}"));
                        beside.push((to.clone(), class.clone()));
                        changed = true;
                        continue;
                    }
                    out.push(format!("class      assigned outright: {k} → {to}"));
                    *k = to.clone();
                    changed = true;
                }
            }
            v2.extend(beside);
            settings.set("netclass_assignments", Json::Obj(v2));
        }
        if changed && write {
            settings.set("netclass_patterns", Json::Arr(pats));
            j.set("net_settings", settings);
            std::fs::write(&pro, j.pretty() + "\n").map_err(|e| format!("{}: {e}", pro.display()))?;
        }
    }
    // Net names as JSON strings in the project's other files.
    let dir = board.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect()).unwrap_or_default();
    files.sort();
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let mut now = text.clone();
        let mut n = 0;
        for (from, to) in renames {
            let (a, b) = (Json::from(from.as_str()).write(), Json::from(to.as_str()).write());
            let k = now.matches(&a).count();
            if k > 0 && living.contains(from) {
                out.push(format!("note       {} names {from}, which is another net now ({to} has its copper): not changed", f.file_name().unwrap_or_default().to_string_lossy()));
            } else if k > 0 {
                now = now.replace(&a, &b);
                n += k;
            }
        }
        // A pattern in a list (classes.json's "/SW_*") that took nets now gone under a sheet gets
        // the same pattern under that sheet beside it, once (PCB-431). Only where every time the
        // pattern is written it stands in a list, so that the file stays as it was written.
        let mut widened = 0;
        if let Ok(j) = Json::parse(&now) {
            let mut in_lists: Vec<String> = Vec::new();
            fn lists(j: &Json, out: &mut Vec<String>) {
                match j {
                    Json::Arr(v) => {
                        for x in v {
                            match x {
                                Json::Str(s) if s.contains('*') || s.contains('?') => out.push(s.clone()),
                                other => lists(other, out),
                            }
                        }
                    }
                    Json::Obj(v) => v.iter().for_each(|(_, x)| lists(x, out)),
                    _ => {}
                }
            }
            lists(&j, &mut in_lists);
            in_lists.sort();
            in_lists.dedup();
            for pat in in_lists {
                let lit = Json::from(pat.as_str()).write();
                let mut under: Vec<String> = Vec::new();
                for (from, to) in renames {
                    if class_match(&pat, from) && !class_match(&pat, to) {
                        if let Some(u) = under_sheet(&pat, from, to).filter(|u| class_match(u, to)) {
                            if !under.contains(&u) && !now.contains(&Json::from(u.as_str()).write()) {
                                under.push(u);
                            }
                        }
                    }
                }
                let mut count = 0;
                fn count_in_lists(j: &Json, pat: &str, n: &mut usize) {
                    match j {
                        Json::Arr(v) => v.iter().for_each(|x| if matches!(x, Json::Str(s) if s == pat) { *n += 1 } else { count_in_lists(x, pat, n) }),
                        Json::Obj(v) => v.iter().for_each(|(_, x)| count_in_lists(x, pat, n)),
                        _ => {}
                    }
                }
                count_in_lists(&j, &pat, &mut count);
                if under.is_empty() || now.matches(&lit).count() != count {
                    continue;
                }
                let more: Vec<String> = under.iter().map(|u| Json::from(u.as_str()).write()).collect();
                now = now.replace(&lit, &format!("{lit}, {}", more.join(", ")));
                out.push(format!("names      {}: {} added beside {pat}, for the nets now in that sheet", f.file_name().unwrap_or_default().to_string_lossy(), under.join(", ")));
                widened += under.len();
            }
        }
        if n > 0 || widened > 0 {
            if n > 0 {
                out.push(format!("names      {}: {n} net name(s)", f.file_name().unwrap_or_default().to_string_lossy()));
            }
            if write {
                std::fs::write(&f, now).map_err(|e| format!("{}: {e}", f.display()))?;
            }
        }
    }
    // Notes are the person's words: only said.
    for f in std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "md")).collect::<Vec<_>>()).unwrap_or_default() {
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let hits: Vec<&String> = renames.iter().map(|(from, _)| from).filter(|from| text.contains(from.as_str())).collect();
        if !hits.is_empty() {
            out.push(format!("note       {} names {} by the old name: not changed", f.file_name().unwrap_or_default().to_string_lossy(), hits.iter().take(4).map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
        }
    }
    Ok(out)
}
