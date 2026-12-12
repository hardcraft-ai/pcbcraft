// SPDX-License-Identifier: Apache-2.0
//! Spike: stage 1 of the placement funnel (docs/placement-funnel.md). A thousand placements of one
//! real board at once on the GPU, the same sums on the CPU to check them and to see the gain, and
//! the engine's own placer (simulated annealing) as the yardstick, from scratch and as the polish
//! of the GPU's best.
//!
//!   cargo run --release -- [BOARD] [--cands N] [--iters I] [--cpu N] [--polish K] [--out DIR]

mod cpu;
mod evo;
mod gpu;
mod legal;
mod macros;
mod plan;
mod problem;
mod stage2;
mod view;
mod xanneal;

use pcbcraft::{kicad, place, svg};
use problem::Problem;
use std::path::PathBuf;
use std::time::Instant;

pub struct Run {
    pub cands: usize,
    pub iters: usize,
    pub gamma0: f32,
    pub gamma1: f32,
    pub lam0: f32,
    pub lam1: f32,
    pub lr0: f32,
    pub lr1: f32,
    pub mu: f32,
    pub penalty: f32,
    /// Turns are chosen every so many steps, until this share of the run.
    pub rot_every: usize,
    pub rot_until: f32,
    /// Annealing at the end of stage 1: rounds, moves per candidate in a round, temperature and
    /// reach (mm) from start to end.
    pub asteps: usize,
    pub amoves: usize,
    pub t0: f32,
    pub t1: f32,
    pub r0: f32,
    pub r1: f32,
    /// Evolution after the annealing: generations, rounds of annealing for each generation's
    /// children, the share kept as the elite, and the children's temperature and reach.
    pub gens: usize,
    pub grounds: usize,
    pub elite: f32,
    pub gt0: f32,
    pub gt1: f32,
    pub gr0: f32,
    pub gr1: f32,
    /// Cross parents (1) or only copy the first (0), for comparison.
    pub cross: bool,
    /// Islands of the population, each evolving on its own.
    pub islands: usize,
    /// Share of the population the parents come from (0: the elite).
    pub pool: f32,
    /// Most of the population one line may hold (0: no limit).
    pub cap: f32,
    /// Share of the time the GPU works: below 1 it rests after every piece as long as the piece
    /// took in proportion (0.5: as long as it worked), so the machine stays light.
    pub duty: f32,
    /// Length of a net's box on the GPU: 0 Manhattan, 1 mean of Manhattan and straight, 2 octilinear.
    pub metric: u32,
    /// With metric 1: the share of a net's length that runs straight.
    pub diag: f32,
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn f(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn arg<T: std::str::FromStr>(a: &[String], name: &str, def: T) -> T {
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(def)
}

fn line(name: &str, s: [f32; 4]) {
    println!("  {name:<28} wire {:>8.1}  overlap {:>7.1} mm²  outside {:>6.1} mm²  total {:>8.1}", s[0], s[1], s[2], s[3]);
}

fn main() -> Result<(), String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let home = std::env::var("HOME").unwrap_or_default();
    let path = a.first().filter(|x| !x.starts_with("--")).cloned().unwrap_or(format!("{home}/PCBCraft/PGM2023/kicad/PGM2023.kicad_pcb"));
    let out: PathBuf = arg(&a, "--out", "out".to_string()).into();
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let run = Run {
        cands: arg(&a, "--cands", 1024),
        iters: arg(&a, "--iters", 1500),
        gamma0: arg(&a, "--gamma0", 4.0),
        gamma1: arg(&a, "--gamma1", 0.3),
        lam0: arg(&a, "--lam0", 0.02),
        lam1: arg(&a, "--lam1", 1000.0),
        lr0: arg(&a, "--lr0", 2.0),
        lr1: arg(&a, "--lr1", 0.02),
        mu: arg(&a, "--mu", 5.0),
        penalty: arg(&a, "--penalty", 100.0),
        rot_every: arg(&a, "--rot-every", 40),
        rot_until: arg(&a, "--rot-until", 0.8),
        asteps: arg(&a, "--asteps", 300),
        amoves: arg(&a, "--amoves", 100),
        t0: arg(&a, "--t0", 3.0),
        t1: arg(&a, "--t1", 0.02),
        r0: arg(&a, "--r0", 3.0),
        r1: arg(&a, "--r1", 0.25),
        gens: arg(&a, "--gens", 10),
        grounds: arg(&a, "--grounds", 100),
        elite: arg(&a, "--elite", 0.1),
        gt0: arg(&a, "--gt0", 1.0),
        gt1: arg(&a, "--gt1", 0.02),
        gr0: arg(&a, "--gr0", 2.0),
        gr1: arg(&a, "--gr1", 0.25),
        cross: arg(&a, "--cross", 0) != 0,
        islands: arg(&a, "--islands", 1),
        pool: arg(&a, "--pool", 0.0),
        cap: arg(&a, "--cap", 0.1),
        duty: arg(&a, "--duty", 1.0),
        metric: arg(&a, "--metric", 0),
        diag: arg(&a, "--diag", 0.5),
    };
    let n_cpu: usize = arg(&a, "--cpu", 32);
    let polish: usize = arg(&a, "--polish", cores());
    let seed: u64 = arg(&a, "--seed", 1);

    let (mut board, doc) = kicad::load(std::path::Path::new(&path))?;
    board.drop_copper();
    // What the GPU does not weigh, the engine must not either, for a fair race: the edges and
    // distances wished for by component classes, and the lining up of small parts. Ties and sheet
    // groups both have. --wishes keeps them for the engine.
    let wishes = a.iter().any(|x| x == "--wishes");
    println!(
        "wishes on the board: {} edge, {} apart, {} out of areas; for the engine {}",
        board.part_edge.len(),
        board.part_apart.len(),
        board.part_out_of.len(),
        if wishes { "kept" } else { "taken away, and no lining up" }
    );
    // The schematic's word (fields `PCBCraft Group`, `PCBCraft Edge`, and the edges of component
    // classes), read before the wishes are taken from the engine.
    let (sch, sch_none) = plan::from_fields(&board, &board.part_edge);
    if sch.has_macros || sch.has_edges || !sch_none.is_empty() {
        let g: Vec<String> = sch.macros.iter().map(|m| format!("{}: {}", m.0, m.1.join(" "))).collect();
        let e: Vec<String> = sch.edges.iter().map(|e| format!("{} {}", e.0, plan::EDGES[e.1 as usize - 1])).collect();
        println!("from the schematic: macros [{}], edges [{}], kept out of macros [{}]", g.join("; "), e.join(", "), sch_none.join(" "));
    }
    if !wishes {
        board.part_edge.clear();
        board.part_apart.clear();
        board.part_out_of.clear();
    }
    // `--plan FILE`: macros, edges and locks as a person (or an AI with them) set them; see plan.rs.
    let plan_in: Option<plan::Plan> = match a.iter().position(|s| s == "--plan").and_then(|k| a.get(k + 1)) {
        Some(f) => Some(plan::parse(&std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?)?),
        None => None,
    };
    if let Some(pl) = &plan_in {
        for p in board.parts.iter_mut().filter(|p| pl.locks.contains(&p.refdes)) {
            p.locked = true;
        }
        let known: std::collections::HashSet<&str> = board.parts.iter().map(|p| p.refdes.as_str()).collect();
        let names = pl.locks.iter().chain(pl.edges.iter().map(|e| &e.0)).chain(pl.macros.iter().flat_map(|m| std::iter::once(&m.0).chain(m.1.iter())));
        let unknown: Vec<&String> = names.filter(|r| !known.contains(r.as_str())).collect();
        if !unknown.is_empty() {
            return Err(format!("the plan names parts the board does not have: {unknown:?}"));
        }
    }
    // `--lock R1,R2`: these parts stay where the board has them (as a designer locks them).
    if let Some(l) = a.iter().position(|s| s == "--lock").and_then(|k| a.get(k + 1)) {
        let want: Vec<&str> = l.split(',').collect();
        for p in board.parts.iter_mut().filter(|p| want.contains(&p.refdes.as_str())) {
            p.locked = true;
        }
    }
    let locked: Vec<&str> = board.parts.iter().filter(|p| p.locked).map(|p| p.refdes.as_str()).collect();
    println!("locked parts: {}", locked.join(" "));
    // `--macros S`: show the parts that belong together (share S of a part's own nets to one other).
    if let Some(sh) = a.iter().position(|s| s == "--macros").and_then(|k| a.get(k + 1)).and_then(|v| v.parse::<f64>().ok()) {
        let ms = macros::find(&board, sh, arg(&a, "--mwide", 6), arg(&a, "--mpins", 8), arg(&a, "--mconn", 0.0), arg(&a, "--mconnpins", 32));
        let n: usize = ms.iter().map(|m| m.members.len()).sum();
        println!("macros at share {sh}: {} macros, {} of {} parts in them", ms.len(), n, board.parts.len());
        for m in &ms {
            let r: Vec<String> = m.members.iter().map(|&i| format!("{} ({})", board.parts[i].refdes, board.parts[i].value)).collect();
            println!("  {}", r.join(" + "));
        }
        if a.iter().any(|s| s == "--macros-only") {
            return Ok(());
        }
    }
    // `--mplace S`: macros at share S laid out once round their anchors, and the board placed with
    // each macro as one part; the boards are expanded to the full board for routing and saving.
    let full = board.clone();
    let mut seats: Vec<macros::Seat> = Vec::new();
    let mut copper: Vec<macros::Copper> = Vec::new();
    let mplace = a.iter().position(|s| s == "--mplace").and_then(|k| a.get(k + 1)).and_then(|v| v.parse::<f64>().ok());
    let from_plan = plan_in.as_ref().is_some_and(|p| p.has_macros);
    let mut ms_used: Vec<macros::Macro> = Vec::new();
    // Where each macro came from (by anchor), for --plan-out: the plan file, the schematic, inferred.
    let mut ms_from: std::collections::HashMap<usize, &str> = Default::default();
    if mplace.is_some() || from_plan || sch.has_macros {
        let idx = |r: &str| board.parts.iter().position(|p| p.refdes == r).unwrap();
        let given = |pl: &plan::Plan| -> Vec<macros::Macro> { pl.macros.iter().map(|(an, mem)| macros::Macro { anchor: idx(an), members: std::iter::once(idx(an)).chain(mem.iter().map(|r| idx(r))).collect() }).filter(|m| m.members.len() >= 2).collect() };
        let ms: Vec<macros::Macro> = if from_plan {
            let v = given(plan_in.as_ref().unwrap());
            ms_from.extend(v.iter().map(|m| (m.anchor, "plan")));
            v
        } else {
            // The schematic's groups as they are; the inference fills in round them, leaving out the
            // parts the schematic has grouped or kept out.
            let mut v = given(&sch);
            ms_from.extend(v.iter().map(|m| (m.anchor, "schematic")));
            if let Some(sh) = mplace {
                let taken: std::collections::HashSet<usize> = v.iter().flat_map(|m| m.members.iter().copied()).chain(sch_none.iter().map(|r| idx(r))).collect();
                for mut m in macros::find(&board, sh, arg(&a, "--mwide", 6), arg(&a, "--mpins", 8), arg(&a, "--mconn", 0.0), arg(&a, "--mconnpins", 32)) {
                    if taken.contains(&m.anchor) {
                        continue;
                    }
                    m.members.retain(|i| !taken.contains(i));
                    if m.members.len() >= 2 {
                        ms_from.insert(m.anchor, "inferred");
                        v.push(m);
                    }
                }
            }
            v
        };
        ms_used = ms.clone();
        for m in &ms {
            seats.extend(macros::arrange(&board, m, arg(&a, "--mgap", 0.25), arg(&a, "--mgapa", 1.0), arg(&a, "--marea", 1.0), arg(&a, "--mlink", 0.0), arg(&a, "--mfree", 2)));
        }
        let built = macros::build(&board, &seats);
        for m in &ms {
            let parts: f64 = m.members.iter().map(|&i| board.parts[i].body.area()).sum();
            let (_, total) = macros::fill(&board, &built, m.anchor);
            println!("  macro {:<5} {:>2} parts, box {:>6.1} mm², bodies fill {:>3.0} %", board.parts[m.anchor].refdes, m.members.len(), total, 100.0 * parts / total.max(1e-9));
        }
        board = built;
        // `--preroute`: each macro's own links routed once; the copper rides with the macro.
        if a.iter().any(|s| s == "--preroute") {
            let t = Instant::now();
            // Macros with a part of very fine pitch (vias in pads) are left to the main routing.
            let anchors: Vec<usize> = ms.iter().filter(|m| !m.members.iter().any(|&i| macros::fine_pitch(&full.parts[i]))).map(|m| m.anchor).collect();
            let skipped: Vec<&str> = ms.iter().filter(|m| !anchors.contains(&m.anchor)).map(|m| full.parts[m.anchor].refdes.as_str()).collect();
            println!("  not prerouted (fine pitch): {}", skipped.join(" "));
            let next = std::sync::atomic::AtomicUsize::new(0);
            let res = std::sync::Mutex::new(Vec::new());
            std::thread::scope(|sc| {
                for _ in 0..cores().min(anchors.len()) {
                    sc.spawn(|| loop {
                        let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&an) = anchors.get(k) else { break };
                        let cu = macros::preroute(&full, an, &seats);
                        res.lock().unwrap().push(cu);
                    });
                }
            });
            copper = res.into_inner().unwrap();
            copper.sort_by_key(|c| c.anchor);
            for cu in &copper {
                println!("  prerouted {:<5} {:>3} tracks {:>2} vias, {} open, {:.0} ms", full.parts[cu.anchor].refdes, cu.tracks.len(), cu.vias.len(), cu.open, cu.ms);
            }
            println!("  macros prerouted in {:.1} s", t.elapsed().as_secs_f64());
            macros::cover_copper(&full, &mut board, &copper);
        }
        println!("macro board: {} macros, {} parts folded into them, {} parts left to place", ms.len(), seats.len(), board.parts.len());
        if let Some(o) = a.iter().position(|s| s == "--out").and_then(|k| a.get(k + 1)) {
            let _ = std::fs::create_dir_all(o);
            let _ = std::fs::write(std::path::Path::new(o).join("macros-as-drawn.svg"), svg::render(&macros::expand(&full, &board, &seats), &[]));
        }
    }
    let ex = |b: &pcbcraft::board::Board| {
        if seats.is_empty() {
            return b.clone();
        }
        let mut e = macros::expand(&full, b, &seats);
        macros::lay_copper(&full, &mut e, &copper);
        e
    };
    // `--tetris`: each macro as its parts' own boxes (and its copper's) to the placer, not one box.
    let mut shapes: std::collections::HashMap<String, problem::Shape> = Default::default();
    if !seats.is_empty() && a.iter().any(|s| s == "--tetris") {
        let anchors: std::collections::BTreeSet<usize> = seats.iter().map(|s| s.anchor).collect();
        for &an in &anchors {
            let sh = macros::shape(&full, an, &seats, &copper, arg(&a, "--room", 1.0));
            println!("  tetris {:<5} {:>2} boxes", full.parts[an].refdes, sh.boxes.len());
            shapes.insert(full.parts[an].refdes.clone(), sh);
        }
    }
    let mut pr = Problem::from_board_shaped(&board, arg(&a, "--room", 1.0), &shapes);
    // `--edges-as-drawn`: connectors whose body lies within `--edge-near` mm (default 1) of the edge
    // margin on the board as drawn are bound to that edge, turned as drawn, free to slide along it.
    // (On a real board the designer says which, as KiCad's component classes do for the engine.)
    let file_edges = plan_in.as_ref().filter(|p| p.has_edges);
    let mut edges: Vec<(String, u32)> = file_edges.map_or_else(|| sch.edges.clone(), |pl| pl.edges.clone());
    let mut edge_from: std::collections::HashMap<String, &str> = edges.iter().map(|e| (e.0.clone(), if file_edges.is_some() { "plan" } else { "schematic" })).collect();
    if !plan_in.as_ref().is_some_and(|p| p.has_edges) && a.iter().any(|s| s == "--edges-as-drawn") {
        let near: f64 = arg(&a, "--edge-near", 1.0);
        let inner = full.bbox().grow(-problem::EDGE_MARGIN);
        for p in &board.parts {
            if p.locked || !matches!(pcbcraft::names::prefix(&p.refdes).as_str(), "J" | "P" | "CN" | "X" | "USB") {
                continue;
            }
            let Some(f) = full.parts.iter().find(|q| q.refdes == p.refdes) else { continue };
            let b = f.abs_body();
            let d = [b.lo.x - inner.lo.x, b.lo.y - inner.lo.y, inner.hi.x - b.hi.x, inner.hi.y - b.hi.y];
            let (k, dk) = d.iter().enumerate().min_by(|x, y| x.1.total_cmp(y.1)).unwrap();
            if *dk < near && !edge_from.contains_key(&p.refdes) {
                edge_from.insert(p.refdes.clone(), "as drawn");
                edges.push((p.refdes.clone(), k as u32 + 1));
            }
        }
    }
    let mut bound = Vec::new();
    for (r, k) in &edges {
        // A member of a macro is bound through its anchor (the macro moves as one).
        let Some(i) = board.parts.iter().position(|p| &p.refdes == r) else {
            println!("  edge {r}: in a macro of another anchor, not bound");
            continue;
        };
        if pr.movable[i] {
            pr.edge[i] = *k;
            pr.fix_turn[i] = 0;
            bound.push(format!("{r} {}", plan::EDGES[*k as usize - 1]));
        }
    }
    if !bound.is_empty() {
        println!("bound to edges: {}", bound.join(", "));
    }
    // `--plan-out FILE`: what is used now (inferred or given), for a person to look over and change.
    if let Some(f) = a.iter().position(|s| s == "--plan-out").and_then(|k| a.get(k + 1)) {
        use std::fmt::Write;
        let mut t = String::from("# Placement plan: change it and run with --plan FILE.\n# macro ANCHOR: MEMBERS  (laid out once round the anchor, placed as one)\n");
        if ms_used.is_empty() {
            t.push_str("macros none\n");
        }
        for m in &ms_used {
            let an = &full.parts[m.anchor];
            let mem: Vec<&str> = m.members[1..].iter().map(|&i| full.parts[i].refdes.as_str()).collect();
            let vals: Vec<String> = m.members.iter().map(|&i| format!("{} {}", full.parts[i].refdes, full.parts[i].value)).collect();
            let _ = writeln!(t, "macro {}: {}    # {}: {}", an.refdes, mem.join(" "), ms_from.get(&m.anchor).unwrap_or(&"inferred"), vals.join(", "));
        }
        t.push_str("# edge REF left|top|right|bottom  (flush with that edge, turned as drawn, free along it)\n");
        if edges.is_empty() {
            t.push_str("edges none\n");
        }
        for (r, k) in &edges {
            let _ = writeln!(t, "edge {r} {}    # {}", plan::EDGES[*k as usize - 1], edge_from.get(r).unwrap_or(&"plan"));
        }
        let locked: Vec<&str> = full.parts.iter().filter(|p| p.locked).map(|p| p.refdes.as_str()).collect();
        let _ = writeln!(t, "# lock REF ...  (stay where the board has them)\nlock {}", locked.join(" "));
        std::fs::write(f, t).map_err(|e| e.to_string())?;
        println!("plan written to {f}");
    }
    // The engine measures a net by its minimum spanning tree, the GPU by its box (half perimeter);
    // for a net of many pins the tree is longer than the box. `--mstw 1` weighs each net by how much
    // longer, by its number of pins (a table of the kind RISA uses), so that the GPU sees large nets
    // as the engine does.
    if arg(&a, "--mstw", 0) != 0 {
        const Q: [(f32, f32); 16] = [
            (3.0, 1.0), (4.0, 1.08), (5.0, 1.15), (6.0, 1.22), (7.0, 1.28), (8.0, 1.34), (9.0, 1.40), (10.0, 1.45),
            (15.0, 1.69), (20.0, 1.89), (25.0, 2.07), (30.0, 2.23), (35.0, 2.39), (40.0, 2.54), (45.0, 2.66), (50.0, 2.79),
        ];
        let q = |k: f32| {
            if k <= 3.0 {
                return 1.0;
            }
            if k >= 50.0 {
                return 2.79 + 0.026 * (k - 50.0);
            }
            let j = Q.iter().position(|x| x.0 >= k).unwrap();
            let (a, b) = (Q[j - 1], Q[j]);
            a.1 + (b.1 - a.1) * (k - a.0) / (b.0 - a.0)
        };
        for n in 0..pr.net_w.len() {
            let [s, e] = pr.net_range[n];
            pr.net_w[n] *= q((e - s) as f32);
        }
    }
    let bb = board.bbox();
    println!("{path}");
    println!(
        "board {:.1} x {:.1} mm, parts {} ({} move), pins {}, nets {} (ties and sheets included)",
        bb.w(),
        bb.h(),
        pr.np,
        pr.n_movable(),
        pr.npin(),
        pr.nn()
    );
    let area = |halo: bool| -> f32 {
        (0..pr.np)
            .filter(|i| pr.movable[*i])
            .map(|i| {
                let (e, h) = (pr.ext[i * 4], if halo { 0.0 } else { pr.halo[i] });
                (e[2] - e[0] - 2.0 * h) * (e[3] - e[1] - 2.0 * h)
            })
            .sum()
    };
    let room = (pr.inner[2] - pr.inner[0]) * (pr.inner[3] - pr.inner[1]);
    println!("parts cover {:.0} % of the room inside the edge margin, {:.0} % with their halos", 100.0 * area(false) / room, 100.0 * area(true) / room);
    let (hpos, hturn) = pr.read(&board);
    println!("\nyardsticks");
    line("the board as drawn", cpu::score(&pr, &hpos, &hturn, run.penalty));

    // Random starts: middles anywhere on the board, half the parts turned.
    let (c, np) = (run.cands, pr.np);
    let starts = |seed: u64| {
        let mut rng = Rng(seed);
        let mut pos0 = Vec::with_capacity(c * np);
        let mut turn0 = Vec::with_capacity(c * np);
        let inner = pr.inner;
        for _ in 0..c {
            for i in 0..np {
                if pr.movable[i] {
                    pos0.push([inner[0] + rng.f() * (inner[2] - inner[0]), inner[1] + rng.f() * (inner[3] - inner[1])]);
                    let t = if rng.f() < 0.5 { 0 } else { (rng.next() % 4) as u32 };
                    turn0.push(if pr.fix_turn[i] >= 0 { pr.fix_turn[i] as u32 } else { t });
                } else {
                    pos0.push(hpos[i]);
                    turn0.push(0);
                }
            }
        }
        (pos0, turn0)
    };
    let (pos0, turn0) = starts(seed);

    // The window: the run to watch, nothing else.
    if a.iter().any(|x| x == "--view") {
        let g = gpu::Gpu::new()?;
        println!("GPU {}; R again from new starts, F full screen, Esc close", g.name);
        let outline = [bb.lo.x as f32, bb.lo.y as f32, bb.hi.x as f32, bb.hi.y as f32];
        let shots = a.iter().position(|x| x == "--shots").and_then(|i| a.get(i + 1)).map(PathBuf::from);
        return view::show(&g, &pr, &run, &starts, seed, outline, arg(&a, "--secs", if run.gens > 0 { 14.0 } else { 8.0 }), shots);
    }

    // The engine's placer from scratch, one seed per core, as the yardstick.
    let mut pp = place::PlaceParams { weak_nets: board.zone_nets(), seed, ..Default::default() };
    if !wishes {
        pp.align_weight = 0.0;
        pp.shy = 0.0;
        pp.orient_weight = 0.0;
    }
    let seeds: usize = arg(&a, "--seeds", cores());
    let t = Instant::now();
    let jobs: Vec<_> = (0..seeds).map(|k| (board.clone(), place::PlaceParams { seed: seed + k as u64, ..pp.clone() })).collect();
    let eng = engine_many(jobs);
    let engine_ms = t.elapsed().as_secs_f64() * 1000.0;
    let ebest = summary(&pr, &run, &format!("engine place x{seeds} ({engine_ms:.0} ms)"), &eng);
    std::fs::write(out.join("engine.svg"), svg::render(&ex(&eng[ebest].0), &[])).map_err(|e| e.to_string())?;
    kicad::save(&ex(&eng[ebest].0), &doc, &out.join("engine.kicad_pcb"), &Default::default())?;

    // The GPU.
    let g = gpu::Gpu::new()?;
    // A small first run, to leave the compiling of the shader out of the timing.
    let warm = Run { cands: 8, iters: 10, gens: 1, ..run };
    let _ = g.run(&pr, &warm, &pos0[..8 * np], &turn0[..8 * np]);
    let go = g.run(&pr, &run, &pos0, &turn0);
    let steps = (c * run.iters) as f64;
    println!(
        "\nGPU {}: {} candidates, {} smooth steps in {:.0} ms ({:.2} M candidate-steps/s), then {} x {} annealing moves in {:.0} ms",
        g.name,
        c,
        run.iters,
        go.ms_descent,
        steps / go.ms_descent / 1000.0,
        run.asteps,
        run.amoves,
        go.ms_anneal
    );
    println!("  net boxes kept by the annealing vs read anew: largest difference {:.4} mm", go.cache_err);
    if !go.history.is_empty() {
        println!(
            "  evolution: {} generations ({} elite, children {} rounds of annealing) in {:.0} ms; best wire by generation:",
            run.gens,
            ((c as f32 * run.elite).round() as usize).clamp(2, c),
            run.grounds,
            go.ms_evolve
        );
        println!("    {}", go.history.iter().map(|h| format!("{:.0}", h[3])).collect::<Vec<_>>().join(" "));
        println!("  lines alive: {}", go.lines.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(" "));
    }
    let mut order: Vec<usize> = (0..c).collect();
    order.sort_by(|x, y| go.score[*x][3].total_cmp(&go.score[*y][3]));
    let legal = go.score.iter().filter(|s| s[1] + s[2] < 1.0).count();
    {
        // A judge of our own: each net's minimum spanning tree in each measure, best of the top 20.
        let top: Vec<usize> = order.iter().take(20).copied().collect();
        let names = ["Manhattan", "mixed", "octilinear"];
        let v: Vec<String> = (0..3u32)
            .map(|m| {
                let b = top.iter().map(|&k| judge(&pr, &go.pos[k * np..(k + 1) * np], &go.turn[k * np..(k + 1) * np], m, run.diag)).fold(f32::MAX, f32::min);
                format!("{} {:.1}", names[m as usize], b)
            })
            .collect();
        println!("  judge, trees in each measure, best of the top 20: {}", v.join(", "));
    }
    line("best", go.score[order[0]]);
    faults(&pr, &go.pos[order[0] * np..(order[0] + 1) * np], &go.turn[order[0] * np..(order[0] + 1) * np]);
    line("10th", go.score[order[9.min(c - 1)]]);
    line("median", go.score[order[c / 2]]);
    println!("  nearly legal (overlap + outside < 1 mm²): {legal} of {c}");

    // The CPU, the same sums for the first candidates.
    if n_cpu > 0 {
        let n = n_cpu.min(c);
        let co = cpu::run(&pr, &Run { cands: n, ..run }, &pos0, &turn0, n);
        // The CPU has only the smooth placement: the GPU the same, for the check.
        let gs = g.run(&pr, &Run { cands: n, asteps: 0, gens: 0, ..run }, &pos0[..n * np], &turn0[..n * np]);
        let per = co.ms / n as f64;
        println!(
            "\nCPU {} threads: {} candidates in {:.0} ms ({:.1} ms each; {} would take {:.1} s, the GPU {:.1}x faster)",
            std::thread::available_parallelism().map(|x| x.get()).unwrap_or(0),
            n,
            co.ms,
            per,
            c,
            per * c as f64 / 1000.0,
            per * c as f64 / go.ms_descent
        );
        let mut diff: Vec<f32> = (0..n).map(|k| (co.score[k][0] - gs.score[k][0]).abs() / co.score[k][0].max(1.0)).collect();
        diff.sort_by(f32::total_cmp);
        println!("  wire GPU vs CPU, same starts: median difference {:.2} %, largest {:.2} %", diff[n / 2] * 100.0, diff[n - 1] * 100.0);
    }

    // `--keep K`: the GPU's K best boards as they are (legal from the annealing), clones left out
    // (a board whose figure lies within 0.5 of one kept already), for routing.
    let keep: usize = arg(&a, "--keep", 0);
    if keep > 0 {
        let mut kept: Vec<usize> = Vec::new();
        for &k in &order {
            if kept.len() >= keep {
                break;
            }
            if go.score[k][1] + go.score[k][2] > 1.0 || kept.iter().any(|&j| (go.score[j][3] - go.score[k][3]).abs() < 0.5) {
                continue;
            }
            kept.push(k);
        }
        for (r, &k) in kept.iter().enumerate() {
            let mut b = board.clone();
            pr.apply(&mut b, &go.pos[k * np..(k + 1) * np], &go.turn[k * np..(k + 1) * np]);
            kicad::save(&ex(&b), &doc, &out.join(format!("gpu-{:02}.kicad_pcb", r + 1)), &Default::default())?;
        }
        println!("  kept {} boards of the GPU as gpu-NN.kicad_pcb", kept.len());
    }

    // `--quick N`: stage 2 quick. The GPU's N best (clones left out), the engine's boards and the
    // board as drawn, each routed a few rounds (`--qrounds`, default 5) side by side: how much
    // still overlaps says how easy the placement is to route.
    let nq: usize = arg(&a, "--quick", 0);
    if nq > 0 {
        let rounds: usize = arg(&a, "--qrounds", 5);
        // How much overlap of the rooms round the parts (mm²) a board may keep and still be routed.
        let qmax: f32 = arg(&a, "--qmax", 1.0);
        let mut picks: Vec<usize> = Vec::new();
        for &k in &order {
            if picks.len() >= nq {
                break;
            }
            if go.score[k][1] + go.score[k][2] > qmax || picks.iter().any(|&j| (go.score[j][3] - go.score[k][3]).abs() < 0.5) {
                continue;
            }
            picks.push(k);
        }
        let mut names: Vec<String> = Vec::new();
        let mut boards: Vec<pcbcraft::board::Board> = Vec::new();
        let mut gpu_fig: Vec<Option<f32>> = Vec::new();
        for (r, &k) in picks.iter().enumerate() {
            let mut b = board.clone();
            pr.apply(&mut b, &go.pos[k * np..(k + 1) * np], &go.turn[k * np..(k + 1) * np]);
            names.push(format!("gpu {:2}", r + 1));
            boards.push(ex(&b));
            gpu_fig.push(Some(go.score[k][3]));
        }
        // `--xlam 0,20,50`: the first `--xn` GPU picks annealed on the CPU with tree + λ · weighted
        // crossings (`--xsteps` moves each), so the router can say whether the term helps.
        let xlam: Vec<f32> = a.iter().position(|s| s == "--xlam").and_then(|k| a.get(k + 1)).map(|s| s.split(',').filter_map(|v| v.parse().ok()).collect()).unwrap_or_default();
        if !xlam.is_empty() {
            let xn: usize = arg(&a, "--xn", 4).min(picks.len());
            let xsteps: usize = arg(&a, "--xsteps", 4000);
            let jobs: Vec<(usize, f32)> = (0..xn).flat_map(|r| xlam.iter().map(move |&l| (r, l))).collect();
            let t = Instant::now();
            let res = std::sync::Mutex::new(Vec::new());
            let next = std::sync::atomic::AtomicUsize::new(0);
            std::thread::scope(|s| {
                for _ in 0..cores().min(jobs.len()) {
                    s.spawn(|| loop {
                        let j = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&(r, l)) = jobs.get(j) else { break };
                        let k = picks[r];
                        let (p, tt) = xanneal::anneal(&pr, &go.pos[k * np..(k + 1) * np], &go.turn[k * np..(k + 1) * np], l, xsteps, seed + j as u64);
                        res.lock().unwrap().push((j, p, tt));
                    });
                }
            });
            let mut res = res.into_inner().unwrap();
            res.sort_by_key(|x| x.0);
            println!("\nCPU anneal of {} GPU boards × λ {:?}, {} moves each: {:.1} s", xn, xlam, xsteps, t.elapsed().as_secs_f64());
            for (j, p, tt) in res {
                let (r, l) = jobs[j];
                let mut b = board.clone();
                pr.apply(&mut b, &p, &tt);
                names.push(format!("g{} λ{}", r + 1, l));
                boards.push(ex(&b));
                gpu_fig.push(None);
            }
        }
        for (r, (b, _)) in eng.iter().enumerate() {
            names.push(format!("engine {r}"));
            boards.push(ex(b));
            gpu_fig.push(None);
        }
        names.push("as drawn".into());
        boards.push(full.clone());
        gpu_fig.push(None);
        // Measures on the full boards, macros opened.
        let prf = Problem::from_board(&full, 1.0);
        let t = Instant::now();
        let qs = stage2::quick_many(&boards, rounds, cores());
        println!("
stage 2 quick: {} boards routed {} rounds on {} cores in {:.1} s", boards.len(), rounds, cores(), t.elapsed().as_secs_f64());
        println!("  {:<10} {:>7} {:>7} {:>8} {:>8} {:>5} {:>5} {:>7} {:>5} {:>6} {:>6}", "board", "GPU", "tree", "overlap1", "overlapN", "nets", "open", "length", "vias", "s", "setup");
        let tree: Vec<f32> = boards.iter().map(|b| {
            let (p, t) = prf.read(b);
            judge(&prf, &p, &t, 0, 0.0)
        }).collect();
        let mut idx: Vec<usize> = (0..boards.len()).collect();
        idx.sort_by_key(|&i| qs[i].overlaps);
        for &i in &idx {
            let q = &qs[i];
            println!(
                "  {:<10} {:>7} {:>7.0} {:>8} {:>8} {:>5} {:>5} {:>7.0} {:>5} {:>6.1} {:>6.1}",
                names[i],
                gpu_fig[i].map_or("".into(), |g| format!("{g:.0}")),
                tree[i],
                q.first,
                q.overlaps,
                q.nets,
                q.open,
                q.length,
                q.vias,
                q.ms / 1000.0,
                q.ms_setup / 1000.0
            );
        }
        // Does the wire predict the ease? Rank correlation over all boards.
        let rank = |v: &[f64]| {
            let mut o: Vec<usize> = (0..v.len()).collect();
            o.sort_by(|a, b| v[*a].total_cmp(&v[*b]));
            let mut r = vec![0.0; v.len()];
            for (k, &i) in o.iter().enumerate() {
                r[i] = k as f64;
            }
            r
        };
        let spear = |x: &[f64], y: &[f64]| {
            let (rx, ry) = (rank(x), rank(y));
            let n = x.len() as f64;
            let m = (n - 1.0) / 2.0;
            let c: f64 = rx.iter().zip(&ry).map(|(a, b)| (a - m) * (b - m)).sum();
            let v: f64 = rx.iter().map(|a| (a - m) * (a - m)).sum();
            c / v
        };
        let ov: Vec<f64> = qs.iter().map(|q| q.overlaps as f64).collect();
        let tr: Vec<f64> = tree.iter().map(|&x| x as f64).collect();
        println!("  rank correlation, tree length vs overlaps after {rounds} rounds: {:.2}", spear(&tr, &ov));
        // Measures of crowding the GPU could weigh, against the router's verdict.
        let figs: Vec<[f64; 16]> = boards.iter().map(|b| {
            let (p, t) = prf.read(b);
            let r = rudy(&prf, &p, &t);
            let (c, cl) = crossings(&prf, &p, &t);
            let e = escape(&prf, &p, &t);
            let g = through(&prf, &p, &t);
            [r[0], r[1], r[2], r[3], r[4], r[5], c, cl, e[0], e[1], e[2], g[0], g[1], g[2], g[3], e[3]]
        }).collect();
        if let Some(dir) = a.iter().position(|s| s == "--qmap").and_then(|k| a.get(k + 1)) {
            conflict_maps(std::path::Path::new(dir), &names, &boards, &qs)?;
        }
        let vp = via_pins(&prf);
        let vparts: std::collections::BTreeSet<&str> = (0..prf.npin()).filter(|&k| vp[k]).map(|k| prf.refdes[prf.pin_part[k] as usize].as_str()).collect();
        println!("  pins with a via in the pad: {} ({:?})", vp.iter().filter(|x| **x).count(), vparts);
        let names_b = names.clone();
        let names = ["RUDY over cap", "RUDY squares", "RUDY max", "pins per bin over 6", "RUDY+pins over cap", "spread (area of parts' box)", "crossings of net trees", "crossings, near ends weighed", "links leaving pins backwards", "backwards, weighed (1-cos)/2", "escape shortfall mm", "bodies passed by links", "share over bodies, straight", "share over bodies, best L", "length over bodies, best L", "pins facing a near edge"];
        for (m, n) in names.iter().enumerate() {
            let v: Vec<f64> = figs.iter().map(|f| f[m]).collect();
            println!("  rank correlation, {n} vs overlaps: {:.2}", spear(&v, &ov));
        }
        println!("  {:<10} {:>8} {:>9} {:>9} {:>10} {:>9} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6}", "board", "overlapN", "crossings", "weighted", "RUDY+pins", "RUDY sq", "back", "backw", "short", "passed", "shareS", "shareL", "mmL", "edge");
        for &i in &idx {
            let f = figs[i];
            println!("  {:<10} {:>8} {:>9.0} {:>9.1} {:>10.0} {:>9.0} {:>6.0} {:>6.1} {:>6.1} {:>6.0} {:>6.3} {:>6.3} {:>6.0} {:>6.1}", names_b[i], qs[i].overlaps, f[6], f[7], f[4], f[1] / 1000.0, f[8], f[9], f[10], f[11], f[12], f[13], f[14], f[15]);
        }
    }

    // Stage 2 begins: the best candidates made legal with the least movement, all cores at once.
    let n_legal: usize = arg(&a, "--legal", 200).min(c);
    let t = Instant::now();
    let picks: Vec<usize> = order.iter().take(n_legal).copied().collect();
    let mut lpos: Vec<Vec<[f32; 2]>> = picks.iter().map(|&k| go.pos[k * np..(k + 1) * np].to_vec()).collect();
    let mut lstuck = vec![0usize; n_legal];
    std::thread::scope(|s| {
        let per = n_legal.div_ceil(cores()).max(1);
        for ((chunk, st), ks) in lpos.chunks_mut(per).zip(lstuck.chunks_mut(per)).zip(picks.chunks(per)) {
            let (pr, go) = (&pr, &go);
            s.spawn(move || {
                for ((p, stk), &k) in chunk.iter_mut().zip(st.iter_mut()).zip(ks) {
                    *stk = legal::legalize(pr, p, &go.turn[k * np..(k + 1) * np]);
                }
            });
        }
    });
    let legal_ms = t.elapsed().as_secs_f64() * 1000.0;
    let lsc: Vec<[f32; 4]> = (0..n_legal).map(|m| cpu::score(&pr, &lpos[m], &go.turn[picks[m] * np..(picks[m] + 1) * np], run.penalty)).collect();
    let mut lord: Vec<usize> = (0..n_legal).collect();
    lord.sort_by(|x, y| lsc[*x][3].total_cmp(&lsc[*y][3]));
    println!("\nlegalized, {} best of the GPU ({:.0} ms; {} parts found no spot)", n_legal, legal_ms, lstuck.iter().sum::<usize>());
    line("best", lsc[lord[0]]);
    line("10th", lsc[lord[9.min(n_legal - 1)]]);
    line("median", lsc[lord[n_legal / 2]]);
    let to_board = |m: usize| {
        let mut b = board.clone();
        pr.apply(&mut b, &lpos[m], &go.turn[picks[m] * np..(picks[m] + 1) * np]);
        b
    };
    let gb = to_board(lord[0]);
    std::fs::write(out.join("gpu-legal.svg"), svg::render(&ex(&gb), &[])).map_err(|e| e.to_string())?;
    kicad::save(&ex(&gb), &doc, &out.join("gpu-legal.kicad_pcb"), &Default::default())?;

    // Then the engine's annealing as polish (refine: only the end of its cooling).
    if polish > 0 {
        let refine: f64 = arg(&a, "--refine", 0.9);
        let t = Instant::now();
        // On the board as it is, every member a part of its own with its own courtyard: a macro as
        // one part is a box round all of them, which is not its outline. The groups stay together
        // by the schematic's fields, as the engine's own placing keeps them.
        let jobs: Vec<_> = lord.iter().take(polish).enumerate().map(|(r, &m)| (ex(&to_board(m)), place::PlaceParams { refine, seed: seed + r as u64, ..pp.clone() })).collect();
        let pol = engine_many(jobs);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        println!();
        let whole = (!seats.is_empty()).then(|| Problem::from_board(&full, arg(&a, "--room", 1.0)));
        let pbest = summary(whole.as_ref().unwrap_or(&pr), &run, &format!("{polish} best legal + engine refine {refine} ({ms:.0} ms)"), &pol);
        println!("  GPU, legalizing and polish together {:.0} ms; the engine alone {:.0} ms", go.ms + legal_ms + ms, engine_ms);
        std::fs::write(out.join("polished-best.svg"), svg::render(&pol[pbest].0, &[])).map_err(|e| e.to_string())?;
        kicad::save(&pol[pbest].0, &doc, &out.join("polished-best.kicad_pcb"), &Default::default())?;
    }
    println!("\npictures and boards in {}", out.display());
    Ok(())
}

/// Parts of a candidate that stand outside the board or on others, for finding faults.
#[allow(dead_code)]
pub fn faults(pr: &Problem, pos: &[[f32; 2]], turn: &[u32]) {
    for i in 0..pr.np {
        if !pr.movable[i] {
            continue;
        }
        let e = pr.ext[i * 4 + turn[i] as usize];
        let h = pr.halo[i];
        let (lo, hi) = ([pos[i][0] + e[0] + h, pos[i][1] + e[1] + h], [pos[i][0] + e[2] - h, pos[i][1] + e[3] - h]);
        let d = [(pr.inner[0] - lo[0]).max(0.0), (pr.inner[1] - lo[1]).max(0.0), (hi[0] - pr.inner[2]).max(0.0), (hi[1] - pr.inner[3]).max(0.0)];
        if d.iter().any(|v| *v > 0.05) {
            println!("    outside {:<6} {:.1}x{:.1} mm, by {:?}", pr.refdes[i], hi[0] - lo[0], hi[1] - lo[1], d.map(|v| (v * 10.0).round() / 10.0));
        }
    }
}

/// Cores for the engine's runs: all, or `GP_CORES` of them (lighter on a machine in use).
fn cores() -> usize {
    std::env::var("GP_CORES").ok().and_then(|v| v.parse().ok()).unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4)).max(1)
}

/// The engine's placer on many boards, as many at a time as there are cores.
fn engine_many(jobs: Vec<(pcbcraft::board::Board, place::PlaceParams)>) -> Vec<(pcbcraft::board::Board, place::PlaceReport)> {
    let n = jobs.len();
    let jobs = std::sync::Mutex::new(jobs.into_iter().enumerate().collect::<Vec<_>>());
    let done = std::sync::Mutex::new(Vec::with_capacity(n));
    std::thread::scope(|s| {
        for _ in 0..cores().min(n) {
            s.spawn(|| loop {
                let Some((k, (mut b, p))) = jobs.lock().unwrap().pop() else { break };
                let rep = place::place(&mut b, &p, &mut |_, _| true);
                done.lock().unwrap().push((k, b, rep));
            });
        }
    });
    let mut d = done.into_inner().unwrap();
    d.sort_by_key(|x| x.0);
    d.into_iter().map(|(_, b, r)| (b, r)).collect()
}

/// Best and median of placements by the engine: our figures and the engine's own wire (its
/// minimum spanning trees). Returns the best.
fn summary(pr: &Problem, run: &Run, name: &str, res: &[(pcbcraft::board::Board, place::PlaceReport)]) -> usize {
    let sc: Vec<[f32; 4]> = res
        .iter()
        .map(|(b, _)| {
            let (p, t) = pr.read(b);
            cpu::score(pr, &p, &t, run.penalty)
        })
        .collect();
    let mut o: Vec<usize> = (0..res.len()).collect();
    o.sort_by(|x, y| sc[*x][3].total_cmp(&sc[*y][3]));
    let mut own: Vec<f64> = res.iter().map(|r| r.1.wire_after).collect();
    if std::env::var("GP_ALL").is_ok() {
        println!("  all: {:?}", own.iter().map(|w| w.round()).collect::<Vec<_>>());
    }
    own.sort_by(f64::total_cmp);
    println!("{name}");
    line("best", sc[o[0]]);
    line("median", sc[o[o.len() / 2]]);
    println!("  engine's own wire: best {:.1}, median {:.1}", own[0], own[own.len() / 2]);
    let mut before: Vec<f64> = res.iter().map(|r| r.1.wire_before).collect();
    before.sort_by(f64::total_cmp);
    println!("  engine's own wire of what it was given: best {:.1}, median {:.1}", before[0], before[before.len() / 2]);
    o[0]
}

/// Weighted minimum spanning trees of all nets of one candidate, in one measure (0 Manhattan, 1 a
/// share `diag` straight and the rest Manhattan, 2 octilinear).
pub fn judge(pr: &Problem, pos: &[[f32; 2]], turn: &[u32], metric: u32, diag: f32) -> f32 {
    let d = |a: [f32; 2], b: [f32; 2]| {
        let (x, y) = ((a[0] - b[0]).abs(), (a[1] - b[1]).abs());
        match metric {
            1 => (1.0 - diag) * (x + y) + diag * (x * x + y * y).sqrt(),
            2 => x.max(y) + 0.414_213_56 * x.min(y),
            _ => x + y,
        }
    };
    let mut total = 0.0;
    for n in 0..pr.net_w.len() {
        let [s, e] = pr.net_range[n];
        let pts: Vec<[f32; 2]> = (s..e)
            .map(|q| {
                let k = pr.net_pins[q as usize] as usize;
                let i = pr.pin_part[k] as usize;
                let o = pr.pin_off[k * 4 + turn[i] as usize];
                [pos[i][0] + o[0], pos[i][1] + o[1]]
            })
            .collect();
        if pts.len() < 2 {
            continue;
        }
        // Prim.
        let mut best = vec![f32::MAX; pts.len()];
        let mut done = vec![false; pts.len()];
        best[0] = 0.0;
        let mut len = 0.0;
        for _ in 0..pts.len() {
            let mut u = usize::MAX;
            for j in 0..pts.len() {
                if !done[j] && (u == usize::MAX || best[j] < best[u]) {
                    u = j;
                }
            }
            done[u] = true;
            len += best[u];
            for j in 0..pts.len() {
                if !done[j] {
                    best[j] = best[j].min(d(pts[u], pts[j]));
                }
            }
        }
        total += pr.net_w[n] * len;
    }
    total
}

/// Crowding of one placement on a grid of 2 mm bins over the room inside the edge margin: RUDY (each
/// signal net's box half perimeter spread evenly over its box) against what two routing layers
/// carry in a bin (a track and its gap 0.4 mm), and pins per bin. Returns: overflow of RUDY, sum of
/// squares of RUDY, largest RUDY, overflow of pins, overflow of RUDY with pins, area of the box
/// round all movable parts (less is tighter).
pub fn rudy(pr: &Problem, pos: &[[f32; 2]], turn: &[u32]) -> [f64; 6] {
    const B: f32 = 2.0;
    let [x0, y0, x1, y1] = pr.inner;
    let (nx, ny) = (((x1 - x0) / B).ceil() as usize, ((y1 - y0) / B).ceil() as usize);
    let cap = 2.0 * B * B / 0.4;
    let mut d = vec![0f32; nx * ny];
    let mut pins = vec![0f32; nx * ny];
    let pin_at = |k: usize| {
        let i = pr.pin_part[k] as usize;
        let o = pr.pin_off[k * 4 + turn[i] as usize];
        [pos[i][0] + o[0], pos[i][1] + o[1]]
    };
    for k in 0..pr.pin_part.len() {
        let p = pin_at(k);
        let bx = (((p[0] - x0) / B).floor().max(0.0) as usize).min(nx - 1);
        let by = (((p[1] - y0) / B).floor().max(0.0) as usize).min(ny - 1);
        pins[by * nx + bx] += 1.0;
    }
    for n in 0..pr.net_w.len() {
        if (pr.net_w[n] - 1.0).abs() > 1e-6 {
            continue;
        }
        let [s, e] = pr.net_range[n];
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for q in s..e {
            let p = pin_at(pr.net_pins[q as usize] as usize);
            for a in 0..2 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        if e - s < 2 {
            continue;
        }
        // A box thinner than a bin is taken as a bin wide, round its middle.
        for a in 0..2 {
            if hi[a] - lo[a] < B {
                let m = (hi[a] + lo[a]) / 2.0;
                lo[a] = m - B / 2.0;
                hi[a] = m + B / 2.0;
            }
        }
        let wire = (hi[0] - lo[0]) + (hi[1] - lo[1]) - B;
        let dens = wire.max(0.5) / ((hi[0] - lo[0]) * (hi[1] - lo[1]));
        let bx0 = (((lo[0] - x0) / B).floor().max(0.0) as usize).min(nx - 1);
        let bx1 = (((hi[0] - x0) / B).floor().max(0.0) as usize).min(nx - 1);
        let by0 = (((lo[1] - y0) / B).floor().max(0.0) as usize).min(ny - 1);
        let by1 = (((hi[1] - y0) / B).floor().max(0.0) as usize).min(ny - 1);
        for by in by0..=by1 {
            for bx in bx0..=bx1 {
                let (cx0, cy0) = (x0 + bx as f32 * B, y0 + by as f32 * B);
                let ox = (hi[0].min(cx0 + B) - lo[0].max(cx0)).max(0.0);
                let oy = (hi[1].min(cy0 + B) - lo[1].max(cy0)).max(0.0);
                d[by * nx + bx] += dens * ox * oy;
            }
        }
    }
    let over: f64 = d.iter().map(|&v| (v - cap).max(0.0) as f64).sum();
    let sq: f64 = d.iter().map(|&v| (v as f64) * (v as f64)).sum();
    let mx = d.iter().cloned().fold(0f32, f32::max) as f64;
    let pover: f64 = pins.iter().map(|&v| (v - 6.0).max(0.0) as f64).sum();
    let both: f64 = d.iter().zip(&pins).map(|(&v, &p)| (v + 1.0 * p - cap).max(0.0) as f64).sum();
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for i in 0..pr.np {
        if !pr.movable[i] {
            continue;
        }
        for a in 0..2 {
            lo[a] = lo[a].min(pos[i][a]);
            hi[a] = hi[a].max(pos[i][a]);
        }
    }
    [over, sq, mx, pover, both, ((hi[0] - lo[0]) * (hi[1] - lo[1])) as f64]
}

/// Crossings between the edges of the signal nets' spanning trees (Manhattan Prim, edges drawn
/// straight): two links that cross must part on two layers or go round each other. Returns the
/// count, and the count where each crossing weighs by how short the two edges are (crossings of
/// short links, in tight places, are the dear ones).
pub fn crossings(pr: &Problem, pos: &[[f32; 2]], turn: &[u32]) -> (f64, f64) {
    let pin_at = |k: usize| {
        let i = pr.pin_part[k] as usize;
        let o = pr.pin_off[k * 4 + turn[i] as usize];
        [pos[i][0] + o[0], pos[i][1] + o[1]]
    };
    let mut segs: Vec<([f32; 2], [f32; 2], usize)> = Vec::new();
    for n in 0..pr.net_w.len() {
        if (pr.net_w[n] - 1.0).abs() > 1e-6 {
            continue;
        }
        let [s, e] = pr.net_range[n];
        let pts: Vec<[f32; 2]> = (s..e).map(|q| pin_at(pr.net_pins[q as usize] as usize)).collect();
        if pts.len() < 2 {
            continue;
        }
        let m = pts.len();
        let mut best = vec![(f32::MAX, 0usize); m];
        let mut done = vec![false; m];
        best[0].0 = 0.0;
        for _ in 0..m {
            let mut u = usize::MAX;
            for j in 0..m {
                if !done[j] && (u == usize::MAX || best[j].0 < best[u].0) {
                    u = j;
                }
            }
            done[u] = true;
            if u != 0 {
                segs.push((pts[best[u].1], pts[u], n));
            }
            for j in 0..m {
                let d = (pts[u][0] - pts[j][0]).abs() + (pts[u][1] - pts[j][1]).abs();
                if !done[j] && d < best[j].0 {
                    best[j] = (d, u);
                }
            }
        }
    }
    let cross = |a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]| {
        let o = |p: [f32; 2], q: [f32; 2], r: [f32; 2]| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
        let (d1, d2, d3, d4) = (o(a, b, c), o(a, b, d), o(c, d, a), o(c, d, b));
        d1 * d2 < 0.0 && d3 * d4 < 0.0
    };
    let len = |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
    let (mut n, mut w) = (0.0, 0.0);
    for i in 0..segs.len() {
        for j in i + 1..segs.len() {
            let (a, b, na) = segs[i];
            let (c, d, nb) = segs[j];
            if na != nb && cross(a, b, c, d) {
                n += 1.0;
                w += 1.0 / (1.0 + len(a, b).min(len(c, d)) as f64);
            }
        }
    }
    (n, w)
}

/// How the pins face their links. Each pin gets the side of its part's body it lies nearest to
/// (its way out); a link of a net's spanning tree that leaves a pin backwards, through or past the
/// body, must go round the part. Returns: links leaving backwards (count, each end counted), the
/// same weighed by how far backwards (1 − cos), and the escape shortfall: per side of a part, the
/// room its pins need in front of them (`PITCH` per pin) less the gap to the nearest other body or
/// the board edge, summed where short (mm).
pub fn escape(pr: &Problem, pos: &[[f32; 2]], turn: &[u32]) -> [f64; 4] {
    const PITCH: f32 = 0.5;
    let body = |i: usize| {
        let e = pr.ext[i * 4 + turn[i] as usize];
        let h = pr.halo[i];
        [pos[i][0] + e[0] + h, pos[i][1] + e[1] + h, pos[i][0] + e[2] - h, pos[i][1] + e[3] - h]
    };
    let bodies: Vec<[f32; 4]> = (0..pr.np).map(body).collect();
    let vias = via_pins(pr);
    let pin_at = |k: usize| {
        let i = pr.pin_part[k] as usize;
        let o = pr.pin_off[k * 4 + turn[i] as usize];
        [pos[i][0] + o[0], pos[i][1] + o[1]]
    };
    // The way out of each pin: 0 −x, 1 −y, 2 +x, 3 +y.
    let way = |k: usize| {
        let b = bodies[pr.pin_part[k] as usize];
        let p = pin_at(k);
        let d = [p[0] - b[0], p[1] - b[1], b[2] - p[0], b[3] - p[1]];
        (0..4).min_by(|x, y| d[*x].total_cmp(&d[*y])).unwrap()
    };
    let normal = |w: usize| match w {
        0 => [-1.0f32, 0.0],
        1 => [0.0, -1.0],
        2 => [1.0, 0.0],
        _ => [0.0, 1.0],
    };
    let (mut back, mut backw) = (0.0f64, 0.0f64);
    // Per part and side, pins on signal nets.
    let mut on_side = vec![[0u32; 4]; pr.np];
    for n in 0..pr.net_w.len() {
        if (pr.net_w[n] - 1.0).abs() > 1e-6 {
            continue;
        }
        let [s, e] = pr.net_range[n];
        let ks: Vec<usize> = (s..e).map(|q| pr.net_pins[q as usize] as usize).collect();
        if ks.len() < 2 {
            continue;
        }
        for &k in &ks {
            if !vias[k] {
                on_side[pr.pin_part[k] as usize][way(k)] += 1;
            }
        }
        let pts: Vec<[f32; 2]> = ks.iter().map(|&k| pin_at(k)).collect();
        let m = pts.len();
        let mut best = vec![(f32::MAX, 0usize); m];
        let mut done = vec![false; m];
        best[0].0 = 0.0;
        for _ in 0..m {
            let mut u = usize::MAX;
            for j in 0..m {
                if !done[j] && (u == usize::MAX || best[j].0 < best[u].0) {
                    u = j;
                }
            }
            done[u] = true;
            if u != 0 {
                let v = best[u].1;
                for (a, b) in [(u, v), (v, u)] {
                    if pr.pin_part[ks[a]] == pr.pin_part[ks[b]] || vias[ks[a]] {
                        continue;
                    }
                    let d = [pts[b][0] - pts[a][0], pts[b][1] - pts[a][1]];
                    let l = (d[0] * d[0] + d[1] * d[1]).sqrt().max(1e-6);
                    let nv = normal(way(ks[a]));
                    let c = (d[0] * nv[0] + d[1] * nv[1]) / l;
                    if c < 0.0 {
                        back += 1.0;
                    }
                    backw += (1.0 - c as f64) / 2.0;
                }
            }
            for j in 0..m {
                let d = (pts[u][0] - pts[j][0]).abs() + (pts[u][1] - pts[j][1]).abs();
                if !done[j] && d < best[j].0 {
                    best[j] = (d, u);
                }
            }
        }
    }
    // The gap in front of each side of a part with pins: the nearest body across its span.
    let mut short = 0.0f64;
    for i in 0..pr.np {
        let b = bodies[i];
        for w in 0..4 {
            let n = on_side[i][w];
            if n == 0 {
                continue;
            }
            let need = n as f32 * PITCH;
            let (ax, lo, hi) = if w % 2 == 0 { (0, b[1], b[3]) } else { (1, b[0], b[2]) };
            let face = if w < 2 { b[ax] } else { b[ax + 2] };
            let mut gap = if w < 2 { face - pr.inner[ax] + 1.5 } else { pr.inner[ax + 2] + 1.5 - face };
            for j in 0..pr.np {
                if j == i || pr.side[i] & pr.side[j] == 0 {
                    continue;
                }
                let o = bodies[j];
                let (olo, ohi) = if ax == 0 { (o[1], o[3]) } else { (o[0], o[2]) };
                if ohi <= lo || olo >= hi {
                    continue;
                }
                let g = if w < 2 { face - o[ax + 2] } else { o[ax] - face };
                if g >= -0.01 {
                    gap = gap.min(g.max(0.0));
                }
            }
            short += (need - gap).max(0.0) as f64;
        }
    }
    // Pins whose way out faces the board's edge close by (within 3 mm of the outline): each
    // weighs by how close, 1 at the edge margin and 0 at 3 mm beyond it.
    let mut edge = 0.0f64;
    for i in 0..pr.np {
        if !pr.movable[i] {
            continue;
        }
        let b = bodies[i];
        for w in 0..4 {
            let n = on_side[i][w];
            if n == 0 {
                continue;
            }
            let face = match w {
                0 => b[0] - pr.inner[0],
                1 => b[1] - pr.inner[1],
                2 => pr.inner[2] - b[2],
                _ => pr.inner[3] - b[3],
            };
            edge += n as f64 * (1.0 - (face as f64 / 3.0)).clamp(0.0, 1.0);
        }
    }
    [back, backw, short, edge]
}

/// How much of the nets' way lies over other parts. For each link of a signal net's spanning
/// tree (its own two parts left out): how many bodies the straight line passes over, the share of
/// its length over bodies, and the same share for the better of its two L-shaped ways (across
/// then along, or along then across), as a router would go. Returns [bodies passed, share
/// straight, share L, length over bodies along L mm]. Bodies on the far side do not count.
pub fn through(pr: &Problem, pos: &[[f32; 2]], turn: &[u32]) -> [f64; 4] {
    let bodies: Vec<[f32; 4]> = (0..pr.np)
        .map(|i| {
            let e = pr.ext[i * 4 + turn[i] as usize];
            let h = pr.halo[i];
            [pos[i][0] + e[0] + h, pos[i][1] + e[1] + h, pos[i][0] + e[2] - h, pos[i][1] + e[3] - h]
        })
        .collect();
    let vias = via_pins(pr);
    let pin_at = |k: usize| {
        let i = pr.pin_part[k] as usize;
        let o = pr.pin_off[k * 4 + turn[i] as usize];
        [pos[i][0] + o[0], pos[i][1] + o[1]]
    };
    // Length of segment a→b inside box o (Liang–Barsky).
    let inside = |a: [f32; 2], b: [f32; 2], o: &[f32; 4]| -> f32 {
        let d = [b[0] - a[0], b[1] - a[1]];
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        for ax in 0..2 {
            if d[ax].abs() < 1e-9 {
                if a[ax] <= o[ax] || a[ax] >= o[ax + 2] {
                    return 0.0;
                }
            } else {
                let (u, v) = ((o[ax] - a[ax]) / d[ax], (o[ax + 2] - a[ax]) / d[ax]);
                t0 = t0.max(u.min(v));
                t1 = t1.min(u.max(v));
            }
        }
        if t1 > t0 { (t1 - t0) * (d[0] * d[0] + d[1] * d[1]).sqrt() } else { 0.0 }
    };
    let (mut passed, mut cov_s, mut len_s, mut cov_l, mut len_l) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for n in 0..pr.net_w.len() {
        if (pr.net_w[n] - 1.0).abs() > 1e-6 {
            continue;
        }
        let [s, e] = pr.net_range[n];
        let ks: Vec<usize> = (s..e).map(|q| pr.net_pins[q as usize] as usize).collect();
        if ks.len() < 2 {
            continue;
        }
        let pts: Vec<[f32; 2]> = ks.iter().map(|&k| pin_at(k)).collect();
        let m = pts.len();
        let mut best = vec![(f32::MAX, 0usize); m];
        let mut done = vec![false; m];
        best[0].0 = 0.0;
        for _ in 0..m {
            let mut u = usize::MAX;
            for j in 0..m {
                if !done[j] && (u == usize::MAX || best[j].0 < best[u].0) {
                    u = j;
                }
            }
            done[u] = true;
            if u != 0 {
                let v = best[u].1;
                let (pa, pb) = (pr.pin_part[ks[u]] as usize, pr.pin_part[ks[v]] as usize);
                let (a, b) = (pts[u], pts[v]);
                let side = pin_sides(pr, &vias, ks[u]) & pin_sides(pr, &vias, ks[v]);
                let mut cs = 0.0f32;
                let (mut l1, mut l2) = (0.0f32, 0.0f32);
                let (c1, c2) = ([b[0], a[1]], [a[0], b[1]]);
                for (j, o) in bodies.iter().enumerate() {
                    // A body stops the link only where it covers every side the link may run on.
                    if j == pa || j == pb || side == 0 || pr.side[j] & side != side {
                        continue;
                    }
                    let x = inside(a, b, o);
                    if x > 0.0 {
                        passed += 1.0;
                        cs += x;
                    }
                    l1 += inside(a, c1, o) + inside(c1, b, o);
                    l2 += inside(a, c2, o) + inside(c2, b, o);
                }
                let ls = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
                cov_s += cs as f64;
                len_s += ls as f64;
                cov_l += l1.min(l2) as f64;
                len_l += ((a[0] - b[0]).abs() + (a[1] - b[1]).abs()) as f64;
            }
            for j in 0..m {
                let d = (pts[u][0] - pts[j][0]).abs() + (pts[u][1] - pts[j][1]).abs();
                if !done[j] && d < best[j].0 {
                    best[j] = (d, u);
                }
            }
        }
    }
    [passed, cov_s / len_s.max(1e-9), cov_l / len_l.max(1e-9), cov_l]
}

/// Pins that end in a via in the pad: the inner rows of a pin array (BGA, WLCSP) and every pin of a
/// part whose pins stand 0.45 mm apart or closer. Their tracks leave on another layer at once, so
/// which way they face and the room in front of them do not count, and they reach both sides.
pub fn via_pins(pr: &Problem) -> Vec<bool> {
    let mut v = vec![false; pr.npin()];
    for i in 0..pr.np {
        let [s, e] = pr.part_pins[i];
        let (s, e) = (s as usize, e as usize);
        if e - s < 2 {
            continue;
        }
        let o: Vec<[f32; 2]> = (s..e).map(|k| pr.pin_off[k * 4]).collect();
        let mut pitch = f32::MAX;
        for a in 0..o.len() {
            for b in a + 1..o.len() {
                let d = (o[a][0] - o[b][0]).abs().max((o[a][1] - o[b][1]).abs());
                if d > 1e-3 {
                    pitch = pitch.min(d);
                }
            }
        }
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in &o {
            for ax in 0..2 {
                lo[ax] = lo[ax].min(p[ax]);
                hi[ax] = hi[ax].max(p[ax]);
            }
        }
        for (q, p) in o.iter().enumerate() {
            let edge = (p[0] - lo[0]).min(hi[0] - p[0]).min(p[1] - lo[1]).min(hi[1] - p[1]);
            v[s + q] = pitch <= 0.45 || edge > 1.5 * pitch;
        }
    }
    v
}

/// The sides (1 front, 2 back) a pin's track can start on: both for a through-hole part or a pin
/// with a via in its pad.
fn pin_sides(pr: &Problem, vias: &[bool], k: usize) -> u32 {
    let s = pr.side[pr.pin_part[k] as usize];
    if vias[k] || s == 0 { 3 } else { s }
}

/// The router's map of where it still fights: per board an SVG of the board with the cells that
/// overlap after the quick rounds as hot squares (1 mm bins, both layers), the parts named; and
/// per board the parts with most overlapping cells over or next to them (0.5 mm round the body).
fn conflict_maps(dir: &std::path::Path, names: &[String], boards: &[pcbcraft::board::Board], qs: &[stage2::Quick]) -> Result<(), String> {
    use std::fmt::Write;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for ((name, b), q) in names.iter().zip(boards).zip(qs) {
        let mut bins: std::collections::HashMap<(i32, i32), usize> = Default::default();
        for (_, p) in &q.points {
            *bins.entry(((p.x).floor() as i32, (p.y).floor() as i32)).or_default() += 1;
        }
        let top = bins.values().copied().max().unwrap_or(1).max(1) as f64;
        let mut g = String::from(r##"<g>"##);
        for ((x, y), n) in &bins {
            let t = (*n as f64 / top).sqrt();
            let _ = write!(g, r##"<rect x="{x}" y="{y}" width="1" height="1" fill="rgb(255,{:.0},40)" fill-opacity="{:.2}"/>"##, 220.0 * (1.0 - t), 0.25 + 0.7 * t);
        }
        g.push_str(r##"</g><g fill="#c8d3e6" font-family="Helvetica" text-anchor="middle">"##);
        let mut per: Vec<(usize, &str)> = Vec::new();
        for p in &b.parts {
            let (lo, hi) = (p.to_abs(p.body.lo), p.to_abs(p.body.hi));
            let (x0, x1, y0, y1) = (lo.x.min(hi.x), lo.x.max(hi.x), lo.y.min(hi.y), lo.y.max(hi.y));
            let size = ((x1 - x0) * (y1 - y0)).sqrt();
            let _ = write!(g, r#"<text x="{:.2}" y="{:.2}" font-size="{:.2}" dominant-baseline="middle">{}</text>"#, (x0 + x1) / 2.0, (y0 + y1) / 2.0, (size * 0.35).clamp(0.6, 2.0), p.refdes);
            let n = q.points.iter().filter(|(_, c)| c.x > x0 - 0.5 && c.x < x1 + 0.5 && c.y > y0 - 0.5 && c.y < y1 + 0.5).count();
            if n > 0 {
                per.push((n, &p.refdes));
            }
        }
        g.push_str("</g>");
        let mut svg = svg::render(b, &[]);
        if let Some(k) = svg.rfind("</svg>") {
            svg.insert_str(k, &g);
        }
        let file = name.replace(' ', "").replace('λ', "l");
        std::fs::write(dir.join(format!("{file}.svg")), svg).map_err(|e| e.to_string())?;
        per.sort_by(|a, b| b.0.cmp(&a.0));
        let list: Vec<String> = per.iter().take(10).map(|(n, r)| format!("{r} {n}")).collect();
        println!("  {:<10} {:>5} cells; most at: {}", name, q.points.len(), list.join(", "));
    }
    Ok(())
}
