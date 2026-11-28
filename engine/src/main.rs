// SPDX-License-Identifier: Apache-2.0
//! Command line front end of the PCBCraft engine.

use pcbcraft::board::Board;
use pcbcraft::route::{self, LayerRole, RouteParams};
use pcbcraft::{drc, kicad, svg};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
pcbcraft: automatic placement and routing for KiCad boards

  pcbcraft info   BOARD                    what is on the board
  pcbcraft check  BOARD [--json]           design rule check: clearances, connections, courtyards
  pcbcraft render BOARD -o FILE.svg        picture of the board
  pcbcraft route  BOARD -o OUT [options]   route the board (existing tracks are replaced)
      --grid MM            routing grid, default 0.1
      --layers h,v,45,any,plane   direction per copper layer, front first (default: front h, back v,
                           inner layers 45, inner layers with a zone are planes)
      --plane NET          net carried by a plane: surface pads only get a via
                           (default: nets with a zone on an inner plane layer)
      --no-planes          route plane nets as tracks too
      --skip NET           leave a net alone
      --width MM --clearance MM --via DIA/DRILL   override the design rules
      --max-iter N         negotiation rounds, default 40
      --via-cost MM --dir-penalty X --turn-cost MM
      --passes N           optimisation passes after the first routing, default 3 (0 = stage one only)
      --svg FILE           picture of the result

BOARD is a .kicad_pcb file. Design rules come from the .kicad_pro next to it when there is one.
";

struct Args {
    pos: Vec<String>,
    opts: HashMap<String, Vec<String>>,
}

impl Args {
    /// Options listed in `flags` take no value; every other option takes one.
    fn parse(argv: &[String], flags: &[&str]) -> Result<Args, String> {
        let mut a = Args { pos: Vec::new(), opts: HashMap::new() };
        let mut i = 0;
        while i < argv.len() {
            let s = &argv[i];
            if let Some(name) = s.strip_prefix("--").or_else(|| s.strip_prefix('-').filter(|n| n.len() == 1)) {
                if flags.contains(&name) {
                    a.opts.entry(name.to_string()).or_default().push(String::new());
                } else {
                    i += 1;
                    let v = argv.get(i).ok_or_else(|| format!("option {s} needs a value"))?;
                    a.opts.entry(name.to_string()).or_default().push(v.clone());
                }
            } else {
                a.pos.push(s.clone());
            }
            i += 1;
        }
        Ok(a)
    }
    fn has(&self, name: &str) -> bool {
        self.opts.contains_key(name)
    }
    fn get(&self, name: &str) -> Option<&str> {
        self.opts.get(name).and_then(|v| v.last()).map(|s| s.as_str())
    }
    fn all(&self, name: &str) -> Vec<String> {
        self.opts.get(name).cloned().unwrap_or_default()
    }
    fn num(&self, name: &str) -> Result<Option<f64>, String> {
        match self.get(name) {
            None => Ok(None),
            Some(v) => v.parse().map(Some).map_err(|_| format!("--{name}: '{v}' is not a number")),
        }
    }
    fn board(&self) -> Result<PathBuf, String> {
        self.pos.first().map(PathBuf::from).ok_or_else(|| "board file missing".to_string())
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = argv.first() else {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    };
    let r = match cmd.as_str() {
        "info" => info(&argv[1..]),
        "check" | "drc" => check(&argv[1..]),
        "render" => render(&argv[1..]),
        "route" => route_cmd(&argv[1..]),
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            Ok(true)
        }
        other => Err(format!("unknown command '{other}'\n\n{USAGE}")),
    };
    match r {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("pcbcraft: {e}");
            ExitCode::from(2)
        }
    }
}

fn print_info(b: &Board) {
    let bb = b.bbox();
    let pads: usize = b.parts.iter().map(|p| p.pads.len()).sum();
    let nets = b.net_pads().iter().filter(|p| p.len() >= 2).count();
    println!("board      {:.1} x {:.1} mm, layers {}", bb.w(), bb.h(), b.layers.join(" "));
    println!(
        "parts      {} ({} locked), pads {}, nets {}",
        b.parts.len(),
        b.parts.iter().filter(|p| p.locked).count(),
        pads,
        nets
    );
    println!("copper     {} tracks {:.1} mm, {} vias, airwires {:.1} mm", b.tracks.len(), b.track_length(), b.vias.len(), b.airwire_length());
    let r = &b.rules;
    println!(
        "rules      clearance {} track {} via {}/{} edge {}",
        r.clearance, r.track_width, r.via_dia, r.via_drill, r.edge_clearance
    );
    let zone_nets = b.zone_nets();
    if !zone_nets.is_empty() {
        let names: Vec<&str> = zone_nets.iter().map(|&n| b.net_name(n)).collect();
        println!("zones      {}", names.join(" "));
    }
}

fn info(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let (b, _) = kicad::load(&a.board()?)?;
    print_info(&b);
    Ok(true)
}

fn print_check(b: &Board, rep: &drc::Report) {
    println!(
        "check      {} nets, {} missing links in {} nets, clearance {}, edge {}, courtyard {}",
        rep.nets_total,
        rep.missing_links(),
        rep.unconnected.len(),
        rep.count("clearance"),
        rep.count("edge"),
        rep.count("courtyard")
    );
    println!(
        "copper     {:.1} mm, {} vias, corners: {} acute, {} right angle",
        rep.track_length, rep.vias, rep.acute_corners, rep.right_corners
    );
    for v in rep.violations.iter().take(15) {
        println!("  {:<10} {} at ({:.2}, {:.2}): {:.3} mm, needs {:.3}", v.kind, v.what, v.at.x, v.at.y, v.actual, v.required);
    }
    if rep.violations.len() > 15 {
        println!("  … {} more", rep.violations.len() - 15);
    }
    for (n, k) in rep.unconnected.iter().take(15) {
        let zone = if b.zone_layers(*n) != 0 { " (has a zone: fill it in KiCad and check again)" } else { "" };
        println!("  open       {} needs {} more link(s){}", b.net_name(*n), k, zone);
    }
    if rep.unconnected.len() > 15 {
        println!("  … {} more", rep.unconnected.len() - 15);
    }
}

fn check(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json"])?;
    let (b, _) = kicad::load(&a.board()?)?;
    let rep = drc::check(&b);
    if a.has("json") {
        println!("{}", rep.to_json(&b).pretty());
    } else {
        print_check(&b, &rep);
    }
    Ok(rep.clean())
}

fn write_svg(b: &Board, path: &Path) -> Result<(), String> {
    let rep = drc::check(b);
    std::fs::write(path, svg::render(b, &rep.airwires)).map_err(|e| format!("{}: {e}", path.display()))
}

fn render(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let (b, _) = kicad::load(&a.board()?)?;
    let out = a.get("o").ok_or("-o FILE.svg missing")?;
    write_svg(&b, Path::new(out))?;
    println!("wrote {out}");
    Ok(true)
}

fn net_list(b: &Board, names: &[String]) -> Result<Vec<usize>, String> {
    names.iter().map(|n| b.net_id(n).ok_or_else(|| format!("no net named '{n}'"))).collect()
}

fn apply_rules(b: &mut Board, a: &Args) -> Result<(), String> {
    if let Some(v) = a.num("width")? {
        b.rules.track_width = v;
    }
    if let Some(v) = a.num("clearance")? {
        b.rules.clearance = v;
    }
    if let Some(v) = a.get("via") {
        let (d, h) = v.split_once('/').ok_or("--via wants DIA/DRILL, for example 0.6/0.3")?;
        b.rules.via_dia = d.parse().map_err(|_| "--via: bad diameter")?;
        b.rules.via_drill = h.parse().map_err(|_| "--via: bad drill")?;
    }
    Ok(())
}

fn route_params(b: &Board, a: &Args) -> Result<RouteParams, String> {
    let mut p = RouteParams::default();
    if let Some(v) = a.num("grid")? {
        p.grid = v;
    }
    if let Some(v) = a.num("max-iter")? {
        p.max_iter = v as usize;
    }
    if let Some(v) = a.num("via-cost")? {
        p.via_cost = v;
    }
    if let Some(v) = a.num("dir-penalty")? {
        p.dir_penalty = v;
    }
    if let Some(v) = a.num("turn-cost")? {
        p.turn_cost = v;
    }
    if let Some(v) = a.num("passes")? {
        p.optimize_passes = v as usize;
    }
    if let Some(v) = a.get("layers") {
        p.roles = v.split(',').map(|s| LayerRole::parse(s).ok_or_else(|| format!("--layers: unknown role '{s}'"))).collect::<Result<_, _>>()?;
        if p.roles.len() != b.layers.len() {
            return Err(format!("--layers: the board has {} copper layers", b.layers.len()));
        }
    }
    p.auto_planes = !a.has("no-planes");
    p.plane_nets = net_list(b, &a.all("plane"))?;
    p.skip_nets = net_list(b, &a.all("skip"))?;
    Ok(p)
}

fn route_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["no-planes", "quiet"])?;
    let (mut b, doc) = kicad::load(&a.board()?)?;
    apply_rules(&mut b, &a)?;
    let p = route_params(&b, &a)?;
    let out = a.get("o").ok_or("-o OUT.kicad_pcb missing")?;
    b.tracks.clear();
    b.vias.clear();
    print_info(&b);
    let quiet = a.has("quiet");
    let t0 = std::time::Instant::now();
    let r = route::route(&mut b, &p, &mut |_, st| {
        if !quiet {
            println!(
                "  {:<9} {:>2}: rerouted {:>4}, overlaps {:>5} in {:>3} nets, open {:>3}, {:>8.1} mm, {:>4} vias, {} ms",
                st.stage, st.iter, st.rerouted, st.conflict_cells, st.conflict_nets, st.missing, st.length, st.vias, st.ms
            );
        }
        true
    });
    let roles: Vec<&str> = r.roles.iter().map(|x| x.name()).collect();
    println!(
        "route      grid {} mm ({} x {} x {}), layers {}, {} nets, {:.1} s",
        p.grid,
        r.nx,
        r.ny,
        r.nl,
        roles.join(","),
        r.net_count(),
        t0.elapsed().as_secs_f64()
    );
    for w in &r.warnings {
        println!("  warning: {w}");
    }
    let planes: Vec<&str> = r.plane_nets().iter().map(|&n| b.net_name(n)).collect();
    if !planes.is_empty() {
        println!("  planes     {} (pads get a via to the plane)", planes.join(" "));
    }
    for (n, k) in r.failed() {
        println!("  failed     {} ({} link(s))", b.net_name(n), k);
    }
    kicad::save(&b, &doc, Path::new(out), &kicad::SaveOptions::default())?;
    let rep = drc::check(&b);
    print_check(&b, &rep);
    if let Some(f) = a.get("svg") {
        std::fs::write(f, svg::render(&b, &rep.airwires)).map_err(|e| format!("{f}: {e}"))?;
    }
    println!("wrote {out}");
    Ok(rep.count("clearance") == 0 && rep.count("edge") == 0)
}
