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
                        out.push('\n');
                        for _ in 0..=depth {
                            out.push('\t');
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
