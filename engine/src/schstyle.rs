// SPDX-License-Identifier: Apache-2.0
//! How a schematic is drawn: where parts go on the sheet, how their pins are joined, and the
//! colours it is shown in. A style is data: a few come with PCBCraft, a project picks one in
//! `schematic-style.json` beside its schematic, and may change any of its values there.
//!
//! The editing commands follow the style where a rule can be followed by a program (how a pin is
//! joined, how far apart parts stand, where a new part goes); the rest (`rules`) is said in words
//! for whoever lays the sheet out, a person or their AI.

use crate::json::Json;
use std::path::{Path, PathBuf};

pub const FILE: &str = "schematic-style.json";

#[derive(Clone, Debug)]
pub struct Style {
    pub name: String,
    pub about: String,
    /// The grid parts and wires stand on, mm.
    pub grid: f64,
    /// Which way signals run across the sheet: "right" (inputs left, outputs right) or "down".
    pub flow: String,
    /// Room kept free around each part, mm.
    pub spacing: f64,
    /// How pins are joined: "labels" (a short stub and a net label at each pin), "wires" (drawn
    /// wires), or "mixed" (a wire when the pins are near, labels when they are not).
    pub connect: String,
    /// The stub from a pin out to its label or power symbol, mm.
    pub stub: f64,
    /// Labels on one sheet: "local"; "global" makes every label global.
    pub labels: String,
    /// Supplies and grounds: "symbols" (power symbols) or "labels".
    pub power: String,
    /// Mixed: pins nearer than this are joined by a wire, mm.
    pub wire_max: f64,
    /// Wires across wires of other nets: "avoid" (a wire goes round, however far, where there is
    /// a way round) or "free" (the shortest way, crossings and all).
    pub crossings: String,
    /// Said in words, for laying out: what goes where.
    pub rules: Vec<String>,
    /// Colours, as hex without '#': page, line, body, text, number, wire, bus, cross, label,
    /// hier, sheet, dnp. `light` says whether the page is light.
    pub colours: Vec<(String, String)>,
    pub light: bool,
}

const KICAD: &[(&str, &str)] = &[
    ("page", "F5F4EF"),
    ("line", "840000"),
    ("body", "FFFFC2"),
    ("text", "006464"),
    ("number", "A90000"),
    ("wire", "009600"),
    ("bus", "000084"),
    ("cross", "0000C2"),
    ("label", "0F0F0F"),
    ("hier", "725600"),
    ("sheet", "840084"),
    ("dnp", "DC090D"),
];

/// Colours from the KiCad set with some changed.
fn cols(changed: &[(&str, &str)]) -> Vec<(String, String)> {
    KICAD.iter().map(|(k, v)| (k.to_string(), changed.iter().find(|(c, _)| c == k).map(|(_, c)| *c).unwrap_or(v).to_string())).collect()
}

/// The same ink for everything drawn, on one paper.
fn ink(page: &str, ink: &str, body: &str, extra: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut v: Vec<(&str, &str)> = KICAD.iter().map(|(k, _)| (*k, ink)).collect();
    for (k, c) in v.iter_mut() {
        if *k == "page" {
            *c = page;
        } else if *k == "body" {
            *c = body;
        } else if let Some((_, e)) = extra.iter().find(|(n, _)| n == k) {
            *c = e;
        }
    }
    cols(&v)
}

fn rules(r: &[&str]) -> Vec<String> {
    r.iter().map(|s| s.to_string()).collect()
}

#[allow(clippy::too_many_arguments)]
fn make(name: &str, about: &str, connect: &str, power: &str, spacing: f64, wire_max: f64, r: &[&str], colours: Vec<(String, String)>, light: bool) -> Style {
    Style {
        name: name.into(),
        about: about.into(),
        grid: 1.27,
        flow: "right".into(),
        spacing,
        connect: connect.into(),
        stub: 2.54,
        labels: "local".into(),
        power: power.into(),
        wire_max,
        crossings: "avoid".into(),
        rules: rules(r),
        colours,
        light,
    }
}

const FLOW: &str = "Signals run from left to right: what comes in on the left, what goes out on the right.";
const BESIDE: &str = "Parts that serve one pin stand beside that pin: the decoupling capacitor by its supply pin, the pull-up by its line.";

/// The styles that come with PCBCraft.
pub fn builtin() -> Vec<Style> {
    vec![
        make(
            "labels",
            "Every pin by a short stub and a net label, supplies by power symbols: tidy, and easy to change. KiCad's colours.",
            "labels",
            "symbols",
            7.62,
            0.0,
            &[
                FLOW,
                "Supplies point up, grounds down: power symbols, never wires across the sheet.",
                "Net names say what the signal is (LED_RED, USART1_TX), not where it goes.",
                BESIDE,
                "One function to an area of the sheet, with a text above it saying what it is (Power, MCU, USB, Debug).",
            ],
            cols(&[]),
            true,
        ),
        make(
            "wires",
            "Drawn wires between parts that stand near each other, labels for the far ones: the classic look. KiCad's colours.",
            "mixed",
            "symbols",
            10.16,
            40.0,
            &[
                FLOW,
                "Supplies at the top, grounds at the bottom.",
                "Wires with square corners, never through a part; a wire ends on another's middle only with a junction.",
                BESIDE,
            ],
            cols(&[]),
            true,
        ),
        make(
            "tube-radio",
            "As the service sheets of old valve radios: one long line from aerial to loudspeaker, stage after stage, everything drawn as wires; the supply rail runs along the top and ground along the bottom. Dark ink on aged paper.",
            "wires",
            "symbols",
            12.7,
            400.0,
            &[
                "The signal is one line across the sheet from left to right, stage after stage (input, gain, filter, output), each stage below its active part.",
                "The supply is a rail drawn as a wire along the top, ground a rail along the bottom; parts drop down to it rather than taking a ground symbol each, where they can.",
                "Everything is wired: labels only where a line must go to another sheet.",
                "Generous room between parts; values written beside each part, as on a service sheet.",
            ],
            ink("EFE3C4", "2B2118", "EFE3C4", &[("wire", "3A2A1C"), ("number", "6B5640"), ("dnp", "8C2A1A")]),
            true,
        ),
        make(
            "instrument",
            "As the service manuals of lab instruments: each assembly in its own box (A1 Power, A2 Input, A3 Display), signal flow left to right, test points and their expected readings written beside them; wires inside a box, labels between boxes. Black on white.",
            "mixed",
            "symbols",
            10.16,
            60.0,
            &[
                "The sheet is split into assemblies, each drawn in a rectangle with its number and name at the top (A1 POWER SUPPLY).",
                "Inside an assembly parts are wired; signals between assemblies are labels in capitals named for the signal (ADC_CLK, +15V_REF).",
                "Test points are marked (TP1 …) and beside each the reading expected there (+5.00 V, 1 kHz square).",
                FLOW,
                "Supplies and references by their exact value in the name (+15V, -15V, +5V_REF).",
            ],
            ink("FFFFFF", "111111", "FFFFFF", &[("sheet", "555555"), ("cross", "1F3A93"), ("dnp", "AA2222")]),
            true,
        ),
        make(
            "phone",
            "As the dense boards of phones: every connection by a net label, no wires between parts, power by rail labels named for their voltage and state (PP3V3_S0, PP1V8_ALWAYS); one function to a sheet, parts packed close. Grey and black on white.",
            "labels",
            "labels",
            5.08,
            0.0,
            &[
                "No wires between parts: each pin has a short stub and a label.",
                "Supply rails are labels, named PP<voltage>_<when it is on>: PP3V3_MAIN, PP1V8_ALWAYS, PPVBAT; ground is GND.",
                "Signal names in capitals, by what they carry and their direction or owner (AP_TO_PMU_RESET_L, I2C0_SDA); _L for active low.",
                "One function to a sheet (PMU, SoC power, Audio, Camera), parts packed close in a grid, decoupling in a row under the chip.",
            ],
            ink("FFFFFF", "222222", "F4F4F4", &[("text", "555555"), ("number", "888888"), ("label", "1F4FB8"), ("hier", "1F4FB8"), ("sheet", "888888"), ("dnp", "CC3333")]),
            true,
        ),
        make(
            "dark",
            "As labels, on a dark page like the board's.",
            "labels",
            "symbols",
            7.62,
            0.0,
            &[FLOW, "Supplies point up, grounds down.", BESIDE],
            cols(&[
                ("page", "10141C"),
                ("line", "E2725B"),
                ("body", "1A2130"),
                ("text", "5EC8C0"),
                ("number", "E8A05A"),
                ("wire", "4ADE80"),
                ("bus", "60A5FA"),
                ("cross", "818CF8"),
                ("label", "E5E7EB"),
                ("hier", "E0B050"),
                ("sheet", "C084FC"),
                ("dnp", "F87171"),
            ]),
            false,
        ),
    ]
}

/// A person's own styles: JSON files in their PCBCraft folder, each starting from another style.
pub fn own_dir() -> PathBuf {
    let home: PathBuf = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default().into();
    home.join(".config/pcbcraft/styles")
}

fn own() -> Vec<(String, Json)> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(own_dir()).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "json") {
            if let Some(j) = std::fs::read_to_string(&p).ok().and_then(|t| Json::parse(&t).ok()) {
                v.push((p.file_stem().unwrap_or_default().to_string_lossy().to_string(), j));
            }
        }
    }
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// A style by its name: one that comes with PCBCraft, or one's own.
pub fn named(name: &str) -> Option<Style> {
    named_depth(name, 0)
}

fn named_depth(name: &str, depth: usize) -> Option<Style> {
    if let Some(s) = builtin().into_iter().find(|s| s.name == name) {
        return Some(s);
    }
    if depth > 8 {
        return None;
    }
    let (_, j) = own().into_iter().find(|(n, _)| n == name)?;
    let base = j.get("style").and_then(|s| s.as_str()).unwrap_or("labels").to_string();
    let mut s = named_depth(&base, depth + 1)?;
    s.name = name.to_string();
    for (k, v) in j.entries() {
        if k != "name" {
            set(&mut s, k, v).ok()?;
        }
    }
    Some(s)
}

/// Keep a style as one's own, under a name: what it starts from and what it changes.
pub fn save_own(name: &str, base: &str, changes: &[(String, Json)]) -> Result<PathBuf, String> {
    if builtin().iter().any(|s| s.name == name) {
        return Err(format!("{name} is a style that comes with PCBCraft: give your own another name"));
    }
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(format!("{name}: a style's name is letters, digits, - and _"));
    }
    let mut items: Vec<(String, Json)> = vec![("style".into(), base.into())];
    items.extend(changes.iter().cloned());
    let j = Json::Obj(items);
    from_json(&j)?;
    let d = own_dir();
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let f = d.join(format!("{name}.json"));
    std::fs::write(&f, j.pretty()).map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(f)
}

/// Where a project keeps its style: beside its top schematic.
pub fn file_of(schematic: &Path) -> PathBuf {
    schematic.parent().unwrap_or(Path::new(".")).join(FILE)
}

/// The style of the project a schematic belongs to: its file's, else "labels".
pub fn of(schematic: &Path) -> Result<Style, String> {
    let f = file_of(schematic);
    let Ok(text) = std::fs::read_to_string(&f) else {
        return Ok(named("labels").unwrap());
    };
    let j = Json::parse(&text).map_err(|e| format!("{}: {e}", f.display()))?;
    from_json(&j).map_err(|e| format!("{}: {e}", f.display()))
}

/// A style from its JSON: `style` names the one it starts from, the rest changes it.
pub fn from_json(j: &Json) -> Result<Style, String> {
    let base = j.get("style").and_then(|s| s.as_str()).unwrap_or("labels");
    let mut s = named(base).ok_or_else(|| format!("no style called {base}: {}", names().join(", ")))?;
    for (k, v) in j.entries() {
        set(&mut s, k, v)?;
    }
    Ok(s)
}

pub fn names() -> Vec<String> {
    let mut v: Vec<String> = builtin().into_iter().map(|s| s.name).collect();
    v.extend(own().into_iter().map(|(n, _)| n));
    v
}

/// Every style there is, those that come with PCBCraft first.
pub fn all() -> Vec<Style> {
    names().iter().filter_map(|n| named(n)).collect()
}

/// One value of a style, by its key, as JSON.
pub fn set(s: &mut Style, key: &str, v: &Json) -> Result<(), String> {
    let num = || v.as_f64().or_else(|| v.as_str().and_then(|t| t.parse().ok())).ok_or_else(|| format!("{key}: a number"));
    let text = || v.as_str().map(|t| t.to_string()).ok_or_else(|| format!("{key}: a word"));
    let one_of = |t: String, ok: &[&str]| if ok.contains(&t.as_str()) { Ok(t) } else { Err(format!("{key}: one of {}", ok.join(", "))) };
    match key {
        "style" => {}
        "name" => s.name = text()?,
        "about" => s.about = text()?,
        "grid" => s.grid = num()?,
        "flow" => s.flow = one_of(text()?, &["right", "down"])?,
        "spacing" => s.spacing = num()?,
        "connect" => s.connect = one_of(text()?, &["labels", "wires", "mixed"])?,
        "stub" => s.stub = num()?,
        "labels" => s.labels = one_of(text()?, &["local", "global"])?,
        "power" => s.power = one_of(text()?, &["symbols", "labels"])?,
        "wire_max" => s.wire_max = num()?,
        "crossings" => s.crossings = one_of(text()?, &["avoid", "free"])?,
        "light" => s.light = v.as_bool().or_else(|| v.as_str().map(|t| t == "true" || t == "yes")).ok_or("light: true or false")?,
        "rules" => s.rules = v.as_arr().iter().filter_map(|r| r.as_str().map(|t| t.to_string())).collect(),
        "colours" | "colors" => {
            for (k, c) in v.entries() {
                let c = c.as_str().ok_or("colours: hex strings")?.trim_start_matches('#').to_uppercase();
                if c.len() != 6 || !c.chars().all(|ch| ch.is_ascii_hexdigit()) {
                    return Err(format!("colours.{k}: {c} is not a colour like 840000"));
                }
                match s.colours.iter_mut().find(|(n, _)| n == k) {
                    Some(e) => e.1 = c,
                    None => return Err(format!("colours.{k}: no such colour; {}", KICAD.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", "))),
                }
            }
        }
        k if k.starts_with("colours.") || k.starts_with("colors.") => {
            let name = k.split_once('.').unwrap().1;
            set(s, "colours", &Json::Obj(vec![(name.to_string(), v.clone())]))?;
        }
        _ => return Err(format!("no such setting {key}: grid, flow, spacing, connect, stub, labels, power, wire_max, crossings, light, rules, colours.NAME")),
    }
    Ok(())
}

pub fn to_json(s: &Style) -> Json {
    Json::obj(vec![
        ("name", s.name.as_str().into()),
        ("about", s.about.as_str().into()),
        ("grid", s.grid.into()),
        ("flow", s.flow.as_str().into()),
        ("spacing", s.spacing.into()),
        ("connect", s.connect.as_str().into()),
        ("stub", s.stub.into()),
        ("labels", s.labels.as_str().into()),
        ("power", s.power.as_str().into()),
        ("wire_max", s.wire_max.into()),
        ("crossings", s.crossings.as_str().into()),
        ("rules", Json::Arr(s.rules.iter().map(|r| r.as_str().into()).collect())),
        ("colours", Json::Obj(s.colours.iter().map(|(k, v)| (k.clone(), Json::str(v.as_str()))).collect())),
        ("light", s.light.into()),
    ])
}

/// Write a project's choice: the style it starts from and what it changes, nothing more.
pub fn save(schematic: &Path, base: &str, changes: &[(String, Json)]) -> Result<PathBuf, String> {
    let f = file_of(schematic);
    let mut items: Vec<(String, Json)> = vec![("style".into(), base.into())];
    items.extend(changes.iter().cloned());
    let j = Json::Obj(items);
    // It must make a style before it is written.
    from_json(&j)?;
    std::fs::write(&f, j.pretty()).map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(f)
}

/// What a project's file says, as it says it: the style it starts from and its changes.
pub fn choice(schematic: &Path) -> (String, Vec<(String, Json)>) {
    let Some(j) = std::fs::read_to_string(file_of(schematic)).ok().and_then(|t| Json::parse(&t).ok()) else {
        return ("labels".into(), vec![]);
    };
    let base = j.get("style").and_then(|s| s.as_str()).unwrap_or("labels").to_string();
    let rest = j.entries().filter(|(k, _)| *k != "style").map(|(k, v)| (k.to_string(), v.clone())).collect();
    (base, rest)
}
