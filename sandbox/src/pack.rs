//! A placement in a line short enough for a link: where each part of a made-up board stands and the
//! board's outline, exact, as text that needs no escaping in an address. The board itself is not in
//! it, only a check that it is the same one: the receiver makes it up again from its parts and seed.

use pcbcraft::board::Board;
use pcbcraft::geom::{Aabb, Pt};

const VERSION: u64 = 1;
/// Steps the positions are written in, nanometres (the file's last decimal): the coarsest that has
/// them all exactly. The GPU leaves parts anywhere, and a part moved by half a micrometre may come
/// to lie on the next one.
const STEPS: [i64; 8] = [1_000_000, 500_000, 250_000, 100_000, 50_000, 10_000, 1_000, 1];
const FRAME: u32 = 34; // bits of an outline's corner and size
const OFFSET: i64 = 1 << (FRAME - 1); // nanometres: what a corner may lie below zero
const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

#[derive(Default)]
struct Out {
    text: String,
    bits: u64,
    n: u32,
}

impl Out {
    fn put(&mut self, v: u64, n: u32) {
        for k in (0..n).rev() {
            self.bits = self.bits << 1 | (v >> k & 1);
            self.n += 1;
            if self.n == 6 {
                self.text.push(LETTERS[self.bits as usize] as char);
                (self.bits, self.n) = (0, 0);
            }
        }
    }

    fn done(mut self) -> String {
        while self.n != 0 {
            self.put(0, 1);
        }
        self.text
    }
}

struct In<'a> {
    text: &'a [u8],
    at: usize,
}

impl In<'_> {
    fn get(&mut self, n: u32) -> Option<u64> {
        let mut v = 0;
        for _ in 0..n {
            let c = *self.text.get(self.at / 6)?;
            let d = LETTERS.iter().position(|&l| l == c)? as u64;
            v = v << 1 | (d >> (5 - self.at % 6) & 1);
            self.at += 1;
        }
        Some(v)
    }
}

/// What a board is made of, whatever its placement: parts, footprints, pads and nets, as 24 bits.
fn check(b: &Board) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |s: &str| {
        for c in s.bytes().chain([0]) {
            h = (h ^ c as u64).wrapping_mul(0x100_0000_01b3);
        }
    };
    for p in &b.parts {
        eat(&p.refdes);
        eat(&p.footprint);
        for d in &p.pads {
            eat(&d.name);
            eat(b.net_name(d.net));
        }
    }
    (h ^ h >> 24 ^ h >> 48) & 0xff_ffff
}

fn nm(v: f64) -> i64 {
    (v * 1e6).round() as i64
}

/// The placement of `b`, or none when it is of a kind a link does not carry.
pub fn pack(b: &Board) -> Option<String> {
    let o = b.bbox();
    let at: Vec<(i64, i64)> = b.parts.iter().map(|p| (nm(p.pos.x), nm(p.pos.y))).collect();
    let (x0, y0) = (at.iter().map(|a| a.0).min()?, at.iter().map(|a| a.1).min()?);
    if b.parts.iter().any(|p| p.back) {
        return None;
    }
    let k = STEPS.iter().position(|s| at.iter().all(|a| (a.0 - x0) % s == 0 && (a.1 - y0) % s == 0))?;
    let most = at.iter().map(|a| (a.0 - x0).max(a.1 - y0) / STEPS[k]).max()? as u64;
    let wide = (64 - most.leading_zeros()).max(1);
    if wide > 31 {
        return None;
    }
    // Turns in hundredths of a degree, -90 kept apart from 270: the file says what it said.
    let turn: Vec<i64> = b.parts.iter().map(|p| (p.rot * 100.0).round() as i64 % 36000).collect();
    let quarters = turn.iter().all(|t| t % 9000 == 0);
    let mut w = Out::default();
    w.put(VERSION, 6);
    w.put(check(b), 24);
    for v in [nm(o.lo.x) + OFFSET, nm(o.lo.y) + OFFSET, nm(o.w()), nm(o.h()), x0 + OFFSET, y0 + OFFSET] {
        if !(0..1 << FRAME).contains(&v) {
            return None;
        }
        w.put(v as u64, FRAME);
    }
    w.put(k as u64, 3);
    w.put(wide as u64, 5);
    w.put(quarters as u64, 1);
    for (a, t) in at.iter().zip(turn) {
        w.put(((a.0 - x0) / STEPS[k]) as u64, wide);
        w.put(((a.1 - y0) / STEPS[k]) as u64, wide);
        if quarters {
            w.put((t / 9000 + 4) as u64, 3);
        } else {
            w.put((t + 36000) as u64, 17);
        }
    }
    Some(w.done())
}

/// The packed placement put on `b`, the same board made up again; its outline.
pub fn unpack(b: &mut Board, text: &str) -> Result<Aabb, String> {
    let mut r = In { text: text.as_bytes(), at: 0 };
    let bad = "the link is damaged: part of it is missing";
    if r.get(6).ok_or(bad)? != VERSION || r.get(24).ok_or(bad)? != check(b) {
        return Err("the link was made by another version of the sandbox".into());
    }
    let mut v = [0i64; 6];
    for x in &mut v {
        *x = r.get(FRAME).ok_or(bad)? as i64;
    }
    let mm = |u: i64| u as f64 / 1e6;
    let lo = Pt::new(mm(v[0] - OFFSET), mm(v[1] - OFFSET));
    let o = Aabb { lo, hi: Pt::new(mm(v[0] - OFFSET + v[2]), mm(v[1] - OFFSET + v[3])) };
    if !(1.0..=2000.0).contains(&o.w()) || !(1.0..=2000.0).contains(&o.h()) {
        return Err(bad.into());
    }
    let step = STEPS[r.get(3).ok_or(bad)? as usize];
    let wide = r.get(5).ok_or(bad)? as u32;
    let quarters = r.get(1).ok_or(bad)? == 1;
    let mut to = Vec::new();
    for _ in 0..b.parts.len() {
        let x = r.get(wide).ok_or(bad)? as i64;
        let y = r.get(wide).ok_or(bad)? as i64;
        let turn = if quarters { r.get(3).map(|t| 90.0 * (t as f64 - 4.0)) } else { r.get(17).map(|t| (t as f64 - 36000.0) / 100.0) };
        to.push((Pt::new(mm(v[4] - OFFSET + x * step), mm(v[5] - OFFSET + y * step)), turn.ok_or(bad)?));
    }
    for (p, (pos, rot)) in b.parts.iter_mut().zip(to) {
        p.pos = pos;
        p.rot = rot;
    }
    Ok(o)
}
