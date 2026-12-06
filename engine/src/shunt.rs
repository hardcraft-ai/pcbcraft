// SPDX-License-Identifier: Apache-2.0
//! A current-sense resistor put into a part's supply in the schematic: the part's supply pins and
//! their bypass capacitors go onto a net of their own, and a resistor of class Shunt joins it to
//! the rail. Several edits one after another; the nets are read again at the end, and if any net
//! joined another the sheet is put back as it was.

use crate::schedit::{self, AddOptions};
use std::path::{Path, PathBuf};

/// What `pcbcraft schematic shunt` is asked.
#[derive(Clone, Debug, Default)]
pub struct Params {
    /// U3, U3.8, or a list of REF.PIN over several parts.
    pub spec: String,
    pub sheet: Option<String>,
    /// Pins of the part, by number or name, comma separated.
    pub pins: Option<String>,
    /// The capacitors that go with the part: a list, or "none".
    pub caps: Option<String>,
    /// Other parts whose pins on the rail go to the part's side.
    pub with: Option<String>,
    pub net: Option<String>,
    pub value: Option<String>,
    pub reference: Option<String>,
    pub footprint: Option<String>,
    /// The peak current, A: sizes the package.
    pub current: Option<f64>,
    pub at: Option<(f64, f64)>,
}

/// Put the shunt in. `say` is given each line of what was done, as it is done. Returns the sheet
/// file written. On an error the sheet is as it was.
pub fn shunt(file: &Path, p: &Params, say: &dyn Fn(String)) -> Result<PathBuf, String> {
    // The sheet is the file the edits go to (with --sheet, not the root's).
    let target = schedit::open(file, p.sheet.as_deref())?.file.clone();
    let before = std::fs::read(&target).map_err(|e| format!("{}: {e}", target.display()))?;
    match steps(file, p, say) {
        Ok(()) => Ok(target),
        Err(e) => {
            let _ = std::fs::write(&target, &before);
            Err(e)
        }
    }
}

fn steps(file: &Path, p: &Params, say: &dyn Fn(String)) -> Result<(), String> {
    let spec = &p.spec;
    // U22, U22.7, or a list of REF.PIN over several parts (a chip and the module that stands in
    // for it): the first part names the shunt, the others' pins go behind it too.
    let listed: Vec<(String, String)> = spec.split(',').filter_map(|x| x.trim().split_once('.').map(|(r, p)| (r.to_string(), p.to_string()))).collect();
    if spec.contains(',') && listed.len() != spec.split(',').count() {
        return Err(format!("'{spec}': a list is of REF.PIN, as U22.7,U22.15,U21.2"));
    }
    let (r, one_pin) = match spec.split_once('.') {
        Some((r, p)) if !spec.contains(',') => (r.to_string(), Some(p.to_string())),
        Some((r, _)) => (r.to_string(), None),
        None => (spec.clone(), None),
    };
    let sheet = p.sheet.as_deref();
    let d = schedit::open(file, sheet)?;
    let sch = crate::schematic::load(&d.file, false)?;
    let sh = sch.sheets.iter().find(|s| s.path == d.paths[0]).ok_or("the sheet is not in the schematic's hierarchy")?;
    let ground = |n: usize| n != 0 && crate::support::ground_name(&sch.nets[n]);
    let short = |n: usize| sch.nets[n].rsplit('/').next().unwrap_or("").to_string();
    let units: Vec<&crate::schematic::Symbol> = sh.symbols.iter().filter(|y| y.reference == r).collect();
    if units.is_empty() {
        return Err(format!("{r}: no such part on this sheet"));
    }
    let asked: Option<Vec<String>> = if listed.len() > 1 {
        Some(listed.iter().filter(|x| x.0 == r).map(|x| x.1.clone()).collect())
    } else {
        one_pin.map(|p| vec![p]).or_else(|| p.pins.as_deref().map(|p| p.split(',').map(|s| s.trim().to_string()).collect()))
    };
    let pins: Vec<(String, usize)> = units
        .iter()
        .flat_map(|y| y.pins.iter())
        .filter(|q| match &asked {
            Some(list) => list.iter().any(|p| *p == q.number || p.eq_ignore_ascii_case(&q.name)),
            None => q.kind == "power_in" && q.net != 0 && !ground(q.net),
        })
        .map(|q| (q.number.clone(), q.net))
        .collect();
    // The other parts' pins of the list, as REF.PIN and net.
    let mut also: Vec<(String, usize)> = Vec::new();
    for (pr, pn) in listed.iter().filter(|x| x.0 != r) {
        let y = sh.symbols.iter().filter(|y| y.reference == *pr).flat_map(|y| y.pins.iter()).find(|q| q.number == *pn || q.name.eq_ignore_ascii_case(pn)).ok_or_else(|| format!("{pr}.{pn}: no such pin on this sheet"))?;
        also.push((format!("{pr}.{}", y.number), y.net));
    }
    let mut nets: Vec<usize> = pins.iter().map(|p| p.1).chain(also.iter().map(|p| p.1)).collect();
    nets.sort();
    nets.dedup();
    let n = match nets.as_slice() {
        [n] if *n != 0 => *n,
        [] | [_] => return Err(format!("{r} has no supply input pin on a net here: name them with --pins 1,8")),
        _ => {
            let list: Vec<String> = nets.iter().map(|&m| format!("{} ({})", short(m), pins.iter().filter(|p| p.1 == m).map(|p| p.0.as_str()).collect::<Vec<_>>().join(","))).collect();
            return Err(format!("{r}'s supply pins are on {}: shunt one rail at a time, --pins …", list.join(", ")));
        }
    };
    // Its own capacitors: between the rail and ground, on this sheet. Without --caps, only when no
    // other chip here feeds from the rail; else the list to choose from.
    let cap = |y: &crate::schematic::Symbol| y.reference.starts_with('C') && y.pins.len() == 2;
    let candidates: Vec<&crate::schematic::Symbol> = sh.symbols.iter().filter(|y| cap(y) && y.pins.iter().any(|q| q.net == n) && y.pins.iter().any(|q| ground(q.net))).collect();
    let others: Vec<&str> = sh
        .symbols
        .iter()
        .filter(|y| y.reference != r && !listed.iter().any(|x| x.0 == y.reference) && !y.power && !cap(y) && y.pins.iter().any(|q| q.net == n && q.kind == "power_in"))
        .map(|y| y.reference.as_str())
        .collect();
    let caps: Vec<&crate::schematic::Symbol> = match p.caps.as_deref() {
        Some("none") => vec![],
        Some(list) => {
            let mut v = Vec::new();
            for c in list.split(',').map(|s| s.trim()) {
                v.push(*candidates.iter().find(|y| y.reference == c).ok_or_else(|| format!("{c} is no capacitor between {} and ground on this sheet", short(n)))?);
            }
            v
        }
        None if others.is_empty() => candidates.clone(),
        None => {
            let list: Vec<String> = candidates.iter().map(|y| format!("{} {}", y.reference, y.value)).collect();
            return Err(format!(
                "{} feeds {} too on this sheet: say which capacitors are {r}'s own with --caps (or none). Between {} and ground here: {}",
                short(n),
                others.join(", "),
                short(n),
                if list.is_empty() { "none".to_string() } else { list.join(", ") }
            ));
        }
    };
    let new_net = p.net.as_deref().map(|s| s.to_string()).unwrap_or_else(|| format!("{}_{r}", short(n)));
    let mut moving: Vec<String> = pins.iter().map(|p| format!("{r}.{}", p.0)).chain(also.iter().map(|p| p.0.clone())).collect();
    for c in &caps {
        if let Some(q) = c.pins.iter().find(|q| q.net == n) {
            moving.push(format!("{}.{}", c.reference, q.number));
        }
    }
    // Other parts' pins on the rail that go to the part's side (a test point there is the
    // shunt's sense point); those not asked for stay on the rail and are told.
    let with: Vec<String> = p.with.as_deref().map(|l| l.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
    for w in &with {
        let y = sh.symbols.iter().find(|y| y.reference == *w).ok_or_else(|| format!("--with {w}: no such part on this sheet"))?;
        let on: Vec<&crate::schematic::Pin> = y.pins.iter().filter(|q| q.net == n).collect();
        if on.is_empty() {
            return Err(format!("--with {w}: none of its pins is on {}", short(n)));
        }
        for q in on {
            moving.push(format!("{w}.{}", q.number));
        }
    }
    let points_left: Vec<&str> = sh.symbols.iter().filter(|y| (y.lib_id.rsplit(':').next().is_some_and(|l| l.starts_with("TestPoint")) || y.reference.starts_with("TP") && y.pins.len() == 1) && !with.contains(&y.reference) && y.pins.iter().any(|q| q.net == n)).map(|y| y.reference.as_str()).collect();
    if !points_left.is_empty() {
        say(format!("note       {} stay(s) on {} (the rail's side); --with {} puts it on the part's side", points_left.join(", "), short(n), points_left[0]));
    }
    let rail_name = d_name(&d, &r, &pins[0].0).unwrap_or_else(|| short(n));
    let paths0 = d.paths[0].clone();
    let sheet_before = sh.names.join("/");
    let loose_before: std::collections::HashSet<(String, String)> = crate::schematic::loose_pins(&sch).into_iter().filter(|(s, _, _)| *s == sheet_before).map(|(_, r, p)| (r, p)).collect();
    drop(d);
    let step = |f: &mut dyn FnMut(&mut schedit::Doc) -> Result<(), String>| -> Result<(), String> {
        let mut d = schedit::open(file, sheet)?;
        f(&mut d)?;
        d.save()?;
        for s in &d.said {
            say(s.clone());
        }
        Ok(())
    };
    step(&mut |d| d.disconnect(&moving))?;
    step(&mut |d| d.connect(&moving, Some(&new_net), Some("labels")))?;
    let value = p.value.as_deref().unwrap_or("1R").to_string();
    let reference = p.reference.as_deref().unwrap_or("RS1+").to_string();
    // The package by the power it takes: --current A, the peak through it; twice the power in
    // hand. Without, 0603, and a note when the value is small enough for the current to matter.
    let ohms = shunt_ohms(&value);
    let footprint = match (p.footprint.as_deref(), p.current) {
        (Some(f), _) => f.to_string(),
        (None, Some(amps)) => {
            let w = amps * amps * ohms.unwrap_or(1.0);
            let (fp, rated) = [("Resistor_SMD:R_0603_1608Metric", 0.1), ("Resistor_SMD:R_0805_2012Metric", 0.125), ("Resistor_SMD:R_1206_3216Metric", 0.25), ("Resistor_SMD:R_2010_5025Metric", 0.5), ("Resistor_SMD:R_2512_6332Metric", 1.0)]
                .into_iter()
                .find(|(_, rated)| *rated >= 2.0 * w)
                .ok_or_else(|| format!("{amps} A through {value} is {w:.2} W: more than one resistor of 2512 takes; a shunt of less value"))?;
            say(format!("note       {amps} A through {value}: {:.0} mW, {:.0} mV across it; {} (rated {rated} W)", w * 1000.0, amps * ohms.unwrap_or(1.0) * 1000.0, fp.rsplit(':').next().unwrap_or(fp)));
            fp.to_string()
        }
        (None, None) => {
            if ohms.is_some_and(|o| o < 1.0) {
                say(format!("note       {value} is for a larger current: --current A (the peak) sizes the package; 0603 takes 0.1 W"));
            }
            "Resistor_SMD:R_0603_1608Metric".to_string()
        }
    };
    let at = p.at;
    let mut made = String::new();
    step(&mut |d| {
        made = d.add(
            "Device:R",
            &AddOptions {
                reference: Some(reference.clone()),
                value: Some(value.clone()),
                footprint: Some(footprint.clone()),
                fields: vec![("Component Class".into(), crate::testpoints::SHUNT_CLASS.into())],
                at,
                near: if at.is_some() { None } else { Some(format!("{r}.{}", pins[0].0)) },
                ..Default::default()
            },
        )?;
        Ok(())
    })?;
    step(&mut |d| d.connect(&[format!("{made}.1")], Some(&rail_name), Some("labels")))?;
    step(&mut |d| d.connect(&[format!("{made}.2")], Some(&new_net), Some("labels")))?;
    // Taking the part's pins off the rail may have cut what held other things to it: a pin left
    // with nothing (the ferrite or regulator that feeds the rail) goes back on the rail by a label,
    // and a label of the rail left hanging (a hierarchical one, to the sheet's pin) takes the place
    // of the new label at the shunt.
    let now = crate::schematic::load(file, false)?;
    let here = |s: &crate::schematic::Schematic| s.sheets.iter().find(|x| x.path == paths0).map(|x| x.names.join("/")).unwrap_or_default();
    let sheet_now = here(&now);
    let cut: Vec<String> = crate::schematic::loose_pins(&now)
        .into_iter()
        .filter(|(sh, r, p)| *sh == sheet_now && !loose_before.contains(&(r.clone(), p.clone())) && !moving.contains(&format!("{r}.{p}")) && *r != made)
        .map(|(_, r, p)| format!("{r}.{p}"))
        .collect();
    // A power symbol of the rail that only fed the moved pins has nothing left to feed: it goes.
    let (flags, cut): (Vec<String>, Vec<String>) = cut.into_iter().partition(|p| p.starts_with('#'));
    if !flags.is_empty() {
        let refs: Vec<String> = flags.iter().map(|p| p.split('.').next().unwrap_or(p).to_string()).collect();
        step(&mut |d| d.remove(&refs))?;
    }
    if !cut.is_empty() {
        step(&mut |d| d.connect(&cut, Some(&rail_name), Some("labels"))).map_err(|e| format!("{} left with nothing, back onto {rail_name}: {e}", cut.join(",")))?;
    }
    let now = crate::schematic::load(file, false)?;
    let hanging: Vec<(f64, f64)> = crate::schematic::loose_labels(&now).into_iter().filter(|(p, t, _, _)| *t == rail_name && *p == sheet_now).map(|l| l.3).collect();
    if let Some(from) = hanging.first().copied() {
        let joined: Vec<(f64, f64)> = now.sheets.iter().filter(|x| x.path == paths0).flat_map(|x| &x.labels).filter(|l| l.text == rail_name && l.kind == "local" && !hanging.contains(&(l.x, l.y))).map(|l| (l.x, l.y)).collect();
        if let Some(to) = joined.first().copied() {
            step(&mut |d| {
                d.adopt_label(&rail_name, from, to);
                Ok(())
            })?;
        }
    }
    // KiCad's check wants a supply input fed by an output: the shunt is that feed.
    step(&mut |d| {
        let flag = d.add("power:PWR_FLAG", &AddOptions { near: Some(format!("{made}.2")), ..Default::default() })?;
        d.connect(&[format!("{flag}.1")], Some(&new_net), Some("labels"))
    })
    .or_else(|_| {
        // No room for a wire out of the flag where it was put: the flag stands on the shunt's
        // pin itself, its pin on the pin's end.
        step(&mut |d| {
            let (_, q) = d.pins_of(&format!("{made}.2"))?.into_iter().next().ok_or("the shunt has no pin 2")?;
            d.add("power:PWR_FLAG", &AddOptions { at: Some((q.x, q.y)), ..Default::default() })?;
            Ok(())
        })
    })?;
    // What KiCad will join, read again: no net may have joined another, and the moved pins are on
    // a net of their own. Else the whole shunt is taken back.
    let after = crate::schematic::load(file, false)?;
    let faults = crate::schematic::joined(&sch, &after, &sheet_before, &moving);
    if !faults.is_empty() {
        return Err(format!("the shunt would join nets that were apart, so nothing was written: {}", faults.join("; ")));
    }
    say(format!("shunt      {made} {value} between {rail_name} and {new_net}: {r} pin(s) {}{} and {} capacitor(s) {}", pins.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(","), also.iter().map(|p| format!(", {}", p.0)).collect::<String>(), caps.len(), caps.iter().map(|c| c.reference.as_str()).collect::<Vec<_>>().join(", ")));
    // What is left on the rail: a regulator's output that lost its only capacitors wants one.
    let after = crate::schematic::load(file, false)?;
    let rail = after.sheets.iter().flat_map(|s| &s.symbols).find(|y| y.reference == made).and_then(|y| y.pins.iter().find(|q| q.number == "1")).map(|q| q.net).filter(|&x| x != 0);
    if let Some(rn) = rail {
        let left = after.sheets.iter().flat_map(|s| &s.symbols).filter(|y| y.reference.starts_with('C') && y.pins.len() == 2 && y.pins.iter().any(|q| q.net == rn)).count();
        if left == 0 {
            let like = if caps.is_empty() { String::new() } else { format!(": copy one of {} there", caps.iter().map(|c| c.reference.as_str()).collect::<Vec<_>>().join(", ")) };
            say(format!("note       {rail_name} has no capacitor left anywhere: what drives it (a regulator's output) wants its own{like}"));
        }
    }
    Ok(())
}

/// A resistor's value in ohms: 1R, 0R1, 4R7, 100m, 10, 1k.
fn shunt_ohms(v: &str) -> Option<f64> {
    let v = v.trim().trim_end_matches(['Ω', 'Ω']).replace("ohm", "");
    let (num, mul) = if let Some(i) = v.find(['R', 'r']) {
        (format!("{}.{}", &v[..i], &v[i + 1..]), 1.0)
    } else if let Some(i) = v.find('m') {
        (format!("{}.{}", &v[..i], &v[i + 1..]), 1e-3)
    } else if let Some(i) = v.find(['k', 'K']) {
        (format!("{}.{}", &v[..i], &v[i + 1..]), 1e3)
    } else {
        (v.clone(), 1.0)
    };
    num.trim_end_matches('.').parse::<f64>().ok().map(|x| x * mul)
}

/// The name a pin's net goes by on the open sheet.
fn d_name(d: &crate::schedit::Doc, r: &str, pin: &str) -> Option<String> {
    d.net_name_of(r, pin)
}

