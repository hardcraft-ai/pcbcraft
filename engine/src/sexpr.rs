// SPDX-License-Identifier: Apache-2.0
//! S-expression reader and writer for KiCad files.

#[derive(Clone, Debug, PartialEq)]
pub enum Sx {
    Atom(String),
    Str(String),
    List(Vec<Sx>),
}

impl Sx {
    pub fn parse(src: &str) -> Result<Sx, String> {
        let b = src.as_bytes();
        let mut i = 0;
        parse_value(b, &mut i)
    }

    pub fn atom(s: impl Into<String>) -> Sx {
        Sx::Atom(s.into())
    }

    pub fn str(s: impl Into<String>) -> Sx {
        Sx::Str(s.into())
    }

    pub fn num(v: f64) -> Sx {
        Sx::Atom(fmt_num(v))
    }

    /// `(head a b c)` from a head name and ready-made items.
    pub fn list(head: &str, items: Vec<Sx>) -> Sx {
        let mut v = Vec::with_capacity(items.len() + 1);
        v.push(Sx::atom(head));
        v.extend(items);
        Sx::List(v)
    }

    pub fn items(&self) -> &[Sx] {
        match self {
            Sx::List(v) => v,
            _ => &[],
        }
    }

    pub fn items_mut(&mut self) -> Option<&mut Vec<Sx>> {
        match self {
            Sx::List(v) => Some(v),
            _ => None,
        }
    }

    /// Name of a list: its first item when that is an atom.
    pub fn head(&self) -> &str {
        match self.items().first() {
            Some(Sx::Atom(a)) => a,
            _ => "",
        }
    }

    pub fn child(&self, name: &str) -> Option<&Sx> {
        self.items().iter().find(|x| x.head() == name)
    }

    pub fn child_mut(&mut self, name: &str) -> Option<&mut Sx> {
        self.items_mut()?.iter_mut().find(|x| x.head() == name)
    }

    pub fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Sx> + 'a {
        self.items().iter().filter(move |x| x.head() == name)
    }

    /// Of a `(property …)`: whether KiCad marks it `private` (a note of the library, KiCad 10:
    /// `(property private "NAME" "VALUE" …)`), its name and its value, past that word.
    pub fn is_private(&self) -> bool {
        matches!(self.items().get(1), Some(Sx::Atom(a)) if a == "private")
    }
    pub fn prop_name(&self) -> Option<&str> {
        self.text(if self.is_private() { 2 } else { 1 })
    }
    pub fn prop_value(&self) -> Option<&str> {
        self.text(if self.is_private() { 3 } else { 2 })
    }

    /// Item `i` (0 is the head) as text, for atoms and strings.
    pub fn text(&self, i: usize) -> Option<&str> {
        match self.items().get(i) {
            Some(Sx::Atom(a)) => Some(a),
            Some(Sx::Str(s)) => Some(s),
            _ => None,
        }
    }

    pub fn f64(&self, i: usize) -> Option<f64> {
        self.text(i)?.parse().ok()
    }

    /// True when the list holds the bare atom `name` or the pair `(name yes)`.
    pub fn flag(&self, name: &str) -> bool {
        self.items().iter().skip(1).any(|x| match x {
            Sx::Atom(a) => a == name,
            Sx::List(_) => x.head() == name && x.text(1) != Some("no"),
            _ => false,
        })
    }

    pub fn write(&self) -> String {
        let mut s = String::new();
        self.emit(&mut s, 0);
        s.push('\n');
        s
    }

    /// Written as `original` was, as far as it is the same: a list that has not changed keeps
    /// its text byte for byte (KiCad's or another tool's layout, so that a small change makes a
    /// small diff), and inside a changed one the same holds for each of its lists; only what is
    /// new or changed is written afresh.
    pub fn write_like(&self, original: &str) -> String {
        let mut out = String::new();
        let old = original.trim();
        if old.starts_with('(') {
            self.emit_like(old, &mut out, 0);
        } else {
            self.emit(&mut out, 0);
        }
        out.push('\n');
        out
    }

    /// Who a list is among its fellows: its head with its uuid, else its first word.
    fn identity(&self) -> Option<(String, String)> {
        let id = self.child("uuid").and_then(|u| u.text(1)).or_else(|| self.text(1))?;
        Some((self.head().to_string(), id.to_string()))
    }

    fn emit_like(&self, old: &str, out: &mut String, depth: usize) {
        let Sx::List(v) = self else { return self.emit(out, depth) };
        let Ok(was) = Sx::parse(old) else { return self.emit(out, depth) };
        if was == *self && !loose_points(old) {
            out.push_str(old);
            return;
        }
        // The old children, by their whole text and by who they are.
        let spans: Vec<(&str, Sx)> = child_spans(old).into_iter().filter_map(|t| Sx::parse(t).ok().map(|x| (t, x))).collect();
        let mut used = vec![false; spans.len()];
        out.push('(');
        let mut broke = false;
        for (k, x) in v.iter().enumerate() {
            if let Sx::List(_) = x {
                if on_the_line(v, k, out) {
                    out.push(' ');
                } else {
                    out.push('\n');
                    for _ in 0..=depth {
                        out.push('\t');
                    }
                }
                let same = (0..spans.len()).find(|&i| !used[i] && spans[i].1 == *x);
                let like = same.or_else(|| {
                    let id = x.identity()?;
                    (0..spans.len()).find(|&i| !used[i] && spans[i].1.identity().as_ref() == Some(&id))
                });
                match like {
                    Some(i) => {
                        used[i] = true;
                        x.emit_like(spans[i].0, out, depth + 1);
                    }
                    None => x.emit(out, depth + 1),
                }
                broke = true;
            } else {
                if k > 0 {
                    out.push(' ');
                }
                x.emit(out, depth);
            }
        }
        if broke {
            out.push('\n');
            for _ in 0..depth {
                out.push('\t');
            }
        }
        out.push(')');
    }

    fn emit(&self, out: &mut String, depth: usize) {
        match self {
            Sx::Atom(a) => out.push_str(a),
            Sx::Str(s) => {
                out.push('"');
                for c in s.chars() {
                    match c {
                        '"' => out.push_str("\\\""),
                        '\\' => out.push_str("\\\\"),
                        '\n' => out.push_str("\\n"),
                        '\r' => out.push_str("\\r"),
                        c => out.push(c),
                    }
                }
                out.push('"');
            }
            Sx::List(v) => {
                out.push('(');
                let mut broke = false;
                for (k, x) in v.iter().enumerate() {
                    if let Sx::List(_) = x {
                        if on_the_line(v, k, out) {
                            out.push(' ');
                        } else {
                            out.push('\n');
                            for _ in 0..=depth {
                                out.push('\t');
                            }
                        }
                        x.emit(out, depth + 1);
                        broke = true;
                    } else {
                        if k > 0 {
                            out.push(' ');
                        }
                        x.emit(out, depth);
                    }
                }
                if broke {
                    out.push('\n');
                    for _ in 0..depth {
                        out.push('\t');
                    }
                }
                out.push(')');
            }
        }
    }
}

/// The longest line KiCad adds another point to.
const POINTS_LINE: usize = 99;

/// KiCad writes every list on a line of its own, but for points: an `(xy …)` after another stays
/// on its line until the line is 99 long. Written the same way here, a file KiCad saves again
/// comes out as it went in.
fn on_the_line(v: &[Sx], k: usize, out: &str) -> bool {
    let point = |x: &Sx| matches!(x, Sx::List(_)) && x.head() == "xy";
    k > 0 && point(&v[k]) && point(&v[k - 1]) && out.len() - out.rfind('\n').map_or(0, |i| i + 1) < POINTS_LINE
}

/// True when the text has a point on a line of its own where KiCad would have put it after the
/// one before: such text is written anew, not kept.
fn loose_points(old: &str) -> bool {
    let mut before: Option<&str> = None;
    for l in old.lines() {
        let point = |l: &str| l.trim_start().starts_with("(xy ");
        if point(l) && before.is_some_and(|b| point(b) && b.len() < POINTS_LINE) {
            return true;
        }
        before = Some(l);
    }
    false
}

/// The text of each list directly inside the outermost one.
fn child_spans(src: &str) -> Vec<&str> {
    let b = src.as_bytes();
    let (mut depth, mut start, mut i) = (0usize, 0usize, 0usize);
    let mut out = Vec::new();
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'(' => {
                depth += 1;
                if depth == 2 {
                    start = i;
                }
            }
            b')' => {
                if depth == 2 {
                    out.push(&src[start..=i]);
                }
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// Number in the form KiCad writes: up to six decimals, no trailing zeros.
pub fn fmt_num(v: f64) -> String {
    let mut s = format!("{:.6}", v);
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s = "0".into();
    }
    s
}

fn skip_ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

fn parse_value(b: &[u8], i: &mut usize) -> Result<Sx, String> {
    skip_ws(b, i);
    if *i >= b.len() {
        return Err("unexpected end of file".into());
    }
    match b[*i] {
        b'(' => {
            *i += 1;
            let mut v = Vec::new();
            loop {
                skip_ws(b, i);
                if *i >= b.len() {
                    return Err("unclosed list".into());
                }
                if b[*i] == b')' {
                    *i += 1;
                    break;
                }
                v.push(parse_value(b, i)?);
            }
            Ok(Sx::List(v))
        }
        b')' => Err(format!("unexpected ')' at byte {}", *i)),
        b'"' => {
            *i += 1;
            let mut s = Vec::new();
            loop {
                if *i >= b.len() {
                    return Err("unclosed string".into());
                }
                let c = b[*i];
                *i += 1;
                match c {
                    b'"' => break,
                    b'\\' if *i < b.len() => {
                        let e = b[*i];
                        *i += 1;
                        s.push(match e {
                            b'n' => b'\n',
                            b'r' => b'\r',
                            b't' => b'\t',
                            o => o,
                        });
                    }
                    o => s.push(o),
                }
            }
            String::from_utf8(s).map(Sx::Str).map_err(|e| e.to_string())
        }
        _ => {
            let st = *i;
            while *i < b.len() && !b[*i].is_ascii_whitespace() && b[*i] != b'(' && b[*i] != b')' {
                *i += 1;
            }
            Ok(Sx::Atom(String::from_utf8_lossy(&b[st..*i]).into_owned()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let src = "(a (b 1 2.5) \"x \\\"y\\\"\" (c (d)))";
        let sx = Sx::parse(src).unwrap();
        assert_eq!(sx.head(), "a");
        assert_eq!(sx.child("b").unwrap().f64(2), Some(2.5));
        assert_eq!(sx.text(2), Some("x \"y\""));
        assert_eq!(Sx::parse(&sx.write()).unwrap(), sx);
    }

    #[test]
    fn numbers() {
        assert_eq!(fmt_num(1.5), "1.5");
        assert_eq!(fmt_num(2.0), "2");
        assert_eq!(fmt_num(-0.0000001), "0");
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    /// One property changed in a symbol written on single lines: only that line changes; a new
    /// one is written afresh; the rest keeps its text.
    #[test]
    fn what_did_not_change_keeps_its_layout() {
        let old = "(kicad_sch (version 1)\n  (symbol (lib_id \"R\") (property \"Value\" \"1k\" (at 1 2 0)) (property \"LCSC\" \"C1\" (at 1 2 0)) (uuid \"a\"))\n  (wire (pts (xy 0 0) (xy 1 0)) (uuid \"w\"))\n)\n";
        let mut x = Sx::parse(old).unwrap();
        let sym = &mut x.items_mut().unwrap()[2];
        let v = sym.items_mut().unwrap();
        v[2] = Sx::parse("(property \"Value\" \"2k\" (at 1 2 0))").unwrap();
        let text = x.write_like(old);
        assert!(text.contains("(property \"LCSC\" \"C1\" (at 1 2 0))"), "{text}");
        assert!(text.contains("(wire (pts (xy 0 0) (xy 1 0)) (uuid \"w\"))"), "{text}");
        assert!(text.contains("(version 1)"), "{text}");
        assert_eq!(Sx::parse(&text).unwrap(), x);
    }

    /// Points stand on one line as KiCad writes them, a new line begun when the line is 99 long;
    /// text that has each point on a line of its own is written anew, though nothing changed.
    #[test]
    fn points_share_a_line() {
        let wire = Sx::parse("(wire (pts (xy 1 2) (xy 3 4)) (uuid \"w\"))").unwrap();
        assert_eq!(wire.write(), "(wire\n\t(pts\n\t\t(xy 1 2) (xy 3 4)\n\t)\n\t(uuid \"w\")\n)\n");
        let many = Sx::list("pts", (0..12).map(|i| Sx::list("xy", vec![Sx::num(100.25 + i as f64), Sx::num(-20.5)])).collect());
        let text = many.write();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4, "{text}");
        assert!(lines[1].len() >= 99 && lines[1].len() < 99 + 20, "{text}");
        let old = "(wire\n\t(pts\n\t\t(xy 1 2)\n\t\t(xy 3 4)\n\t)\n\t(uuid \"w\")\n)";
        assert_eq!(wire.write_like(old), wire.write());
        let kept = "(wire (pts (xy 1 2) (xy 3 4)) (uuid \"w\"))";
        assert_eq!(wire.write_like(kept), format!("{kept}\n"));
    }
}
