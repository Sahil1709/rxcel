//! Per-sheet layout and formatting state: cell/row/column styles, sizes,
//! hidden rows and columns, merged cells, AutoFilter, tables, pivot tables
//! and frozen panes.
//!
//! A sheet holds this behind an `Arc`, so undo snapshots are cheap
//! (copy-on-write) and every formatting command is exactly reversible.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use crate::address::{CellPos, CellRange};
use crate::formula::{wildcard_match, Axis};
use crate::pivot::PivotDef;
use crate::style::Rgb;
use crate::value::{parse_number, Value};

/// A compact set of row indices (one bit per row).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowBits(Vec<u64>);

impl RowBits {
    pub fn get(&self, r: u32) -> bool {
        self.0.get(r as usize / 64).is_some_and(|w| w >> (r % 64) & 1 == 1)
    }

    pub fn set(&mut self, r: u32, v: bool) {
        let i = r as usize / 64;
        if i >= self.0.len() {
            if !v {
                return;
            }
            self.0.resize(i + 1, 0);
        }
        if v {
            self.0[i] |= 1 << (r % 64);
        } else {
            self.0[i] &= !(1 << (r % 64));
        }
    }

    pub fn count(&self) -> u64 {
        self.0.iter().map(|w| w.count_ones() as u64).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|w| *w == 0)
    }

    fn shift(&mut self, at: u32, delta: i64) {
        let n = self.0.len() as u32 * 64;
        let mut out = RowBits::default();
        for r in 0..n {
            if !self.get(r) {
                continue;
            }
            if let Some(nr) = shift_index(r, at, delta) {
                out.set(nr, true);
            }
        }
        *self = out;
    }
}

/// New index of `i` after inserting (`delta > 0`) or deleting (`delta < 0`)
/// at `at`; `None` if it was deleted.
pub fn shift_index(i: u32, at: u32, delta: i64) -> Option<u32> {
    if i < at {
        return Some(i);
    }
    if delta < 0 && (i as i64) < at as i64 - delta {
        return None;
    }
    Some((i as i64 + delta).clamp(0, crate::address::MAX_INDEX as i64) as u32)
}

/// Adjust a range for a structural change on `axis`. Insertions inside the
/// range grow it; deleting all of it returns `None`.
pub fn shift_range(r: CellRange, axis: Axis, at: u32, delta: i64) -> Option<CellRange> {
    let (lo, hi) = match axis {
        Axis::Row => (r.start.row, r.end.row),
        Axis::Col => (r.start.col, r.end.col),
    };
    let (nlo, nhi) = if delta > 0 {
        (if lo >= at { lo as i64 + delta } else { lo as i64 }, if hi >= at { hi as i64 + delta } else { hi as i64 })
    } else {
        let n = -delta;
        let end = at as i64 + n;
        let (lo, hi) = (lo as i64, hi as i64);
        if lo >= at as i64 && hi < end {
            return None;
        }
        let nlo = if lo < at as i64 {
            lo
        } else if lo < end {
            at as i64
        } else {
            lo - n
        };
        let nhi = if hi < at as i64 {
            hi
        } else if hi < end {
            at as i64 - 1
        } else {
            hi - n
        };
        (nlo, nhi)
    };
    let (nlo, nhi) = (nlo.max(0) as u32, nhi.max(0) as u32);
    Some(match axis {
        Axis::Row => CellRange::new(CellPos::new(nlo, r.start.col), CellPos::new(nhi, r.end.col)),
        Axis::Col => CellRange::new(CellPos::new(r.start.row, nlo), CellPos::new(r.end.row, nhi)),
    })
}

fn shift_keys<V: Clone>(m: &BTreeMap<u32, V>, at: u32, delta: i64) -> BTreeMap<u32, V> {
    m.iter().filter_map(|(k, v)| shift_index(*k, at, delta).map(|nk| (nk, v.clone()))).collect()
}

fn shift_set(m: &BTreeSet<u32>, at: u32, delta: i64) -> BTreeSet<u32> {
    m.iter().filter_map(|k| shift_index(*k, at, delta)).collect()
}

// ------------------------------------------------------------------ filters

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterOp {
    Equals,
    NotEquals,
    Greater,
    GreaterOrEqual,
    Less,
    LessOrEqual,
    BeginsWith,
    EndsWith,
    Contains,
    NotContains,
}

impl FilterOp {
    pub const ALL: [FilterOp; 10] = [
        FilterOp::Equals,
        FilterOp::NotEquals,
        FilterOp::Greater,
        FilterOp::GreaterOrEqual,
        FilterOp::Less,
        FilterOp::LessOrEqual,
        FilterOp::BeginsWith,
        FilterOp::EndsWith,
        FilterOp::Contains,
        FilterOp::NotContains,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FilterOp::Equals => "equals",
            FilterOp::NotEquals => "does not equal",
            FilterOp::Greater => "is greater than",
            FilterOp::GreaterOrEqual => "is greater than or equal to",
            FilterOp::Less => "is less than",
            FilterOp::LessOrEqual => "is less than or equal to",
            FilterOp::BeginsWith => "begins with",
            FilterOp::EndsWith => "ends with",
            FilterOp::Contains => "contains",
            FilterOp::NotContains => "does not contain",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Criterion {
    pub op: FilterOp,
    pub value: String,
}

impl Criterion {
    pub fn matches(&self, text: &str, value: &Value) -> bool {
        let num = |s: &str| parse_number(s).or_else(|| crate::date::parse_iso(s));
        let cell_num = match value {
            Value::Number(n) | Value::Date(n) => Some(*n),
            Value::Text(t) => num(t),
            _ => None,
        };
        let crit_num = num(&self.value);
        let lt = text.to_lowercase();
        let lv = self.value.to_lowercase();
        let ord = match (cell_num, crit_num) {
            (Some(a), Some(b)) => a.partial_cmp(&b),
            _ => Some(crate::value::compare_text(text, &self.value)),
        };
        use std::cmp::Ordering::*;
        match self.op {
            FilterOp::Equals => match (cell_num, crit_num) {
                (Some(a), Some(b)) => a == b,
                _ => wildcard_match(&self.value, text),
            },
            FilterOp::NotEquals => !(Criterion { op: FilterOp::Equals, value: self.value.clone() }).matches(text, value),
            FilterOp::Greater => !text.is_empty() && ord == Some(Greater),
            FilterOp::GreaterOrEqual => !text.is_empty() && matches!(ord, Some(Greater | Equal)),
            FilterOp::Less => !text.is_empty() && ord == Some(Less),
            FilterOp::LessOrEqual => !text.is_empty() && matches!(ord, Some(Less | Equal)),
            FilterOp::BeginsWith => lt.starts_with(&lv),
            FilterOp::EndsWith => lt.ends_with(&lv),
            FilterOp::Contains => lt.contains(&lv),
            FilterOp::NotContains => !lt.contains(&lv),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ColumnFilter {
    /// Show rows whose displayed text is in `allowed` (plus blanks if `blanks`).
    Values { allowed: BTreeSet<String>, blanks: bool },
    /// One or two conditions joined with AND (`and = true`) or OR.
    Custom { first: Criterion, second: Option<(bool, Criterion)> },
}

/// A filter ready for fast matching (value lists compared case-insensitively).
pub struct PreparedFilter<'a> {
    filter: &'a ColumnFilter,
    lower: Option<std::collections::HashSet<String>>,
}

impl PreparedFilter<'_> {
    pub fn matches(&self, text: &str, value: &Value) -> bool {
        match (self.filter, &self.lower) {
            (ColumnFilter::Values { blanks, .. }, Some(set)) => {
                if text.is_empty() {
                    *blanks
                } else {
                    set.contains(&text.to_lowercase())
                }
            }
            (f, _) => f.matches(text, value),
        }
    }
}

impl ColumnFilter {
    pub fn prepare(&self) -> PreparedFilter<'_> {
        let lower = match self {
            ColumnFilter::Values { allowed, .. } => Some(allowed.iter().map(|a| a.to_lowercase()).collect()),
            _ => None,
        };
        PreparedFilter { filter: self, lower }
    }

    /// `text` is the cell as displayed, `value` its computed value.
    pub fn matches(&self, text: &str, value: &Value) -> bool {
        match self {
            ColumnFilter::Values { allowed, blanks } => {
                if text.is_empty() {
                    *blanks
                } else {
                    allowed.contains(text) || allowed.iter().any(|a| a.to_lowercase() == text.to_lowercase())
                }
            }
            ColumnFilter::Custom { first, second } => {
                let a = first.matches(text, value);
                match second {
                    None => a,
                    Some((true, c)) => a && c.matches(text, value),
                    Some((false, c)) => a || c.matches(text, value),
                }
            }
        }
    }

    pub fn describe(&self) -> String {
        match self {
            ColumnFilter::Values { allowed, blanks } => {
                let mut v: Vec<&str> = allowed.iter().map(String::as_str).take(3).collect();
                if *blanks {
                    v.push("(Blanks)");
                }
                let more = if allowed.len() > 3 { ", …" } else { "" };
                format!("Showing: {}{more}", v.join(", "))
            }
            ColumnFilter::Custom { first, second } => {
                let mut s = format!("{} \"{}\"", first.op.label(), first.value);
                if let Some((and, c)) = second {
                    s.push_str(&format!(" {} {} \"{}\"", if *and { "and" } else { "or" }, c.op.label(), c.value));
                }
                s
            }
        }
    }
}

/// A sheet-level AutoFilter. `range` includes the header row.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoFilter {
    pub range: CellRange,
    /// Keyed by absolute column index.
    pub columns: BTreeMap<u32, ColumnFilter>,
}

// ------------------------------------------------------------------- tables

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TableTone {
    Light,
    Medium,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TableStyle {
    pub tone: TableTone,
    /// 0..7: black/grey, blue, orange, grey, gold, light blue, green.
    pub color: u8,
}

impl Default for TableStyle {
    fn default() -> Self {
        TableStyle { tone: TableTone::Medium, color: 1 }
    }
}

pub const TABLE_COLORS: [Rgb; 7] = [
    Rgb(0x40, 0x40, 0x40),
    Rgb(0x15, 0x60, 0x82),
    Rgb(0xE9, 0x71, 0x32),
    Rgb(0x7F, 0x7F, 0x7F),
    Rgb(0xBF, 0x90, 0x00),
    Rgb(0x0F, 0x9E, 0xD5),
    Rgb(0x19, 0x6B, 0x24),
];

impl TableStyle {
    pub fn accent(&self) -> Rgb {
        TABLE_COLORS[self.color as usize % TABLE_COLORS.len()]
    }

    /// Excel's built-in table style number (TableStyleMedium2 etc.).
    pub fn excel_index(&self) -> u8 {
        self.color % 7 + 1
    }

    pub fn name(&self) -> String {
        let tone = match self.tone {
            TableTone::Light => "Light",
            TableTone::Medium => "Medium",
            TableTone::Dark => "Dark",
        };
        format!("TableStyle{tone}{}", self.excel_index())
    }
}

/// What a table style contributes to a cell's look.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TableLook {
    pub fill: Option<Rgb>,
    pub color: Option<Rgb>,
    pub bold: bool,
    pub border_bottom: Option<Rgb>,
    pub border_top: Option<Rgb>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub name: String,
    /// Header row through total row (inclusive).
    pub range: CellRange,
    pub style: TableStyle,
    pub total_row: bool,
    pub banded_rows: bool,
    pub banded_cols: bool,
    pub first_col: bool,
    pub last_col: bool,
    pub filter_buttons: bool,
    pub filters: BTreeMap<u32, ColumnFilter>,
}

impl Table {
    pub fn new(name: String, range: CellRange) -> Self {
        Table {
            name,
            range,
            style: TableStyle::default(),
            total_row: false,
            banded_rows: true,
            banded_cols: false,
            first_col: false,
            last_col: false,
            filter_buttons: true,
            filters: BTreeMap::new(),
        }
    }

    pub fn header_row(&self) -> u32 {
        self.range.start.row
    }

    /// Rows holding data (between header and total row).
    pub fn data_rows(&self) -> std::ops::RangeInclusive<u32> {
        let end = if self.total_row { self.range.end.row.saturating_sub(1) } else { self.range.end.row };
        self.range.start.row + 1..=end
    }

    pub fn look(&self, pos: CellPos) -> TableLook {
        if !self.range.contains(pos) {
            return TableLook::default();
        }
        let accent = self.style.accent();
        let mut look = TableLook::default();
        let is_header = pos.row == self.header_row();
        let is_total = self.total_row && pos.row == self.range.end.row;
        let data_idx = pos.row.saturating_sub(self.range.start.row + 1);
        let col_idx = pos.col - self.range.start.col;
        let band = (self.banded_rows && data_idx.is_multiple_of(2)) || (self.banded_cols && col_idx.is_multiple_of(2));
        match self.style.tone {
            TableTone::Light => {
                if is_header {
                    look.bold = true;
                    look.border_bottom = Some(accent);
                } else if is_total {
                    look.bold = true;
                    look.border_top = Some(accent);
                } else if band {
                    look.fill = Some(accent.tint(0.82));
                }
            }
            TableTone::Medium => {
                if is_header {
                    look.bold = true;
                    look.fill = Some(accent);
                    look.color = Some(Rgb::WHITE);
                } else if is_total {
                    look.bold = true;
                    look.border_top = Some(accent);
                    look.border_bottom = Some(accent);
                } else if band {
                    look.fill = Some(accent.tint(0.8));
                }
                if !is_header && pos.row == self.range.end.row {
                    look.border_bottom = Some(accent.tint(0.4));
                }
            }
            TableTone::Dark => {
                if is_header {
                    look.bold = true;
                    look.fill = Some(Rgb::BLACK);
                    look.color = Some(Rgb::WHITE);
                    look.border_bottom = Some(Rgb::WHITE);
                } else if is_total {
                    look.bold = true;
                    look.fill = Some(accent.shade(0.5));
                    look.color = Some(Rgb::WHITE);
                } else {
                    look.fill = Some(if band { accent.shade(0.25) } else { accent });
                    look.color = Some(Rgb::WHITE);
                }
            }
        }
        if (self.first_col && col_idx == 0) || (self.last_col && pos.col == self.range.end.col) {
            look.bold = true;
        }
        look
    }
}

// ------------------------------------------------------------- the format

#[derive(Clone, Debug, Default)]
pub struct SheetFormat {
    pub cells: HashMap<CellPos, u32>,
    pub row_styles: BTreeMap<u32, u32>,
    pub col_styles: BTreeMap<u32, u32>,
    pub col_widths: BTreeMap<u32, f32>,
    pub row_heights: BTreeMap<u32, f32>,
    pub hidden_rows: BTreeSet<u32>,
    pub hidden_cols: BTreeSet<u32>,
    /// Rows hidden by AutoFilter/table filters.
    pub filtered: Arc<RowBits>,
    pub merges: Vec<CellRange>,
    pub autofilter: Option<AutoFilter>,
    pub tables: Vec<Table>,
    pub pivots: Vec<PivotDef>,
    /// Frozen rows and columns (top-left pane size).
    pub frozen: (u32, u32),
}

impl SheetFormat {
    pub fn style_id(&self, pos: CellPos) -> u32 {
        if let Some(id) = self.cells.get(&pos) {
            return *id;
        }
        if let Some(id) = self.row_styles.get(&pos.row) {
            return *id;
        }
        self.col_styles.get(&pos.col).copied().unwrap_or(0)
    }

    pub fn is_row_hidden(&self, r: u32) -> bool {
        self.hidden_rows.contains(&r) || self.filtered.get(r)
    }

    pub fn is_col_hidden(&self, c: u32) -> bool {
        self.hidden_cols.contains(&c)
    }

    pub fn merge_at(&self, pos: CellPos) -> Option<CellRange> {
        self.merges.iter().copied().find(|m| m.contains(pos))
    }

    pub fn table_at(&self, pos: CellPos) -> Option<usize> {
        self.tables.iter().position(|t| t.range.contains(pos))
    }

    pub fn pivot_at(&self, pos: CellPos) -> Option<usize> {
        self.pivots.iter().position(|p| p.extent.is_some_and(|e| e.contains(pos)) || p.anchor == pos)
    }

    pub fn has_formatting(&self) -> bool {
        !self.cells.is_empty()
            || !self.row_styles.is_empty()
            || !self.col_styles.is_empty()
            || !self.merges.is_empty()
            || !self.tables.is_empty()
            || self.autofilter.is_some()
            || !self.hidden_rows.is_empty()
            || !self.hidden_cols.is_empty()
    }

    /// Shift everything for a structural change.
    pub fn shift(&mut self, axis: Axis, at: u32, delta: i64) {
        match axis {
            Axis::Row => {
                self.cells =
                    self.cells.iter().filter_map(|(p, v)| shift_index(p.row, at, delta).map(|r| (CellPos::new(r, p.col), *v))).collect();
                self.row_styles = shift_keys(&self.row_styles, at, delta);
                self.row_heights = shift_keys(&self.row_heights, at, delta);
                self.hidden_rows = shift_set(&self.hidden_rows, at, delta);
                if !self.filtered.is_empty() {
                    Arc::make_mut(&mut self.filtered).shift(at, delta);
                }
            }
            Axis::Col => {
                self.cells =
                    self.cells.iter().filter_map(|(p, v)| shift_index(p.col, at, delta).map(|c| (CellPos::new(p.row, c), *v))).collect();
                self.col_styles = shift_keys(&self.col_styles, at, delta);
                self.col_widths = shift_keys(&self.col_widths, at, delta);
                self.hidden_cols = shift_set(&self.hidden_cols, at, delta);
                if let Some(af) = &mut self.autofilter {
                    af.columns = shift_keys(&af.columns, at, delta);
                }
                for t in &mut self.tables {
                    t.filters = shift_keys(&t.filters, at, delta);
                }
            }
        }
        self.merges = self.merges.iter().filter_map(|m| shift_range(*m, axis, at, delta)).filter(|m| !m.is_single()).collect();
        if let Some(af) = &mut self.autofilter {
            match shift_range(af.range, axis, at, delta) {
                Some(r) => af.range = r,
                None => self.autofilter = None,
            }
        }
        self.tables = std::mem::take(&mut self.tables)
            .into_iter()
            .filter_map(|mut t| {
                t.range = shift_range(t.range, axis, at, delta)?;
                Some(t)
            })
            .collect();
        for p in &mut self.pivots {
            if let Some(r) = shift_range(CellRange::single(p.anchor), axis, at, delta) {
                p.anchor = r.start;
            }
            p.extent = p.extent.and_then(|e| shift_range(e, axis, at, delta));
        }
        let (fr, fc) = self.frozen;
        self.frozen = match axis {
            Axis::Row if fr > at => ((fr as i64 + delta).max(at as i64) as u32, fc),
            Axis::Col if fc > at => (fr, (fc as i64 + delta).max(at as i64) as u32),
            _ => self.frozen,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_shifting() {
        let r = CellRange::new(CellPos::new(2, 0), CellPos::new(5, 0));
        assert_eq!(shift_range(r, Axis::Row, 3, 2).unwrap().end.row, 7);
        assert_eq!(shift_range(r, Axis::Row, 0, 1).unwrap().start.row, 3);
        assert_eq!(shift_range(r, Axis::Row, 2, -4), None);
        let d = shift_range(r, Axis::Row, 4, -5).unwrap();
        assert_eq!((d.start.row, d.end.row), (2, 3));
    }

    #[test]
    fn rowbits() {
        let mut b = RowBits::default();
        b.set(3, true);
        b.set(200, true);
        assert!(b.get(3) && b.get(200) && !b.get(4));
        b.shift(0, 1);
        assert!(b.get(4) && b.get(201));
        b.shift(4, -1);
        assert!(!b.get(4) && b.get(200));
        assert_eq!(b.count(), 1);
    }

    #[test]
    fn criteria() {
        let c = |op, v: &str| Criterion { op, value: v.into() };
        assert!(c(FilterOp::Greater, "10").matches("12", &Value::Number(12.0)));
        assert!(!c(FilterOp::Greater, "10").matches("9", &Value::Number(9.0)));
        assert!(c(FilterOp::Contains, "ñan").matches("Ñandú", &Value::text("Ñandú")));
        assert!(c(FilterOp::Equals, "a*").matches("apple", &Value::text("apple")));
        assert!(c(FilterOp::Greater, "2024-01-01").matches("2024-02-01", &Value::text("2024-02-01")));
        let f = ColumnFilter::Values { allowed: ["x".to_string()].into_iter().collect(), blanks: true };
        assert!(f.matches("", &Value::Empty) && f.matches("x", &Value::text("x")) && !f.matches("y", &Value::text("y")));
    }
}
