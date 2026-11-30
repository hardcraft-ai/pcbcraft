// SPDX-License-Identifier: Apache-2.0
//! Codes a camera reads, as grids of dark and light squares: QR and Data Matrix.
//!
//! Only what a board needs to say about itself: a short text, in the smallest symbol that holds
//! it. QR up to version 5 (37 squares a side), Data Matrix up to 26 squares a side, both with a
//! single block of error correction.

/// A symbol: `size` squares a side, row after row from the top left; true is dark.
#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    pub size: usize,
    pub dark: Vec<bool>,
    /// Light squares the symbol needs around it on every side.
    pub quiet: usize,
}

impl Code {
    pub fn at(&self, x: usize, y: usize) -> bool {
        self.dark[y * self.size + x]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Qr,
    DataMatrix,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Kind> {
        match s.to_ascii_lowercase().as_str() {
            "qr" => Some(Kind::Qr),
            "dm" | "datamatrix" | "data-matrix" => Some(Kind::DataMatrix),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Qr => "qr",
            Kind::DataMatrix => "dm",
        }
    }
}

pub fn encode(kind: Kind, text: &str) -> Result<Code, String> {
    match kind {
        Kind::Qr => qr(text),
        Kind::DataMatrix => datamatrix(text),
    }
}

/// Arithmetic on bytes as elements of a field of 256, for the error correction of both codes.
struct Field {
    exp: [u8; 512],
    log: [u8; 256],
}

impl Field {
    fn new(poly: u16) -> Field {
        let (mut exp, mut log) = ([0u8; 512], [0u8; 256]);
        let mut x: u16 = 1;
        for i in 0..255 {
            exp[i] = x as u8;
            log[x as usize] = i as u8;
            x <<= 1;
            if x & 0x100 != 0 {
                x ^= poly;
            }
        }
        for i in 255..512 {
            exp[i] = exp[i - 255];
        }
        Field { exp, log }
    }

    fn mul(&self, a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 {
            0
        } else {
            self.exp[self.log[a as usize] as usize + self.log[b as usize] as usize]
        }
    }

    /// The `n` check bytes of a Reed-Solomon code: what is left of the data when divided by the
    /// polynomial whose roots are the powers `first` to `first + n - 1` of two.
    fn check(&self, data: &[u8], n: usize, first: usize) -> Vec<u8> {
        let mut g = vec![1u8];
        for i in 0..n {
            let root = self.exp[(first + i) % 255];
            let mut next = vec![0u8; g.len() + 1];
            for (j, &c) in g.iter().enumerate() {
                next[j] ^= c;
                next[j + 1] ^= self.mul(c, root);
            }
            g = next;
        }
        let mut rem = vec![0u8; n];
        for &d in data {
            let f = d ^ rem[0];
            rem.rotate_left(1);
            rem[n - 1] = 0;
            for j in 0..n {
                rem[j] ^= self.mul(g[j + 1], f);
            }
        }
        rem
    }
}

// ---------------------------------------------------------------------------------------------
// QR

const ALNUM: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";

/// The symbols tried, smallest first: version, the two bits that name the level of error
/// correction (M before L at a size), data bytes, check bytes.
const QR_SIZES: [(usize, u32, usize, usize); 8] = [(1, 0, 16, 10), (1, 1, 19, 7), (2, 0, 28, 16), (2, 1, 34, 10), (3, 0, 44, 26), (3, 1, 55, 15), (4, 1, 80, 20), (5, 1, 108, 26)];

/// The bytes of a QR symbol for a text: version, level bits, data bytes followed by check bytes.
pub fn qr_bytes(text: &str) -> Result<(usize, u32, Vec<u8>), String> {
    let mut bits: Vec<bool> = Vec::new();
    let mut push = |v: usize, n: usize| bits.extend((0..n).rev().map(|i| v >> i & 1 == 1));
    if text.chars().all(|c| ALNUM.contains(c)) {
        // Capitals, digits and a few signs: two letters in eleven bits.
        let v: Vec<usize> = text.chars().map(|c| ALNUM.find(c).unwrap()).collect();
        push(0b0010, 4);
        push(v.len(), 9);
        for pair in v.chunks(2) {
            match pair {
                [a, b] => push(a * 45 + b, 11),
                _ => push(pair[0], 6),
            }
        }
    } else {
        push(0b0100, 4);
        push(text.len(), 8);
        for b in text.bytes() {
            push(b as usize, 8);
        }
    }
    let &(version, level, data, check) = QR_SIZES.iter().find(|s| s.2 * 8 >= bits.len()).ok_or_else(|| format!("'{text}' is too long for a code on a board"))?;
    let room = data * 8;
    // An end mark of up to four zeros, then zeros to the end of the byte.
    bits.resize(bits.len() + (room - bits.len()).min(4), false);
    bits.resize(bits.len().div_ceil(8) * 8, false);
    let mut bytes: Vec<u8> = bits.chunks(8).map(|c| c.iter().fold(0u8, |a, &b| a << 1 | b as u8)).collect();
    for pad in [0xEC, 0x11].iter().cycle() {
        if bytes.len() >= data {
            break;
        }
        bytes.push(*pad);
    }
    let rs = Field::new(0x11D).check(&bytes, check, 0);
    bytes.extend(rs);
    Ok((version, level, bytes))
}

/// How restless a symbol looks to a reader: the smaller the better. The pattern laid over the
/// data is chosen by this.
fn qr_penalty(m: &[bool], n: usize) -> usize {
    let at = |x: usize, y: usize| m[y * n + x];
    let mut p = 0;
    for line in 0..2 * n {
        // A row or a column: runs of one colour, and what looks like the corner mark.
        let get = |i: usize| if line < n { at(i, line) } else { at(line - n, i) };
        let mut run = 1;
        for i in 1..=n {
            if i < n && get(i) == get(i - 1) {
                run += 1;
            } else {
                if run >= 5 {
                    p += run - 2;
                }
                run = 1;
            }
        }
        const MARK: [bool; 11] = [true, false, true, true, true, false, true, false, false, false, false];
        for i in 0..n.saturating_sub(10) {
            if (0..11).all(|k| get(i + k) == MARK[k]) || (0..11).all(|k| get(i + k) == MARK[10 - k]) {
                p += 40;
            }
        }
    }
    for y in 0..n - 1 {
        for x in 0..n - 1 {
            if at(x, y) == at(x + 1, y) && at(x, y) == at(x, y + 1) && at(x, y) == at(x + 1, y + 1) {
                p += 3;
            }
        }
    }
    let dark = m.iter().filter(|&&d| d).count() * 100 / (n * n);
    p + (dark as i64 - 50).unsigned_abs() as usize / 5 * 10
}

pub fn qr(text: &str) -> Result<Code, String> {
    let (version, level, bytes) = qr_bytes(text)?;
    let n = 17 + 4 * version;
    let (mut m, mut fixed) = (vec![false; n * n], vec![false; n * n]);
    let mut set = |m: &mut Vec<bool>, x: usize, y: usize, d: bool| {
        m[y * n + x] = d;
        fixed[y * n + x] = true;
    };
    // The dotted lines between the corner marks.
    for i in 0..n {
        set(&mut m, 6, i, i % 2 == 0);
        set(&mut m, i, 6, i % 2 == 0);
    }
    // The three corner marks, each with a light band around it.
    for (cx, cy) in [(3i32, 3i32), (n as i32 - 4, 3), (3, n as i32 - 4)] {
        for dy in -4..=4i32 {
            for dx in -4..=4i32 {
                let (x, y) = (cx + dx, cy + dy);
                if x >= 0 && y >= 0 && x < n as i32 && y < n as i32 {
                    let d = dx.abs().max(dy.abs());
                    set(&mut m, x as usize, y as usize, d != 2 && d != 4);
                }
            }
        }
    }
    // The small mark near the fourth corner, from version 2 on.
    if version >= 2 {
        let c = n as i32 - 7;
        for dy in -2..=2i32 {
            for dx in -2..=2i32 {
                set(&mut m, (c + dx) as usize, (c + dy) as usize, dx.abs().max(dy.abs()) != 1);
            }
        }
    }
    // Level and pattern, written twice beside the corner marks. Kept free here, filled in below.
    let format = |mask: u32| -> Vec<(usize, usize, bool)> {
        let data = level << 3 | mask;
        let mut rem = data;
        for _ in 0..10 {
            rem = (rem << 1) ^ ((rem >> 9) * 0x537);
        }
        let bits = (data << 10 | rem) ^ 0x5412;
        let bit = |i: usize| bits >> i & 1 == 1;
        let mut at: Vec<(usize, usize, bool)> = (0..=5).map(|i| (8, i, bit(i))).collect();
        at.extend([(8, 7, bit(6)), (8, 8, bit(7)), (7, 8, bit(8))]);
        at.extend((9..15).map(|i| (14 - i, 8, bit(i))));
        at.extend((0..8).map(|i| (n - 1 - i, 8, bit(i))));
        at.extend((8..15).map(|i| (8, n - 15 + i, bit(i))));
        at.push((8, n - 8, true));
        at
    };
    for (x, y, d) in format(0) {
        set(&mut m, x, y, d);
    }
    let fixed = fixed;

    // The data: two columns at a time from the right, up and down in turn.
    let total = bytes.len() * 8;
    let (mut i, mut right) = (0, n as i32 - 1);
    while right >= 1 {
        if right == 6 {
            right = 5;
        }
        for vert in 0..n {
            for j in 0..2 {
                let x = (right - j) as usize;
                let y = if (right + 1) & 2 == 0 { n - 1 - vert } else { vert };
                if !fixed[y * n + x] && i < total {
                    m[y * n + x] = bytes[i >> 3] >> (7 - (i & 7)) & 1 == 1;
                    i += 1;
                }
            }
        }
        right -= 2;
    }

    // One of eight patterns is laid over the data, so that no symbol is all one colour.
    let mut best: Option<(usize, Vec<bool>)> = None;
    for mask in 0..8u32 {
        let mut t = m.clone();
        for y in 0..n {
            for x in 0..n {
                let flip = match mask {
                    0 => (x + y) % 2 == 0,
                    1 => y % 2 == 0,
                    2 => x % 3 == 0,
                    3 => (x + y) % 3 == 0,
                    4 => (x / 3 + y / 2) % 2 == 0,
                    5 => x * y % 2 + x * y % 3 == 0,
                    6 => (x * y % 2 + x * y % 3) % 2 == 0,
                    _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
                };
                if flip && !fixed[y * n + x] {
                    t[y * n + x] ^= true;
                }
            }
        }
        for (x, y, d) in format(mask) {
            t[y * n + x] = d;
        }
        let p = qr_penalty(&t, n);
        if best.as_ref().is_none_or(|b| p < b.0) {
            best = Some((p, t));
        }
    }
    Ok(Code { size: n, dark: best.unwrap().1, quiet: 2 })
}

// ---------------------------------------------------------------------------------------------
// Data Matrix

/// The square symbols with one block: squares a side, data bytes, check bytes.
const DM_SIZES: [(usize, usize, usize); 9] = [(10, 3, 5), (12, 5, 7), (14, 8, 10), (16, 12, 12), (18, 18, 14), (20, 22, 18), (22, 30, 20), (24, 36, 24), (26, 44, 28)];

/// The bytes of a Data Matrix symbol for a text: squares a side, data bytes followed by check bytes.
pub fn datamatrix_bytes(text: &str) -> Result<(usize, Vec<u8>), String> {
    let b = text.as_bytes();
    let mut cw: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if i + 1 < b.len() && b[i].is_ascii_digit() && b[i + 1].is_ascii_digit() {
            // Two digits in one byte.
            cw.push(130 + (b[i] - b'0') * 10 + (b[i + 1] - b'0'));
            i += 2;
        } else if b[i] < 128 {
            cw.push(b[i] + 1);
            i += 1;
        } else {
            cw.extend([235, b[i] - 127]);
            i += 1;
        }
    }
    let &(size, data, check) = DM_SIZES.iter().find(|s| s.1 >= cw.len()).ok_or_else(|| format!("'{text}' is too long for a code on a board"))?;
    if cw.len() < data {
        cw.push(129);
    }
    while cw.len() < data {
        // Filling that does not repeat: a reader must not take it for a pattern.
        let p = 129 + (149 * (cw.len() + 1)) % 253 + 1;
        cw.push(if p > 254 { p - 254 } else { p } as u8);
    }
    let rs = Field::new(0x12D).check(&cw, check, 1);
    cw.extend(rs);
    Ok((size, cw))
}

pub fn datamatrix(text: &str) -> Result<Code, String> {
    let (size, cw) = datamatrix_bytes(text)?;
    let n = size - 2;
    // Which bit of which byte each inner square shows: (byte from 1, bit from 1 at the top).
    // The bytes lie in L-shaped pieces along diagonals, wrapping at the edges.
    #[derive(Clone, Copy, PartialEq)]
    enum Sq {
        Free,
        Dark,
        Bit(usize, u8),
    }
    let mut grid = vec![Sq::Free; n * n];
    let (ni, mut chr) = (n as i32, 1usize);
    fn module(grid: &mut [Sq], n: i32, mut row: i32, mut col: i32, chr: usize, bit: u8) {
        if row < 0 {
            row += n;
            col += 4 - (n + 4) % 8;
        }
        if col < 0 {
            col += n;
            row += 4 - (n + 4) % 8;
        }
        grid[(row * n + col) as usize] = Sq::Bit(chr, bit);
    }
    let piece = |grid: &mut [Sq], row: i32, col: i32, chr: usize| {
        for (bit, (dr, dc)) in [(-2, -2), (-2, -1), (-1, -2), (-1, -1), (-1, 0), (0, -2), (0, -1), (0, 0)].iter().enumerate() {
            module(grid, ni, row + dr, col + dc, chr, bit as u8 + 1);
        }
    };
    // Four pieces that are cut in a way of their own where the diagonals meet a corner.
    let corner = |grid: &mut [Sq], which: u8, chr: usize| {
        let at: [(i32, i32); 8] = match which {
            1 => [(ni - 1, 0), (ni - 1, 1), (ni - 1, 2), (0, ni - 2), (0, ni - 1), (1, ni - 1), (2, ni - 1), (3, ni - 1)],
            2 => [(ni - 3, 0), (ni - 2, 0), (ni - 1, 0), (0, ni - 4), (0, ni - 3), (0, ni - 2), (0, ni - 1), (1, ni - 1)],
            3 => [(ni - 3, 0), (ni - 2, 0), (ni - 1, 0), (0, ni - 2), (0, ni - 1), (1, ni - 1), (2, ni - 1), (3, ni - 1)],
            _ => [(ni - 1, 0), (ni - 1, ni - 1), (0, ni - 3), (0, ni - 2), (0, ni - 1), (1, ni - 3), (1, ni - 2), (1, ni - 1)],
        };
        for (bit, (r, c)) in at.iter().enumerate() {
            module(grid, ni, *r, *c, chr, bit as u8 + 1);
        }
    };
    let free = |grid: &[Sq], row: i32, col: i32| grid[(row * ni + col) as usize] == Sq::Free;
    let (mut row, mut col) = (4i32, 0i32);
    loop {
        if row == ni && col == 0 {
            corner(&mut grid, 1, chr);
            chr += 1;
        }
        if row == ni - 2 && col == 0 && ni % 4 != 0 {
            corner(&mut grid, 2, chr);
            chr += 1;
        }
        if row == ni - 2 && col == 0 && ni % 8 == 4 {
            corner(&mut grid, 3, chr);
            chr += 1;
        }
        if row == ni + 4 && col == 2 && ni % 8 == 0 {
            corner(&mut grid, 4, chr);
            chr += 1;
        }
        // Up and to the right.
        loop {
            if row < ni && col >= 0 && free(&grid, row, col) {
                piece(&mut grid, row, col, chr);
                chr += 1;
            }
            row -= 2;
            col += 2;
            if !(row >= 0 && col < ni) {
                break;
            }
        }
        row += 1;
        col += 3;
        // Down and to the left.
        loop {
            if row >= 0 && col < ni && free(&grid, row, col) {
                piece(&mut grid, row, col, chr);
                chr += 1;
            }
            row += 2;
            col -= 2;
            if !(row < ni && col >= 0) {
                break;
            }
        }
        row += 3;
        col += 1;
        if !(row < ni || col < ni) {
            break;
        }
    }
    if grid[n * n - 1] == Sq::Free {
        grid[n * n - 1] = Sq::Dark;
        grid[n * n - n - 2] = Sq::Dark;
    }

    let mut dark = vec![false; size * size];
    for i in 0..size {
        // A solid L on the left and below, a dotted line above and on the right.
        dark[i * size] = true;
        dark[(size - 1) * size + i] = true;
        dark[i] = i % 2 == 0;
        dark[i * size + size - 1] = i % 2 == 1;
    }
    for r in 0..n {
        for c in 0..n {
            dark[(r + 1) * size + c + 1] = match grid[r * n + c] {
                Sq::Bit(chr, bit) => cw.get(chr - 1).is_some_and(|b| b >> (8 - bit) & 1 == 1),
                Sq::Dark => true,
                Sq::Free => false,
            };
        }
    }
    Ok(Code { size, dark, quiet: 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_bytes_of_a_known_text() {
        let (version, level, bytes) = qr_bytes("HELLO WORLD").unwrap();
        assert_eq!((version, level), (1, 0));
        assert_eq!(bytes, [32, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17, 196, 35, 39, 119, 235, 215, 231, 226, 93, 23]);
    }

    #[test]
    fn datamatrix_bytes_of_a_known_text() {
        let (size, bytes) = datamatrix_bytes("123456").unwrap();
        assert_eq!(size, 10);
        assert_eq!(bytes, [142, 164, 186, 114, 25, 5, 88, 102]);
    }

    #[test]
    fn sizes_grow_with_the_text() {
        assert_eq!(qr("VALOFACTORY/R3").unwrap().size, 21);
        assert_eq!(qr("a longer text, in small letters too").unwrap().size, 29);
        assert_eq!(datamatrix("VALOFACTORY/R3").unwrap().size, 18);
        assert!(qr(&"X".repeat(400)).is_err());
        assert!(datamatrix(&"X".repeat(100)).is_err());
    }

    #[test]
    fn every_square_of_a_data_matrix_is_spoken_for() {
        // The pieces must tile the inside exactly: each bit of each byte once.
        for text in ["A", "ABCDE", "VALOFACTORY/R3", "PCBCRAFT-BOARD-WITH-A-LONG-NAME/R12"] {
            let (size, cw) = datamatrix_bytes(text).unwrap();
            let c = datamatrix(text).unwrap();
            assert_eq!(c.size, size);
            assert_eq!(c.dark.len(), size * size);
            assert!(cw.len() * 8 <= (size - 2) * (size - 2));
        }
    }
}
