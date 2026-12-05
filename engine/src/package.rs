// SPDX-License-Identifier: Apache-2.0
//! The package a part comes in, read from its footprint's name: `Capacitor_SMD:C_0603_1608Metric`
//! is a plain 0603 chip, `Package_QFP:LQFP-64_10x10mm_P0.5mm` an LQFP-64. KiCad's libraries name
//! footprints by a convention (the package, its size, its pitch, then what is special); other
//! libraries mostly follow it. Chip sizes are always told in inches (0603), the way parts are
//! bought, with the metric size beside: an "0603" alone is ambiguous between the two.
//!
//! The datasheet says the same in its own words; reading it and comparing is the AI's part (the
//! `packages` command lists both side by side, the schematic skill says how).

/// What the footprint's name says.
#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    /// Short: `0603`, `SOT-23-5`, `LQFP-64`, `DIP-8`, `1×4 header`.
    pub name: String,
    /// The rest in words: size, pitch, variant (`chip 1.6 × 0.8 mm (1608 metric)`).
    pub about: String,
    /// False when the name could be read two ways (a bare `0603` with no metric size beside it).
    pub sure: bool,
}

/// Chip sizes: imperial code, metric code, length and width in mm.
const CHIPS: [(&str, &str, f64, f64); 16] = [
    ("01005", "0402", 0.4, 0.2),
    ("0201", "0603", 0.6, 0.3),
    ("0402", "1005", 1.0, 0.5),
    ("0603", "1608", 1.6, 0.8),
    ("0805", "2012", 2.0, 1.25),
    ("1008", "2520", 2.5, 2.0),
    ("1206", "3216", 3.2, 1.6),
    ("1210", "3225", 3.2, 2.5),
    ("1806", "4516", 4.5, 1.6),
    ("1812", "4532", 4.5, 3.2),
    ("1825", "4564", 4.5, 6.4),
    ("2010", "5025", 5.0, 2.5),
    ("2220", "5750", 5.7, 5.0),
    ("2512", "6332", 6.3, 3.2),
    ("2816", "7142", 7.1, 4.2),
    ("2920", "7451", 7.4, 5.1),
];

/// Families whose name is the package: the token starts with one of these.
const FAMILIES: [&str; 50] = [
    "SOT", "SOD", "SC-", "SOIC", "SO-", "SOP", "SSOP", "TSSOP", "HTSSOP", "MSOP", "VSSOP", "TSOP", "QSOP", "QFN", "VQFN", "WQFN", "UQFN", "TQFN", "DFN",
    "TDFN", "WDFN", "UDFN", "LQFP", "TQFP", "QFP", "PQFP", "BGA", "LFBGA", "TFBGA", "WLCSP", "CSP", "LGA", "DIP", "PDIP", "SDIP", "TO-", "DO-", "DPAK",
    "D2PAK", "PowerPAK", "SON", "VSON", "WSON", "PLCC", "SIP", "DSUB", "DSBGA", "MiniMELF", "MicroMELF", "MELF",
];

/// Diodes' moulded packages and the JEDEC name beside.
const SMX: [(&str, &str); 3] = [("SMA", "DO-214AC"), ("SMB", "DO-214AA"), ("SMC", "DO-214AB")];

/// The package in a footprint's name (`LIB:NAME` or `NAME`), when it says one.
pub fn of(footprint: &str) -> Option<Package> {
    let name = footprint.rsplit(':').next()?.trim();
    if name.is_empty() {
        return None;
    }
    let tokens: Vec<&str> = name.split('_').collect();
    chip(&tokens).or_else(|| tantalum(name)).or_else(|| family(&tokens)).or_else(|| header(name, &tokens))
        .or_else(|| usb(name))
        .or_else(|| board_thing(&tokens))
        .or_else(|| body(&tokens))
}

fn mm(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn chip_package(i: &(&str, &str, f64, f64), sure: bool, extra: &str) -> Package {
    Package { name: i.0.to_string(), about: format!("chip {} × {} mm ({} metric){extra}", mm(i.2), mm(i.3), i.1), sure }
}

/// `R_0603_1608Metric`, `C_0402_1005Metric_Pad0.74x0.62mm_HandSolder`, `LED_0805_2012Metric`,
/// `R_1608Metric`, and a bare `C_0603`: KiCad's older names, in inches.
fn chip(tokens: &[&str]) -> Option<Package> {
    let extra = if tokens.iter().any(|t| t.eq_ignore_ascii_case("HandSolder")) { ", hand-solder pads" } else { "" };
    for (k, t) in tokens.iter().enumerate() {
        if let Some(metric) = t.strip_suffix("Metric") {
            let size = CHIPS.iter().find(|c| c.1 == metric)?;
            // The imperial code before it, when given, must agree.
            if k > 0 && tokens[k - 1].chars().all(|c| c.is_ascii_digit()) && tokens[k - 1] != size.0 {
                return None;
            }
            return Some(chip_package(size, true, extra));
        }
    }
    // A bare size after a passive's letter: KiCad's older way of naming, always inches.
    const PASSIVE: [&str; 9] = ["R", "C", "L", "D", "LED", "FB", "Fuse", "F", "CP"];
    if tokens.len() >= 2 && PASSIVE.contains(&tokens[0]) {
        if let Some(size) = CHIPS.iter().find(|c| c.0 == tokens[1]) {
            return Some(chip_package(size, true, extra));
        }
    }
    None
}

/// Tantalum and polymer capacitors: `CP_EIA-3216-18_Kemet-A` is case A, 1206 in inches.
fn tantalum(name: &str) -> Option<Package> {
    let at = name.find("EIA-")?;
    let code: String = name[at + 4..].chars().take_while(|c| c.is_ascii_digit()).collect();
    let size = CHIPS.iter().find(|c| c.1 == code)?;
    let rest = &name[at + 4 + code.len()..];
    let height: String = rest.strip_prefix('-').unwrap_or("").chars().take_while(|c| c.is_ascii_digit()).collect();
    let case = name.rsplit_once('-').filter(|(_, c)| c.len() == 1 && c.chars().all(|c| c.is_ascii_uppercase())).map(|(_, c)| format!(", case {c}"));
    Some(Package {
        name: size.0.to_string(),
        about: format!(
            "moulded {} × {} mm (EIA {}{}{})",
            mm(size.2),
            mm(size.3),
            size.1,
            if height.is_empty() { String::new() } else { format!("-{height}") },
            case.unwrap_or_default()
        ),
        sure: true,
    })
}

/// `LQFP-64_10x10mm_P0.5mm`, `SOT-23-5`, `D_SOD-123`, `QFN-32-1EP_5x5mm_P0.5mm`, `D_SMA`,
/// `TO-220-3_Vertical`, `DIP-8_W7.62mm`, `DSUB-15_Socket_Horizontal…`.
fn family(tokens: &[&str]) -> Option<Package> {
    let (k, fam) = tokens.iter().enumerate().find(|(_, t)| {
        FAMILIES.iter().any(|f| t.starts_with(f) && (f.ends_with('-') || t.len() == f.len() || !t[f.len()..].starts_with(|c: char| c.is_ascii_lowercase())))
            || SMX.iter().any(|(s, _)| *t == s)
    })?;
    let mut about = Vec::new();
    let mut pkg = fam.to_string();
    if let Some((_, jedec)) = SMX.iter().find(|(s, _)| fam == s) {
        about.push(jedec.to_string());
    }
    // An exposed pad is part of the package's name in words, not in the short one.
    if let Some(at) = pkg.find("-1EP") {
        pkg.truncate(at);
        about.push("exposed pad".into());
    }
    for t in &tokens[k + 1..] {
        if let Some(body) = t.strip_suffix("mm").filter(|b| b.contains('x') && b.chars().next().is_some_and(|c| c.is_ascii_digit())) {
            about.push(format!("body {} mm", body.replace('x', " × ")));
        } else if let Some(p) = t.strip_prefix('P').and_then(|p| p.strip_suffix("mm")).and_then(|p| p.parse::<f64>().ok()) {
            about.push(pitch(p));
        } else if let Some(w) = t.strip_prefix('W').and_then(|p| p.strip_suffix("mm")).and_then(|p| p.parse::<f64>().ok()) {
            about.push(format!("rows {} mm apart", mm(w)));
        } else if matches!(*t, "Vertical" | "Horizontal") {
            about.push(t.to_lowercase());
        }
    }
    Some(Package { name: pkg, about: about.join(", "), sure: true })
}

/// A pitch in mm, with inches beside when it is a round number of them (2.54 mm is 0.1 in).
fn pitch(p: f64) -> String {
    let inch = p / 25.4;
    let mils = (inch * 1000.0).round();
    if (inch * 1000.0 - mils).abs() < 0.05 && mils >= 20.0 {
        format!("pitch {} mm ({} in)", mm(p), mm(mils / 1000.0))
    } else {
        format!("pitch {} mm", mm(p))
    }
}

/// `PinHeader_1x04_P2.54mm_Vertical`, `PinSocket_2x05_P1.27mm…`, `JST_XH_B4B-XH-A_1x04_P2.50mm_Vertical`.
fn header(name: &str, tokens: &[&str]) -> Option<Package> {
    let k = tokens.iter().position(|t| {
        let mut it = t.splitn(2, 'x');
        let (a, b) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
        !a.is_empty() && !b.is_empty() && a.chars().all(|c| c.is_ascii_digit()) && b.chars().all(|c| c.is_ascii_digit())
    })?;
    let (rows, pins) = tokens[k].split_once('x')?;
    let kind = if name.starts_with("PinHeader") {
        "header"
    } else if name.starts_with("PinSocket") {
        "socket"
    } else {
        "connector"
    };
    let lead = if kind == "connector" { tokens[..k].join(" ") } else { String::new() };
    let mut about: Vec<String> = Vec::new();
    if !lead.is_empty() {
        about.push(lead);
    }
    for t in &tokens[k + 1..] {
        if let Some(p) = t.strip_prefix('P').and_then(|p| p.strip_suffix("mm")).and_then(|p| p.parse::<f64>().ok()) {
            about.push(pitch(p));
        } else if matches!(*t, "Vertical" | "Horizontal") {
            about.push(t.to_lowercase());
        }
    }
    let n = |s: &str| s.trim_start_matches('0').to_string();
    Some(Package { name: format!("{}×{} {kind}", n(rows), n(pins)), about: about.join(", "), sure: true })
}

fn usb(name: &str) -> Option<Package> {
    let l = name.to_lowercase();
    let what = if l.starts_with("usb_c") {
        "USB-C"
    } else if l.starts_with("usb_micro") {
        "USB micro-B"
    } else if l.starts_with("usb_mini") {
        "USB mini-B"
    } else if l.starts_with("usb_a") {
        "USB-A"
    } else if l.starts_with("usb_b") {
        "USB-B"
    } else {
        return None;
    };
    let kind = if l.contains("plug") { "plug" } else { "receptacle" };
    Some(Package { name: format!("{what} {kind}"), about: name.replace('_', " "), sure: true })
}

/// What is not a part bought: a test point, a mounting hole, a solder jumper.
fn board_thing(tokens: &[&str]) -> Option<Package> {
    let size = |prefix: char| tokens.iter().find_map(|t| t.strip_prefix(prefix)?.strip_suffix("mm")?.parse::<f64>().ok());
    let (name, about) = match tokens.first()? {
        &"TestPoint" => ("test point", size('D').map(|d| format!("pad Ø {} mm", mm(d))).unwrap_or_default()),
        &"MountingHole" => (tokens.iter().find(|t| t.starts_with('M') && t[1..].parse::<f64>().is_ok()).copied().unwrap_or("hole"), tokens.get(1).map(|d| format!("hole {}", d.replace("mm", " mm"))).unwrap_or_default()),
        t if t.starts_with("SolderJumper") => ("solder jumper", t.strip_prefix("SolderJumper-").map(|n| format!("{n} pads")).unwrap_or_default()),
        _ => return None,
    };
    let name = if name.starts_with('M') && name != "hole" { format!("{name} hole") } else { name.to_string() };
    Some(Package { name, about, sure: true })
}

/// Anything else with its body's size in the name (`Crystal_SMD_3225-4Pin_3.2x2.5mm`,
/// `L_Bourns_SRP7028A_7.3x6.6mm`): what it is and how big.
fn body(tokens: &[&str]) -> Option<Package> {
    let size = tokens.iter().rev().find_map(|t| {
        let (a, b) = t.strip_suffix("mm")?.split_once('x')?;
        Some((a.parse::<f64>().ok()?, b.parse::<f64>().ok()?))
    })?;
    let what = match tokens[0] {
        "Crystal" => "crystal",
        "Oscillator" => "oscillator",
        "L" => "inductor",
        "C" | "CP" => "capacitor",
        "R" => "resistor",
        "D" => "diode",
        "LED" => "LED",
        "Fuse" => "fuse",
        "Buzzer" => "buzzer",
        _ => "body",
    };
    let pins = tokens.iter().find_map(|t| t.split('-').find_map(|q| q.strip_suffix("Pin")).and_then(|n| n.parse::<u32>().ok()));
    Some(Package {
        name: format!("{what} {} × {} mm", mm(size.0), mm(size.1)),
        about: [tokens[1..tokens.len() - 1].join(" "), pins.map(|n| format!("{n} pins")).unwrap_or_default()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "),
        sure: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(fp: &str) -> String {
        of(fp).map(|p| p.name).unwrap_or_default()
    }

    #[test]
    fn chips_in_inches() {
        let p = of("Capacitor_SMD:C_0603_1608Metric").unwrap();
        assert_eq!(p.name, "0603");
        assert!(p.sure);
        assert!(p.about.contains("1.6 × 0.8 mm (1608 metric)"), "{}", p.about);
        assert_eq!(name("Resistor_SMD:R_0402_1005Metric_Pad0.72x0.64mm_HandSolder"), "0402");
        assert_eq!(name("LED_SMD:LED_0805_2012Metric"), "0805");
        assert_eq!(name("R_1608Metric"), "0603");
        assert_eq!(name("R_01005_0402Metric"), "01005");
        let bare = of("mylib:C_0603").unwrap();
        assert_eq!(bare.name, "0603");
        assert!(bare.sure);
        assert_eq!(name("L_0805"), "0805");
        // The two sizes disagree: nothing is said rather than something wrong.
        assert_eq!(of("C_0603_1005Metric"), None);
    }

    #[test]
    fn tantalum_case() {
        let p = of("Capacitor_Tantalum_SMD:CP_EIA-3216-18_Kemet-A").unwrap();
        assert_eq!(p.name, "1206");
        assert!(p.about.contains("EIA 3216-18, case A"), "{}", p.about);
    }

    #[test]
    fn families() {
        let p = of("Package_QFP:LQFP-64_10x10mm_P0.5mm").unwrap();
        assert_eq!(p.name, "LQFP-64");
        assert_eq!(p.about, "body 10 × 10 mm, pitch 0.5 mm");
        assert_eq!(name("Package_TO_SOT_SMD:SOT-23-5"), "SOT-23-5");
        assert_eq!(name("Diode_SMD:D_SOD-123"), "SOD-123");
        assert_eq!(of("Diode_SMD:D_SMA").unwrap().about, "DO-214AC");
        let q = of("Package_DFN_QFN:QFN-32-1EP_5x5mm_P0.5mm_EP3.45x3.45mm").unwrap();
        assert_eq!(q.name, "QFN-32");
        assert!(q.about.starts_with("exposed pad, body 5 × 5 mm"), "{}", q.about);
        let d = of("Package_DIP:DIP-8_W7.62mm").unwrap();
        assert_eq!((d.name.as_str(), d.about.as_str()), ("DIP-8", "rows 7.62 mm apart"));
        let s = of("Package_SO:SOIC-8_3.9x4.9mm_P1.27mm").unwrap();
        assert_eq!(s.about, "body 3.9 × 4.9 mm, pitch 1.27 mm (0.05 in)");
        assert_eq!(name("Connector_Dsub:DSUB-15_Socket_Horizontal_P2.77x2.84mm_EdgePinOffset9.40mm"), "DSUB-15");
        assert_eq!(name("Package_TO_SOT_THT:TO-220-3_Vertical"), "TO-220-3");
    }

    #[test]
    fn connectors() {
        let p = of("Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Vertical").unwrap();
        assert_eq!(p.name, "1×4 header");
        assert_eq!(p.about, "pitch 2.54 mm (0.1 in), vertical");
        assert_eq!(name("Connector_USB:USB_C_Receptacle_GCT_USB4085"), "USB-C receptacle");
        assert_eq!(of("Something:Weird_Part"), None);
        assert_eq!(name("Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm"), "crystal 3.2 × 2.5 mm");
        assert_eq!(name("TestPoint:TestPoint_Pad_D1.0mm"), "test point");
        assert_eq!(name("MountingHole:MountingHole_3.2mm_M3_Pad_Via"), "M3 hole");
        assert_eq!(name("Diode_SMD:D_MiniMELF"), "MiniMELF");
    }
}

/// What the maker prints on the package, from the part's `Marking` field: lines parted by ` | `,
/// what changes from part to part in braces (`STM32U535 | RET6 | {YWW}`). Empty when not known.
pub fn marking(fields: &[(String, String)]) -> String {
    fields.iter().find(|(k, _)| k.eq_ignore_ascii_case("marking")).map(|f| f.1.trim().to_string()).unwrap_or_default()
}

/// As the views read it: `{"name", "about", "sure"}`, or null when the name says nothing.
pub fn json(footprint: &str) -> crate::json::Json {
    use crate::json::Json;
    match of(footprint) {
        Some(p) => Json::obj(vec![("name", p.name.as_str().into()), ("about", p.about.as_str().into()), ("sure", p.sure.into())]),
        None => Json::Null,
    }
}
