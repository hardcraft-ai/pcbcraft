// SPDX-License-Identifier: Apache-2.0
//! Whether two schematics, or a schematic and a board, join the same pins the same way: the check
//! that a tidier drawing, a page moved into a sheet of its own or a board brought up to date did
//! not change the circuit. Nets are compared by the pins on them, not by their names, so a net
//! renamed is told apart from a net split or joined.

use crate::board::Board;
use crate::json::Json;
use crate::schematic::Schematic;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What one side says: its parts with value and footprint, and the net of each pin.
#[derive(Default, Debug, Clone)]
pub struct Netlist {
    pub parts: BTreeMap<String, (String, String)>,
    /// `(part, pin)` to the net's name; a pin on no net, or alone on its net, is not here.
    pub pins: BTreeMap<(String, String), String>,
    /// Every pin the side has, on a net or not.
    pub all_pins: BTreeSet<(String, String)>,
    /// Parts of a board that no symbol stands for (KiCad's `board_only`: holes, fiducials, logos):
    /// not compared.
    pub board_only: Vec<String>,
}

/// Leaves out the nets with one pin: a pin alone on a net is joined to nothing, whatever its name.
fn settle(mut n: Netlist) -> Netlist {
    let mut count: HashMap<&String, usize> = HashMap::new();
    for net in n.pins.values() {
        *count.entry(net).or_default() += 1;
    }
    let alone: BTreeSet<String> = count.into_iter().filter(|(_, c)| *c < 2).map(|(k, _)| k.clone()).collect();
    n.pins.retain(|_, net| !alone.contains(net));
    n
}

pub fn of_schematic(s: &Schematic) -> Netlist {
    let mut n = Netlist::default();
    for sh in &s.sheets {
        for y in sh.symbols.iter().filter(|y| !y.power) {
            let e = n.parts.entry(y.reference.clone()).or_default();
            if e.0.is_empty() {
                // The text variables KiCad fills in on the board.
                e.0 = y.value.replace("${SHEETNAME}", sh.names.last().map(|s| s.as_str()).unwrap_or("")).replace("${REFERENCE}", &y.reference);
            }
            if e.1.is_empty() {
                e.1 = y.footprint.clone();
            }
            for q in &y.pins {
                let k = (y.reference.clone(), q.number.clone());
                n.all_pins.insert(k.clone());
                if q.net != 0 {
                    n.pins.insert(k, s.nets[q.net].clone());
                }
            }
        }
    }
    settle(n)
}

pub fn of_board(b: &Board) -> Netlist {
    let mut n = Netlist::default();
    for p in &b.parts {
        if p.attrs.iter().any(|a| a == "board_only") {
            n.board_only.push(p.refdes.clone());
            continue;
        }
        n.parts.insert(p.refdes.clone(), (p.value.clone(), p.footprint.clone()));
        for d in p.pads.iter().filter(|d| !d.name.is_empty()) {
            let k = (p.refdes.clone(), d.name.clone());
            n.all_pins.insert(k.clone());
            if d.net != 0 {
                n.pins.insert(k, b.nets[d.net].clone());
            }
        }
    }
    settle(n)
}

/// Net names of one side to the pins on them.
type Side = BTreeMap<String, Vec<String>>;

/// A group of nets that do not match one to one: the A nets and the B nets that share pins, each
/// with its pins (those of parts both sides have).
#[derive(Debug, Clone, PartialEq)]
pub struct Mismatch {
    pub a: Vec<(String, Vec<String>)>,
    pub b: Vec<(String, Vec<String>)>,
}

#[derive(Default, Debug, Clone)]
pub struct Diff {
    pub only_a: Vec<String>,
    pub only_b: Vec<String>,
    /// Part, A's value, B's value.
    pub values: Vec<(String, String, String)>,
    pub footprints: Vec<(String, String, String)>,
    /// Pins one side has and the other does not, where they are joined to something.
    pub pins_only_a: Vec<String>,
    pub pins_only_b: Vec<String>,
    /// Nets the same pin for pin under another name: A's name, B's name.
    pub renamed: Vec<(String, String)>,
    pub nets: Vec<Mismatch>,
    /// Nets that match, renamed or not.
    pub same_nets: usize,
}

impl Diff {
    /// Whether the circuit is the same: the parts, their values and footprints, and the pins each
    /// net joins. Names count only when `names` is asked for.
    pub fn same(&self, names: bool) -> bool {
        self.only_a.is_empty()
            && self.only_b.is_empty()
            && self.values.is_empty()
            && self.footprints.is_empty()
            && self.pins_only_a.is_empty()
            && self.pins_only_b.is_empty()
            && self.nets.is_empty()
            && (!names || self.renamed.is_empty())
    }

    pub fn to_json(&self, names: bool) -> Json {
        let strs = |v: &[String]| Json::Arr(v.iter().map(|s| s.as_str().into()).collect());
        let trio = |v: &[(String, String, String)]| Json::Arr(v.iter().map(|(p, a, b)| Json::obj(vec![("part", p.as_str().into()), ("a", a.as_str().into()), ("b", b.as_str().into())])).collect());
        let side = |v: &[(String, Vec<String>)]| Json::Arr(v.iter().map(|(n, p)| Json::obj(vec![("net", n.as_str().into()), ("pins", strs(p))])).collect());
        Json::obj(vec![
            ("same", self.same(names).into()),
            ("same_nets", (self.same_nets as f64).into()),
            ("only_a", strs(&self.only_a)),
            ("only_b", strs(&self.only_b)),
            ("values", trio(&self.values)),
            ("footprints", trio(&self.footprints)),
            ("pins_only_a", strs(&self.pins_only_a)),
            ("pins_only_b", strs(&self.pins_only_b)),
            ("renamed", Json::Arr(self.renamed.iter().map(|(a, b)| Json::obj(vec![("a", a.as_str().into()), ("b", b.as_str().into())])).collect())),
            ("nets", Json::Arr(self.nets.iter().map(|m| Json::obj(vec![("a", side(&m.a)), ("b", side(&m.b))])).collect())),
        ])
    }
}

/// The nets compared by their pins. A pin on no net stands for itself, so a pin that is joined on
/// one side and loose on the other shows as a mismatch with "(loose)" on that side.
pub fn compare(a: &Netlist, b: &Netlist) -> Diff {
    let mut d = Diff::default();
    for (p, (va, fa)) in &a.parts {
        match b.parts.get(p) {
            None => d.only_a.push(p.clone()),
            Some((vb, fb)) => {
                // A text variable left unfilled on either side says nothing either way.
                if va != vb && !va.contains("${") && !vb.contains("${") {
                    d.values.push((p.clone(), va.clone(), vb.clone()));
                }
                if !fa.is_empty() && !fb.is_empty() && fa != fb {
                    d.footprints.push((p.clone(), fa.clone(), fb.clone()));
                }
            }
        }
    }
    d.only_b = b.parts.keys().filter(|p| !a.parts.contains_key(*p)).cloned().collect();
    let both = |k: &(String, String)| a.parts.contains_key(&k.0) && b.parts.contains_key(&k.0);
    let pin = |k: &(String, String)| format!("{}.{}", k.0, k.1);
    // A pin one side does not have at all: told when it is joined on the other side.
    for k in a.pins.keys().filter(|k| both(k) && !b.all_pins.contains(*k)) {
        d.pins_only_a.push(pin(k));
    }
    for k in b.pins.keys().filter(|k| both(k) && !a.all_pins.contains(*k)) {
        d.pins_only_b.push(pin(k));
    }

    // Nodes: A's nets, B's nets, and a loose pin of either side on its own. Joined where a pin
    // sits on both: what comes out are the groups of nets that share pins.
    #[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
    enum Node {
        A(String),
        B(String),
        LooseA(String),
        LooseB(String),
    }
    let mut ids: HashMap<Node, usize> = HashMap::new();
    let mut nodes: Vec<Node> = Vec::new();
    let mut up: Vec<usize> = Vec::new();
    let mut id = |n: Node, nodes: &mut Vec<Node>, up: &mut Vec<usize>| -> usize {
        *ids.entry(n.clone()).or_insert_with(|| {
            nodes.push(n);
            up.push(up.len());
            up.len() - 1
        })
    };
    fn find(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let mut members: Vec<((String, String), usize, usize)> = Vec::new();
    let keys: BTreeSet<&(String, String)> = a.pins.keys().chain(b.pins.keys()).filter(|k| both(k) && a.all_pins.contains(*k) && b.all_pins.contains(*k)).collect();
    for k in keys {
        let na = match a.pins.get(k) {
            Some(n) => Node::A(n.clone()),
            None => Node::LooseA(pin(k)),
        };
        let nb = match b.pins.get(k) {
            Some(n) => Node::B(n.clone()),
            None => Node::LooseB(pin(k)),
        };
        let (ia, ib) = (id(na, &mut nodes, &mut up), id(nb, &mut nodes, &mut up));
        let (ra, rb) = (find(&mut up, ia), find(&mut up, ib));
        if ra != rb {
            up[ra] = rb;
        }
        members.push((k.clone(), ia, ib));
    }
    let mut groups: BTreeMap<usize, (Side, Side)> = BTreeMap::new();
    for (k, ia, ib) in &members {
        let g = find(&mut up, *ia);
        let e = groups.entry(g).or_default();
        let name = |n: &Node| match n {
            Node::A(s) | Node::B(s) => s.clone(),
            Node::LooseA(_) | Node::LooseB(_) => "(loose)".to_string(),
        };
        e.0.entry(name(&nodes[*ia])).or_default().push(pin(k));
        e.1.entry(name(&nodes[*ib])).or_default().push(pin(k));
    }
    let mut out: Vec<Mismatch> = Vec::new();
    for (_, (ga, gb)) in groups {
        if ga.len() == 1 && gb.len() == 1 {
            let (na, nb) = (ga.keys().next().unwrap(), gb.keys().next().unwrap());
            if na != "(loose)" || nb != "(loose)" {
                d.same_nets += 1;
                if na != nb {
                    d.renamed.push((na.clone(), nb.clone()));
                }
            }
            continue;
        }
        out.push(Mismatch { a: ga.into_iter().collect(), b: gb.into_iter().collect() });
    }
    d.nets = out;
    d
}

/// One line a difference, in the words the other commands use.
pub fn lines(d: &Diff, names: bool) -> Vec<String> {
    let mut out = Vec::new();
    let short = |v: &[String]| {
        let mut s = v.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
        if v.len() > 6 {
            s.push_str(&format!(" and {} more", v.len() - 6));
        }
        s
    };
    if !d.only_a.is_empty() {
        out.push(format!("only in A  {}", d.only_a.join(", ")));
    }
    if !d.only_b.is_empty() {
        out.push(format!("only in B  {}", d.only_b.join(", ")));
    }
    for (p, a, b) in &d.values {
        out.push(format!("value      {p}: {a} → {b}"));
    }
    for (p, a, b) in &d.footprints {
        out.push(format!("footprint  {p}: {a} → {b}"));
    }
    if !d.pins_only_a.is_empty() {
        out.push(format!("pin only A {} (joined in A, not a pin of the part in B)", short(&d.pins_only_a)));
    }
    if !d.pins_only_b.is_empty() {
        out.push(format!("pin only B {} (joined in B, not a pin of the part in A)", short(&d.pins_only_b)));
    }
    for m in &d.nets {
        let side = |v: &[(String, Vec<String>)]| v.iter().map(|(n, p)| format!("{n} ({})", short(p))).collect::<Vec<_>>().join(" + ");
        out.push(format!("nets       A {} ≠ B {}", side(&m.a), side(&m.b)));
    }
    let word = if names { "renamed   " } else { "name      " };
    for (a, b) in &d.renamed {
        out.push(format!("{word} {a} → {b}"));
    }
    out
}
