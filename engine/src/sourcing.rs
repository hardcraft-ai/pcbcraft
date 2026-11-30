// SPDX-License-Identifier: Apache-2.0
//! Sourcing: the parts one has chosen to use, where each can be bought, what it costs there and how
//! many the seller has, and the pieces on one's own shelf.
//!
//! The parts live in catalogues in the workspace, one per organisation (`parts/<org>/`), each a git
//! repository of its own: a part copied from one organisation's catalogue to another's keeps a
//! record of where it came from, and nothing goes the other way unless the person says so. A
//! catalogue holds
//!
//! - `parts/<id>.json`: one part (maker's number, description, links, sellers and their offers),
//! - `prices/<id>.jsonl`: a line whenever a seller's price or stock changed,
//! - `stock.json`: lots on the shelf (how many came, how many are left, where they are).
//!
//! This is bookkeeping only. Which part to choose, and finding its symbol, footprint and 3D model,
//! is the work of the person's own assistant (`skill/sourcing`); it records its findings here.

use crate::json::Json;
use crate::parts::{self, PartsParams};
use crate::project::now_iso;
use crate::workspace;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The sellers an offer can be read from now, by the name used in the catalogue.
pub const SELLERS: &[&str] = &["digikey", "jlcpcb"];
/// Sellers a link is recognised for, whose offers are not read yet: the part is recorded with the
/// link and their code, and the offer waits for an interface key.
pub const KNOWN: &[&str] = &["digikey", "jlcpcb", "lcsc", "mouser", "farnell"];

/// Where the catalogues are.
pub fn root() -> PathBuf {
    workspace::root().join("parts")
}

/// The organisations that have a catalogue.
pub fn orgs() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(root())
        .map(|r| r.filter_map(|e| e.ok()).filter(|e| e.path().join("parts").is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn valid_org(org: &str) -> bool {
    !org.is_empty() && org.len() <= 40 && org.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let o = Command::new("git").arg("-C").arg(dir).args(args).output().map_err(|e| format!("git: {e}"))?;
    if !o.status.success() {
        return Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&o.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&o.stdout).to_string())
}

/// One organisation's catalogue.
pub struct Catalog {
    pub org: String,
    pub dir: PathBuf,
}

impl Catalog {
    /// The catalogue named, or the only one there is, or the one the settings name.
    pub fn open(org: Option<&str>) -> Result<Catalog, String> {
        let have = orgs();
        let org = match org {
            Some(o) => o.to_string(),
            None => match workspace::Settings::load().org {
                Some(o) => o,
                None if have.len() == 1 => have[0].clone(),
                None if have.is_empty() => return Err("no catalogue yet: pcbcraft sourcing init ORG".into()),
                None => return Err(format!("which catalogue? --org {} (or pcbcraft home --org NAME)", have.join("|"))),
            },
        };
        let dir = root().join(&org);
        if !dir.join("parts").is_dir() {
            return Err(format!("no catalogue {org}: pcbcraft sourcing init {org}"));
        }
        Ok(Catalog { org, dir })
    }

    /// Make a new catalogue, a git repository of its own.
    pub fn init(org: &str) -> Result<Catalog, String> {
        if !valid_org(org) {
            return Err(format!("'{org}': a catalogue's name is letters, digits, - and _"));
        }
        let dir = root().join(org);
        if dir.join("parts").is_dir() {
            return Err(format!("the catalogue {org} is there already"));
        }
        for sub in ["parts", "prices"] {
            std::fs::create_dir_all(dir.join(sub)).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let c = Catalog { org: org.to_string(), dir };
        c.write_stock(&[])?;
        std::fs::write(c.dir.join(".gitignore"), ".DS_Store\n").map_err(|e| e.to_string())?;
        if !c.dir.join(".git").exists() {
            git(&c.dir, &["init", "-q"])?;
        }
        c.commit(&format!("Catalogue {org}"))?;
        Ok(c)
    }

    pub fn commit(&self, msg: &str) -> Result<(), String> {
        git(&self.dir, &["add", "-A"])?;
        if git(&self.dir, &["status", "--porcelain"])?.trim().is_empty() {
            return Ok(());
        }
        git(&self.dir, &["commit", "-q", "-m", msg]).map(|_| ())
    }

    fn part_file(&self, id: &str) -> PathBuf {
        self.dir.join("parts").join(format!("{id}.json"))
    }

    /// Every part, by id.
    pub fn parts(&self) -> Vec<Json> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(self.dir.join("parts")).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect()).unwrap_or_default();
        files.sort();
        files.iter().filter_map(|f| std::fs::read_to_string(f).ok().and_then(|t| Json::parse(&t).ok())).collect()
    }

    pub fn get(&self, id: &str) -> Option<Json> {
        std::fs::read_to_string(self.part_file(id)).ok().and_then(|t| Json::parse(&t).ok())
    }

    pub fn save(&self, part: &Json) -> Result<(), String> {
        let id = text(part, "id");
        if id.is_empty() {
            return Err("a part without an id".into());
        }
        let f = self.part_file(&id);
        std::fs::write(&f, part.pretty() + "\n").map_err(|e| format!("{}: {e}", f.display()))
    }

    fn next_id(&self) -> String {
        let n = self.parts().iter().filter_map(|p| text(p, "id").strip_prefix('P').and_then(|n| n.parse::<u32>().ok())).max().unwrap_or(0);
        format!("P{:04}", n + 1)
    }

    /// The part a word stands for: its id, its maker's number (or one of its alternatives), or a
    /// seller's code for it.
    pub fn find(&self, word: &str) -> Option<Json> {
        let w = word.trim().to_lowercase();
        if w.is_empty() {
            return None;
        }
        let parts = self.parts();
        parts.iter().find(|p| text(p, "id").to_lowercase() == w).or_else(|| parts.iter().find(|p| numbers(p).iter().any(|n| n.to_lowercase() == w))).cloned()
    }

    pub fn stock(&self) -> Vec<Json> {
        std::fs::read_to_string(self.dir.join("stock.json")).ok().and_then(|t| Json::parse(&t).ok()).and_then(|j| j.get("lots").map(|l| l.as_arr().to_vec())).unwrap_or_default()
    }

    pub fn write_stock(&self, lots: &[Json]) -> Result<(), String> {
        let f = self.dir.join("stock.json");
        std::fs::write(&f, Json::obj(vec![("lots", Json::Arr(lots.to_vec()))]).pretty() + "\n").map_err(|e| format!("{}: {e}", f.display()))
    }

    /// Pieces left on the shelf of one part.
    pub fn on_shelf(&self, id: &str) -> f64 {
        self.stock().iter().filter(|l| text(l, "part") == id).map(|l| num(l, "left")).sum()
    }

    /// The price and stock changes of a part, oldest first.
    pub fn history(&self, id: &str) -> Vec<Json> {
        std::fs::read_to_string(self.dir.join("prices").join(format!("{id}.jsonl"))).map(|t| t.lines().filter_map(|l| Json::parse(l).ok()).collect()).unwrap_or_default()
    }

    fn note_history(&self, id: &str, line: &Json) -> Result<(), String> {
        use std::io::Write;
        let f = self.dir.join("prices").join(format!("{id}.jsonl"));
        let mut w = std::fs::OpenOptions::new().create(true).append(true).open(&f).map_err(|e| format!("{}: {e}", f.display()))?;
        writeln!(w, "{}", line.write()).map_err(|e| e.to_string())
    }
}

pub fn text(j: &Json, k: &str) -> String {
    j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

pub fn num(j: &Json, k: &str) -> f64 {
    j.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0)
}

/// Every number a part is known by: the maker's, its alternatives' and the sellers' codes.
pub fn numbers(p: &Json) -> Vec<String> {
    let mut v = vec![text(p, "mpn")];
    v.extend(p.get("alternates").map(|a| a.as_arr()).unwrap_or(&[]).iter().filter_map(|a| a.as_str().map(String::from)));
    v.extend(p.get("sources").map(|a| a.as_arr()).unwrap_or(&[]).iter().map(|s| text(s, "code")));
    v.retain(|n| !n.is_empty());
    v
}

/// What a link to a seller's or a maker's page says about the part.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link {
    pub url: String,
    /// The seller, when the page is one of the known sellers'.
    pub seller: Option<String>,
    /// The seller's own code for the part, when the link carries it.
    pub code: Option<String>,
    /// The maker's number, when the link carries it.
    pub mpn: Option<String>,
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// LCSC's and JLCPCB's code is a C and digits.
fn c_code(s: &str) -> Option<String> {
    let s = s.trim();
    (s.len() >= 2 && s.starts_with(['C', 'c']) && s[1..].chars().all(|c| c.is_ascii_digit())).then(|| format!("C{}", &s[1..]))
}

/// Read a link (or a bare number) the person pasted.
pub fn read_link(input: &str) -> Link {
    let input = input.trim();
    if !input.contains("://") && !input.contains('/') {
        // A bare number: a JLCPCB/LCSC code, or a maker's number.
        return match c_code(input) {
            Some(c) => Link { url: String::new(), seller: Some("jlcpcb".into()), code: Some(c), mpn: None },
            None => Link { url: String::new(), seller: None, code: None, mpn: Some(input.to_string()) },
        };
    }
    let rest = input.split_once("://").map(|x| x.1).unwrap_or(input);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_lowercase();
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let segs: Vec<String> = path.split('/').filter(|s| !s.is_empty()).map(unescape).collect();
    let after = |word: &str| segs.iter().position(|s| s.eq_ignore_ascii_case(word)).map(|i| segs[i + 1..].to_vec()).unwrap_or_default();
    let qv = |key: &str| query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| unescape(v)));
    let mut l = Link { url: input.to_string(), ..Link::default() };
    if host.contains("digikey.") {
        l.seller = Some("digikey".into());
        // /<lang>/products/detail/<maker>/<maker's number>/<DigiKey's product id>
        let d = after("detail");
        l.mpn = d.get(1).cloned();
        // The older form /product-detail/<lang>/<maker>/<DigiKey number>/<id> carries DigiKey's number.
        let old = after("product-detail");
        if let Some(code) = old.get(2) {
            l.code = Some(code.clone());
        }
    } else if host.contains("mouser.") {
        l.seller = Some("mouser".into());
        // /ProductDetail/<maker>/<maker's number> or /ProductDetail/<Mouser number>
        let d = after("ProductDetail");
        match d.len() {
            0 => {}
            1 => l.code = Some(d[0].clone()),
            _ => l.mpn = Some(d[1].clone()),
        }
    } else if host.contains("farnell.") || host.contains("element14.") || host.contains("newark.") {
        l.seller = Some("farnell".into());
        // /<slug>/dp/<order code>
        l.code = after("dp").first().cloned();
    } else if host.contains("lcsc.") {
        l.seller = Some("lcsc".into());
        // /product-detail/<slug>_C1525.html
        l.code = segs.last().and_then(|s| s.trim_end_matches(".html").rsplit('_').next().and_then(c_code));
    } else if host.contains("jlcpcb.") {
        l.seller = Some("jlcpcb".into());
        // /partdetail/<slug>/C1525, /partdetail/<slug>-C1525 or a search for the code
        l.code = segs.last().and_then(|s| s.rsplit(['-', '/']).next().and_then(c_code)).or_else(|| qv("searchTxt").and_then(|s| c_code(&s)));
    }
    l
}

/// What one seller offers of a part, as read now.
#[derive(Clone, Debug, Default)]
pub struct Offer {
    pub seller: String,
    pub code: String,
    pub mpn: String,
    pub maker: String,
    pub description: String,
    pub package: String,
    pub category: String,
    pub datasheet: String,
    /// Active, NRND, Obsolete … when the seller says.
    pub lifecycle: String,
    pub url: String,
    /// Cut tape, reel …, when the seller sells the part in more than one.
    pub packaging: String,
    pub stock: f64,
    pub moq: f64,
    pub currency: String,
    /// (from this many, unit price), smallest quantity first.
    pub breaks: Vec<(f64, f64)>,
    /// In JLCPCB's basic or preferred library.
    pub basic: bool,
}

impl Offer {
    /// The unit price for this many pieces.
    pub fn price_at(&self, qty: f64) -> Option<f64> {
        self.breaks.iter().rfind(|b| b.0 <= qty.max(1.0)).or(self.breaks.first()).map(|b| b.1)
    }

    pub fn to_json(&self) -> Json {
        let mut j = Json::obj(vec![
            ("seller", self.seller.as_str().into()),
            ("code", self.code.as_str().into()),
            ("url", self.url.as_str().into()),
            ("stock", self.stock.into()),
            ("moq", self.moq.into()),
            ("currency", self.currency.as_str().into()),
            ("breaks", Json::Arr(self.breaks.iter().map(|b| Json::Arr(vec![b.0.into(), b.1.into()])).collect())),
            ("seen", now_iso().into()),
        ]);
        if self.basic {
            j.set("basic", true.into());
        }
        if !self.packaging.is_empty() {
            j.set("packaging", self.packaging.as_str().into());
        }
        j
    }
}

fn source_params(fresh: bool) -> PartsParams {
    // A refresh asks again; a look-up within a day reuses the answer on disk.
    PartsParams { cache_days: if fresh { 0.0 } else { 1.0 }, ..PartsParams::default() }
}

fn jlcpcb(key: &str, want_code: bool, fresh: bool) -> Result<Option<Offer>, String> {
    let (j, _) = parts::search(key, &source_params(fresh))?;
    let list = j.path(&["data", "componentPageInfo", "list"]).map(|l| l.as_arr()).unwrap_or(&[]);
    let k = key.to_lowercase();
    let hit = list.iter().find(|c| if want_code { text(c, "componentCode").eq_ignore_ascii_case(key) } else { text(c, "componentModelEn").to_lowercase() == k });
    let Some(c) = hit else { return Ok(None) };
    let mut breaks: Vec<(f64, f64)> = c.get("componentPrices").map(|p| p.as_arr()).unwrap_or(&[]).iter().filter_map(|p| Some((p.get("startNumber")?.as_f64()?, p.get("productPrice")?.as_f64()?))).collect();
    breaks.sort_by(|a, b| a.0.total_cmp(&b.0));
    let suffix = text(c, "urlSuffix");
    Ok(Some(Offer {
        seller: "jlcpcb".into(),
        code: text(c, "componentCode"),
        mpn: text(c, "componentModelEn"),
        maker: text(c, "componentBrandEn"),
        description: text(c, "describe"),
        package: text(c, "componentSpecificationEn"),
        category: text(c, "componentTypeEn"),
        datasheet: text(c, "dataManualUrl"),
        lifecycle: String::new(),
        packaging: String::new(),
        url: if suffix.is_empty() { String::new() } else { format!("https://jlcpcb.com/partdetail/{suffix}") },
        stock: num(c, "stockCount"),
        moq: num(c, "minPurchaseNum").max(1.0),
        currency: "USD".into(),
        breaks,
        basic: text(c, "componentLibraryType") == "base" || c.get("preferredComponentFlag").and_then(|v| v.as_bool()).unwrap_or(false),
    }))
}

fn digikey(key: &str, fresh: bool) -> Result<Option<Offer>, String> {
    let Some((j, _)) = parts::digikey::product(key, &source_params(fresh))? else {
        return Err("no DigiKey API key (DIGIKEY_CLIENT_ID and DIGIKEY_CLIENT_SECRET, or the keychain item digikey-api)".into());
    };
    let Some(prod) = j.get("Product") else { return Ok(None) };
    let s = |v: Option<&Json>| v.and_then(|x| x.as_str()).unwrap_or("").to_string();
    let n = |v: Option<&Json>| v.and_then(|x| x.as_f64()).unwrap_or(0.0);
    let vars = prod.get("ProductVariations").map(|v| v.as_arr()).unwrap_or(&[]);
    let stock = |v: &Json| n(v.get("QuantityAvailableforPackageType"));
    let moq = |v: &Json| n(v.get("MinimumOrderQuantity")).max(1.0);
    // The packaging asked for, else the one in stock with the smallest minimum (cut tape).
    let asked = vars.iter().find(|v| s(v.get("DigiKeyProductNumber")).eq_ignore_ascii_case(key));
    let mut stocked: Vec<&Json> = vars.iter().filter(|v| stock(v) > 0.0).collect();
    stocked.sort_by(|a, b| moq(a).total_cmp(&moq(b)));
    let mut by_moq: Vec<&Json> = vars.iter().collect();
    by_moq.sort_by(|a, b| moq(a).total_cmp(&moq(b)));
    let Some(var) = asked.or(stocked.first().copied()).or(by_moq.first().copied()) else { return Ok(None) };
    let mut breaks: Vec<(f64, f64)> = var.get("StandardPricing").map(|p| p.as_arr()).unwrap_or(&[]).iter().map(|p| (n(p.get("BreakQuantity")), n(p.get("UnitPrice")))).filter(|b| b.1 > 0.0).collect();
    breaks.sort_by(|a, b| a.0.total_cmp(&b.0));
    let package = prod.get("Parameters").map(|p| p.as_arr()).unwrap_or(&[]).iter().find(|p| s(p.get("ParameterText")).starts_with("Supplier Device Package") || s(p.get("ParameterText")).starts_with("Package / Case")).map(|p| s(p.get("ValueText"))).unwrap_or_default();
    Ok(Some(Offer {
        seller: "digikey".into(),
        code: s(var.get("DigiKeyProductNumber")),
        mpn: s(prod.get("ManufacturerProductNumber")),
        maker: s(prod.path(&["Manufacturer", "Name"])),
        description: s(prod.path(&["Description", "DetailedDescription"])),
        package,
        category: s(prod.path(&["Category", "Name"])),
        datasheet: { let d = s(prod.get("DatasheetUrl")); if d.starts_with("//") { format!("https:{d}") } else { d } },
        lifecycle: s(prod.path(&["ProductStatus", "Status"])),
        packaging: s(var.path(&["PackageType", "Name"])),
        url: s(prod.get("ProductUrl")),
        stock: if vars.is_empty() { n(prod.get("QuantityAvailable")) } else { stock(var) },
        moq: moq(var),
        currency: std::env::var("DIGIKEY_CURRENCY").unwrap_or_else(|_| "USD".into()),
        breaks,
        basic: false,
    }))
}

/// Ask a seller what they offer, by their own code or the maker's number.
pub fn offer(seller: &str, code: Option<&str>, mpn: Option<&str>, fresh: bool) -> Result<Option<Offer>, String> {
    match seller {
        "jlcpcb" | "lcsc" => match (code, mpn) {
            (Some(c), _) => jlcpcb(c, true, fresh),
            (None, Some(m)) => jlcpcb(m, false, fresh),
            _ => Ok(None),
        },
        "digikey" => match code.or(mpn) {
            Some(k) => digikey(k, fresh),
            None => Ok(None),
        },
        other if KNOWN.contains(&other) => Err(format!("{other}: offers are not read yet, only recorded (PCB-71)")),
        other => Err(format!("{other}: not a seller PCBCraft knows ({})", KNOWN.join(", "))),
    }
}

/// What adding a part did.
pub struct Added {
    pub part: Json,
    /// It was in the catalogue already; the link and offers were added to it.
    pub existing: bool,
    /// Sellers asked, and what each said.
    pub said: Vec<(String, String)>,
}

/// Add a part from a link or a number: the sellers that can be asked are asked by the maker's
/// number, and the part is recorded with every offer found. A part already in the catalogue gets
/// the new link and offers instead.
pub fn add(cat: &Catalog, input: &str, mpn: Option<&str>, maker: Option<&str>, note: Option<&str>) -> Result<Added, String> {
    let link = read_link(input);
    let mut said = Vec::new();
    let mut offers: Vec<Offer> = Vec::new();
    let mut mpn: Option<String> = mpn.map(String::from).or(link.mpn.clone());
    // The seller the link is for, first: it may tell the maker's number.
    if let Some(seller) = &link.seller {
        match offer(seller, link.code.as_deref(), mpn.as_deref(), false) {
            Ok(Some(o)) => {
                said.push((seller.clone(), format!("{} {} in stock", o.code, o.stock)));
                if mpn.is_none() && !o.mpn.is_empty() {
                    mpn = Some(o.mpn.clone());
                }
                offers.push(o);
            }
            Ok(None) => said.push((seller.clone(), "not found".into())),
            Err(e) => said.push((seller.clone(), e)),
        }
    }
    let Some(mpn) = mpn.filter(|m| !m.trim().is_empty()) else {
        return Err(format!("the maker's number is not in the link: give it with --mpn{}", if said.is_empty() { String::new() } else { format!(" ({})", said.iter().map(|(s, w)| format!("{s}: {w}")).collect::<Vec<_>>().join("; ")) }));
    };
    for seller in SELLERS {
        if offers.iter().any(|o| o.seller == *seller) || link.seller.as_deref() == Some(*seller) {
            continue;
        }
        match offer(seller, None, Some(&mpn), false) {
            Ok(Some(o)) => {
                said.push((seller.to_string(), format!("{} {} in stock", o.code, o.stock)));
                offers.push(o);
            }
            Ok(None) => said.push((seller.to_string(), "not found".into())),
            Err(e) => said.push((seller.to_string(), e)),
        }
    }
    let existing = cat.find(&mpn).or_else(|| offers.iter().find_map(|o| cat.find(&o.code)));
    let mut part = existing.clone().unwrap_or_else(|| {
        Json::obj(vec![
            ("id", cat.next_id().into()),
            ("mpn", mpn.as_str().into()),
            ("maker", "".into()),
            ("description", "".into()),
            ("package", "".into()),
            ("category", "".into()),
            ("lifecycle", "".into()),
            ("datasheet", "".into()),
            ("preferred", true.into()),
            ("alternates", Json::Arr(vec![])),
            ("links", Json::Arr(vec![])),
            ("sources", Json::Arr(vec![])),
            ("cad", Json::obj(vec![])),
            ("added", now_iso().into()),
        ])
    });
    // Facts: what is set stays; empty ones are filled from the offers, the maker's own words first.
    let fill = |part: &mut Json, key: &str, val: &str| {
        if text(part, key).is_empty() && !val.is_empty() {
            part.set(key, val.into());
        }
    };
    if let Some(m) = maker {
        part.set("maker", m.into());
    }
    let mut by_detail: Vec<&Offer> = offers.iter().collect();
    by_detail.sort_by_key(|o| if o.seller == "digikey" { 0 } else { 1 });
    for o in by_detail {
        fill(&mut part, "maker", &o.maker);
        fill(&mut part, "description", &o.description);
        fill(&mut part, "package", &o.package);
        fill(&mut part, "category", &o.category);
        fill(&mut part, "datasheet", &o.datasheet);
        if !o.lifecycle.is_empty() {
            part.set("lifecycle", o.lifecycle.as_str().into());
        }
    }
    if let Some(n) = note {
        part.set("note", n.into());
    }
    if !link.url.is_empty() {
        let mut links: Vec<Json> = part.get("links").map(|l| l.as_arr().to_vec()).unwrap_or_default();
        if !links.iter().any(|l| l.as_str() == Some(link.url.as_str())) {
            links.push(link.url.as_str().into());
        }
        part.set("links", Json::Arr(links));
    }
    let mut sources: Vec<Json> = part.get("sources").map(|l| l.as_arr().to_vec()).unwrap_or_default();
    let id = text(&part, "id");
    for o in &offers {
        let j = o.to_json();
        match sources.iter_mut().find(|s| text(s, "seller") == o.seller && text(s, "code") == o.code) {
            Some(s) => *s = j,
            None => sources.push(j),
        }
        cat.note_history(&id, &history_line(o))?;
    }
    // A seller recognised from the link whose offers cannot be read yet: kept with its code.
    if let (Some(seller), Some(code)) = (&link.seller, &link.code) {
        if !offers.iter().any(|o| &o.seller == seller) && !sources.iter().any(|s| text(s, "seller") == *seller && text(s, "code") == *code) {
            sources.push(Json::obj(vec![("seller", seller.as_str().into()), ("code", code.as_str().into()), ("url", link.url.as_str().into())]));
        }
    }
    part.set("sources", Json::Arr(sources));
    cat.save(&part)?;
    cat.commit(&format!("{} {}: {}", if existing.is_some() { "Sources for" } else { "Add" }, id, mpn))?;
    Ok(Added { part, existing: existing.is_some(), said })
}

fn history_line(o: &Offer) -> Json {
    Json::obj(vec![
        ("at", now_iso().into()),
        ("seller", o.seller.as_str().into()),
        ("code", o.code.as_str().into()),
        ("stock", o.stock.into()),
        ("currency", o.currency.as_str().into()),
        ("breaks", Json::Arr(o.breaks.iter().map(|b| Json::Arr(vec![b.0.into(), b.1.into()])).collect())),
    ])
}

/// A change a refresh found.
pub struct Change {
    pub id: String,
    pub seller: String,
    pub code: String,
    pub what: String,
}

/// Ask every seller again for the parts named (all when none) and record what changed. Sellers
/// whose offers cannot be read yet are left as they are.
pub fn refresh(cat: &Catalog, only: &[String], mut say: impl FnMut(&str)) -> Result<Vec<Change>, String> {
    let mut changes = Vec::new();
    for mut part in cat.parts() {
        let id = text(&part, "id");
        if !only.is_empty() && !only.iter().any(|w| cat.find(w).is_some_and(|p| text(&p, "id") == id)) {
            continue;
        }
        let mpn = text(&part, "mpn");
        let mut sources: Vec<Json> = part.get("sources").map(|l| l.as_arr().to_vec()).unwrap_or_default();
        for s in sources.iter_mut() {
            let seller = text(s, "seller");
            if !SELLERS.contains(&seller.as_str()) {
                continue;
            }
            let code = text(s, "code");
            let o = match offer(&seller, Some(&code).filter(|c| !c.is_empty()).map(|c| c.as_str()), Some(&mpn), true) {
                Ok(Some(o)) => o,
                Ok(None) => {
                    say(&format!("{id} {seller} {code}: not found any more"));
                    continue;
                }
                Err(e) => {
                    say(&format!("{id} {seller}: {e}"));
                    continue;
                }
            };
            let old_stock = num(s, "stock");
            let old_breaks = s.get("breaks").cloned().unwrap_or(Json::Arr(vec![]));
            let new = o.to_json();
            let mut what = Vec::new();
            if old_stock != o.stock {
                what.push(format!("stock {old_stock} -> {}", o.stock));
            }
            if Some(&old_breaks) != new.get("breaks") {
                let p1 = |b: &Json| b.as_arr().first().and_then(|x| x.as_arr().get(1)).and_then(|v| v.as_f64());
                what.push(format!("price {} -> {} {}", p1(&old_breaks).map(|v| format!("{v}")).unwrap_or("?".into()), o.price_at(1.0).map(|v| format!("{v}")).unwrap_or("?".into()), o.currency));
            }
            if !what.is_empty() {
                cat.note_history(&id, &history_line(&o))?;
                changes.push(Change { id: id.clone(), seller: seller.clone(), code: o.code.clone(), what: what.join(", ") });
            }
            *s = new;
            if !o.lifecycle.is_empty() && o.lifecycle != text(&part, "lifecycle") {
                if !text(&part, "lifecycle").is_empty() {
                    changes.push(Change { id: id.clone(), seller: seller.clone(), code: o.code.clone(), what: format!("{} -> {}", text(&part, "lifecycle"), o.lifecycle) });
                }
                part.set("lifecycle", o.lifecycle.as_str().into());
            }
        }
        part.set("sources", Json::Arr(sources));
        cat.save(&part)?;
    }
    cat.commit(&format!("Refresh: {} changes", changes.len()))?;
    Ok(changes)
}

/// What taking lots in did.
#[derive(Debug, Default)]
pub struct Imported {
    pub taken: usize,
    /// Lots there already by their reference, brought up to date (left, place, price, note).
    pub updated: usize,
    pub skipped: usize,
    pub new_parts: usize,
}

/// Lots taken in from a file: `{ "lots": [ { ref, mpn, maker, description, package, datasheet,
/// lifecycle, url, seller, code, qty, left, place, price, currency, date, order, invoice, note,
/// owner } ] }`. `ref` is the lot's name in the record it comes from: a lot with a reference
/// already in the stock is brought up to date instead of added, so the same file can be taken in
/// again while the other record is still kept. Without a reference, a lot with the same seller,
/// order and code as one there is skipped. A lot whose part is not in the catalogue makes a part
/// (not preferred, without offers until refreshed); a seller's code new to a known part is added
/// to its sources.
pub fn import_lots(cat: &Catalog, file: &Path) -> Result<Imported, String> {
    let j = Json::parse(&std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?)?;
    let mut lots = cat.stock();
    let mut parts = cat.parts();
    let mut changed: Vec<usize> = Vec::new();
    let mut r = Imported::default();
    for l in j.get("lots").map(|l| l.as_arr()).unwrap_or(&[]) {
        let (code, seller, rf) = (text(l, "code"), text(l, "seller"), text(l, "ref"));
        if text(l, "mpn").is_empty() && code.is_empty() {
            r.skipped += 1;
            continue;
        }
        let pi = part_for(&mut parts, l, &mut changed, &mut r.new_parts);
        let id = text(&parts[pi], "id");
        let qty = l.get("qty").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let left = l.get("left").and_then(|v| v.as_f64()).unwrap_or(qty);
        if !rf.is_empty() {
            if let Some(x) = lots.iter_mut().find(|x| text(x, "ref") == rf) {
                let mut fresh = lot(&[], &id, qty, left, l);
                fresh.set("id", text(x, "id").into());
                if *x != fresh {
                    *x = fresh;
                    r.updated += 1;
                }
                continue;
            }
        } else {
            let key = (seller.clone(), text(l, "order"), code.clone());
            if !key.1.is_empty() && lots.iter().any(|x| (text(x, "seller"), text(x, "order"), text(x, "code")) == key) {
                r.skipped += 1;
                continue;
            }
        }
        let new = lot(&lots, &id, qty, left, l);
        lots.push(new);
        r.taken += 1;
    }
    changed.sort();
    changed.dedup();
    for i in changed {
        cat.save(&parts[i])?;
    }
    cat.write_stock(&lots)?;
    let name = file.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    cat.commit(&format!("Lots from {name}: {} new, {} brought up to date, {} new parts", r.taken, r.updated, r.new_parts))?;
    Ok(r)
}

/// A new lot, numbered after the ones there are.
pub fn lot(lots: &[Json], part: &str, qty: f64, left: f64, from: &Json) -> Json {
    let n = lots.iter().filter_map(|l| text(l, "id").strip_prefix('L').and_then(|n| n.parse::<u32>().ok())).max().unwrap_or(0);
    let mut j = Json::obj(vec![("id", format!("L{:04}", n + 1).into()), ("part", part.into()), ("qty", qty.into()), ("left", left.into())]);
    for k in ["ref", "place", "seller", "code", "order", "invoice", "currency", "date", "note", "owner"] {
        let v = text(from, k);
        if !v.is_empty() {
            j.set(k, v.into());
        }
    }
    if let Some(p) = from.get("price").and_then(|v| v.as_f64()) {
        j.set("price", p.into());
    }
    match text(&j, "date") {
        d if d.is_empty() => j.set("date", now_iso()[..10].into()),
        d if d.len() > 10 => j.set("date", d[..10].into()),
        _ => {}
    }
    j
}

/// Take pieces off the shelf, oldest lot first. Returns how many were taken.
pub fn take(lots: &mut [Json], part: &str, mut qty: f64) -> f64 {
    let want = qty;
    for l in lots.iter_mut().filter(|l| text(l, "part") == part) {
        let left = num(l, "left");
        let t = left.min(qty);
        if t > 0.0 {
            l.set("left", (left - t).into());
            qty -= t;
        }
    }
    want - qty
}

/// The cheapest offer for this many pieces among those in stock, by seller.
pub fn best(part: &Json, qty: f64) -> Option<(String, String, f64, String)> {
    part.get("sources")
        .map(|s| s.as_arr())
        .unwrap_or(&[])
        .iter()
        .filter(|s| num(s, "stock") >= qty)
        .filter_map(|s| {
            let mut breaks: Vec<(f64, f64)> = s.get("breaks").map(|b| b.as_arr()).unwrap_or(&[]).iter().filter_map(|b| Some((b.as_arr().first()?.as_f64()?, b.as_arr().get(1)?.as_f64()?))).collect();
            breaks.sort_by(|a, b| a.0.total_cmp(&b.0));
            let p = breaks.iter().rfind(|b| b.0 <= qty.max(1.0)).or(breaks.first())?.1;
            Some((text(s, "seller"), text(s, "code"), p, text(s, "currency")))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
}

/// The part a record names by its maker's number or seller's code: found among `parts`, or made
/// (not preferred) and pushed to them. A seller's code new to a known part becomes one more source,
/// and an offer the record carries (`offer`: breaks, stock, seen) is kept on that source when the
/// part has none newer. Indices of parts to save go to `changed`.
fn part_for(parts: &mut Vec<Json>, l: &Json, changed: &mut Vec<usize>, made: &mut usize) -> usize {
    let (mpn, code, seller) = (text(l, "mpn"), text(l, "code"), text(l, "seller"));
    let find = |parts: &[Json], w: &str| {
        let w = w.to_lowercase();
        parts.iter().position(|p| !w.is_empty() && numbers(p).iter().any(|n| n.to_lowercase() == w))
    };
    let i = match find(parts, &mpn).or_else(|| find(parts, &code)) {
        Some(i) => {
            let p = &mut parts[i];
            if !code.is_empty() && !seller.is_empty() && !numbers(p).iter().any(|n| n.eq_ignore_ascii_case(&code)) {
                let mut sources: Vec<Json> = p.get("sources").map(|s| s.as_arr().to_vec()).unwrap_or_default();
                sources.push(Json::obj(vec![("seller", seller.as_str().into()), ("code", code.as_str().into())]));
                p.set("sources", Json::Arr(sources));
                changed.push(i);
            }
            if text(p, "mpn").is_empty() && !mpn.is_empty() {
                p.set("mpn", mpn.as_str().into());
                changed.push(i);
            }
            i
        }
        None => {
            let n = parts.iter().filter_map(|p| text(p, "id").strip_prefix('P').and_then(|n| n.parse::<u32>().ok())).max().unwrap_or(0);
            let mut sources = Vec::new();
            if !code.is_empty() && !seller.is_empty() {
                sources.push(Json::obj(vec![("seller", seller.as_str().into()), ("code", code.as_str().into())]));
            }
            let url = text(l, "url");
            parts.push(Json::obj(vec![
                ("id", format!("P{:04}", n + 1).into()),
                ("mpn", mpn.as_str().into()),
                ("maker", text(l, "maker").into()),
                ("description", text(l, "description").into()),
                ("package", text(l, "package").into()),
                ("category", "".into()),
                ("lifecycle", text(l, "lifecycle").into()),
                ("datasheet", text(l, "datasheet").into()),
                ("preferred", false.into()),
                ("alternates", Json::Arr(vec![])),
                ("links", Json::Arr(if url.is_empty() { vec![] } else { vec![url.into()] })),
                ("sources", Json::Arr(sources)),
                ("cad", Json::obj(vec![])),
                ("added", now_iso().into()),
            ]));
            *made += 1;
            changed.push(parts.len() - 1);
            parts.len() - 1
        }
    };
    if let Some(o) = l.get("offer") {
        let p = &mut parts[i];
        let mut sources: Vec<Json> = p.get("sources").map(|s| s.as_arr().to_vec()).unwrap_or_default();
        if let Some(s) = sources.iter_mut().find(|s| text(s, "seller") == text(o, "seller") && text(s, "code") == text(o, "code")) {
            if text(s, "seen") < text(o, "seen") {
                let mut n = o.clone();
                if text(&n, "url").is_empty() {
                    n.set("url", text(s, "url").into());
                }
                *s = n;
                p.set("sources", Json::Arr(sources));
                changed.push(i);
            }
        }
    }
    i
}

/// What taking needs in did.
#[derive(Debug, Default)]
pub struct NeedsImported {
    pub needs: usize,
    pub updated: usize,
    pub orders: usize,
    pub new_parts: usize,
}

pub fn needs_of(cat: &Catalog) -> (Vec<Json>, Vec<Json>) {
    let j = std::fs::read_to_string(cat.dir.join("needs.json")).ok().and_then(|t| Json::parse(&t).ok());
    let get = |k: &str| j.as_ref().and_then(|j| j.get(k)).map(|l| l.as_arr().to_vec()).unwrap_or_default();
    (get("needs"), get("orders"))
}

pub fn write_needs(cat: &Catalog, needs: &[Json], orders: &[Json]) -> Result<(), String> {
    let f = cat.dir.join("needs.json");
    std::fs::write(&f, Json::obj(vec![("needs", Json::Arr(needs.to_vec())), ("orders", Json::Arr(orders.to_vec()))]).pretty() + "\n").map_err(|e| format!("{}: {e}", f.display()))
}

fn next(list: &[Json], prefix: char) -> String {
    let n = list.iter().filter_map(|l| text(l, "id").strip_prefix(prefix).and_then(|n| n.parse::<u32>().ok())).max().unwrap_or(0);
    format!("{prefix}{:04}", n + 1)
}

/// A need: so many of a part (or of something described, not yet a part) for a project.
pub fn need(project: &str, part: &str, qty: f64, from: &Json) -> Json {
    let mut j = Json::obj(vec![("project", project.into()), ("part", part.into()), ("qty", qty.into())]);
    for k in ["ref", "description", "note", "order", "added"] {
        let v = text(from, k);
        if !v.is_empty() {
            j.set(k, v.into());
        }
    }
    if text(&j, "added").is_empty() {
        j.set("added", now_iso().into());
    }
    j
}

/// Needs and orders from a file: `{ "orders": [ { ref, seller, number, state, created, ordered,
/// received, note } ], "needs": [ { ref, project, qty, mpn, code, seller, maker, description, url,
/// datasheet, lifecycle, offer, order (the order's ref), note, added } ] }`. As with lots, a known
/// `ref` is brought up to date. A need without a maker's number or code stays a description.
pub fn import_needs(cat: &Catalog, file: &Path) -> Result<NeedsImported, String> {
    let j = Json::parse(&std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?)?;
    let (mut needs, mut orders) = needs_of(cat);
    let mut parts = cat.parts();
    let mut changed = Vec::new();
    let mut r = NeedsImported::default();
    for o in j.get("orders").map(|l| l.as_arr()).unwrap_or(&[]) {
        let rf = text(o, "ref");
        let mut n = Json::obj(vec![]);
        for k in ["ref", "seller", "number", "state", "created", "ordered", "received", "note"] {
            let v = text(o, k);
            if !v.is_empty() {
                n.set(k, v.into());
            }
        }
        match orders.iter_mut().find(|x| !rf.is_empty() && text(x, "ref") == rf) {
            Some(x) => {
                let mut keep = Json::obj(vec![("id", text(x, "id").into())]);
                if let Json::Obj(kv) = &n {
                    for (k, v) in kv {
                        keep.set(k, v.clone());
                    }
                }
                *x = keep;
            }
            None => {
                let mut keep = Json::obj(vec![("id", next(&orders, 'O').into())]);
                if let Json::Obj(kv) = &n {
                    for (k, v) in kv {
                        keep.set(k, v.clone());
                    }
                }
                orders.push(keep);
                r.orders += 1;
            }
        }
    }
    for l in j.get("needs").map(|l| l.as_arr()).unwrap_or(&[]) {
        let part = if text(l, "mpn").is_empty() && text(l, "code").is_empty() {
            String::new()
        } else {
            let i = part_for(&mut parts, l, &mut changed, &mut r.new_parts);
            text(&parts[i], "id")
        };
        let mut from = l.clone();
        let oref = text(l, "order");
        from.set("order", orders.iter().find(|o| !oref.is_empty() && text(o, "ref") == oref).map(|o| text(o, "id")).unwrap_or_default().into());
        if !part.is_empty() {
            from.set("description", "".into());
        }
        let rf = text(l, "ref");
        let at = needs.iter().position(|x| !rf.is_empty() && text(x, "ref") == rf);
        if let Some(i) = at {
            from.set("added", text(&needs[i], "added").into());
        }
        let n = need(&text(l, "project"), &part, l.get("qty").and_then(|v| v.as_f64()).unwrap_or(1.0), &from);
        let mut keep = Json::obj(vec![("id", at.map(|i| text(&needs[i], "id")).unwrap_or_else(|| next(&needs, 'N')).into())]);
        if let Json::Obj(kv) = &n {
            for (k, v) in kv {
                keep.set(k, v.clone());
            }
        }
        match at {
            Some(i) if needs[i] != keep => {
                needs[i] = keep;
                r.updated += 1;
            }
            Some(_) => {}
            None => {
                needs.push(keep);
                r.needs += 1;
            }
        }
    }
    changed.sort();
    changed.dedup();
    for i in changed {
        cat.save(&parts[i])?;
    }
    write_needs(cat, &needs, &orders)?;
    let name = file.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    cat.commit(&format!("Needs from {name}: {} new, {} brought up to date, {} orders, {} new parts", r.needs, r.updated, r.orders, r.new_parts))?;
    Ok(r)
}

/// A new need, numbered after the ones there are.
pub fn add_need(cat: &Catalog, project: &str, what: &str, qty: f64, note: Option<&str>) -> Result<Json, String> {
    let (mut needs, orders) = needs_of(cat);
    let part = cat.find(what);
    let mut from = Json::obj(vec![]);
    if part.is_none() {
        from.set("description", what.into());
    }
    if let Some(n) = note {
        from.set("note", n.into());
    }
    let n = need(project, &part.as_ref().map(|p| text(p, "id")).unwrap_or_default(), qty, &from);
    let mut keep = Json::obj(vec![("id", next(&needs, 'N').into())]);
    if let Json::Obj(kv) = &n {
        for (k, v) in kv {
            keep.set(k, v.clone());
        }
    }
    needs.push(keep.clone());
    write_needs(cat, &needs, &orders)?;
    cat.commit(&format!("Need {} for {project}: {qty} x {what}", text(&keep, "id")))?;
    Ok(keep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links() {
        let l = read_link("https://www.digikey.fi/en/products/detail/murata-electronics/GRM155R71C104KA88D/587751");
        assert_eq!((l.seller.as_deref(), l.mpn.as_deref(), l.code.as_deref()), (Some("digikey"), Some("GRM155R71C104KA88D"), None));
        let l = read_link("https://www.mouser.fi/ProductDetail/STMicroelectronics/STM32F072CBT6?qs=abc");
        assert_eq!((l.seller.as_deref(), l.mpn.as_deref()), (Some("mouser"), Some("STM32F072CBT6")));
        let l = read_link("https://fi.farnell.com/stmicroelectronics/stm32f072cbt6/mcu/dp/2333328");
        assert_eq!((l.seller.as_deref(), l.code.as_deref()), (Some("farnell"), Some("2333328")));
        let l = read_link("https://www.lcsc.com/product-detail/multilayer-ceramic-capacitors-mlcc-smd-smt_samsung-electro-mechanics-cl05b104ko5nnnc_C1525.html");
        assert_eq!((l.seller.as_deref(), l.code.as_deref()), (Some("lcsc"), Some("C1525")));
        let l = read_link("https://jlcpcb.com/partdetail/PANASONIC-ERJ1GNF1500C/C2074059");
        assert_eq!((l.seller.as_deref(), l.code.as_deref()), (Some("jlcpcb"), Some("C2074059")));
        assert_eq!(read_link("c1525").code.as_deref(), Some("C1525"));
        assert_eq!(read_link("TPS62840DLCR").mpn.as_deref(), Some("TPS62840DLCR"));
        let l = read_link("https://www.ti.com/product/TPS62840");
        assert_eq!((l.seller, l.mpn), (None, None));
    }

    #[test]
    fn shelf() {
        let mut lots = vec![lot(&[], "P0001", 10.0, 10.0, &Json::obj(vec![("place", "L03".into())]))];
        lots.push(lot(&lots, "P0001", 5.0, 5.0, &Json::obj(vec![])));
        assert_eq!(text(&lots[1], "id"), "L0002");
        assert_eq!(take(&mut lots, "P0001", 12.0), 12.0);
        assert_eq!((num(&lots[0], "left"), num(&lots[1], "left")), (0.0, 3.0));
        assert_eq!(take(&mut lots, "P0001", 9.0), 3.0);
    }

    #[test]
    fn import_again() {
        let dir = std::env::temp_dir().join(format!("pcbcraft-sourcing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["parts", "prices"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let cat = Catalog { org: "t".into(), dir: dir.clone() };
        let _ = git(&dir, &["init", "-q"]);
        let _ = git(&dir, &["config", "user.email", "t@t"]);
        let _ = git(&dir, &["config", "user.name", "t"]);
        let f = dir.join("lots.json");
        let one = r#"{"lots":[{"ref":"E1","mpn":"ABC","seller":"digikey","code":"1-ND","qty":10},{"ref":"E2","mpn":"ABC","seller":"digikey","code":"6-ND","qty":5},{"ref":"E3","seller":"digikey","code":"9-ND","qty":1}]}"#;
        std::fs::write(&f, one).unwrap();
        let r = import_lots(&cat, &f).unwrap();
        assert_eq!((r.taken, r.updated, r.new_parts), (3, 0, 2));
        assert_eq!(numbers(&cat.find("ABC").unwrap()).len(), 3);
        std::fs::write(&f, one.replace(r#""qty":10}"#, r#""qty":10,"left":4,"place":"L03"}"#)).unwrap();
        let r = import_lots(&cat, &f).unwrap();
        assert_eq!((r.taken, r.updated, r.new_parts), (0, 1, 0));
        let lots = cat.stock();
        assert_eq!((text(&lots[0], "id"), num(&lots[0], "left"), text(&lots[0], "place")), ("L0001".into(), 4.0, "L03".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cheapest() {
        let p = Json::parse(r#"{"sources":[{"seller":"digikey","code":"a","stock":100,"currency":"EUR","breaks":[[1,0.1],[10,0.05]]},{"seller":"jlcpcb","code":"C1","stock":5,"currency":"USD","breaks":[[1,0.01]]}]}"#).unwrap();
        assert_eq!(best(&p, 1.0).map(|b| b.0), Some("jlcpcb".into()));
        assert_eq!(best(&p, 20.0).map(|b| (b.0, b.2)), Some(("digikey".into(), 0.05)));
    }
}
