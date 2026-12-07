//! Cell addresses (`A1`, `$B$7`, `XFD1048577`…). Rows and columns are 0-based
//! internally and 1-based / lettered on screen. There is no artificial grid
//! limit: anything that fits in a `u32` is addressable.

use std::fmt;

/// Maximum addressable row/column index (inclusive).
pub const MAX_INDEX: u32 = u32::MAX - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct CellPos {
    pub row: u32,
    pub col: u32,
}

impl CellPos {
    pub const fn new(row: u32, col: u32) -> Self {
        Self { row, col }
    }

    pub fn to_a1(self) -> String {
        format!("{}{}", col_name(self.col), self.row as u64 + 1)
    }

    /// Move by a signed offset, clamping at 0 and `MAX_INDEX`.
    pub fn offset(self, drow: i64, dcol: i64) -> Self {
        let clamp = |v: i64| v.clamp(0, MAX_INDEX as i64) as u32;
        Self { row: clamp(self.row as i64 + drow), col: clamp(self.col as i64 + dcol) }
    }
}

impl fmt::Display for CellPos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_a1())
    }
}

/// Inclusive rectangular range, always normalised so `start <= end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CellRange {
    pub start: CellPos,
    pub end: CellPos,
}

impl CellRange {
    pub fn new(a: CellPos, b: CellPos) -> Self {
        Self { start: CellPos::new(a.row.min(b.row), a.col.min(b.col)), end: CellPos::new(a.row.max(b.row), a.col.max(b.col)) }
    }

    pub fn single(p: CellPos) -> Self {
        Self { start: p, end: p }
    }

    pub fn contains(&self, p: CellPos) -> bool {
        p.row >= self.start.row && p.row <= self.end.row && p.col >= self.start.col && p.col <= self.end.col
    }

    pub fn rows(&self) -> u64 {
        (self.end.row - self.start.row) as u64 + 1
    }

    pub fn cols(&self) -> u64 {
        (self.end.col - self.start.col) as u64 + 1
    }

    pub fn is_single(&self) -> bool {
        self.start == self.end
    }

    pub fn to_a1(&self) -> String {
        if self.is_single() {
            self.start.to_a1()
        } else {
            format!("{}:{}", self.start.to_a1(), self.end.to_a1())
        }
    }
}

/// 0 -> "A", 25 -> "Z", 26 -> "AA", …
pub fn col_name(col: u32) -> String {
    let mut n = col as u64 + 1;
    let mut buf = Vec::with_capacity(4);
    while n > 0 {
        let rem = ((n - 1) % 26) as u8;
        buf.push(b'A' + rem);
        n = (n - 1) / 26;
    }
    buf.reverse();
    String::from_utf8(buf).expect("ascii")
}

/// "A" -> 0, "aa" -> 26. Returns `None` for empty/invalid/overflowing input.
pub fn parse_col(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 7 {
        return None;
    }
    let mut n: u64 = 0;
    for b in s.bytes() {
        let up = b.to_ascii_uppercase();
        if !up.is_ascii_uppercase() {
            return None;
        }
        n = n * 26 + (up - b'A' + 1) as u64;
    }
    let idx = n - 1;
    (idx <= MAX_INDEX as u64).then_some(idx as u32)
}

/// Parse a 1-based row number into a 0-based index.
pub fn parse_row(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u64 = s.parse().ok()?;
    if n == 0 || n - 1 > MAX_INDEX as u64 {
        return None;
    }
    Some((n - 1) as u32)
}

/// A parsed `A1`-style reference with its `$` absolute markers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct A1Ref {
    pub pos: CellPos,
    pub col_abs: bool,
    pub row_abs: bool,
}

/// Parse `A1`, `$A1`, `A$1`, `$A$1` (case-insensitive).
pub fn parse_a1_ref(s: &str) -> Option<A1Ref> {
    let b = s.as_bytes();
    let mut i = 0;
    let col_abs = b.first() == Some(&b'$');
    if col_abs {
        i += 1;
    }
    let col_start = i;
    while i < b.len() && b[i].is_ascii_alphabetic() {
        i += 1;
    }
    let col = parse_col(&s[col_start..i])?;
    let row_abs = b.get(i) == Some(&b'$');
    if row_abs {
        i += 1;
    }
    let row = parse_row(&s[i..])?;
    Some(A1Ref { pos: CellPos::new(row, col), col_abs, row_abs })
}

/// Parse a plain `A1` address (absolute markers allowed but ignored).
pub fn parse_a1(s: &str) -> Option<CellPos> {
    parse_a1_ref(s.trim()).map(|r| r.pos)
}

/// Parse `A1` or `A1:C9` (used by the Name Box).
pub fn parse_range(s: &str) -> Option<CellRange> {
    let s = s.trim();
    match s.split_once(':') {
        Some((a, b)) => Some(CellRange::new(parse_a1(a)?, parse_a1(b)?)),
        None => parse_a1(s).map(CellRange::single),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn col_names_roundtrip() {
        for (i, name) in [(0, "A"), (25, "Z"), (26, "AA"), (51, "AZ"), (52, "BA"), (701, "ZZ"), (702, "AAA"), (16383, "XFD")] {
            assert_eq!(col_name(i), name);
            assert_eq!(parse_col(name), Some(i));
        }
        for i in 0..20_000 {
            assert_eq!(parse_col(&col_name(i)), Some(i));
        }
    }

    #[test]
    fn a1_parsing() {
        assert_eq!(parse_a1("B3"), Some(CellPos::new(2, 1)));
        assert_eq!(parse_a1("$b$3"), Some(CellPos::new(2, 1)));
        // Beyond Excel's 1,048,576 row limit is fine.
        assert_eq!(parse_a1("A5000000"), Some(CellPos::new(4_999_999, 0)));
        assert_eq!(parse_a1("A0"), None);
        assert_eq!(parse_a1("1A"), None);
        assert_eq!(parse_a1("SEPT1").map(|p| p.col), parse_col("SEPT"));
        let r = parse_a1_ref("A$7").unwrap();
        assert!(!r.col_abs && r.row_abs);
        assert_eq!(parse_range("c3:a1").unwrap().to_a1(), "A1:C3");
    }
}
