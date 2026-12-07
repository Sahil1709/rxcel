//! Formatting, layout, filter, table and pivot commands on a [`Workbook`].
//! Each command is one undo step; none of them changes stored cell text
//! unless it is inherently about content (e.g. a table's total row).

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::address::{col_name, CellPos, CellRange, MAX_INDEX};
use crate::format::{AutoFilter, ColumnFilter, RowBits, SheetFormat, Table, TableStyle};
use crate::pivot::{self, PivotDef};
use crate::style::{BorderLine, BorderPreset, HAlign, Rgb, StylePatch, StyleTable};
use crate::value::{compare_text, parse_number};
use crate::workbook::{Op, Workbook};

/// Largest non-whole-row/column selection that can be formatted cell by cell.
pub const MAX_FORMAT_CELLS: u64 = 4_000_000;

/// (first data row, last data row, column filters) of one filtered range.
type FilterSpec = (u32, u32, Vec<(u32, ColumnFilter)>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FilterTarget {
    AutoFilter,
    Table(usize),
}

fn set_or_remove(map: &mut BTreeMap<u32, u32>, k: u32, v: u32) {
    if v == 0 {
        map.remove(&k);
    } else {
        map.insert(k, v);
    }
}

/// Style a cell would have without its own entry.
fn base_id(f: &SheetFormat, p: CellPos) -> u32 {
    f.row_styles.get(&p.row).or_else(|| f.col_styles.get(&p.col)).copied().unwrap_or(0)
}

fn put_cell(f: &mut SheetFormat, p: CellPos, id: u32) {
    if id == base_id(f, p) {
        f.cells.remove(&p);
    } else {
        f.cells.insert(p, id);
    }
}

impl CellRange {
    pub fn intersects(&self, o: &CellRange) -> bool {
        self.start.row <= o.end.row && o.start.row <= self.end.row && self.start.col <= o.end.col && o.start.col <= self.end.col
    }

    pub fn is_whole_cols(&self) -> bool {
        self.start.row == 0 && self.end.row >= MAX_INDEX
    }

    pub fn is_whole_rows(&self) -> bool {
        self.start.col == 0 && self.end.col >= MAX_INDEX
    }
}

impl Workbook {
    // ------------------------------------------------------------- extents

    /// (rows, columns) actually used by data.
    pub fn used_extent(&self, sheet: usize) -> (u32, u32) {
        let sh = &self.sheets[sheet];
        (sh.row_count() as u32, sh.max_cols() as u32)
    }

    /// The contiguous block of data around `pos` (what Ctrl+A / Ctrl+T pick).
    pub fn current_region(&self, sheet: usize, pos: CellPos) -> CellRange {
        let sh = &self.sheets[sheet];
        let filled = |r: u32, c: u32| !sh.raw(CellPos::new(r, c)).is_empty();
        let row_has = |r: u32, c1: u32, c2: u32| {
            sh.row(r)
                .is_some_and(|row| row.iter().enumerate().skip(c1 as usize).take((c2 - c1 + 1) as usize).any(|(_, (s, _))| !s.is_empty()))
        };
        let (mut r1, mut r2, mut c1, mut c2) = (pos.row, pos.row, pos.col, pos.col);
        loop {
            let mut grew = false;
            let (lc, rc) = (c1.saturating_sub(1), c2 + 1);
            while r1 > 0 && row_has(r1 - 1, lc, rc) {
                r1 -= 1;
                grew = true;
            }
            while (r2 as usize) + 1 < sh.row_count() && row_has(r2 + 1, lc, rc) {
                r2 += 1;
                grew = true;
            }
            if c1 > 0 && (r1.saturating_sub(1)..=r2 + 1).any(|r| filled(r, c1 - 1)) {
                c1 -= 1;
                grew = true;
            }
            if (r1.saturating_sub(1)..=r2 + 1).any(|r| filled(r, c2 + 1)) {
                c2 += 1;
                grew = true;
            }
            if !grew {
                break;
            }
        }
        CellRange::new(CellPos::new(r1, c1), CellPos::new(r2, c2))
    }

    // ------------------------------------------------------------- styles

    /// Apply style changes to a range. Whole columns/rows are stored as
    /// column/row styles, so formatting column A of a 3-million-row sheet is
    /// instant.
    pub fn format_range(&mut self, sheet: usize, range: CellRange, patches: &[StylePatch]) -> Result<(), String> {
        let (_, used_cols) = self.used_extent(sheet);
        let (wc, wr) = (range.is_whole_cols(), range.is_whole_rows());
        if !wc && !wr && range.rows() * range.cols() > MAX_FORMAT_CELLS {
            return Err("That selection is too large to format cell by cell — select whole columns or rows instead.".into());
        }
        self.edit_format(sheet, |f, st| {
            let patch = |st: &mut StyleTable, id: u32| patches.iter().fold(id, |id, p| st.patched(id, p));
            if wc {
                let c2 = if wr { used_cols.max(26) - 1 } else { range.end.col };
                for c in range.start.col..=c2 {
                    let id = f.col_styles.get(&c).copied().unwrap_or(0);
                    let new = patch(st, id);
                    set_or_remove(&mut f.col_styles, c, new);
                }
                let keys: Vec<CellPos> = f.cells.keys().filter(|p| p.col >= range.start.col && p.col <= c2).copied().collect();
                for p in keys {
                    let new = patch(st, f.cells[&p]);
                    put_cell(f, p, new);
                }
                for (r, rid) in f.row_styles.clone() {
                    for c in range.start.col..=c2 {
                        let p = CellPos::new(r, c);
                        if !f.cells.contains_key(&p) {
                            let new = patch(st, rid);
                            put_cell(f, p, new);
                        }
                    }
                }
            } else if wr {
                // Cells where a column style meets these rows keep the column's look.
                for (c, cid) in f.col_styles.clone() {
                    for r in range.start.row..=range.end.row {
                        let p = CellPos::new(r, c);
                        if !f.cells.contains_key(&p) {
                            let resolved = f.row_styles.get(&r).copied().unwrap_or(cid);
                            let new = patch(st, resolved);
                            f.cells.insert(p, new);
                        }
                    }
                }
                let keys: Vec<CellPos> = f.cells.keys().filter(|p| p.row >= range.start.row && p.row <= range.end.row).copied().collect();
                for p in keys {
                    if f.col_styles.contains_key(&p.col) && !f.row_styles.contains_key(&p.row) {
                        continue; // just created above, already patched
                    }
                    let new = patch(st, f.cells[&p]);
                    f.cells.insert(p, new);
                }
                for r in range.start.row..=range.end.row {
                    let id = f.row_styles.get(&r).copied().unwrap_or(0);
                    let new = patch(st, id);
                    set_or_remove(&mut f.row_styles, r, new);
                }
                let keys: Vec<CellPos> = f.cells.keys().filter(|p| p.row >= range.start.row && p.row <= range.end.row).copied().collect();
                for p in keys {
                    let id = f.cells[&p];
                    put_cell(f, p, id);
                }
            } else {
                for r in range.start.row..=range.end.row {
                    for c in range.start.col..=range.end.col {
                        let p = CellPos::new(r, c);
                        let new = patch(st, f.style_id(p));
                        put_cell(f, p, new);
                    }
                }
            }
        });
        Ok(())
    }

    /// Borders over a range (outside/inside/all…).
    pub fn set_borders(
        &mut self,
        sheet: usize,
        range: CellRange,
        preset: BorderPreset,
        line: BorderLine,
        color: Rgb,
    ) -> Result<(), String> {
        let range = self.clip_to_used(sheet, range);
        if range.rows() * range.cols() > MAX_FORMAT_CELLS {
            return Err("That selection is too large for borders.".into());
        }
        let b = Some((line, color));
        self.edit_format(sheet, |f, st| {
            for r in range.start.row..=range.end.row {
                for c in range.start.col..=range.end.col {
                    let p = CellPos::new(r, c);
                    let (top, bottom, left, right) = (r == range.start.row, r == range.end.row, c == range.start.col, c == range.end.col);
                    let mut ps: Vec<StylePatch> = Vec::new();
                    match preset {
                        BorderPreset::None => ps.extend([
                            StylePatch::BorderTop(None),
                            StylePatch::BorderBottom(None),
                            StylePatch::BorderLeft(None),
                            StylePatch::BorderRight(None),
                        ]),
                        BorderPreset::All => ps.extend([
                            StylePatch::BorderTop(b),
                            StylePatch::BorderBottom(b),
                            StylePatch::BorderLeft(b),
                            StylePatch::BorderRight(b),
                        ]),
                        BorderPreset::Outside | BorderPreset::ThickOutside => {
                            let bb = if preset == BorderPreset::ThickOutside { Some((BorderLine::Thick, color)) } else { b };
                            if top {
                                ps.push(StylePatch::BorderTop(bb));
                            }
                            if bottom {
                                ps.push(StylePatch::BorderBottom(bb));
                            }
                            if left {
                                ps.push(StylePatch::BorderLeft(bb));
                            }
                            if right {
                                ps.push(StylePatch::BorderRight(bb));
                            }
                        }
                        BorderPreset::Inside => {
                            if !bottom {
                                ps.push(StylePatch::BorderBottom(b));
                            }
                            if !right {
                                ps.push(StylePatch::BorderRight(b));
                            }
                        }
                        BorderPreset::Top if top => ps.push(StylePatch::BorderTop(b)),
                        BorderPreset::Bottom if bottom => ps.push(StylePatch::BorderBottom(b)),
                        BorderPreset::Left if left => ps.push(StylePatch::BorderLeft(b)),
                        BorderPreset::Right if right => ps.push(StylePatch::BorderRight(b)),
                        BorderPreset::ThickBottom if bottom => ps.push(StylePatch::BorderBottom(Some((BorderLine::Thick, color)))),
                        BorderPreset::DoubleBottom if bottom => ps.push(StylePatch::BorderBottom(Some((BorderLine::Double, color)))),
                        BorderPreset::TopAndBottom => {
                            if top {
                                ps.push(StylePatch::BorderTop(b));
                            }
                            if bottom {
                                ps.push(StylePatch::BorderBottom(b));
                            }
                        }
                        _ => {}
                    }
                    if ps.is_empty() {
                        continue;
                    }
                    let id = ps.iter().fold(f.style_id(p), |id, x| st.patched(id, x));
                    put_cell(f, p, id);
                }
            }
        });
        Ok(())
    }

    fn clip_to_used(&self, sheet: usize, r: CellRange) -> CellRange {
        let (rows, cols) = self.used_extent(sheet);
        let mut r = r;
        if r.is_whole_cols() {
            r.end.row = rows.max(1) - 1;
        }
        if r.is_whole_rows() {
            r.end.col = cols.max(1) - 1;
        }
        CellRange::new(r.start, CellPos::new(r.end.row.max(r.start.row), r.end.col.max(r.start.col)))
    }

    /// Remove all formatting from a range (keeps the text).
    pub fn clear_formats(&mut self, sheet: usize, range: CellRange) {
        let (wc, wr) = (range.is_whole_cols(), range.is_whole_rows());
        let range = if wc || wr { range } else { self.clip_to_used(sheet, range) };
        self.edit_format(sheet, |f, _| {
            if wc {
                f.col_styles.retain(|c, _| *c < range.start.col || *c > range.end.col);
            }
            if wr {
                f.row_styles.retain(|r, _| *r < range.start.row || *r > range.end.row);
            }
            let keys: Vec<CellPos> = f.cells.keys().filter(|p| range.contains(**p)).copied().collect();
            for p in keys {
                f.cells.remove(&p);
            }
            if !wc && !wr && range.rows() * range.cols() <= MAX_FORMAT_CELLS {
                for r in range.start.row..=range.end.row {
                    for c in range.start.col..=range.end.col {
                        let p = CellPos::new(r, c);
                        if base_id(f, p) != 0 {
                            f.cells.insert(p, 0);
                        }
                    }
                }
            }
            f.merges.retain(|m| !range.contains(m.start) || !range.contains(m.end));
        });
    }

    /// Resolved style ids for a block (for copy/paste with formatting).
    pub fn style_block(&self, sheet: usize, range: CellRange) -> Vec<Vec<u32>> {
        let f = &self.sheets[sheet].fmt;
        (range.start.row..=range.end.row)
            .map(|r| (range.start.col..=range.end.col).map(|c| f.style_id(CellPos::new(r, c))).collect())
            .collect()
    }

    pub fn paste_styles(&mut self, sheet: usize, at: CellPos, block: &[Vec<u32>]) {
        self.edit_format(sheet, |f, _| {
            for (i, row) in block.iter().enumerate() {
                for (j, id) in row.iter().enumerate() {
                    put_cell(f, CellPos::new(at.row + i as u32, at.col + j as u32), *id);
                }
            }
        });
    }

    // ------------------------------------------------------- sizes & hiding

    pub fn set_col_widths(&mut self, sheet: usize, cols: std::ops::RangeInclusive<u32>, w: Option<f32>) {
        self.edit_format(sheet, |f, _| {
            for c in cols {
                match w {
                    Some(w) => f.col_widths.insert(c, w),
                    None => f.col_widths.remove(&c),
                };
            }
        });
    }

    pub fn set_col_width(&mut self, sheet: usize, col: u32, w: Option<f32>) {
        self.set_col_widths(sheet, col..=col, w);
    }

    pub fn set_row_heights(&mut self, sheet: usize, rows: std::ops::RangeInclusive<u32>, h: Option<f32>) {
        self.edit_format(sheet, |f, _| {
            for r in rows {
                match h {
                    Some(h) => f.row_heights.insert(r, h),
                    None => f.row_heights.remove(&r),
                };
            }
        });
    }

    /// Set several rows' heights in one undo step (`None` = default height).
    pub fn set_row_heights_each(&mut self, sheet: usize, heights: &[(u32, Option<f32>)]) {
        self.edit_format(sheet, |f, _| {
            for (r, h) in heights {
                match h {
                    Some(h) => f.row_heights.insert(*r, *h),
                    None => f.row_heights.remove(r),
                };
            }
        });
    }

    pub fn set_rows_hidden(&mut self, sheet: usize, rows: std::ops::RangeInclusive<u32>, hidden: bool) {
        self.edit_format(sheet, |f, _| {
            if hidden {
                f.hidden_rows.extend(rows);
            } else {
                let (a, b) = (*rows.start(), *rows.end());
                f.hidden_rows.retain(|r| *r < a || *r > b);
            }
        });
    }

    pub fn set_cols_hidden(&mut self, sheet: usize, cols: std::ops::RangeInclusive<u32>, hidden: bool) {
        self.edit_format(sheet, |f, _| {
            if hidden {
                f.hidden_cols.extend(cols);
            } else {
                let (a, b) = (*cols.start(), *cols.end());
                f.hidden_cols.retain(|c| *c < a || *c > b);
            }
        });
    }

    /// Freeze panes (view state, not an undo step).
    pub fn set_frozen(&mut self, sheet: usize, rows: u32, cols: u32) {
        self.sheets[sheet].fmt_mut().frozen = (rows, cols);
        self.revision += 1;
    }

    // ------------------------------------------------------------- merges

    /// Merge a range. Like a spreadsheet, only the top-left value is kept.
    pub fn merge(&mut self, sheet: usize, range: CellRange, center: bool) {
        if range.is_single() || range.rows() * range.cols() > 1_000_000 {
            return;
        }
        self.begin_group();
        let mut clears = Vec::new();
        for r in range.start.row..=range.end.row {
            for c in range.start.col..=range.end.col {
                let p = CellPos::new(r, c);
                if p != range.start && !self.raw(sheet, p).is_empty() {
                    clears.push((p, String::new()));
                }
            }
        }
        self.set_cells(sheet, clears);
        self.edit_format(sheet, |f, st| {
            f.merges.retain(|m| !m.intersects(&range));
            f.merges.push(range);
            if center {
                let id = st.patched(f.style_id(range.start), &StylePatch::HAlign(HAlign::Center));
                put_cell(f, range.start, id);
            }
        });
        self.end_group();
    }

    pub fn unmerge(&mut self, sheet: usize, range: CellRange) {
        if !self.sheets[sheet].fmt.merges.iter().any(|m| m.intersects(&range)) {
            return;
        }
        self.edit_format(sheet, |f, _| f.merges.retain(|m| !m.intersects(&range)));
    }

    // ------------------------------------------------------------ filters

    /// Header + data range and the column filters of a filter target.
    pub fn filter_spec(&self, sheet: usize, target: FilterTarget) -> Option<(CellRange, BTreeMap<u32, ColumnFilter>)> {
        let f = &self.sheets[sheet].fmt;
        match target {
            FilterTarget::AutoFilter => f.autofilter.as_ref().map(|a| (a.range, a.columns.clone())),
            FilterTarget::Table(i) => f.tables.get(i).map(|t| {
                let end = *t.data_rows().end();
                (CellRange::new(t.range.start, CellPos::new(end.max(t.range.start.row), t.range.end.col)), t.filters.clone())
            }),
        }
    }

    /// The filter header button at `pos`, if any.
    pub fn filter_button_at(&self, sheet: usize, pos: CellPos) -> Option<FilterTarget> {
        let f = &self.sheets[sheet].fmt;
        if let Some(af) = &f.autofilter {
            if pos.row == af.range.start.row && pos.col >= af.range.start.col && pos.col <= af.range.end.col {
                return Some(FilterTarget::AutoFilter);
            }
        }
        f.tables
            .iter()
            .position(|t| t.filter_buttons && pos.row == t.header_row() && pos.col >= t.range.start.col && pos.col <= t.range.end.col)
            .map(FilterTarget::Table)
    }

    /// Rows hidden by filters, computed for a (possibly new) format.
    fn compute_filter_bits(&self, sheet: usize, f: &SheetFormat) -> RowBits {
        let mut specs: Vec<FilterSpec> = Vec::new();
        if let Some(af) = &f.autofilter {
            if !af.columns.is_empty() {
                specs.push((af.range.start.row + 1, af.range.end.row, af.columns.iter().map(|(k, v)| (*k, v.clone())).collect()));
            }
        }
        for t in &f.tables {
            if !t.filters.is_empty() {
                let rows = t.data_rows();
                specs.push((*rows.start(), *rows.end(), t.filters.iter().map(|(k, v)| (*k, v.clone())).collect()));
            }
        }
        let mut bits = RowBits::default();
        for (a, b, cols) in specs {
            let prepared: Vec<(u32, crate::format::PreparedFilter)> = cols.iter().map(|(c, f)| (*c, f.prepare())).collect();
            for r in a..=b {
                for (c, filt) in &prepared {
                    let p = CellPos::new(r, *c);
                    let d = self.display(sheet, p);
                    if !filt.matches(&d.text, &self.value(sheet, p)) {
                        bits.set(r, true);
                        break;
                    }
                }
            }
        }
        bits
    }

    /// Replace a sheet's format (one undo step), recomputing filtered rows.
    fn commit_format(&mut self, sheet: usize, mut new: SheetFormat) {
        new.filtered = Arc::new(self.compute_filter_bits(sheet, &new));
        let before = self.sheets[sheet].fmt.clone();
        self.sheets[sheet].fmt = Arc::new(new);
        let after = self.sheets[sheet].fmt.clone();
        self.commit(vec![Op::Format { sheet, before, after }]);
    }

    /// Re-run filters against current data (Data ▸ Reapply).
    pub fn reapply_filters(&mut self, sheet: usize) {
        let f = &self.sheets[sheet].fmt;
        if f.autofilter.as_ref().is_none_or(|a| a.columns.is_empty())
            && f.tables.iter().all(|t| t.filters.is_empty())
            && f.filtered.is_empty()
        {
            return;
        }
        let bits = self.compute_filter_bits(sheet, &self.sheets[sheet].fmt.clone());
        self.sheets[sheet].fmt_mut().filtered = Arc::new(bits);
        self.revision += 1;
    }

    /// Extend a range down over contiguous data below it (filters grow with the data).
    fn extend_down(&self, sheet: usize, r: CellRange) -> CellRange {
        let sh = &self.sheets[sheet];
        let mut end = r.end.row;
        while (end as usize) + 1 < sh.row_count() && (r.start.col..=r.end.col).any(|c| !sh.raw(CellPos::new(end + 1, c)).is_empty()) {
            end += 1;
        }
        CellRange::new(r.start, CellPos::new(end, r.end.col))
    }

    /// Turn the AutoFilter on (over the selection or its current region) or off.
    /// Returns whether filtering is now on.
    pub fn toggle_autofilter(&mut self, sheet: usize, sel: CellRange) -> Result<bool, String> {
        let mut f = (*self.sheets[sheet].fmt).clone();
        if f.autofilter.is_some() {
            f.autofilter = None;
            self.commit_format(sheet, f);
            return Ok(false);
        }
        let range = if sel.is_single() || sel.is_whole_cols() || sel.is_whole_rows() {
            let start = if sel.is_single() { sel.start } else { CellPos::new(0, sel.start.col) };
            self.current_region(sheet, start)
        } else {
            sel
        };
        if self.raw(sheet, range.start).is_empty() && range.is_single() {
            return Err("Select a cell inside your data first.".into());
        }
        if f.tables.iter().any(|t| t.range.intersects(&range)) {
            return Err("This range is a table — tables have their own filter buttons.".into());
        }
        f.autofilter = Some(AutoFilter { range, columns: BTreeMap::new() });
        self.commit_format(sheet, f);
        Ok(true)
    }

    /// Set (or clear with `None`) one column's filter.
    pub fn set_column_filter(&mut self, sheet: usize, target: FilterTarget, col: u32, filter: Option<ColumnFilter>) {
        let mut f = (*self.sheets[sheet].fmt).clone();
        match target {
            FilterTarget::AutoFilter => {
                let Some(af) = f.autofilter.as_mut() else { return };
                af.range = self.extend_down(sheet, af.range);
                match filter {
                    Some(x) => af.columns.insert(col, x),
                    None => af.columns.remove(&col),
                };
            }
            FilterTarget::Table(i) => {
                let Some(t) = f.tables.get_mut(i) else { return };
                match filter {
                    Some(x) => t.filters.insert(col, x),
                    None => t.filters.remove(&col),
                };
            }
        }
        self.commit_format(sheet, f);
    }

    /// Clear every filter on the sheet (keeps the filter buttons).
    pub fn clear_filters(&mut self, sheet: usize) {
        let mut f = (*self.sheets[sheet].fmt).clone();
        if let Some(af) = f.autofilter.as_mut() {
            af.columns.clear();
        }
        for t in &mut f.tables {
            t.filters.clear();
        }
        self.commit_format(sheet, f);
    }

    /// Distinct displayed values of a filter column (honouring the *other*
    /// columns' filters), sorted, plus whether blanks occur. Capped at
    /// `limit` values.
    pub fn filter_values(&self, sheet: usize, target: FilterTarget, col: u32, limit: usize) -> (Vec<String>, bool, bool) {
        let Some((range, cols)) = self.filter_spec(sheet, target) else { return (vec![], false, false) };
        let range = if target == FilterTarget::AutoFilter { self.extend_down(sheet, range) } else { range };
        let others_owned: Vec<(u32, ColumnFilter)> = cols.into_iter().filter(|(c, _)| *c != col).collect();
        let others: Vec<(u32, crate::format::PreparedFilter)> = others_owned.iter().map(|(c, f)| (*c, f.prepare())).collect();
        // Listed case-insensitively, keeping the first spelling seen.
        let mut seen: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        let mut blanks = false;
        let mut truncated = false;
        for r in range.start.row + 1..=range.end.row {
            if others.iter().any(|(c, f)| {
                let p = CellPos::new(r, *c);
                !f.matches(&self.display(sheet, p).text, &self.value(sheet, p))
            }) {
                continue;
            }
            let t = self.display(sheet, CellPos::new(r, col)).text.into_owned();
            if t.is_empty() {
                blanks = true;
            } else {
                let low = t.to_lowercase();
                if seen.len() < limit {
                    seen.entry(low).or_insert(t);
                } else if !seen.contains_key(&low) {
                    truncated = true;
                }
            }
        }
        let mut v: Vec<String> = seen.into_values().collect();
        v.sort_by(|a, b| match (parse_number(a), parse_number(b)) {
            (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            _ => compare_text(a, b),
        });
        (v, blanks, truncated)
    }

    /// (visible data rows, total data rows) of a filter target.
    pub fn filter_counts(&self, sheet: usize, target: FilterTarget) -> (u64, u64) {
        let Some((range, _)) = self.filter_spec(sheet, target) else { return (0, 0) };
        let total = (range.end.row - range.start.row) as u64;
        let f = &self.sheets[sheet].fmt;
        let hidden = (range.start.row + 1..=range.end.row).filter(|r| f.filtered.get(*r)).count() as u64;
        (total - hidden, total)
    }

    /// Sort the data rows of a filter target by one of its columns.
    pub fn sort_filter_target(&mut self, sheet: usize, target: FilterTarget, col: u32, ascending: bool) {
        if let Some((range, _)) = self.filter_spec(sheet, target) {
            let range = if target == FilterTarget::AutoFilter { self.extend_down(sheet, range) } else { range };
            if range.end.row > range.start.row {
                self.sort_rows(sheet, range.start.row + 1, range.end.row, col, ascending);
            }
        }
    }

    // ------------------------------------------------------------- tables

    pub fn table_names(&self) -> Vec<String> {
        self.sheets.iter().flat_map(|s| s.fmt.tables.iter().map(|t| t.name.clone())).collect()
    }

    /// Format a range as a table. Without headers, a header row is inserted
    /// above it (`Column1`, `Column2`, …). Returns the table index.
    pub fn create_table(&mut self, sheet: usize, range: CellRange, has_headers: bool, style: TableStyle) -> Result<usize, String> {
        let mut range = if range.is_single() { self.current_region(sheet, range.start) } else { self.clip_to_used(sheet, range) };
        let f = &self.sheets[sheet].fmt;
        if f.tables.iter().any(|t| t.range.intersects(&range)) {
            return Err("A table can't overlap another table.".into());
        }
        if f.merges.iter().any(|m| m.intersects(&range)) {
            return Err("A table can't contain merged cells — unmerge them first.".into());
        }
        let names = self.table_names();
        let mut k = names.len() + 1;
        while names.iter().any(|n| n.eq_ignore_ascii_case(&format!("Table{k}"))) {
            k += 1;
        }
        self.begin_group();
        if !has_headers {
            self.insert_rows(sheet, range.start.row, 1);
            range = CellRange::new(range.start, CellPos::new(range.end.row + 1, range.end.col));
        }
        // Headers must be present and unique.
        let mut seen = std::collections::HashSet::new();
        let mut fixes = Vec::new();
        for (i, c) in (range.start.col..=range.end.col).enumerate() {
            let p = CellPos::new(range.start.row, c);
            let mut h = self.display(sheet, p).text.into_owned();
            if h.is_empty() || !seen.insert(h.to_lowercase()) {
                let mut n = i + 1;
                h = format!("Column{n}");
                while !seen.insert(h.to_lowercase()) {
                    n += 1;
                    h = format!("Column{n}");
                }
                fixes.push((p, h));
            }
        }
        self.set_cells(sheet, fixes);
        let mut f = (*self.sheets[sheet].fmt).clone();
        if f.autofilter.as_ref().is_some_and(|a| a.range.intersects(&range)) {
            f.autofilter = None;
        }
        let mut t = Table::new(format!("Table{k}"), range);
        t.style = style;
        f.tables.push(t);
        let idx = f.tables.len() - 1;
        self.commit_format(sheet, f);
        self.end_group();
        Ok(idx)
    }

    /// Change a table's options (style, banding, filter buttons, name…).
    pub fn update_table(&mut self, sheet: usize, idx: usize, change: impl FnOnce(&mut Table)) {
        let mut f = (*self.sheets[sheet].fmt).clone();
        let Some(t) = f.tables.get_mut(idx) else { return };
        change(t);
        self.commit_format(sheet, f);
    }

    pub fn remove_table(&mut self, sheet: usize, idx: usize) {
        let mut f = (*self.sheets[sheet].fmt).clone();
        if idx < f.tables.len() {
            f.tables.remove(idx);
            self.commit_format(sheet, f);
        }
    }

    /// Add/remove a table's total row (label in the first column, a
    /// SUBTOTAL in each numeric column).
    pub fn set_table_total_row(&mut self, sheet: usize, idx: usize, on: bool) {
        let Some(t) = self.sheets[sheet].fmt.tables.get(idx).cloned() else { return };
        if t.total_row == on {
            return;
        }
        self.begin_group();
        if on {
            let row = t.range.end.row + 1;
            if (t.range.start.col..=t.range.end.col).any(|c| !self.raw(sheet, CellPos::new(row, c)).is_empty()) {
                self.insert_rows(sheet, row, 1);
            }
            let mut cells = vec![(CellPos::new(row, t.range.start.col), "Total".to_string())];
            for c in t.range.start.col + 1..=t.range.end.col {
                let numeric = (t.range.start.row + 1..=t.range.end.row)
                    .any(|r| parse_number(&self.display(sheet, CellPos::new(r, c)).text).is_some());
                if numeric {
                    let a = CellPos::new(t.range.start.row + 1, c).to_a1();
                    let b = CellPos::new(t.range.end.row, c).to_a1();
                    cells.push((CellPos::new(row, c), format!("=SUBTOTAL(109,{a}:{b})")));
                }
            }
            self.set_cells(sheet, cells);
            self.update_table(sheet, idx, |t| {
                t.range.end.row = row;
                t.total_row = true;
            });
        } else {
            let row = t.range.end.row;
            let clears: Vec<(CellPos, String)> =
                (t.range.start.col..=t.range.end.col).map(|c| (CellPos::new(row, c), String::new())).collect();
            self.set_cells(sheet, clears);
            self.update_table(sheet, idx, |t| {
                t.range.end.row -= 1;
                t.total_row = false;
            });
        }
        self.end_group();
    }

    // ------------------------------------------------------------- pivots

    /// Field (column header) names of a pivot's source.
    pub fn pivot_fields(&self, def: &PivotDef) -> Vec<String> {
        let Some(s) = self.sheet_index(&def.source_sheet) else { return vec![] };
        (def.source.start.col..=def.source.end.col)
            .map(|c| {
                let t = self.display(s, CellPos::new(def.source.start.row, c)).text.into_owned();
                if t.is_empty() {
                    format!("Column{}", c - def.source.start.col + 1)
                } else {
                    t
                }
            })
            .collect()
    }

    /// Distinct values of a pivot source field (for report filters).
    pub fn pivot_field_values(&self, def: &PivotDef, field: u32, limit: usize) -> Vec<String> {
        let Some(s) = self.sheet_index(&def.source_sheet) else { return vec![] };
        let mut seen = std::collections::BTreeSet::new();
        for r in def.source.start.row + 1..=def.source.end.row {
            let t = self.display(s, CellPos::new(r, def.source.start.col + field)).text.into_owned();
            seen.insert(if t.is_empty() { "(blank)".to_string() } else { t });
            if seen.len() >= limit {
                break;
            }
        }
        seen.into_iter().collect()
    }

    /// Create a pivot table from `source` (header row first). With no
    /// destination, a new sheet is added. Returns (sheet, pivot index).
    pub fn create_pivot(&mut self, src_sheet: usize, source: CellRange, dest: Option<(usize, CellPos)>) -> Result<(usize, usize), String> {
        let source = if source.is_single() { self.current_region(src_sheet, source.start) } else { self.clip_to_used(src_sheet, source) };
        if source.rows() < 2 {
            return Err("A pivot table needs a header row and at least one row of data.".into());
        }
        self.begin_group();
        let (sheet, anchor) = match dest {
            Some(d) => d,
            None => {
                let s = self.add_sheet();
                let mut k = 1;
                while self.sheet_index(&format!("Pivot{k}")).is_some() {
                    k += 1;
                }
                let _ = self.rename_sheet(s, &format!("Pivot{k}"));
                (s, CellPos::new(2, 0))
            }
        };
        let n = self.sheets.iter().map(|s| s.fmt.pivots.len()).sum::<usize>() + 1;
        let def = PivotDef::new(format!("PivotTable{n}"), self.sheets[src_sheet].name.clone(), source, anchor);
        let mut f = (*self.sheets[sheet].fmt).clone();
        f.pivots.push(def);
        let idx = f.pivots.len() - 1;
        self.commit_format(sheet, f);
        self.refresh_pivot(sheet, idx);
        self.end_group();
        Ok((sheet, idx))
    }

    /// Change a pivot's layout and recompute it (one undo step).
    pub fn update_pivot(&mut self, sheet: usize, idx: usize, change: impl FnOnce(&mut PivotDef)) {
        let mut f = (*self.sheets[sheet].fmt).clone();
        let Some(p) = f.pivots.get_mut(idx) else { return };
        change(p);
        self.begin_group();
        self.commit_format(sheet, f);
        self.refresh_pivot(sheet, idx);
        self.end_group();
    }

    /// Recompute a pivot from its source and rewrite its output cells.
    pub fn refresh_pivot(&mut self, sheet: usize, idx: usize) {
        let Some(def) = self.sheets[sheet].fmt.pivots.get(idx).cloned() else { return };
        let Some(src) = self.sheet_index(&def.source_sheet) else { return };
        let out = pivot::compute(&def, |p| self.display(src, p).text, |p| self.value(src, p));
        let names = self.pivot_fields(&def);

        let mut grid: Vec<Vec<String>> = Vec::new();
        for (fld, allowed) in &def.filters {
            let label = match allowed.len() {
                0 => "(All)".to_string(),
                1 => allowed.iter().next().cloned().unwrap_or_default(),
                _ => "(Multiple Items)".to_string(),
            };
            grid.push(vec![names.get(*fld as usize).cloned().unwrap_or_default(), label]);
        }
        if !def.filters.is_empty() {
            grid.push(vec![]);
        }
        let top = grid.len();
        let empty_layout = def.rows.is_empty() && def.cols.is_empty() && def.values.is_empty();
        if empty_layout {
            grid.push(vec![def.name.clone()]);
            grid.push(vec!["Choose fields from the PivotTable Fields pane to build the report.".into()]);
        } else {
            grid.extend(out.cells.iter().cloned());
        }
        let width = grid.iter().map(Vec::len).max().unwrap_or(1).max(1) as u32;
        let a = def.anchor;
        let extent = CellRange::new(a, CellPos::new(a.row + grid.len().max(1) as u32 - 1, a.col + width - 1));

        let mut cells: Vec<(CellPos, String)> = Vec::new();
        if let Some(old) = def.extent {
            for r in old.start.row..=old.end.row {
                for c in old.start.col..=old.end.col {
                    let p = CellPos::new(r, c);
                    if !extent.contains(p) && !self.raw(sheet, p).is_empty() {
                        cells.push((p, String::new()));
                    }
                }
            }
        }
        for (i, row) in grid.iter().enumerate() {
            for j in 0..width as usize {
                cells.push((CellPos::new(a.row + i as u32, a.col + j as u32), row.get(j).cloned().unwrap_or_default()));
            }
        }
        self.begin_group();
        self.set_cells(sheet, cells);
        let header_rows = if empty_layout { 0 } else { out.header_rows };
        let total_row = if empty_layout { None } else { out.total_row };
        self.edit_format(sheet, |f, st| {
            if let Some(old) = def.extent {
                f.cells.retain(|p, _| !old.contains(*p));
            }
            let head = st.intern(crate::style::CellStyle {
                bold: true,
                fill: Some(Rgb(0xDD, 0xEB, 0xF7)),
                border_bottom: Some((BorderLine::Thin, Rgb(0x9B, 0xC2, 0xE6))),
                ..Default::default()
            });
            let total = st.intern(crate::style::CellStyle {
                bold: true,
                fill: Some(Rgb(0xDD, 0xEB, 0xF7)),
                border_top: Some((BorderLine::Thin, Rgb(0x9B, 0xC2, 0xE6))),
                ..Default::default()
            });
            let bold = st.intern(crate::style::CellStyle { bold: true, ..Default::default() });
            for i in 0..top.saturating_sub(1) {
                f.cells.insert(CellPos::new(a.row + i as u32, a.col), bold);
            }
            if empty_layout {
                f.cells.insert(CellPos::new(a.row + top as u32, a.col), bold);
            }
            for i in 0..header_rows {
                for j in 0..width {
                    f.cells.insert(CellPos::new(a.row + (top + i) as u32, a.col + j), head);
                }
            }
            if let Some(t) = total_row {
                for j in 0..width {
                    f.cells.insert(CellPos::new(a.row + (top + t) as u32, a.col + j), total);
                }
            }
            if let Some(p) = f.pivots.get_mut(idx) {
                p.extent = Some(extent);
            }
            for j in 0..width {
                f.col_widths.entry(a.col + j).or_insert(if j == 0 { 130.0 } else { 110.0 });
            }
        });
        self.end_group();
    }

    pub fn remove_pivot(&mut self, sheet: usize, idx: usize) {
        let Some(def) = self.sheets[sheet].fmt.pivots.get(idx).cloned() else { return };
        self.begin_group();
        if let Some(e) = def.extent {
            self.clear_range(sheet, e);
        }
        self.edit_format(sheet, |f, _| {
            if let Some(e) = def.extent {
                f.cells.retain(|p, _| !e.contains(*p));
            }
            f.pivots.remove(idx);
        });
        self.end_group();
    }
}

/// Excel-style column header name, used in UI labels.
pub fn column_label(c: u32) -> String {
    col_name(c)
}
