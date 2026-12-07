//! Sheet storage.
//!
//! Memory layout: one `PackedRow` (a single boxed byte slice) per row. Each
//! field is encoded as `varint(len << 1 | quoted)` followed by its UTF-8
//! bytes. That is ~1–2 bytes of overhead per cell instead of 24+ for a
//! `String`, no per-cell allocation, and an empty row costs 16 bytes.
//!
//! The `quoted` bit remembers whether a CSV field was written with quotes so
//! saving an untouched file reproduces it byte-for-byte.
//!
//! Rows are ragged on purpose: a CSV row with 3 fields stays 3 fields even if
//! another row has 10. Nothing gets padded with trailing delimiters.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::address::CellPos;
use crate::format::SheetFormat;
use crate::formula::{self, Expr};

#[derive(Clone, Default, PartialEq, Eq)]
pub struct PackedRow(Box<[u8]>);

impl std::fmt::Debug for PackedRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter().map(|(s, _)| s)).finish()
    }
}

fn write_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn read_varint(buf: &[u8], pos: &mut usize) -> u64 {
    let mut v = 0u64;
    let mut shift = 0;
    loop {
        let b = buf[*pos];
        *pos += 1;
        v |= ((b & 0x7f) as u64) << shift;
        if b < 0x80 {
            return v;
        }
        shift += 7;
    }
}

pub struct FieldIter<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Iterator for FieldIter<'a> {
    type Item = (&'a str, bool);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.buf.len() {
            return None;
        }
        let tag = read_varint(self.buf, &mut self.pos);
        let len = (tag >> 1) as usize;
        let bytes = &self.buf[self.pos..self.pos + len];
        self.pos += len;
        // SAFETY: PackedRow is only ever built from `&str` fields (see `from_fields`),
        // so every field slice is valid UTF-8.
        let s = unsafe { std::str::from_utf8_unchecked(bytes) };
        Some((s, tag & 1 == 1))
    }
}

impl PackedRow {
    pub fn from_fields<'a, I: IntoIterator<Item = (&'a str, bool)>>(fields: I) -> Self {
        let mut out = Vec::new();
        for (s, quoted) in fields {
            write_varint(&mut out, ((s.len() as u64) << 1) | quoted as u64);
            out.extend_from_slice(s.as_bytes());
        }
        PackedRow(out.into_boxed_slice())
    }

    /// Append one encoded field to a row buffer (see [`PackedRow::from_encoded`]).
    pub fn push_field(buf: &mut Vec<u8>, s: &str, quoted: bool) {
        write_varint(buf, ((s.len() as u64) << 1) | quoted as u64);
        buf.extend_from_slice(s.as_bytes());
    }

    /// Build from a buffer filled by [`PackedRow::push_field`].
    pub fn from_encoded(buf: &[u8]) -> Self {
        PackedRow(buf.into())
    }

    pub fn from_strs<'a, I: IntoIterator<Item = &'a str>>(fields: I) -> Self {
        Self::from_fields(fields.into_iter().map(|s| (s, false)))
    }

    pub fn iter(&self) -> FieldIter<'_> {
        FieldIter { buf: &self.0, pos: 0 }
    }

    pub fn len(&self) -> usize {
        self.iter().count()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, col: u32) -> Option<(&str, bool)> {
        self.iter().nth(col as usize)
    }

    pub fn heap_bytes(&self) -> usize {
        self.0.len()
    }

    pub fn to_owned_fields(&self) -> Vec<(String, bool)> {
        self.iter().map(|(s, q)| (s.to_string(), q)).collect()
    }

    /// Set a field, extending the row with empty fields if needed.
    /// Keeps the field's original quoted flag.
    pub fn set(&mut self, col: u32, text: &str) {
        let mut fields: Vec<(&str, bool)> = self.iter().collect();
        let col = col as usize;
        if col >= fields.len() {
            fields.resize(col + 1, ("", false));
        }
        fields[col].0 = text;
        *self = Self::from_fields(fields);
    }

    pub fn truncate(&mut self, len: usize) {
        if self.len() > len {
            *self = Self::from_fields(self.iter().take(len).collect::<Vec<_>>());
        }
    }

    /// Insert `n` empty fields at `at` (no-op for rows shorter than `at`).
    pub fn insert_empty(&mut self, at: usize, n: usize) {
        let mut fields: Vec<(&str, bool)> = self.iter().collect();
        if at >= fields.len() {
            return;
        }
        fields.splice(at..at, std::iter::repeat_n(("", false), n));
        *self = Self::from_fields(fields);
    }

    /// Remove up to `n` fields at `at`, returning them.
    pub fn remove_range(&mut self, at: usize, n: usize) -> Vec<(String, bool)> {
        let mut fields: Vec<(&str, bool)> = self.iter().collect();
        if at >= fields.len() {
            return Vec::new();
        }
        let end = (at + n).min(fields.len());
        let removed = fields.drain(at..end).map(|(s, q)| (s.to_string(), q)).collect();
        *self = Self::from_fields(fields);
        removed
    }

    /// Re-insert previously removed fields at `at`.
    pub fn insert_fields(&mut self, at: usize, ins: &[(String, bool)]) {
        let mut fields: Vec<(&str, bool)> = self.iter().collect();
        if at > fields.len() {
            fields.resize(at, ("", false));
        }
        fields.splice(at..at, ins.iter().map(|(s, q)| (s.as_str(), *q)));
        *self = Self::from_fields(fields);
    }
}

/// A parsed formula, kept alongside the raw text that is the source of truth.
#[derive(Clone, Debug)]
pub struct Formula {
    pub expr: Expr,
}

/// Is this raw cell text a formula? (`=` followed by something.)
pub fn is_formula(raw: &str) -> bool {
    raw.len() > 1 && raw.starts_with('=')
}

#[derive(Clone, Debug)]
pub struct Sheet {
    pub name: String,
    rows: Vec<PackedRow>,
    formulas: BTreeMap<CellPos, Formula>,
    /// Formatting, sizes, filters, tables… (copy-on-write for cheap undo snapshots).
    pub fmt: Arc<SheetFormat>,
}

impl Sheet {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), rows: Vec::new(), formulas: BTreeMap::new(), fmt: Arc::new(SheetFormat::default()) }
    }

    /// Build a sheet from already-packed rows (used by the file readers).
    pub fn from_rows(name: impl Into<String>, rows: Vec<PackedRow>) -> Self {
        let mut sheet = Self::new(name);
        sheet.rows = rows;
        sheet.reparse_all_formulas();
        sheet
    }

    pub fn reparse_all_formulas(&mut self) {
        self.formulas.clear();
        for (r, row) in self.rows.iter().enumerate() {
            for (c, (s, _)) in row.iter().enumerate() {
                if is_formula(s) {
                    self.formulas.insert(CellPos::new(r as u32, c as u32), Formula { expr: formula::parse(s) });
                }
            }
        }
    }

    /// Number of stored rows (including trailing blank rows that were in the file).
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn rows(&self) -> &[PackedRow] {
        &self.rows
    }

    pub fn row(&self, r: u32) -> Option<&PackedRow> {
        self.rows.get(r as usize)
    }

    /// Widest row (number of fields). O(rows) — cache it if you need it per frame.
    pub fn max_cols(&self) -> usize {
        self.rows.iter().map(PackedRow::len).max().unwrap_or(0)
    }

    pub fn raw(&self, pos: CellPos) -> &str {
        self.rows.get(pos.row as usize).and_then(|r| r.get(pos.col)).map_or("", |(s, _)| s)
    }

    pub fn fmt_mut(&mut self) -> &mut SheetFormat {
        Arc::make_mut(&mut self.fmt)
    }

    pub fn is_row_hidden(&self, r: u32) -> bool {
        self.fmt.is_row_hidden(r)
    }

    pub fn formula(&self, pos: CellPos) -> Option<&Formula> {
        self.formulas.get(&pos)
    }

    pub fn formulas(&self) -> &BTreeMap<CellPos, Formula> {
        &self.formulas
    }

    /// Low-level set; returns the previous text. Rows/fields are extended as needed.
    pub(crate) fn set_raw(&mut self, pos: CellPos, text: &str) -> String {
        let r = pos.row as usize;
        let old = self.raw(pos).to_string();
        if old == text {
            return old;
        }
        if r >= self.rows.len() {
            if text.is_empty() {
                return old;
            }
            self.rows.resize_with(r + 1, PackedRow::default);
        }
        self.rows[r].set(pos.col, text);
        if is_formula(text) {
            self.formulas.insert(pos, Formula { expr: formula::parse(text) });
        } else {
            self.formulas.remove(&pos);
        }
        old
    }

    /// Shape info needed to undo an extension exactly.
    pub(crate) fn shape_at(&self, r: u32) -> (usize, usize) {
        (self.rows.len(), self.rows.get(r as usize).map_or(0, PackedRow::len))
    }

    pub(crate) fn restore_shape(&mut self, r: u32, (rows_len, row_len): (usize, usize)) {
        if let Some(row) = self.rows.get_mut(r as usize) {
            row.truncate(row_len);
        }
        if self.rows.len() > rows_len {
            self.rows.truncate(rows_len);
        }
    }

    pub(crate) fn insert_rows(&mut self, at: usize, rows: Vec<PackedRow>) {
        let n = rows.len();
        if at >= self.rows.len() && rows.iter().all(PackedRow::is_empty) {
            // Inserting blank rows below the data changes nothing visible; don't
            // grow the file with blank lines.
            return;
        }
        if at > self.rows.len() {
            self.rows.resize_with(at, PackedRow::default);
        }
        self.rows.splice(at..at, rows);
        self.shift_formula_keys_rows(at as u32, n as i64);
    }

    pub(crate) fn remove_rows(&mut self, at: usize, n: usize) -> Vec<PackedRow> {
        if at >= self.rows.len() {
            self.shift_formula_keys_rows(at as u32, -(n as i64));
            return Vec::new();
        }
        let end = (at + n).min(self.rows.len());
        let removed: Vec<PackedRow> = self.rows.drain(at..end).collect();
        self.shift_formula_keys_rows(at as u32, -(n as i64));
        removed
    }

    pub(crate) fn insert_cols(&mut self, at: usize, data: &[(u32, Vec<(String, bool)>)], n: usize) {
        if data.is_empty() {
            for row in &mut self.rows {
                row.insert_empty(at, n);
            }
        } else {
            for (r, fields) in data {
                self.rows[*r as usize].insert_fields(at, fields);
            }
        }
        self.reparse_all_formulas();
    }

    pub(crate) fn remove_cols(&mut self, at: usize, n: usize) -> Vec<(u32, Vec<(String, bool)>)> {
        let mut out = Vec::new();
        for (r, row) in self.rows.iter_mut().enumerate() {
            let removed = row.remove_range(at, n);
            if !removed.is_empty() {
                out.push((r as u32, removed));
            }
        }
        self.reparse_all_formulas();
        out
    }

    pub(crate) fn replace_rows(&mut self, start: usize, new_rows: Vec<PackedRow>) -> Vec<PackedRow> {
        let end = start + new_rows.len();
        if end > self.rows.len() {
            self.rows.resize_with(end, PackedRow::default);
        }
        let old: Vec<PackedRow> = self.rows.splice(start..end, new_rows).collect();
        self.reparse_all_formulas();
        old
    }

    fn shift_formula_keys_rows(&mut self, at: u32, delta: i64) {
        let moved: Vec<(CellPos, Formula)> = self.formulas.range(CellPos::new(at, 0)..).map(|(k, v)| (*k, v.clone())).collect();
        if moved.is_empty() {
            return;
        }
        self.formulas.retain(|k, _| k.row < at);
        for (k, f) in moved {
            let nr = k.row as i64 + delta;
            if nr >= at as i64 || delta > 0 {
                self.formulas.insert(CellPos::new(nr as u32, k.col), f);
            }
        }
    }

    /// Approximate heap usage of the cell store, in bytes.
    pub fn memory_bytes(&self) -> usize {
        self.rows.capacity() * std::mem::size_of::<PackedRow>() + self.rows.iter().map(PackedRow::heap_bytes).sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_row_roundtrip() {
        let mut r = PackedRow::from_fields([("a", false), ("Año, ñandú", true), ("", false)]);
        assert_eq!(r.len(), 3);
        assert_eq!(r.get(1), Some(("Año, ñandú", true)));
        r.set(1, "changed");
        assert_eq!(r.get(1), Some(("changed", true)), "quoted flag survives edits");
        r.set(5, "x");
        assert_eq!(r.len(), 6);
        r.truncate(3);
        assert_eq!(r.len(), 3);
        let long = "x".repeat(1000);
        let r2 = PackedRow::from_strs([long.as_str(), "b"]);
        assert_eq!(r2.get(0).unwrap().0.len(), 1000);
        assert_eq!(r2.get(1).unwrap().0, "b");
    }

    #[test]
    fn compact_memory() {
        let r = PackedRow::from_strs(["id", "name", "42"]);
        assert_eq!(r.heap_bytes(), 3 + 2 + 4 + 2);
        assert_eq!(std::mem::size_of::<PackedRow>(), 16);
    }
}
