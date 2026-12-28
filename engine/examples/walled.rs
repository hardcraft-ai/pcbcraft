// Trial, not for the repository: what would let each walled pad out.
use pcbcraft::board::*;
use pcbcraft::geom::*;
use pcbcraft::{drc, kicad, learn, link, room};
use std::path::Path;
struct Ctx<'a> { b: &'a Board, pads: Vec<AbsPad>, me: AbsPad }
impl Ctx<'_> {
    // cap: the clearance taken instead of the class's, where smaller
    fn via_ok(&self, pos: Pt, dia: f64, drill: f64, cap: f64) -> bool {
        let (b, n) = (self.b, self.me.net);
        let v = Via { pos, dia, drill, net: n, span: None, locked: false };
        let r = dia / 2.0;
        if !b.holds(pos) || b.edges.iter().any(|(a, e)| dist_pt_seg(pos, *a, *e) < b.rules.edge_clearance.min(if cap < 1.0 { 0.2 } else { 9.0 }) + r) { return false; }
        self.pads.iter().all(|q| {
            let d = q.shape.sdf(pos) - r;
            if q.net == n && n != NO_NET {
                return (q.part == self.me.part && q.pad == self.me.pad) || q.drill <= 0.0 || q.shape.c.dist(pos) - (q.drill + drill) / 2.0 >= b.rules.hole_to_hole || q.shape.sdf(pos) < 0.0;
            }
            d >= b.pad_gap(n, q).min(cap).max(b.hole_room(&v).min(if cap < 1.0 { 0.2 - (dia - drill) / 2.0 } else { 9.0 })) - 1e-6 && (q.drill <= 0.0 || q.shape.c.dist(pos) - (q.drill + drill) / 2.0 >= b.rules.hole_to_hole)
        })
    }
    fn seg_ok(&self, a: Pt, e: Pt, w: f64, l: usize, cap: f64) -> bool {
        let (b, n) = (self.b, self.me.net);
        self.pads.iter().filter(|q| (q.net != n || n == NO_NET) && q.layers & (1 << l) != 0).all(|q| q.shape.dist_seg(a, e) - w / 2.0 >= b.pad_gap(n, q).min(cap) - 1e-6)
            && !b.edges.iter().any(|(x, y)| dist_seg_seg(a, e, *x, *y) < b.rules.edge_clearance.min(if cap < 1.0 { 0.2 } else { 9.0 }) + w / 2.0)
    }
    fn starts(&self) -> Vec<Pt> {
        let s = &self.me.shape;
        let (l, u) = if s.hx >= s.hy { (s.hx - s.hy, Pt::new(1.0, 0.0)) } else { (s.hy - s.hx, Pt::new(0.0, 1.0)) };
        let u = rot(u, s.rot);
        [0.0, 1.0, -1.0, 0.5, -0.5].iter().map(|k| s.c + u * (l * k)).collect()
    }
    fn beside(&self, w: f64, dia: f64, drill: f64, cap: f64, far: f64) -> Option<f64> {
        let l = self.me.layers.trailing_zeros() as usize;
        let gap = drc::via_pad_gap(self.b, self.me.layers);
        let mut best: Option<f64> = None;
        for s in self.starts() {
            for k in 0..48 {
                let a = k as f64 * std::f64::consts::TAU / 48.0;
                let u = Pt::new(a.cos(), a.sin());
                let mut d = dia / 2.0;
                while d < far {
                    let pos = s + u * d;
                    d += 0.05;
                    if self.me.shape.sdf(pos) - dia / 2.0 < gap || best.is_some_and(|x| x <= d) { continue; }
                    if !self.seg_ok(s, pos, w, l, cap) { break; }
                    if self.via_ok(pos, dia, drill, cap) { best = Some(d); break; }
                }
            }
        }
        best
    }
    fn exit(&self, w: f64, cap: f64) -> bool {
        let l = self.me.layers.trailing_zeros() as usize;
        self.starts().iter().any(|&s| (0..48).any(|k| {
            let a = k as f64 * std::f64::consts::TAU / 48.0;
            let u = Pt::new(a.cos(), a.sin());
            let mut e = 0.0;
            while self.me.shape.sdf(s + u * e) < 0.0 { e += 0.02; }
            self.seg_ok(s, s + u * (e + 1.5), w, l, cap)
        }))
    }
    fn inside(&self, dia: f64, drill: f64, cap: f64) -> bool {
        let s = &self.me.shape;
        (-10..=10).any(|i| (-10..=10).any(|j| {
            let p = s.c + rot(Pt::new(s.hx * 0.95 * i as f64 / 10.0, s.hy * 0.95 * j as f64 / 10.0), s.rot);
            s.sdf(p) <= 0.0 && self.via_ok(p, dia, drill, cap)
        }))
    }
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (b, _) = kicad::load(Path::new(&a[1])).unwrap();
    let (h, _) = kicad::load(Path::new(&a[2])).unwrap();
    let chk = drc::check(&b);
    let hp = h.abs_pads();
    let mut bare = b.clone();
    bare.tracks.clear();
    bare.vias.clear();
    for (part, pad) in learn::walled(&b, &chk) {
        let pads = b.abs_pads();
        let me = pads.iter().find(|x| x.part == part && x.pad == pad).unwrap().clone();
        let q = &b.parts[part];
        let c = b.class_of(me.net).clone();
        let x = Ctx { b: &b, me: me.clone(), pads };
        let smd = me.kind == PadKind::Smd;
        let short = 2.0 * me.shape.hx.min(me.shape.hy);
        let neck = c.track_width.min(short.max(b.rules.track_width));
        let thin = c.track_width.min(b.rules.min_track.max(0.1).min(0.127f64.max(0.1)));
        let near = x.pads.iter().filter(|o| !(o.part == part && o.pad == pad) && o.layers & me.layers != 0 && o.net != me.net).map(|o| {
            // the gap between the two shapes, by the corners and edges of each
            let r = |s: &RBox| -> Vec<Pt> { (0..40).map(|i| { let t = i as f64 / 40.0 * 4.0; let (k, f) = (t as usize, t.fract() * 2.0 - 1.0); let p = match k { 0 => (f, -1.0), 1 => (1.0, f), 2 => (-f, 1.0), _ => (-1.0, -f) }; s.c + rot(Pt::new(p.0 * s.hx, p.1 * s.hy), s.rot) }).collect() };
            let g = r(&o.shape).into_iter().map(|p| me.shape.sdf(p)).chain(r(&me.shape).into_iter().map(|p| o.shape.sdf(p))).fold(f64::INFINITY, f64::min);
            (g, o.part == part)
        }).fold((f64::INFINITY, true), |m, v| if v.0 < m.0 { v } else { m });
        let pitch = q.pads.iter().enumerate().filter(|(i, _)| *i != pad).map(|(_, d)| d.pos.dist(q.pads[pad].pos)).fold(f64::INFINITY, f64::min);
        let fixed = room::exits(&bare, part, pad, neck, 0.5).iter().all(|e| e.blocked.is_some() || e.free < 1.5);
        let spots = learn::spots(&b, part, pad);
        let old = spots.iter().filter(|s| x.via_ok(s.via, c.via_dia, c.via_drill, 9.0) && x.seg_ok(me.shape.c, s.via, c.track_width, s.layer, 9.0)).count();
        let f = |v: Option<f64>| v.map_or("null".to_string(), |d| format!("{d:.2}"));
        let (hv, big) = ((0.45, 0.2), 9.0);
        // the human's way out of the same pad
        let mut hum = String::from("null");
        if let Some(hpart) = h.parts.iter().position(|p| p.refdes == q.refdes) {
            if let Some(p) = hp.iter().filter(|p| p.part == hpart && h.parts[hpart].pads[p.pad].name == q.pads[pad].name).min_by(|m, n| m.shape.c.dist(me.shape.c).total_cmp(&n.shape.c.dist(me.shape.c))) {
                let w = h.tracks.iter().filter(|t| t.net == p.net && p.holds_end(t, 1e-6)).map(|t| t.width).fold(f64::INFINITY, f64::min);
                let viain = h.vias.iter().any(|v| v.net == p.net && p.shape.sdf(v.pos) <= 0.0);
                let viatouch = h.vias.iter().filter(|v| v.net == p.net).map(|v| p.shape.sdf(v.pos) - v.dia / 2.0).fold(f64::INFINITY, f64::min);
                let zone = h.zones.iter().any(|z| z.net == p.net && z.layers & p.layers != 0 && z.polys.iter().any(|g| in_poly(p.shape.c, g)));
                let mut gap = f64::INFINITY;
                for t in h.tracks.iter().filter(|t| t.net == p.net && p.holds_end(t, 1e-6)) {
                    for o in hp.iter().filter(|o| o.net != p.net && o.layers & (1 << t.layer) != 0) { gap = gap.min(o.shape.dist_seg(t.a, t.b) - t.width / 2.0); }
                }
                hum = format!("{{\"w\":{},\"via_in\":{viain},\"via_gap\":{:.3},\"zone\":{zone},\"gap\":{},\"clr\":{},\"same_place\":{}}}", f(w.is_finite().then_some(w)), viatouch.min(99.0), f(gap.is_finite().then_some(gap)), h.class_of(p.net).clearance, p.shape.c.dist(me.shape.c) < 0.01);
            }
        }
        println!("{{\"ref\":\"{}\",\"pad\":\"{}\",\"net\":\"{}\",\"n\":{},\"smd\":{smd},\"w\":{short:.3},\"l\":{:.3},\"pitch\":{:.3},\"near\":{:.3},\"near_own\":{},\"cw\":{},\"clr\":{},\"via\":{},\"drill\":{},\"min_track\":{},\"layers\":{},\"fixed\":{fixed},\"fine\":{},\"old\":{old},\"beside\":{},\"beside_thin\":{},\"beside_small\":{},\"exit_thin\":{},\"in_class\":{},\"in_small\":{},\"in_tiny\":{},\"b_exit\":{},\"b_beside\":{},\"b_in\":{},\"human\":{hum}}}",
            q.refdes, q.pads[pad].name, b.net_name(me.net).replace('\\', "/").replace('"', ""), q.pads.len(), 2.0 * me.shape.hx.max(me.shape.hy), pitch.min(99.0), near.0.min(99.0), near.1, c.track_width, c.clearance, c.via_dia, c.via_drill, b.rules.min_track, b.layers.len(),
            link::fine_in_pad(&b, part, pad, 0.8),
            f(smd.then(|| x.beside(neck, c.via_dia, c.via_drill, big, 3.0)).flatten()), f(smd.then(|| x.beside(thin, c.via_dia, c.via_drill, big, 3.0)).flatten()), f(smd.then(|| x.beside(thin, hv.0, hv.1, big, 3.0)).flatten()),
            x.exit(thin, big), x.inside(c.via_dia, c.via_drill, big), x.inside(hv.0, hv.1, big), x.inside(0.35, 0.2, big),
            x.exit(0.1, 0.1), f(smd.then(|| x.beside(0.1, hv.0, hv.1, 0.1, 3.0)).flatten()), x.inside(0.35, 0.2, 0.1));
    }
}
fn in_poly(p: Pt, g: &[Pt]) -> bool {
    let mut c = false;
    let mut j = g.len() - 1;
    for i in 0..g.len() {
        if (g[i].y > p.y) != (g[j].y > p.y) && p.x < (g[j].x - g[i].x) * (p.y - g[i].y) / (g[j].y - g[i].y) + g[i].x { c = !c; }
        j = i;
    }
    c
}
