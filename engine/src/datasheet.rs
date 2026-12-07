//! A part's footprint against the public facts read from its datasheet, kept by SourceCraft
//! (`facts/<maker>/<number>.json`): the package, its pins, the footprints that fit and the marking.
//! A footprint that does not fit the datasheet's package is a fault to be put right before the
//! board is made.

use sourcecraft::json::Json;

/// The public facts there are: SourceCraft's `SOURCECRAFT_FACTS`, else `~/SourceCraft/facts`, or the
/// organisation's database when SourceCraft keeps its store in one. None there, none known.
pub fn all() -> Vec<Json> {
    let facts = sourcecraft::facts::load(&sourcecraft::facts::dir()).into_iter().filter_map(|(_, j)| j.ok()).collect();
    unreached();
    facts
}

/// Say once when SourceCraft's database could not be asked: the facts and the catalogue then look
/// empty, and a footprint not checked is not a footprint that fits.
fn unreached() {
    static SAID: std::sync::Once = std::sync::Once::new();
    if let Some(e) = sourcecraft::store::fault() {
        SAID.call_once(|| eprintln!("note       SourceCraft's store could not be read ({e}): parts are not checked against their datasheets"));
    }
}

/// The parts of the organisation's SourceCraft catalogue, to find a maker's number from a seller's
/// code (`C2687116`). None when there is no catalogue.
pub fn catalogue() -> Vec<Json> {
    let parts = sourcecraft::catalog::Catalog::open(None).map(|c| c.parts()).unwrap_or_default();
    unreached();
    parts
}

/// The numbers a part may be known by in the facts: its own, the maker's number the catalogue
/// gives for it, and its value (a part valued by its number: `USBLC6-4SC6`).
pub fn numbers_of(number: &str, value: &str, catalogue: &[Json]) -> Vec<String> {
    let mut out = vec![number.trim().to_string()];
    if !number.trim().is_empty() {
        if let Some(p) = catalogue.iter().find(|p| sourcecraft::catalog::numbers(p).iter().any(|n| n.eq_ignore_ascii_case(number.trim()))) {
            out.push(text(p, "mpn"));
        }
    }
    out.push(value.trim().to_string());
    out.retain(|n| !n.is_empty());
    out
}

/// How a footprint stands against the datasheet.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// One of the footprints the facts name.
    Listed,
    /// Not named in the facts, but the package in its name is the datasheet's.
    SamePackage,
    /// The footprint's package or pins are not the datasheet's: what differs.
    Conflict(String),
    /// Facts there are, but the footprint's name says no package to compare.
    NotCompared,
}

/// What the facts say of one part.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub verdict: Verdict,
    /// The package as its datasheet calls it.
    pub package: String,
    /// The marking printed on it, lines between ` | `; empty when the datasheet gives none.
    pub marking: String,
    /// Where it was read.
    pub doc: String,
}

impl Checked {
    pub fn conflict(&self) -> bool {
        matches!(self.verdict, Verdict::Conflict(_))
    }

    /// In words, for a report line.
    pub fn say(&self) -> String {
        match &self.verdict {
            Verdict::Listed => format!("fits the datasheet ({})", self.package),
            Verdict::SamePackage => format!("the datasheet's package ({}), the footprint not among those checked", self.package),
            Verdict::Conflict(w) => format!("CONFLICT: {w}"),
            Verdict::NotCompared => format!("the datasheet says {}; the footprint's name has no package to compare", self.package),
        }
    }
}

fn text(j: &Json, k: &str) -> String {
    j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

/// The facts of a part by any of its numbers (`numbers_of`), if there are any. `pads`: the numbered pads of the part's
/// footprint on a board (None from a schematic), held against the datasheet's pins.
pub fn check(footprint: &str, numbers: &[String], pads: Option<usize>, facts: &[Json]) -> Option<Checked> {
    let f = numbers.iter().find_map(|n| facts.iter().find(|f| text(f, "mpn").eq_ignore_ascii_case(n)))?;
    let pk = f.get("package");
    let package = pk.map(|p| text(p, "name")).unwrap_or_default();
    let pins = pk.and_then(|p| p.get("pins")).and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
    let doc = f.get("read").map(|r| r.as_arr()).and_then(|r| r.first()).map(|r| text(r, "doc")).unwrap_or_default();
    let name = footprint.rsplit(':').next().unwrap_or("").trim();
    let listed = f.get("footprints").map(|l| l.as_arr()).unwrap_or(&[]).iter().filter_map(|x| x.as_str()).any(|x| x == footprint || x.rsplit(':').next() == Some(name));
    let ours = crate::package::of(footprint).map(|p| p.name);
    let verdict = match (pads, ours) {
        (Some(n), _) if pins > 0 && n < pins => Verdict::Conflict(format!("the footprint has {n} pads, the datasheet's {package} {pins} pins")),
        _ if listed => Verdict::Listed,
        (_, Some(o)) if !package.is_empty() && sourcecraft::preferred::packages_differ(&o, &package) => Verdict::Conflict(format!("the footprint is {o}, the datasheet's package {package}")),
        (_, Some(_)) if !package.is_empty() => Verdict::SamePackage,
        _ => Verdict::NotCompared,
    };
    Some(Checked { verdict, package, marking: text(f, "marking"), doc })
}

/// The numbered pads of a footprint: pads with a name, each name once (an exposed pad's many
/// pieces are one).
pub fn numbered_pads(part: &crate::board::Part) -> usize {
    let mut names: Vec<&str> = part.pads.iter().map(|p| p.name.as_str()).filter(|n| !n.is_empty()).collect();
    names.sort_unstable();
    names.dedup();
    names.len()
}

/// Does a library symbol's name stand for this maker's number? The same, an `x` of the symbol
/// standing for any letter or digit (`STM32F072C8Tx` for `STM32F072C8T6`), or the number going on
/// from the whole name (`BSS123` for `BSS123-7-F`).
pub fn symbol_fits(symbol: &str, mpn: &str) -> bool {
    let name = symbol.rsplit(':').next().unwrap_or(symbol).to_uppercase();
    let mpn = mpn.trim().to_uppercase();
    if name.is_empty() || mpn.is_empty() {
        return false;
    }
    if name == mpn {
        return true;
    }
    let wild = name.len() == mpn.len() && name.chars().zip(mpn.chars()).all(|(a, b)| a == b || a == 'X' && b.is_ascii_alphanumeric());
    wild || name.len() >= 5 && !name.contains('X') && mpn.starts_with(&name) && mpn[name.len()..].starts_with(|c: char| !c.is_ascii_alphanumeric())
}

/// A preferred part of the catalogue: its id, its maker's number, and whether nothing is missing.
pub type Preferred = (String, String, bool);

/// The organisation's preferred part a symbol stands for, if any (`sourcecraft preferred`).
pub fn preferred_for(symbol: &str, catalogue: &[Json], facts: &[Json]) -> Option<Preferred> {
    catalogue
        .iter()
        .filter(|p| sourcecraft::preferred::wished(p) && symbol_fits(symbol, &text(p, "mpn")))
        .map(|p| (text(p, "id"), text(p, "mpn"), sourcecraft::preferred::gaps(p, facts).is_empty()))
        .max_by_key(|x| x.2)
}
