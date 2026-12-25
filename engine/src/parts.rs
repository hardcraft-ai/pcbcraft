// SPDX-License-Identifier: Apache-2.0
//! Finding a part to buy for every part on the board, from the seller's public part search.
//!
//! The search is the one the seller's own web page uses. It is asked slowly (one question every few
//! seconds) and every answer is kept on disk, so a board is looked up once and the seller's site is
//! not burdened. An official interface with a key replaces this when one is at hand.

use crate::board::*;
use crate::json::Json;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, SystemTime};

const SEARCH_URL: &str = "https://jlcpcb.com/api/overseas-pcb-order/v1/shoppingCart/smtGood/selectSmtComponentList/v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    /// Lowest cost: a part from the fab's basic library when one fits (no set-up fee per part
    /// type), then the lowest price.
    Cheapest,
    /// Only parts that are plentiful in stock, basic library first: the ones least likely to
    /// run out or be withdrawn.
    Stocked,
    /// The best part: tightest tolerance and steadiest over temperature, then price.
    Best,
}

impl Policy {
    pub fn parse(s: &str) -> Option<Policy> {
        Some(match s {
            "cheapest" => Policy::Cheapest,
            "stocked" | "no-obsolete" => Policy::Stocked,
            "best" => Policy::Best,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Policy::Cheapest => "cheapest",
            Policy::Stocked => "stocked",
            Policy::Best => "best",
        }
    }
}

#[derive(Clone, Debug)]
pub struct PartsParams {
    pub policy: Policy,
    /// Seconds between two questions to the maker.
    pub interval: f64,
    /// Days an answer on disk stays good.
    pub cache_days: f64,
    /// Stock below this many pieces does not count as "in stock" for the stocked policy.
    pub min_stock: f64,
    /// Only these references, when not empty.
    pub only: Vec<String>,
    /// Look for small resistors, capacitors and inductors in this package (for example "0402")
    /// instead of the one on the board. Low-value resistors, large capacitors and parts already
    /// in a big package are left as they are.
    pub passive_size: Option<String>,
}

impl Default for PartsParams {
    fn default() -> PartsParams {
        PartsParams { policy: Policy::Cheapest, interval: 3.0, cache_days: 7.0, min_stock: 1000.0, only: Vec::new(), passive_size: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Resistor,
    Capacitor,
    Inductor,
    Other,
}

/// A part the seller stocks.
#[derive(Clone, Debug)]
pub struct Candidate {
    /// Who sells it: "JLCPCB" or "DigiKey".
    pub supplier: String,
    pub code: String,
    pub mpn: String,
    pub brand: String,
    pub package: String,
    pub description: String,
    pub stock: f64,
    /// In the fab's basic or preferred library: no set-up fee per part type.
    pub basic: bool,
    /// Unit price for a small quantity, in the seller's currency.
    pub price: f64,
    pub datasheet: String,
    pub tolerance: Option<f64>,
    pub tempco_ppm: Option<f64>,
    pub dielectric: String,
    pub volts: Option<f64>,
    /// Resistance in ohms, capacitance in farads or inductance in henries read from the description.
    pub value: Option<f64>,
}

/// The parts of the board that are the same thing to buy, and what was found for them.
#[derive(Clone, Debug)]
pub struct Line {
    pub refs: Vec<String>,
    pub value: String,
    pub package: String,
    /// The room the part's pads take on the board, long side first, mm: what a body must suit
    /// when the footprint names no chip size.
    pub land: (f64, f64),
    /// The maker's series the footprint is named after (`FNR4030S`), when it is.
    pub series: String,
    pub kind: Kind,
    /// Set for a crystal or an oscillator: the frequency it is to have in MHz, when the board
    /// says it.
    pub timing: Option<Option<f64>>,
    /// Manufacturer's part number from the schematic fields, when the part carries one.
    pub mpn: String,
    /// DigiKey's part number from the schematic fields, when the part carries one.
    pub dk_pn: String,
    pub query: String,
    /// Part number the board already carries.
    pub have: String,
    /// The highest voltage on the part's nets, as their names say it (+3V3, +5V, VBUS): a
    /// capacitor rated below it is no candidate.
    pub need_volts: Option<f64>,
    /// Best first. Empty when nothing fits.
    pub found: Vec<Candidate>,
    /// The first candidate is surely this part and can be bought: the value and package were
    /// checked, or the part number matches, and the seller has it in stock.
    pub sure: bool,
    pub note: String,
}

impl Line {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("refs", Json::Arr(self.refs.iter().map(|r| r.as_str().into()).collect())),
            ("value", self.value.as_str().into()),
            ("package", self.package.as_str().into()),
            ("query", self.query.as_str().into()),
            ("need_volts", self.need_volts.map(Json::from).unwrap_or(Json::Null)),
            ("mpn", self.mpn.as_str().into()),
            ("have", self.have.as_str().into()),
            ("note", self.note.as_str().into()),
            ("sure", self.sure.into()),
            (
                "found",
                Json::Arr(
                    self.found
                        .iter()
                        .take(5)
                        .map(|c| {
                            Json::obj(vec![
                                ("supplier", c.supplier.as_str().into()),
                                ("code", c.code.as_str().into()),
                                ("mpn", c.mpn.as_str().into()),
                                ("brand", c.brand.as_str().into()),
                                ("package", c.package.as_str().into()),
                                ("description", c.description.as_str().into()),
                                ("stock", c.stock.into()),
                                ("basic", c.basic.into()),
                                ("price", c.price.into()),
                                ("datasheet", c.datasheet.as_str().into()),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }
}

/// A value written the way engineers write it: "10k", "4k7", "4R7", "100n", "4u7", "22pF", "0.1uF",
/// "10mR". Returns the number in base units (ohm, farad, henry).
pub fn parse_value(text: &str, kind: Kind) -> Option<f64> {
    let t: String = text.trim().chars().take_while(|c| !matches!(c, ' ' | '/' | ',' | '(')).collect();
    let t = t.replace(['µ', 'μ'], "u").replace('Ω', "R");
    let t = t.strip_suffix("ohm").or_else(|| t.strip_suffix("Ohm")).map(|x| format!("{x}R")).unwrap_or(t);
    let t = t.trim_end_matches(['F', 'H']).to_string();
    let mult = |c: char| -> Option<f64> {
        Some(match c {
            'p' => 1e-12,
            'n' => 1e-9,
            'u' => 1e-6,
            'm' => 1e-3,
            'R' | 'r' => 1.0,
            'k' | 'K' => 1e3,
            'M' => 1e6,
            'G' => 1e9,
            _ => return None,
        })
    };
    let (mut digits, mut frac, mut scale) = (String::new(), String::new(), None);
    let mut after = false;
    for c in t.chars() {
        if c.is_ascii_digit() {
            if after { frac.push(c) } else { digits.push(c) }
        } else if c == '.' && !after && scale.is_none() {
            after = true;
        } else {
            // "10mR" and "4k7R": the letter that scales comes first, a trailing R only says "resistor".
            let m = mult(c)?;
            if scale.is_none() || (scale == Some(1.0) && !matches!(c, 'R' | 'r')) {
                scale = Some(m);
            }
            after = true;
        }
    }
    if digits.is_empty() && frac.is_empty() {
        return None;
    }
    let n: f64 = format!("{}.{}", if digits.is_empty() { "0" } else { &digits }, if frac.is_empty() { "0" } else { &frac }).parse().ok()?;
    let default = match kind {
        // A bare number on a capacitor is not a value anyone can trust.
        Kind::Capacitor | Kind::Inductor => return scale.map(|s| n * s),
        _ => 1.0,
    };
    Some(n * scale.unwrap_or(default))
}

/// The value the way the seller's descriptions write it: "10kΩ", "100nF", "4.7uH".
pub fn format_value(v: f64, kind: Kind) -> String {
    let unit = match kind {
        Kind::Resistor => "Ω",
        Kind::Capacitor => "F",
        Kind::Inductor => "H",
        Kind::Other => "",
    };
    if v == 0.0 {
        return format!("0{unit}");
    }
    let steps: [(f64, &str); 7] = [(1e6, "M"), (1e3, "k"), (1.0, ""), (1e-3, "m"), (1e-6, "u"), (1e-9, "n"), (1e-12, "p")];
    for (m, p) in steps {
        if v >= m * 0.9999 || m == 1e-12 {
            let x = v / m;
            let s = format!("{:.3}", x);
            let s = s.trim_end_matches('0').trim_end_matches('.');
            return format!("{s}{p}{unit}");
        }
    }
    String::new()
}

/// Imperial chip size in a footprint name: "R_0603_1608Metric" gives "0603".
pub fn chip_size(footprint: &str) -> Option<String> {
    let name = footprint.rsplit(':').next().unwrap_or(footprint);
    name.split(|c: char| !c.is_ascii_digit()).find(|s| s.len() == 4 && matches!(*s, "0201" | "0402" | "0603" | "0805" | "1206" | "1210" | "1812" | "2010" | "2512")).map(String::from)
}

/// Does a seller's package name tell another chip size than `size` (imperial, as `chip_size`
/// gives it)? A package may name the size as the footprint does (`0603`, `LED-0603`), by its
/// metric code (`1608`) or by its body (`SMD,1.6x0.8mm`); one that tells no size at all (`SMD`)
/// is not a misfit.
pub fn other_chip_size(package: &str, size: &str) -> bool {
    // imperial, metric, body length and width in mm
    const SIZES: [(&str, &str, f64, f64); 9] = [("0201", "0603", 0.6, 0.3), ("0402", "1005", 1.0, 0.5), ("0603", "1608", 1.6, 0.8), ("0805", "2012", 2.0, 1.25), ("1206", "3216", 3.2, 1.6), ("1210", "3225", 3.2, 2.5), ("1812", "4532", 4.5, 3.2), ("2010", "5025", 5.0, 2.5), ("2512", "6332", 6.3, 3.2)];
    let Some(&(_, metric, len, wid)) = SIZES.iter().find(|s| s.0 == size) else { return false };
    let codes: Vec<&str> = package.split(|c: char| !c.is_ascii_digit()).filter(|s| s.len() == 4).collect();
    if codes.contains(&size) || (size != "0201" && codes.contains(&metric)) {
        return false;
    }
    // A body written out: 1.6x0.8mm, 2.0*1.25.
    let lower = package.to_lowercase().replace(['*', '×'], "x");
    let number = |s: &str, from_end: bool| -> Option<f64> {
        let ok = |c: &char| c.is_ascii_digit() || *c == '.';
        let t: String = if from_end { s.chars().rev().take_while(ok).collect::<Vec<_>>().into_iter().rev().collect() } else { s.chars().take_while(ok).collect() };
        t.parse().ok()
    };
    if let Some((a, b)) = lower.split_once('x').and_then(|(l, r)| Some((number(l.trim_end(), true)?, number(r.trim_start(), false)?))) {
        let near = |x: f64, y: f64| (x - y).abs() <= 0.26;
        return !((near(a, len) && near(b, wid)) || (near(a, wid) && near(b, len)));
    }
    // Another size by its code; nothing said is no misfit.
    codes.iter().any(|c| SIZES.iter().any(|s| s.0 == *c))
}

/// The body a seller's package name tells, long side first, mm: a chip code (`0805`), or the
/// sizes written out (`SMD,4x4mm`). None when it tells none.
pub fn body_size(package: &str) -> Option<(f64, f64)> {
    const CODES: [(&str, f64, f64); 12] = [("0201", 0.6, 0.3), ("0402", 1.0, 0.5), ("0603", 1.6, 0.8), ("0805", 2.0, 1.25), ("0806", 2.0, 1.6), ("1008", 2.5, 2.0), ("1206", 3.2, 1.6), ("1210", 3.2, 2.5), ("1812", 4.5, 3.2), ("2010", 5.0, 2.5), ("2512", 6.3, 3.2), ("2520", 6.3, 5.0)];
    let lower = package.to_lowercase().replace(['*', '×'], "x");
    let ok = |c: &char| c.is_ascii_digit() || *c == '.';
    for (i, _) in lower.match_indices('x') {
        let a: String = lower[..i].trim_end_matches("mm").chars().rev().take_while(ok).collect::<Vec<_>>().into_iter().rev().collect();
        let b: String = lower[i + 1..].chars().take_while(ok).collect();
        if let (Ok(a), Ok(b)) = (a.parse::<f64>(), b.parse::<f64>()) {
            return Some((a.max(b), a.min(b)));
        }
    }
    let code = lower.split(|c: char| !c.is_ascii_digit()).find(|s| s.len() == 4)?;
    CODES.iter().find(|c| c.0 == code).map(|c| (c.1, c.2))
}

/// Would a body of `body` stand on pads that take `land`? The pads reach a little past the body
/// or end a little inside it.
fn suits(body: (f64, f64), land: (f64, f64)) -> bool {
    body.0 >= 0.75 * land.0 && body.0 <= 1.15 * land.0 + 0.2 && body.1 >= 0.75 * land.1
}

/// The maker's series a footprint is named after: the word of its name with letters first and a
/// size in digits behind them, `L_Changjiang_FNR4030S` gives `FNR4030S`.
fn series_of(footprint: &str) -> String {
    let name = footprint.rsplit(':').next().unwrap_or(footprint);
    let word = |w: &&str| w.len() >= 5 && w.chars().take_while(|c| c.is_ascii_uppercase()).count() >= 2 && w.chars().filter(|c| c.is_ascii_digit()).count() >= 3 && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    name.split('_').skip(1).find(word).unwrap_or("").to_string()
}

/// The frequency a part is to have, MHz, as its value or a field of its own says it (`26MHz`,
/// `32.768 kHz`). The description tells the series' range and is not asked.
fn frequency(part: &Part) -> Option<f64> {
    let fields = part.fields.iter().filter(|f| !matches!(f.0.to_lowercase().as_str(), "description" | "datasheet" | "footprint") && !f.0.starts_with("ki_")).map(|f| f.1.as_str());
    std::iter::once(part.value.as_str()).chain(fields).find_map(megahertz)
}

fn megahertz(text: &str) -> Option<f64> {
    let t = text.replace(' ', "");
    // A range is no one frequency.
    let one = |v: f64, unit: &str| t.find(unit).filter(|&i| !t[..i].trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').ends_with(['-', '~', '–'])).map(|_| v);
    if let Some((v, _)) = number_before(&t, "MHz", "") {
        return one(v, "MHz");
    }
    number_before(&t, "kHz", "").and_then(|(v, _)| one(v / 1000.0, "kHz"))
}

/// Does a part's number or its description tell this frequency? Makers write 26 MHz as `26.000`,
/// `260` or `26M` between the number's other groups.
fn has_frequency(c: &Candidate, mhz: f64) -> bool {
    if let Some(f) = megahertz(&c.description) {
        return (f - mhz).abs() <= mhz * 1e-4;
    }
    let bare = |s: &str| s.chars().filter(|c| c.is_ascii_digit()).collect::<String>().trim_matches('0').to_string();
    let want = bare(&format!("{mhz:.6}"));
    c.mpn.split(['-', '_', '/', ' ']).skip(1).any(|g| g.chars().next().is_some_and(|c| c.is_ascii_digit()) && bare(g) == want)
}

/// The names a schematic gives the maker's part number, as letters and digits.
const NUMBER_NAMES: [&str; 16] = [
    "mfgpn", "mpn", "mfrpn", "mfpn", "manufacturerpartnumber", "manufacturerpn", "mfgpartnumber", "mfrpartnumber", "mfgpartno", "mfrpartno",
    "manufacturerpartno", "partnumber", "partno", "manfpn", "mfgno", "mfrno",
];

/// Is a field one a part is bought by: the maker's number, a seller's number, the seller?
pub fn buying_field(name: &str) -> bool {
    let key: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
    NUMBER_NAMES.contains(&key.as_str()) || matches!(key.as_str(), "lcsc" | "lcscpart" | "jlcpcbpart" | "jlcpcb" | "jlc" | "supplier" | "dkpn" | "digikey" | "digikeypartnumber" | "mouser" | "mouserpartnumber")
}

/// The manufacturer's part number among a part's fields, whatever the schematic calls it:
/// MFG_PN, MPN, Manufacturer_Part_Number, "Mfr. Part No" and the like.
pub fn manufacturer_number(part: &Part) -> Option<&str> {
    const NAMES: [&str; 16] = NUMBER_NAMES;
    part.fields
        .iter()
        .find(|(name, value)| {
            let key: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
            NAMES.contains(&key.as_str()) && value.trim().len() >= 4 && value.trim() != "~"
        })
        .map(|f| f.1.trim())
}

pub fn kind_of(part: &Part) -> Kind {
    let prefix = crate::names::prefix(&part.refdes);
    match prefix.as_str() {
        "R" => Kind::Resistor,
        "C" => Kind::Capacitor,
        "L" | "FB" => Kind::Inductor,
        _ => Kind::Other,
    }
}

/// A number followed by a unit in free text: `10kΩ`, `±1%`, `100ppm`, `50V`.
fn number_before(text: &str, unit: &str, prefixes: &str) -> Option<(f64, char)> {
    let chars: Vec<char> = text.chars().collect();
    let u: Vec<char> = unit.chars().collect();
    let mut i = 0;
    while i + u.len() <= chars.len() {
        if chars[i..i + u.len()] == u[..] {
            let mut j = i;
            let mut pre = ' ';
            if j > 0 && prefixes.contains(chars[j - 1]) {
                pre = chars[j - 1];
                j -= 1;
            }
            let end = j;
            while j > 0 && (chars[j - 1].is_ascii_digit() || chars[j - 1] == '.') {
                j -= 1;
            }
            if j < end {
                if let Ok(n) = chars[j..end].iter().collect::<String>().parse::<f64>() {
                    return Some((n, pre));
                }
            }
        }
        i += 1;
    }
    None
}

fn scale(prefix: char) -> f64 {
    match prefix {
        'p' => 1e-12,
        'n' => 1e-9,
        'u' | 'µ' | 'μ' => 1e-6,
        'm' => 1e-3,
        'k' | 'K' => 1e3,
        'M' => 1e6,
        _ => 1.0,
    }
}

fn candidate(c: &Json, kind: Kind) -> Option<Candidate> {
    let s = |k: &str| c.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let description = s("describe");
    let prices = c.get("componentPrices").map(|p| p.as_arr()).unwrap_or(&[]);
    let price = prices.iter().filter_map(|p| p.get("productPrice").and_then(|v| v.as_f64())).fold(f64::NAN, f64::max);
    let library = s("componentLibraryType");
    let value = match kind {
        Kind::Resistor => number_before(&description, "Ω", "mkMG").map(|(n, p)| n * scale(p)),
        Kind::Capacitor => number_before(&description, "F", "pnuµμm").map(|(n, p)| n * scale(p)),
        Kind::Inductor => number_before(&description, "H", "pnuµμm").map(|(n, p)| n * scale(p)),
        Kind::Other => None,
    };
    let dielectric = ["C0G", "NP0", "X8R", "X7R", "X7S", "X6S", "X5R", "Y5V", "Z5U"].iter().find(|d| description.contains(*d)).map(|d| d.to_string()).unwrap_or_default();
    Some(Candidate {
        supplier: "JLCPCB".into(),
        code: s("componentCode"),
        mpn: s("componentModelEn"),
        brand: s("componentBrandEn"),
        package: s("componentSpecificationEn"),
        stock: c.get("stockCount").and_then(|v| v.as_f64()).unwrap_or(0.0),
        basic: library == "base" || c.get("preferredComponentFlag").and_then(|v| v.as_bool()).unwrap_or(false),
        price: if price.is_nan() { return None } else { price },
        datasheet: s("dataManualUrl"),
        tolerance: number_before(&description, "%", "").map(|x| x.0),
        tempco_ppm: number_before(&description, "ppm", "").map(|x| x.0),
        dielectric,
        volts: number_before(&description, "V", "k").map(|(n, p)| n * scale(p)),
        value,
        description,
    })
    .filter(|c| !c.code.is_empty())
}

fn cache_dir() -> PathBuf {
    let home = std::env::var("HOME").or_else(|_| std::env::var("LOCALAPPDATA")).unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".cache").join("pcbcraft").join("jlcpcb")
}

fn hash(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Ask the seller's search, or the answer kept from an earlier question. The second value says
/// whether the seller was asked now.
pub fn search(keyword: &str, p: &PartsParams) -> Result<(Json, bool), String> {
    let dir = cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join(format!("{}.json", hash(keyword)));
    let fresh = |f: &PathBuf, max: Duration| std::fs::metadata(f).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok()).map(|age| age < max).unwrap_or(false);
    if fresh(&file, Duration::from_secs_f64(p.cache_days * 86400.0)) {
        if let Ok(j) = std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|t| Json::parse(&t)) {
            return Ok((j, false));
        }
    }
    // Keep our distance from the previous question, whoever asked it.
    let stamp = dir.join("last-request");
    if let Some(age) = std::fs::metadata(&stamp).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok()) {
        let wait = p.interval.max(1.0) - age.as_secs_f64();
        if wait > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(wait));
        }
    }
    let _ = std::fs::write(&stamp, keyword);
    let body = Json::obj(vec![("keyword", keyword.into()), ("currentPage", 1usize.into()), ("pageSize", 25usize.into())]).write();
    let out = Command::new("curl")
        .args(["-s", "-m", "40", "-X", "POST", SEARCH_URL, "-H", "Content-Type: application/json", "-H", "Accept: application/json"])
        .args(["-A", concat!("pcbcraft/", env!("CARGO_PKG_VERSION"), " (part lookup, one request every few seconds)"), "-d", &body])
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let j = Json::parse(&text).map_err(|_| "JLCPCB's part search did not answer as expected: stop and try later".to_string())?;
    if j.get("code").and_then(|c| c.as_f64()) != Some(200.0) {
        return Err(format!("JLCPCB's part search refused: {}", j.get("message").and_then(|m| m.as_str()).unwrap_or("no reason given")));
    }
    let _ = std::fs::write(&file, &text);
    Ok((j, true))
}

/// One of the seller's parts by its number (C15008): price, stock and library, from the search or
/// the answer kept on disk. None when the seller does not know the number.
pub fn by_code(code: &str, p: &PartsParams) -> Result<(Option<Candidate>, bool), String> {
    let (j, asked) = search(code, p)?;
    let list = j.path(&["data", "componentPageInfo", "list"]).map(|l| l.as_arr()).unwrap_or(&[]);
    Ok((list.iter().filter_map(|c| candidate(c, Kind::Other)).find(|c| c.code.eq_ignore_ascii_case(code)), asked))
}

/// The voltage a net's name says it carries: +3V3 and 3.3V are 3.3, +5V and VBUS or VUSB are 5,
/// +1V8 1.8, +12V 12. None when the name says none (GND, VCC, VADJ, signals).
pub fn net_volts(name: &str) -> Option<f64> {
    let n = name.rsplit('/').next().unwrap_or(name).to_uppercase();
    if n.contains("VBUS") || n.contains("VUSB") {
        return Some(5.0);
    }
    let c: Vec<char> = n.chars().collect();
    for i in 0..c.len() {
        if c[i] != 'V' || i == 0 || !c[i - 1].is_ascii_digit() {
            continue;
        }
        // The digits before the V, with a point among them or not, and those after it as decimals.
        let mut s = i;
        while s > 0 && (c[s - 1].is_ascii_digit() || c[s - 1] == '.') {
            s -= 1;
        }
        let whole: String = c[s..i].iter().collect();
        let mut e = i + 1;
        while e < c.len() && c[e].is_ascii_digit() {
            e += 1;
        }
        let frac: String = c[i + 1..e].iter().collect();
        let text = if frac.is_empty() || whole.contains('.') { whole } else { format!("{whole}.{frac}") };
        if let Ok(v) = text.parse::<f64>() {
            if v > 0.0 && v <= 1000.0 {
                return Some(v);
            }
        }
    }
    None
}

/// Chip sizes from small to large.
const SIZES: [&str; 9] = ["0201", "0402", "0603", "0805", "1206", "1210", "1812", "2010", "2512"];

fn size_rank(size: &str) -> Option<usize> {
    SIZES.iter().position(|s| *s == size)
}

/// Is the part one whose size was chosen for a reason? A current-sense resistor, a part in a
/// large package or a bulk capacitor is left in the package it has.
fn keep_size(kind: Kind, value: Option<f64>, package: &str) -> Option<&'static str> {
    if matches!(package, "1206" | "1210" | "1812" | "2010" | "2512") {
        return Some("large package kept: chosen for power or voltage");
    }
    match (kind, value) {
        (Kind::Resistor, Some(v)) if v < 1.0 => Some("low-value resistor kept: likely a current shunt"),
        (Kind::Capacitor, Some(v)) if v >= 4.7e-6 => Some("large capacitor kept: needs its package"),
        (Kind::Inductor, _) => Some("inductor kept: current rating depends on its size"),
        _ => None,
    }
}

fn rank(found: &mut Vec<Candidate>, kind: Kind, p: &PartsParams) {
    if p.policy == Policy::Stocked {
        found.retain(|c| c.stock >= p.min_stock);
    }
    let dielectric_rank = |d: &str| match d {
        "C0G" | "NP0" => 0,
        "X8R" => 1,
        "X7R" => 2,
        "X7S" | "X6S" => 3,
        "X5R" => 4,
        "" => 5,
        _ => 6,
    };
    found.sort_by(|a, b| {
        let key = |c: &Candidate| -> (f64, f64, f64, f64) {
            // A part is no use when the seller has only a handful of it.
            let no_stock = if c.stock >= 100.0 { 0.0 } else { 1.0 };
            let ext = if c.basic { 0.0 } else { 1.0 };
            match p.policy {
                Policy::Cheapest | Policy::Stocked => (no_stock, ext, c.price, -c.stock),
                Policy::Best => {
                    let stability = if kind == Kind::Capacitor { dielectric_rank(&c.dielectric) as f64 } else { c.tempco_ppm.unwrap_or(1e6) };
                    (no_stock, c.tolerance.unwrap_or(100.0), stability, c.price)
                }
            }
        };
        key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal).then(a.code.cmp(&b.code))
    });
}

/// The board's parts grouped into what has to be bought, without asking anyone yet.
pub fn lines(board: &Board, p: &PartsParams) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for part in &board.parts {
        if part.pads.is_empty() || part.has_attr("exclude_from_bom") || part.has_attr("dnp") || part.has_attr("board_only") {
            continue;
        }
        if !p.only.is_empty() && !p.only.contains(&part.refdes) {
            continue;
        }
        let kind = kind_of(part);
        let mut package = chip_size(&part.footprint).unwrap_or_default();
        let mut copper = crate::geom::Aabb::empty();
        for ap in &part.pads {
            // A pad turned a quarter turn has its sides the other way round.
            let (hx, hy) = if (ap.rot.rem_euclid(180.0) - 90.0).abs() < 45.0 { (ap.hy, ap.hx) } else { (ap.hx, ap.hy) };
            copper.add(crate::geom::Pt::new(ap.pos.x - hx, ap.pos.y - hy));
            copper.add(crate::geom::Pt::new(ap.pos.x + hx, ap.pos.y + hy));
        }
        let tenth = |v: f64| (v * 10.0).round() / 10.0;
        let land = (tenth(copper.w().max(copper.h())), tenth(copper.w().min(copper.h())));
        let series = if kind != Kind::Other && package.is_empty() { series_of(&part.footprint) } else { String::new() };
        // A crystal or an oscillator is not told by its series alone.
        let timing = kind == Kind::Other && (matches!(crate::names::prefix(&part.refdes).as_str(), "Y" | "X" | "XTAL" | "OSC") || part.footprint.starts_with("Oscillator") || part.footprint.starts_with("Crystal"));
        let mhz = if timing { Some(frequency(part)) } else { None };
        let value = if kind == Kind::Other { None } else { parse_value(&part.value, kind) };
        let mut note = String::new();
        if let (Some(size), false) = (&p.passive_size, package.is_empty() || kind == Kind::Other) {
            // A larger package, or a part named by the person, is a choice made on purpose.
            let larger = matches!((size_rank(size), size_rank(&package)), (Some(a), Some(b)) if a > b);
            let kept = if larger || p.only.contains(&part.refdes) { None } else { keep_size(kind, value, &package) };
            match kept {
                Some(why) => note = why.to_string(),
                None if *size != package => {
                    note = format!("package {package} -> {size}");
                    package = size.clone();
                }
                None => {}
            }
        }
        let query = match (kind, value) {
            (Kind::Other, _) | (_, None) => part.value.clone(),
            (k, Some(v)) => format!("{} {}", format_value(v, k), package).trim().to_string(),
        };
        let have = crate::fab::part_number(part).unwrap_or("").to_string();
        let need_volts = part.pads.iter().filter_map(|pd| net_volts(board.net_name(pd.net))).fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))));
        // A manufacturer's part number says exactly which part is meant. It is used as it is,
        // unless the part is being moved to another package, where it no longer applies.
        let resized = note.starts_with("package ");
        let mpn = if resized { String::new() } else { manufacturer_number(part).unwrap_or("").to_string() };
        match out.iter_mut().find(|l| l.query == query && l.package == package && l.have == have && l.mpn == mpn && l.land == land && l.series == series && l.timing == mhz) {
            Some(l) => {
                l.refs.push(part.refdes.clone());
                if let Some(v) = need_volts {
                    l.need_volts = Some(l.need_volts.map_or(v, |m| m.max(v)));
                }
            }
            None => {
                let dk_pn = if resized { String::new() } else { digikey::number(part).unwrap_or("").to_string() };
                out.push(Line { refs: vec![part.refdes.clone()], value: part.value.clone(), package, land, series, timing: mhz, kind, mpn, dk_pn, query, have, need_volts, found: Vec::new(), sure: false, note })
            }
        }
    }
    out
}

/// Look up one line: at JLCPCB first, and at DigiKey when JLCPCB has no sure answer.
/// Returns whether anyone was asked (rather than the disk).
pub fn find(line: &mut Line, p: &PartsParams) -> Result<bool, String> {
    let asked = find_at_maker(line, p)?;
    if line.sure {
        return Ok(asked);
    }
    Ok(digikey::fallback(line, p)? || asked)
}

fn find_at_maker(line: &mut Line, p: &PartsParams) -> Result<bool, String> {
    let mut asked_before = false;
    if !line.mpn.is_empty() {
        // By the manufacturer's part number first: the same number, or the maker's fuller form of it.
        let (j, asked) = search(&line.mpn, p)?;
        asked_before = asked;
        let want = line.mpn.to_lowercase();
        let list = j.path(&["data", "componentPageInfo", "list"]).map(|l| l.as_arr()).unwrap_or(&[]);
        let mut found: Vec<Candidate> = list.iter().filter_map(|c| candidate(c, line.kind)).collect();
        found.retain(|c| {
            let m = c.mpn.to_lowercase();
            m == want || (m.len() >= 6 && want.starts_with(&m)) || m.starts_with(&want)
        });
        found.sort_by(|a, b| (b.mpn.to_lowercase() == want).cmp(&(a.mpn.to_lowercase() == want)).then(b.stock.total_cmp(&a.stock)).then(a.code.cmp(&b.code)));
        if let Some(c) = found.first() {
            line.sure = c.stock >= 1.0;
            if !line.sure {
                line.note = format!("{} is out of stock at JLCPCB", line.mpn);
            }
            if let Some(why) = too_low(line, c) {
                line.sure = false;
                line.note = format!("{}: {why}; choose another", line.mpn);
            }
            line.found = found;
            return Ok(asked);
        }
        line.note = format!("{} is not in JLCPCB's catalogue", line.mpn);
        if line.kind == Kind::Other {
            line.note.push_str(": choose an alternative");
            return Ok(asked);
        }
        line.note.push_str("; nearest by value and package instead");
    }
    if line.query.trim().is_empty() || line.query == "~" {
        line.note = "no value to search with".into();
        return Ok(asked_before);
    }
    if line.kind == Kind::Other {
        // A search is only worth making with something that looks like a part number.
        let prefix = crate::names::prefix(&line.refs[0]);
        if matches!(prefix.as_str(), "J" | "P" | "CN" | "CON" | "H" | "MH" | "TP" | "FID" | "SW" | "S" | "BT" | "G" | "LOGO") {
            line.note = "connector, switch or mechanical part: choose by hand".into();
            return Ok(false);
        }
        let v = line.value.trim();
        if v.len() < 4 || !v.chars().any(|c| c.is_ascii_digit()) || v.contains(' ') {
            line.note = "the value is not a part number: choose by hand".into();
            return Ok(false);
        }
    }
    let empty = |j: &Json| j.path(&["data", "componentPageInfo", "list"]).map(|l| l.as_arr().is_empty()).unwrap_or(true);
    // By the series the footprint is named after first: the value alone gives any body there is.
    let (mut j, mut asked) = if line.series.is_empty() { search(&line.query, p)? } else { search(&format!("{} {}", line.query, line.series), p)? };
    if empty(&j) && !line.series.is_empty() {
        let (j2, asked2) = search(&line.query, p)?;
        j = j2;
        asked |= asked2;
    }
    // KiCad symbol names end in a lower-case x where the part number has a variable letter.
    let trimmed = line.query.trim_end_matches('x');
    if empty(&j) && line.kind == Kind::Other && trimmed.len() >= 5 && trimmed != line.query {
        let (j2, asked2) = search(trimmed, p)?;
        j = j2;
        asked |= asked2;
    }
    let list = j.path(&["data", "componentPageInfo", "list"]).map(|l| l.as_arr()).unwrap_or(&[]);
    let want = if line.kind == Kind::Other { None } else { parse_value(&line.value, line.kind) };
    let mut found: Vec<Candidate> = list.iter().filter_map(|c| candidate(c, line.kind)).collect();
    // Only what really is this part: the same value and the same package.
    found.retain(|c| {
        let value_ok = match (want, c.value) {
            (Some(w), Some(v)) => (v - w).abs() <= w * 0.011,
            (Some(_), None) => false,
            (None, _) => true,
        };
        // Without a chip size in the footprint, a body that does not suit the pads is no
        // candidate (an 0805 on the pads of a 4 x 4 mm inductor, PCB-506).
        let package_ok = if line.package.is_empty() { line.kind == Kind::Other || body_size(&c.package).is_none_or(|b| suits(b, line.land)) } else { c.package.contains(&line.package) };
        value_ok && package_ok
    });
    // A capacitor rated below its net's voltage is no candidate.
    let before = found.len();
    found.retain(|c| too_low(line, c).is_none());
    let low = before - found.len();
    if line.kind == Kind::Other {
        // A named part: the seller's own order of relevance, exact part number first.
        // A named part: only what carries that name, the best stocked first.
        let v = line.value.trim_end_matches('x').to_lowercase();
        let wildcard = v.len() != line.value.len();
        // The very part number, or the symbol's variable letters filled in. A longer name is a
        // variant (another package, a latching relay, another maker's copy) and needs a look.
        let exact = |c: &Candidate| {
            let m = c.mpn.to_lowercase();
            m == v || (wildcard && m.starts_with(&v) && m.len() <= v.len() + 2)
        };
        found.retain(|c| c.mpn.to_lowercase().starts_with(&v));
        found.sort_by(|a, b| exact(b).cmp(&exact(a)).then(b.stock.total_cmp(&a.stock)).then(a.code.cmp(&b.code)));
        if p.policy == Policy::Stocked {
            found.retain(|c| c.stock > 0.0);
        }
        // The series is the value and the frequency stands in the rest of the number: only those
        // of the frequency asked for, and none preferred while the board does not say it.
        if let (Some(mhz), false) = (line.timing, found.first().is_some_and(exact)) {
            match mhz {
                Some(f) => {
                    found.retain(|c| has_frequency(c, f));
                    if found.is_empty() {
                        line.note = format!("none of the series at {f} MHz: choose by hand");
                    }
                }
                None if found.len() > 1 => {
                    line.note = "the frequency is not said: these are of different frequencies; give the part's full number (MPN) or a field Frequency (26MHz)".into();
                    line.found = found;
                    return Ok(asked || asked_before);
                }
                None => {}
            }
        }
        match found.first() {
            Some(c) if exact(c) && c.stock >= 1.0 => line.sure = true,
            Some(c) if exact(c) => line.note = "out of stock at JLCPCB".into(),
            Some(_) => line.note = "a variant of the name: check that it is the same part".into(),
            None => {}
        }
    } else {
        rank(&mut found, line.kind, p);
        if line.package.is_empty() {
            // The footprint's own series first, then those that tell a body that suits.
            let own = |c: &Candidate| !line.series.is_empty() && c.mpn.to_uppercase().contains(&line.series.to_uppercase());
            found.sort_by_key(|c| (!own(c), body_size(&c.package).is_none()));
            if found.first().is_some_and(|c| !own(c)) && line.note.is_empty() {
                line.note = "the footprint names no chip size: check that the body suits it".into();
            }
            line.sure = found.first().is_some_and(|c| own(c) && c.stock >= 100.0);
        } else {
            line.sure = found.first().is_some_and(|c| c.stock >= 100.0);
        }
        if found.first().is_some_and(|c| c.stock < 100.0) && line.note.is_empty() {
            line.note = "hardly any in stock: consider another value or package".into();
        }
    }
    if line.kind == Kind::Capacitor {
        // Those that say their voltage before those that do not.
        found.sort_by_key(|c| c.volts.is_none());
    }
    if low > 0 {
        let v = line.need_volts.unwrap_or(0.0);
        let said = format!("{low} rated below the {v} V of its net left out");
        line.note = if line.note.is_empty() { said } else { format!("{}; {said}", line.note) };
    }
    if found.is_empty() && line.note.is_empty() {
        line.note = "nothing found that fits".into();
    }
    // A stand-in for a part named by its manufacturer's number is a suggestion, not a decision.
    if !line.mpn.is_empty() {
        line.sure = false;
    }
    line.found = found;
    Ok(asked || asked_before)
}

/// Why a capacitor will not do on its net: rated below the voltage the net's name says.
fn too_low(line: &Line, c: &Candidate) -> Option<String> {
    let (Some(need), Some(rated)) = (line.need_volts, c.volts) else { return None };
    (line.kind == Kind::Capacitor && rated + 1e-9 < need).then(|| format!("rated {rated} V, its net carries {need} V"))
}

/// DigiKey as the second source: asked through its official product interface, with the user's
/// own key, when the board fab has no sure answer for a part.
pub mod digikey {
    use super::*;
    use std::io::Write;
    use std::process::Stdio;
    use std::sync::Mutex;
    use std::time::Instant;

    /// The field a DigiKey part number is written to.
    pub const FIELD: &str = "DK_PN";
    static TOKEN: Mutex<Option<(String, Instant)>> = Mutex::new(None);

    /// DigiKey's part number among a part's fields.
    pub fn number(part: &Part) -> Option<&str> {
        part.fields
            .iter()
            .find(|(name, value)| {
                let key: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
                matches!(key.as_str(), "dkpn" | "digikey" | "digikeypn" | "digikeypartnumber" | "digikeypartno" | "dkpartnumber") && value.trim().len() >= 4
            })
            .map(|f| f.1.trim())
    }

    /// Client id and secret of the user's DigiKey API application: from the environment
    /// (DIGIKEY_CLIENT_ID, DIGIKEY_CLIENT_SECRET), or on macOS from the keychain items
    /// `digikey-api` with accounts `client_id` and `client_secret`.
    fn credentials() -> Option<(String, String)> {
        let one = |env: &str, account: &str| {
            std::env::var(env).ok().filter(|v| !v.is_empty()).or_else(|| {
                if !cfg!(target_os = "macos") {
                    return None;
                }
                let o = Command::new("security").args(["find-generic-password", "-s", "digikey-api", "-a", account, "-w"]).output().ok()?;
                o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|v| !v.is_empty())
            })
        };
        Some((one("DIGIKEY_CLIENT_ID", "client_id")?, one("DIGIKEY_CLIENT_SECRET", "client_secret")?))
    }

    fn base() -> &'static str {
        if std::env::var("DIGIKEY_SANDBOX").is_ok() {
            "https://sandbox-api.digikey.com"
        } else {
            "https://api.digikey.com"
        }
    }

    /// Run curl with its options given on standard input, so that keys never show in a process list.
    fn curl(config: &str) -> Result<(u16, String), String> {
        let mut child = Command::new("curl").args(["-s", "-m", "30", "-w", "\n%{http_code}", "-K", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| format!("curl: {e}"))?;
        child.stdin.take().ok_or("curl: no input")?.write_all(config.as_bytes()).map_err(|e| e.to_string())?;
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let (body, code) = text.rsplit_once('\n').unwrap_or((&text, "0"));
        Ok((code.trim().parse().unwrap_or(0), body.to_string()))
    }

    fn token() -> Result<Option<String>, String> {
        let Some((id, secret)) = credentials() else { return Ok(None) };
        let mut held = TOKEN.lock().map_err(|e| e.to_string())?;
        if let Some((t, since)) = held.as_ref() {
            if since.elapsed() < Duration::from_secs(480) {
                return Ok(Some(t.clone()));
            }
        }
        let cfg = format!("url = \"{}/v1/oauth2/token\"\nrequest = \"POST\"\ndata = \"grant_type=client_credentials&client_id={id}&client_secret={secret}\"\n", base());
        let (code, body) = curl(&cfg)?;
        let t = Json::parse(&body).ok().and_then(|j| j.get("access_token").and_then(|t| t.as_str()).map(String::from));
        match t {
            Some(t) if code == 200 => {
                *held = Some((t.clone(), Instant::now()));
                Ok(Some(t))
            }
            _ => Err(format!("DigiKey did not give a token (HTTP {code}): check the client id and secret")),
        }
    }

    /// One product by DigiKey or manufacturer part number, from disk when asked before.
    fn product(code: &str, p: &PartsParams) -> Result<Option<(Json, bool)>, String> {
        let dir = cache_dir().with_file_name("digikey");
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let file = dir.join(format!("{}.json", hash(code)));
        let fresh = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok()).map(|age| age.as_secs_f64() < p.cache_days * 86400.0).unwrap_or(false);
        if fresh {
            if let Ok(j) = std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|t| Json::parse(&t)) {
                return Ok(Some((j, false)));
            }
        }
        let Some(token) = token()? else { return Ok(None) };
        let (id, _) = credentials().ok_or("DigiKey key missing")?;
        let site = std::env::var("DIGIKEY_SITE").unwrap_or_else(|_| "US".into());
        let currency = std::env::var("DIGIKEY_CURRENCY").unwrap_or_else(|_| "USD".into());
        let escaped: String = code.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        let cfg = format!(
            "url = \"{}/products/v4/search/{escaped}/productdetails\"\nheader = \"Authorization: Bearer {token}\"\nheader = \"X-DIGIKEY-Client-Id: {id}\"\nheader = \"X-DIGIKEY-Locale-Site: {site}\"\nheader = \"X-DIGIKEY-Locale-Language: en\"\nheader = \"X-DIGIKEY-Locale-Currency: {currency}\"\nheader = \"Accept: application/json\"\n",
            base()
        );
        std::thread::sleep(Duration::from_millis(400));
        let (status, body) = curl(&cfg)?;
        let j = match status {
            200 => Json::parse(&body)?,
            404 => Json::obj(vec![]),
            other => return Err(format!("DigiKey answered HTTP {other}")),
        };
        let _ = std::fs::write(&file, j.write());
        Ok(Some((j, true)))
    }

    fn candidate(j: &Json, wanted: &str) -> Option<Candidate> {
        let prod = j.get("Product")?;
        let s = |v: Option<&Json>| v.and_then(|x| x.as_str()).unwrap_or("").to_string();
        let n = |v: Option<&Json>| v.and_then(|x| x.as_f64()).unwrap_or(0.0);
        // Packagings of the same part (cut tape, reel): the one asked for when it is in stock,
        // otherwise the one in stock with the smallest minimum order.
        let vars = prod.get("ProductVariations").map(|v| v.as_arr()).unwrap_or(&[]);
        let stock = |v: &Json| n(v.get("QuantityAvailableforPackageType"));
        let moq = |v: &Json| n(v.get("MinimumOrderQuantity")).max(1.0);
        let asked = vars.iter().find(|v| s(v.get("DigiKeyProductNumber")).eq_ignore_ascii_case(wanted) && stock(v) > 0.0);
        let mut stocked: Vec<&Json> = vars.iter().filter(|v| stock(v) > 0.0).collect();
        stocked.sort_by(|a, b| moq(a).total_cmp(&moq(b)));
        let var = asked.or(stocked.first().copied()).or(vars.first())?;
        let price = var.get("StandardPricing").map(|p| p.as_arr()).unwrap_or(&[]).first().map(|p| n(p.get("UnitPrice"))).unwrap_or_else(|| n(prod.get("UnitPrice")));
        let status = s(prod.path(&["ProductStatus", "Status"]));
        let description = s(prod.path(&["Description", "DetailedDescription"]));
        Some(Candidate {
            supplier: "DigiKey".into(),
            code: s(var.get("DigiKeyProductNumber")),
            mpn: s(prod.get("ManufacturerProductNumber")),
            brand: s(prod.path(&["Manufacturer", "Name"])),
            package: s(prod.path(&["Description", "ProductDescription"])),
            description: if status.is_empty() || status == "Active" { description } else { format!("{description} [{status}]") },
            stock: stock(var).max(n(prod.get("QuantityAvailable"))),
            basic: false,
            price,
            datasheet: s(prod.get("DatasheetUrl")),
            tolerance: None,
            tempco_ppm: None,
            dielectric: String::new(),
            volts: None,
            value: None,
        })
        .filter(|c| !c.code.is_empty())
    }

    /// The second source for a line the seller could not settle: by the DigiKey number the
    /// schematic carries, or by the manufacturer's part number. Without an API key a DigiKey
    /// number from the schematic is still passed on, unchecked.
    pub fn fallback(line: &mut Line, p: &PartsParams) -> Result<bool, String> {
        let key = if !line.dk_pn.is_empty() {
            line.dk_pn.clone()
        } else if !line.mpn.is_empty() {
            line.mpn.clone()
        } else if line.kind == Kind::Other && line.value.len() >= 5 && line.value.chars().any(|c| c.is_ascii_digit()) && !line.value.contains(' ') && !line.note.contains("by hand") {
            // The value is the part number.
            line.value.trim_end_matches('x').to_string()
        } else {
            return Ok(false);
        };
        let Some((j, asked)) = product(&key, p)? else {
            if !line.dk_pn.is_empty() {
                // No key to ask with: the number the designer wrote down stands as it is.
                line.found.insert(
                    0,
                    Candidate {
                        supplier: "DigiKey".into(),
                        code: line.dk_pn.clone(),
                        mpn: line.mpn.clone(),
                        brand: String::new(),
                        package: line.package.clone(),
                        description: "from the schematic, not checked".into(),
                        stock: 0.0,
                        basic: false,
                        price: 0.0,
                        datasheet: String::new(),
                        tolerance: None,
                        tempco_ppm: None,
                        dielectric: String::new(),
                        volts: None,
                        value: None,
                    },
                );
                line.sure = true;
                line.note = "not at JLCPCB; DigiKey number from the schematic, stock not checked (no DigiKey API key)".into();
            }
            return Ok(false);
        };
        match candidate(&j, &key) {
            Some(c) if c.stock >= 1.0 => {
                line.note = format!("not at JLCPCB: DigiKey has {}", c.stock);
                line.found.insert(0, c);
                line.sure = true;
            }
            Some(c) => {
                line.note = format!("not at JLCPCB; at DigiKey {} is out of stock", c.code);
                line.found.push(c);
            }
            None => line.note = format!("{}; not at DigiKey either", if line.note.is_empty() { "not at JLCPCB" } else { &line.note }),
        }
        Ok(asked)
    }
}

/// Metric name of an imperial chip size, as KiCad's library footprints carry both.
fn metric(size: &str) -> Option<&'static str> {
    Some(match size {
        "0201" => "0603",
        "0402" => "1005",
        "0603" => "1608",
        "0805" => "2012",
        "1206" => "3216",
        "1210" => "3225",
        _ => return None,
    })
}

#[derive(Debug, Default)]
pub struct Applied {
    /// Parts that got a part number.
    pub numbered: usize,
    /// Parts whose footprint was exchanged for another size.
    pub resized: Vec<String>,
    pub notes: Vec<String>,
}

/// Write the chosen parts into the board file: the part number as the `LCSC` field, and a new
/// footprint where the line asks for another package. After a change of footprints the board has
/// to be placed and routed again.
pub fn apply(board: &Board, doc: &mut crate::kicad::Doc, lines: &[Line], project: &std::path::Path) -> Applied {
    let mut out = Applied::default();
    for line in lines.iter().filter(|l| l.sure) {
        let Some(best) = line.found.first() else { continue };
        for r in &line.refs {
            let Some(i) = board.parts.iter().position(|p| &p.refdes == r) else { continue };
            let part = &board.parts[i];
            let old_size = chip_size(&part.footprint).unwrap_or_default();
            if !line.package.is_empty() && !old_size.is_empty() && old_size != line.package {
                // Another package: the library footprint of the same family in the new size.
                let (Some(m_old), Some(m_new)) = (metric(&old_size), metric(&line.package)) else {
                    out.notes.push(format!("{r}: no footprint rule for {} -> {}", old_size, line.package));
                    continue;
                };
                let id = part.footprint.replace(&format!("{old_size}_{m_old}Metric"), &format!("{}_{m_new}Metric", line.package));
                let lib = if id != part.footprint && !part.back { crate::import::library_footprint(&id, project) } else { None };
                let (Some(new), Some(old)) = (lib, doc.part_node(i).cloned()) else {
                    out.notes.push(format!("{r}: footprint {id} not available (or the part is on the back): size kept, no number written"));
                    continue;
                };
                let new = crate::import::exchange_footprint(&old, new, &id);
                if let Some(node) = doc.part_node_mut(i) {
                    *node = new;
                }
                out.resized.push(r.clone());
            }
            if best.supplier == "DigiKey" {
                doc.set_field(i, digikey::FIELD, &best.code);
            } else {
                doc.set_field(i, "LCSC", &best.code);
            }
            doc.set_field(i, "Supplier", &best.supplier);
            out.numbered += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voltages_of_nets() {
        let v = |n: &str| net_volts(n);
        assert_eq!((v("/+3V3"), v("+3V3IO"), v("/VUSB"), v("VBUS"), v("+5V"), v("+1V8"), v("+12V"), v("3.3V")), (Some(3.3), Some(3.3), Some(5.0), Some(5.0), Some(5.0), Some(1.8), Some(12.0), Some(3.3)));
        assert_eq!((v("GND"), v("/VADJ"), v("VCC"), v("Net-(L1-Pad1)"), v("/SDA")), (None, None, None, None, None));
        let line = Line { refs: vec![], value: "100u".into(), package: "0603".into(), land: (2.4, 0.95), series: String::new(), timing: None, kind: Kind::Capacitor, mpn: String::new(), dk_pn: String::new(), query: String::new(), have: String::new(), need_volts: Some(3.3), found: vec![], sure: false, note: String::new() };
        let cap = |volts: Option<f64>| Candidate { supplier: "JLCPCB".into(), code: "C1".into(), mpn: String::new(), brand: String::new(), package: "0603".into(), description: String::new(), stock: 1e4, basic: false, price: 0.1, datasheet: String::new(), tolerance: None, tempco_ppm: None, dielectric: String::new(), volts, value: Some(1e-4) };
        assert!(too_low(&line, &cap(Some(2.5))).is_some(), "2.5 V on a 3.3 V net");
        assert!(too_low(&line, &cap(Some(6.3))).is_none() && too_low(&line, &cap(None)).is_none());
    }

    #[test]
    fn bodies_series_and_frequencies() {
        assert_eq!(body_size("SMD,5.8x5.2mm"), Some((5.8, 5.2)));
        assert_eq!((body_size("0805"), body_size("SMD"), body_size("SMD2016-4P")), (Some((2.0, 1.25)), None, None));
        // The pads of L_Changjiang_FNR4030S.
        let land = (4.1, 3.7);
        for (p, ok) in [("SMD,4x4mm", true), ("0805", false), ("1206", false), ("SMD,2.5x2mm", false), ("SMD,5x5mm", false), ("SMD,8x8mm", false)] {
            assert_eq!(suits(body_size(p).unwrap(), land), ok, "{p}");
        }
        let s = |f: &str| series_of(f);
        assert_eq!(s("Inductor_SMD:L_Changjiang_FNR4030S"), "FNR4030S");
        assert_eq!((s("Inductor_SMD:L_4.0x4.0mm_H3"), s("Capacitor_SMD:CP_Elec_6.3x7.7"), s("L_0805_2012Metric")), (String::new(), String::new(), String::new()));
        assert_eq!((megahertz("26MHz"), megahertz("32.768 kHz"), megahertz("10-52 MHz"), megahertz("ECS-TXO")), (Some(26.0), Some(0.032768), None, None));
        let c = |mpn: &str| Candidate { supplier: "JLCPCB".into(), code: "C1".into(), mpn: mpn.into(), brand: String::new(), package: String::new(), description: "SMD2016-4P Temperature Compensated Crystal Oscillators (TCXO) ROHS".into(), stock: 1.0, basic: false, price: 0.1, datasheet: String::new(), tolerance: None, tempco_ppm: None, dielectric: String::new(), volts: None, value: None };
        assert!(has_frequency(&c("ECS-TXO-20CSMV4-260-AN-TR"), 26.0));
        assert!(!has_frequency(&c("ECS-TXO-20CSMV4-520-AN-TR"), 26.0) && has_frequency(&c("ECS-TXO-20CSMV4-384-AY-TR"), 38.4));
    }

    #[test]
    fn values() {
        let r = |t| parse_value(t, Kind::Resistor);
        assert_eq!(r("10k"), Some(10_000.0));
        assert_eq!(r("4k7"), Some(4_700.0));
        assert_eq!(r("4R7"), Some(4.7));
        assert_eq!(r("100"), Some(100.0));
        assert_eq!(r("1M"), Some(1e6));
        assert!((r("10mR").unwrap() - 0.01).abs() < 1e-12);
        assert_eq!(r("0R"), Some(0.0));
        let c = |t| parse_value(t, Kind::Capacitor);
        assert!((c("100n").unwrap() - 100e-9).abs() < 1e-15);
        assert!((c("4u7").unwrap() - 4.7e-6).abs() < 1e-12);
        assert!((c("22pF").unwrap() - 22e-12).abs() < 1e-18);
        assert!((c("0.1uF").unwrap() - 100e-9).abs() < 1e-15);
        assert!((c("10uF/16V").unwrap() - 10e-6).abs() < 1e-12);
        assert_eq!(c("100"), None);
        assert_eq!(format_value(10_000.0, Kind::Resistor), "10kΩ");
        assert_eq!(format_value(100e-9, Kind::Capacitor), "100nF");
        assert_eq!(format_value(4.7e-6, Kind::Capacitor), "4.7uF");
        assert_eq!(format_value(4.7, Kind::Resistor), "4.7Ω");
    }

    #[test]
    fn sizes_and_text() {
        assert_eq!(chip_size("Resistor_SMD:R_0603_1608Metric").as_deref(), Some("0603"));
        assert_eq!(chip_size("Package_SO:SOIC-8_3.9x4.9mm_P1.27mm"), None);
        // A seller's package tells the size in its own way, or not at all.
        for fits in ["0603", "LED-0603", "0603(1608 Metric)", "1608", "SMD,1.6x0.8mm", "SMD,0.8x1.6mm", "SMD", ""] {
            assert!(!other_chip_size(fits, "0603"), "{fits}");
        }
        for other in ["0402", "R0402", "SMD,1.0x0.5mm", "SMD,2x1.2mm", "1206"] {
            assert!(other_chip_size(other, "0603"), "{other}");
        }
        assert!(other_chip_size("0603", "0201") && !other_chip_size("SMD,2x1.2mm", "0805"));
        assert_eq!(number_before("100mW 10kΩ 75V Thick Film Resistor ±1% ±100ppm/℃", "Ω", "mkMG"), Some((10.0, 'k')));
        assert_eq!(number_before("±1% ±100ppm/℃", "%", ""), Some((1.0, ' ')));
        assert_eq!(number_before("±1% ±100ppm/℃", "ppm", ""), Some((100.0, ' ')));
        assert!(keep_size(Kind::Resistor, Some(0.01), "0603").is_some());
        assert!(keep_size(Kind::Capacitor, Some(100e-9), "0603").is_none());
    }
}
