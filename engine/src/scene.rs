// SPDX-License-Identifier: Apache-2.0
//! The board as plain JSON for viewers: shapes in millimetres, no CAD concepts needed to draw it.

use crate::board::*;
use crate::geom::{point_in_poly, Aabb, Pt};
use crate::json::Json;
use crate::place::PlaceStat;
use crate::route::{IterStat, Router};

fn n(v: f64) -> Json {
    Json::Num((v * 1e4).round() / 1e4)
}

fn arr(v: &[f64]) -> Json {
    Json::Arr(v.iter().map(|x| n(*x)).collect())
}

/// Tracks as `[x1, y1, x2, y2, width, layer, net]` and vias as `[x, y, diameter, drill, net]`,
/// with `first layer, last layer` after them for a blind or buried via.
pub fn copper(tracks: &[Track], vias: &[Via]) -> (Json, Json) {
    (
        Json::Arr(tracks.iter().map(|t| arr(&[t.a.x, t.a.y, t.b.x, t.b.y, t.width, t.layer as f64, t.net as f64])).collect()),
        Json::Arr(
            vias.iter()
                .map(|v| match v.span {
                    Some((a, b)) => arr(&[v.pos.x, v.pos.y, v.dia, v.drill, v.net as f64, a as f64, b as f64]),
                    None => arr(&[v.pos.x, v.pos.y, v.dia, v.drill, v.net as f64]),
                })
                .collect(),
        ),
    )
}

/// Part positions as `[x, y, rotation]`, in board order.
pub fn positions(board: &Board) -> Json {
    Json::Arr(board.parts.iter().map(|p| arr(&[p.pos.x, p.pos.y, p.rot])).collect())
}

/// Links still to be made as `[x1, y1, x2, y2, net]`.
pub fn lines(l: &[(Pt, Pt, usize)]) -> Json {
    Json::Arr(l.iter().map(|(a, b, net)| arr(&[a.x, a.y, b.x, b.y, *net as f64])).collect())
}

/// For each part, how many smaller parts on its side of the board stand inside its outline: a
/// shield can, a module or a socket with parts under it. Viewers draw such a part as glass.
fn holds(board: &Board) -> Vec<usize> {
    let parts = &board.parts;
    let middles: Vec<crate::geom::Pt> = parts.iter().map(|p| p.to_abs(p.body.center())).collect();
    parts
        .iter()
        .map(|a| {
            let b = a.body;
            if b.w() < 4.0 || b.h() < 4.0 {
                return 0;
            }
            let ring = [b.lo, crate::geom::Pt::new(b.hi.x, b.lo.y), b.hi, crate::geom::Pt::new(b.lo.x, b.hi.y)].map(|q| a.to_abs(q));
            (0..parts.len())
                .filter(|&j| {
                    let c = &parts[j];
                    !std::ptr::eq(a, c) && c.back == a.back && c.body.area() < 0.5 * b.area() && crate::geom::point_in_poly(middles[j], &ring)
                })
                .count()
        })
        .collect()
}

fn silk_line(l: &crate::board::SilkLine) -> Json {
    arr(&[l.a.x, l.a.y, l.b.x, l.b.y, l.width, l.back as u8 as f64])
}

fn silk_text(t: &crate::board::SilkText) -> Json {
    Json::Arr(vec![n(t.pos.x), n(t.pos.y), n(t.rot), n(t.height), n(t.width), n(t.thickness), t.back.into(), t.hidden.into(), t.text.as_str().into(), (t.align as f64).into()])
}

/// Where copper of the zone's net that goes through layer `l` meets the zone's pour there, as
/// `[x, y, radius]`: its vias, and its pads with a pin, joined all over or by spokes.
fn joins(board: &Board, pads: &[AbsPad], z: &Zone, l: usize) -> Vec<Json> {
    let fills: Vec<(Aabb, &Vec<Pt>)> = z.fills.iter().filter(|f| f.0 == l).map(|(_, p)| (p.iter().fold(Aabb::empty(), |mut b, q| { b.add(*q); b }), p)).collect();
    let poured = |p: Pt| fills.iter().any(|(b, poly)| b.lo.x <= p.x && p.x <= b.hi.x && b.lo.y <= p.y && p.y <= b.hi.y && point_in_poly(p, poly));
    // The pour may stop at the hole and reach a pad by narrow spokes only: looked at round it.
    let round = |c: Pt, r: f64, n: usize| (0..n).any(|k| { let a = std::f64::consts::TAU * k as f64 / n as f64; poured(c + Pt::new(a.cos(), a.sin()) * r) });
    let n = board.layers.len();
    let vias = board.vias.iter().filter(|v| v.net == z.net && v.layer_mask(n) & (1 << l) != 0).filter(|v| poured(v.pos) || round(v.pos, 0.45 * v.dia, 8)).map(|v| arr(&[v.pos.x, v.pos.y, v.dia / 2.0]));
    let pins = pads
        .iter()
        .filter(|a| a.net == z.net && board.parts[a.part].pads[a.pad].kind == PadKind::Thru)
        .map(|a| (a.shape.aabb().center(), &board.parts[a.part].pads[a.pad]))
        .map(|(c, d)| (c, d.hx.min(d.hy)))
        .filter(|(c, r)| poured(*c) || round(*c, 0.95 * r, 48))
        .map(|(c, r)| arr(&[c.x, c.y, r]));
    vias.chain(pins).collect()
}

/// The zones: where copper is poured, for which net, on which layers. `polys` are the outlines
/// drawn; `fills` the copper the file holds, `[layer, [x, y, x, y …]]` for each piece, its holes
/// cut in from the rim; `joins` where vias and pins meet it, `[layer, [[x, y, radius] …]]`.
/// Of the zones in `stale` (by number) the copper is no longer true, and is left out.
pub fn pours(board: &Board, stale: &[usize]) -> Json {
    let n3 = |v: f64| Json::Num((v * 1e3).round() / 1e3);
    let pads = board.abs_pads();
    Json::Arr(
        board
            .zones
            .iter()
            .enumerate()
            .map(|(i, z)| {
                let old = stale.contains(&i);
                let on: Vec<usize> = (0..board.layers.len()).filter(|l| z.layers & (1 << l) != 0).collect();
                let fills = if old { &[][..] } else { &z.fills[..] };
                let met = |l: &usize| (!old && z.fills.iter().any(|f| f.0 == *l)).then(|| Json::Arr(vec![(*l).into(), Json::Arr(joins(board, &pads, z, *l))]));
                Json::obj(vec![
                    ("net", z.net.into()),
                    ("name", board.net_name(z.net).into()),
                    ("layers", Json::Arr(on.iter().map(|l| (*l).into()).collect())),
                    ("priority", (z.priority as f64).into()),
                    ("polys", Json::Arr(z.polys.iter().map(|poly| Json::Arr(poly.iter().map(|p| arr(&[p.x, p.y])).collect())).collect())),
                    ("fills", Json::Arr(fills.iter().map(|(l, poly)| Json::Arr(vec![(*l).into(), Json::Arr(poly.iter().flat_map(|p| [n3(p.x), n3(p.y)]).collect())])).collect())),
                    ("joins", Json::Arr(on.iter().filter_map(met).collect())),
                    ("stale", (old && !z.fills.is_empty()).into()),
                ])
            })
            .collect(),
    )
}

pub fn scene(board: &Board) -> Json {
    let bb = board.bbox();
    let holds = holds(board);
    let (tracks, vias) = copper(&board.tracks, &board.vias);
    let r = &board.rules;
    Json::obj(vec![
        ("layers", Json::Arr(board.layers.iter().map(|l| l.as_str().into()).collect())),
        ("bbox", arr(&[bb.lo.x, bb.lo.y, bb.hi.x, bb.hi.y])),
        ("outline", (!board.edges.is_empty()).into()),
        ("thickness", n(if board.thickness > 0.0 { board.thickness } else { 1.6 })),
        ("edges", Json::Arr(board.edges.iter().map(|(a, b)| arr(&[a.x, a.y, b.x, b.y])).collect())),
        // The outline as the bit mills it, its inner corners rounded, and the panel's V-cuts.
        ("mill", Json::Arr(crate::mill::milled(&board.edges, crate::mill::BIT).iter().map(|(a, b)| arr(&[a.x, a.y, b.x, b.y])).collect())),
        ("bit", crate::mill::BIT.into()),
        ("vcuts", Json::Arr(board.vcuts.iter().map(|(a, b)| arr(&[a.x, a.y, b.x, b.y])).collect())),
        ("nets", Json::Arr(board.nets.iter().map(|s| s.as_str().into()).collect())),
        // The supplies and grounds, where following a signal stops (follow.rs).
        ("supplies", Json::Arr(crate::follow::supplies(board).iter().enumerate().filter(|(_, s)| **s).map(|(n, _)| (n as f64).into()).collect())),
        // The class of every net: 0 for the default one, k for `classes[k - 1]`.
        ("net_class", Json::Arr((0..board.nets.len()).map(|i| board.net_class.get(i).copied().filter(|&k| k <= board.classes.len()).unwrap_or(0).into()).collect())),
        (
            "parts",
            Json::Arr(
                board
                    .parts
                    .iter()
                    .zip(holds.iter().zip(board.held()))
                    .map(|(p, (&holds, held))| {
                        Json::obj(vec![
                            ("ref", p.refdes.as_str().into()),
                            ("holds", holds.into()),
                            // Silkscreen in the part's own frame: strokes [x1, y1, x2, y2, width, back]
                            // and texts [x, y, turn, height, letter width, stroke, back, hidden, text].
                            ("silk", Json::Arr(p.silk.iter().map(silk_line).collect())),
                            ("texts", Json::Arr(p.texts.iter().map(silk_text).collect())),
                            ("value", p.value.as_str().into()),
                            ("footprint", p.footprint.as_str().into()),
                            ("package", crate::package::json(&p.footprint)),
                            ("sheet", p.sheet.as_str().into()),
                            ("classes", Json::Arr(p.classes.iter().map(|c| c.as_str().into()).collect())),
                            // What the schematic asks of placement: a group, an edge (PCBCraft Group, PCBCraft Edge).
                            ("group", p.field(crate::classes::GROUP_FIELD).map_or(Json::Null, |g| g.trim().into())),
                            ("edge", crate::classes::field_edge(p).map_or(Json::Null, |k| crate::classes::EDGES[k as usize].into())),
                            ("x", n(p.pos.x)),
                            ("y", n(p.pos.y)),
                            ("rot", n(p.rot)),
                            ("back", p.back.into()),
                            ("locked", p.locked.into()),
                            ("held", held.map_or(Json::Null, |n| board.net_name(n).into())),
                            ("through", p.is_through().into()),
                            ("body", arr(&[p.body.lo.x, p.body.lo.y, p.body.hi.x, p.body.hi.y])),
                            ("mpn", crate::parts::manufacturer_number(p).unwrap_or("").into()),
                            // What the maker prints on the package, as its datasheet says (the AI fills it).
                            ("marking", crate::package::marking(&p.fields).into()),
                            // Each pad's name and what the schematic calls its pin, in the order of `pads`.
                            ("pins", Json::Arr(p.pads.iter().map(|d| d.name.as_str().into()).collect())),
                            ("funcs", Json::Arr(p.pads.iter().map(|d| d.func.as_str().into()).collect())),
                            (
                                "pin1",
                                // Where pin 1 is, in the part's own frame, for marking it.
                                match p.pads.iter().find(|d| d.name == "1" || d.name == "A1") {
                                    Some(d) => arr(&[d.pos.x, d.pos.y]),
                                    None => Json::Null,
                                },
                            ),
                            (
                                "model",
                                match &p.model {
                                    Some(m) => Json::obj(vec![("path", m.path.as_str().into()), ("offset", arr(&m.offset)), ("scale", arr(&m.scale)), ("rotate", arr(&m.rotate))]),
                                    None => Json::Null,
                                },
                            ),
                            (
                                "pads",
                                Json::Arr(
                                    p.pads
                                        .iter()
                                        .map(|d| {
                                            // [x, y, half width, half height, corner radius, rotation, layer mask, kind, net, drill]
                                            arr(&[
                                                d.pos.x,
                                                d.pos.y,
                                                d.hx,
                                                d.hy,
                                                d.r,
                                                d.rot,
                                                (if d.kind == PadKind::Smd { d.layers } else { board.all_layers() }) as f64,
                                                match d.kind {
                                                    PadKind::Smd => 0.0,
                                                    PadKind::Thru => 1.0,
                                                    PadKind::NpThru => 2.0,
                                                },
                                                d.net as f64,
                                                d.drill,
                                            ])
                                        })
                                        .collect(),
                                ),
                            ),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("tracks", tracks),
        ("vias", vias),
        (
            "rules",
            Json::obj(vec![
                ("clearance", r.clearance.into()),
                ("track_width", r.track_width.into()),
                ("via_dia", r.via_dia.into()),
                ("via_drill", r.via_drill.into()),
                ("edge_clearance", r.edge_clearance.into()),
            ]),
        ),
        (
            "classes",
            Json::Arr(
                board
                    .classes
                    .iter()
                    .map(|c| {
                        Json::obj(vec![
                            ("name", c.name.as_str().into()),
                            ("clearance", c.clearance.into()),
                            ("track_width", c.track_width.into()),
                            ("via_dia", c.via_dia.into()),
                        ])
                    })
                    .collect(),
            ),
        ),
        // Classes that wish to keep apart, nets' and parts': the two names and the millimetres.
        ("apart", Json::Arr(board.apart.iter().map(|(a, b, by)| Json::Arr(vec![a.as_str().into(), b.as_str().into(), n(*by)])).collect())),
        ("part_apart", Json::Arr(board.part_apart.iter().map(|(a, b, by)| Json::Arr(vec![a.as_str().into(), b.as_str().into(), n(*by)])).collect())),
        ("zones", Json::Arr(board.zone_nets().iter().map(|&z| board.net_name(z).into()).collect())),
        // The ink on the board itself, what the board says about itself included: strokes,
        // texts, and filled shapes as [back, x, y, x, y …].
        ("silk", Json::Arr(board.silk.iter().chain(board.marks.iter().flat_map(|m| &m.lines)).map(silk_line).collect())),
        ("texts", Json::Arr(board.texts.iter().chain(board.marks.iter().flat_map(|m| &m.texts)).map(silk_text).collect())),
        (
            "ink",
            Json::Arr(
                board
                    .ink
                    .iter()
                    .chain(board.marks.iter().flat_map(|m| &m.ink))
                    .map(|a| Json::Arr(std::iter::once(Json::from(a.back)).chain(a.pts.iter().flat_map(|p| [n(p.x), n(p.y)])).collect()))
                    .collect(),
            ),
        ),
        ("name", board.title.as_str().into()),
        ("rev", board.rev.as_str().into()),
        (
            "marks",
            Json::Arr(
                board
                    .marks
                    .iter()
                    .filter(|m| !m.area.is_empty())
                    .map(|m| {
                        Json::obj(vec![
                            ("kind", m.kind.as_str().into()),
                            ("spec", Json::Arr(m.spec.iter().map(|s| s.as_str().into()).collect())),
                            ("area", arr(&[m.area.lo.x, m.area.lo.y, m.area.hi.x, m.area.hi.y])),
                            ("back", m.back.into()),
                            ("text", m.texts.first().map(|t| t.text.as_str()).unwrap_or("").into()),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("pours", pours(board, &[])),
    ])
}

/// One routing round as an event for a viewer: the figures and the copper as it stands.
pub fn route_event(r: &Router, st: &IterStat) -> Json {
    let (t, v) = r.emit();
    let (tracks, vias) = copper(&t, &v);
    Json::obj(vec![
        ("kind", "route".into()),
        ("stage", st.stage.into()),
        ("iter", st.iter.into()),
        ("rerouted", st.rerouted.into()),
        ("overlaps", st.conflict_cells.into()),
        ("overlap_nets", st.conflict_nets.into()),
        ("open", st.missing.into()),
        ("length", n(st.length)),
        ("vias_n", st.vias.into()),
        ("ms", (st.ms as usize).into()),
        // Memory: the router's maps, and what the process holds now.
        ("maps", (r.bytes() as f64).into()),
        ("mem", crate::memory::now().map(|m| Json::from(m as f64)).unwrap_or(Json::Null)),
        ("tracks", tracks),
        ("vias", vias),
        ("conflicts", Json::Arr(r.conflict_points().iter().map(|(l, p)| arr(&[p.x, p.y, *l as f64])).collect())),
    ])
}

/// One annealing step as an event for a viewer.
pub fn place_event(board: &Board, st: &PlaceStat) -> Json {
    let bb = st.region;
    Json::obj(vec![
        ("kind", "place".into()),
        ("step", st.step.into()),
        ("steps", st.steps.into()),
        ("temperature", n(st.temperature)),
        ("wire", n(st.wire)),
        ("overlap", n(st.overlap)),
        ("accepted", n(st.accepted)),
        ("positions", positions(board)),
        ("bbox", arr(&[bb.lo.x, bb.lo.y, bb.hi.x, bb.hi.y])),
    ])
}

/// The board as the page shows it: the scene with its figures, restore points, branches, fab,
/// standing and habits. `dirty`: changed in a session since its file was read or written.
pub fn view(board: &Board, path: &std::path::Path, dirty: bool) -> Json {
    use crate::project::{self, Project};
    use crate::{drc, habits, workspace};
    let rep = if dirty { drc::check(board) } else { drc::check_poured(board) };
    let mut j = scene(board);
    j.set("file", path.to_string_lossy().to_string().into());
    j.set("metrics", project::characterize(board, &rep));
    j.set("airwires", lines(&rep.airwires));
    let project = Project::of(path);
    j.set("points", Json::Arr(project.points().iter().map(|p| p.to_json()).collect()));
    // The project the board belongs to and its branches: other takes on the same board.
    if let Some(root) = workspace::project_root(path) {
        j.set("project", root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into());
        j.set("branches", Json::Arr(project.branches().unwrap_or_default().iter().map(|b| b.to_json()).collect()));
    }
    j.set("roles", Json::Arr(crate::route::default_roles(board).iter().map(|r| r.name().into()).collect()));
    // The corridors kept with the board: name, width and the path as x1, y1, x2, y2, … (PCB-435).
    let kept = crate::corridor::saved(path).unwrap_or_default();
    j.set(
        "corridors",
        Json::Arr(
            kept.iter()
                .filter_map(|c| {
                    let (pts, w) = crate::corridor::drawn(board, c)?;
                    Some(Json::obj(vec![("name", c.name.as_str().into()), ("width", n(w)), ("path", Json::Arr(pts.iter().flat_map(|p| [n(p.x), n(p.y)]).collect()))]))
                })
                .collect(),
        ),
    );
    if let Ok(m) = crate::maker::Maker::load("jlcpcb") {
        j.set("fab", m.name.as_str().into());
        j.set("fab_layers", Json::Arr(m.layer_counts().into_iter().map(|n| n.into()).collect()));
        j.set(
            "fab_stackups",
            Json::Arr(
                m.layer_counts()
                    .into_iter()
                    .flat_map(|n| m.stackups(n).into_iter().map(move |st| (n, st)))
                    .map(|(n, st)| {
                        Json::obj(vec![
                            ("layers", n.into()),
                            ("name", st.name.as_str().into()),
                            ("thickness", st.nominal.into()),
                            ("outer_oz", st.outer_oz.into()),
                            ("inner_oz", st.inner_oz.into()),
                            ("default", st.default.into()),
                        ])
                    })
                    .collect(),
            ),
        );
        j.set("fab_notes", Json::Arr(m.check(board).into_iter().map(|w| w.into()).collect()));
    }
    j.set("vias_open", Json::Arr(board.open_vias.iter().map(|&o| o.into()).collect()));
    // What the board is called, and whether that is final.
    let (mut rev, released) = crate::release::standing(board, path);
    if dirty && project.has_rev(&board.rev) {
        // Changed here since it was released, though the file does not know yet.
        rev = project.working_rev(&board.rev);
    }
    j.set("name", crate::marks::name_of(board, path).into());
    j.set(
        "standing",
        Json::obj(vec![
            ("rev", rev.into()),
            ("released", (released && !dirty).into()),
            ("last", project.revs().last().map(|n| Json::from(format!("r{n}"))).unwrap_or(Json::Null)),
            ("next", project.next_rev().into()),
            ("label", workspace::Settings::load().label.map(Json::from).unwrap_or(Json::Null)),
        ]),
    );
    j.set("dirty", dirty.into());
    // The habits that hold here, without what was changed to learn them: that is long.
    let lesson = |h: &habits::Habit| {
        let mut j = h.to_json();
        j.set("changes", h.changes.get("lines").cloned().unwrap_or(Json::Arr(Vec::new())));
        j.set("open", h.open().into());
        j
    };
    j.set("habits", Json::Arr(habits::for_board(path).iter().map(lesson).collect()));
    j.set("assistant", workspace::Settings::load().assistant.is_some().into());
    j
}
