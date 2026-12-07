//! Workbook: sheets + computed values + undo/redo.
//!
//! Every mutation goes through a transaction of reversible `Op`s, so undo is
//! exact — including the shape of ragged CSV rows.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

use crate::address::{CellPos, CellRange};
use crate::date;
use crate::format::SheetFormat;
use crate::formula::{self, Axis, Evaluator, Expr};
use crate::sheet::{is_formula, PackedRow, Sheet};
use crate::style::{CellStyle, Rgb, StyleTable};
use crate::value::{compare, interpret_literal, parse_number, ErrorKind, Value};

#[derive(Clone, Debug)]
pub(crate) enum Op {
    Set {
        sheet: usize,
        pos: CellPos,
        old: String,
        new: String,
        shape: (usize, usize),
    },
    InsertRows {
        sheet: usize,
        at: usize,
        rows: Vec<PackedRow>,
    },
    RemoveRows {
        sheet: usize,
        at: usize,
        n: usize,
        rows: Vec<PackedRow>,
    },
    InsertCols {
        sheet: usize,
        at: usize,
        n: usize,
    },
    RemoveCols {
        sheet: usize,
        at: usize,
        n: usize,
        data: Vec<(u32, Vec<(String, bool)>)>,
    },
    ReplaceRows {
        sheet: usize,
        start: usize,
        old: Vec<PackedRow>,
        new: Vec<PackedRow>,
    },
    AddSheet {
        index: usize,
        sheet: Box<Sheet>,
    },
    RemoveSheet {
        index: usize,
        sheet: Box<Sheet>,
    },
    RenameSheet {
        index: usize,
        old: String,
        new: String,
    },
    /// Whole-sheet formatting snapshot (styles, sizes, filters, tables, pivots…).
    Format {
        sheet: usize,
        before: Arc<SheetFormat>,
        after: Arc<SheetFormat>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellKind {
    Empty,
    Number,
    Text,
    Bool,
    Error,
}

/// What the grid needs to draw a cell.
pub struct CellDisplay<'a> {
    pub text: Cow<'a, str>,
    pub kind: CellKind,
    pub is_formula: bool,
    /// Colour from a number format section such as `[Red]`.
    pub color: Option<Rgb>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SelectionStats {
    pub count: u64,
    pub numeric_count: u64,
    pub sum: f64,
}

#[derive(Clone, Debug, Default)]
pub struct FindOptions {
    pub match_case: bool,
    pub whole_cell: bool,
}

struct Txn {
    id: u64,
    ops: Vec<Op>,
}

pub struct Workbook {
    pub(crate) sheets: Vec<Sheet>,
    pub(crate) values: HashMap<(usize, CellPos), Value>,
    undo: Vec<Txn>,
    redo: Vec<Txn>,
    next_txn: u64,
    saved_txn: u64,
    /// Ops collected while a group is open (one undo step for a compound command).
    group: Option<Vec<Op>>,
    group_depth: u32,
    /// All cell styles used in the workbook.
    pub styles: StyleTable,
    /// Increments on every change; UIs use it to invalidate caches.
    pub revision: u64,
}

impl Default for Workbook {
    fn default() -> Self {
        Self::new()
    }
}

impl Workbook {
    pub fn new() -> Self {
        Self::from_sheets(vec![Sheet::new("Sheet1")])
    }

    pub fn from_sheets(sheets: Vec<Sheet>) -> Self {
        let sheets = if sheets.is_empty() { vec![Sheet::new("Sheet1")] } else { sheets };
        let mut wb = Self {
            sheets,
            values: HashMap::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            next_txn: 1,
            saved_txn: 0,
            group: None,
            group_depth: 0,
            styles: StyleTable::default(),
            revision: 0,
        };
        wb.recalc();
        wb
    }

    // ------------------------------------------------------------------ reads

    pub fn sheets(&self) -> &[Sheet] {
        &self.sheets
    }

    pub fn sheet(&self, i: usize) -> &Sheet {
        &self.sheets[i]
    }

    pub fn sheet_count(&self) -> usize {
        self.sheets.len()
    }

    pub fn raw(&self, sheet: usize, pos: CellPos) -> &str {
        self.sheets[sheet].raw(pos)
    }

    pub fn value(&self, sheet: usize, pos: CellPos) -> Value {
        if is_formula(self.raw(sheet, pos)) {
            self.values.get(&(sheet, pos)).cloned().unwrap_or(Value::Empty)
        } else {
            interpret_literal(self.raw(sheet, pos))
        }
    }

    pub fn style_id(&self, sheet: usize, pos: CellPos) -> u32 {
        self.sheets[sheet].fmt.style_id(pos)
    }

    pub fn style(&self, sheet: usize, pos: CellPos) -> &CellStyle {
        self.styles.get(self.style_id(sheet, pos))
    }

    /// The cell as it should be shown: number formats applied, the stored
    /// text untouched.
    pub fn display(&self, sheet: usize, pos: CellPos) -> CellDisplay<'_> {
        let raw = self.raw(sheet, pos);
        if raw.is_empty() {
            return CellDisplay { text: Cow::Borrowed(""), kind: CellKind::Empty, is_formula: false, color: None };
        }
        let formula = is_formula(raw);
        if let Some(nf) = self.styles.num_format(self.style_id(sheet, pos)) {
            if !nf.is_text_only() || formula {
                let v = self.value(sheet, pos);
                let v = match v {
                    Value::Text(ref t) if nf.is_date() => date::parse_iso(t).map(Value::Date).unwrap_or(v),
                    other => other,
                };
                if let Some((text, color)) = nf.format(&v) {
                    let kind = if matches!(v, Value::Text(_)) { CellKind::Text } else { kind_of(&v) };
                    return CellDisplay { text: Cow::Owned(text), kind, is_formula: formula, color };
                }
            }
        }
        if formula {
            let v = self.values.get(&(sheet, pos)).cloned().unwrap_or(Value::Empty);
            return CellDisplay { text: Cow::Owned(v.display()), kind: kind_of(&v), is_formula: true, color: None };
        }
        // Literals are shown exactly as stored. Only the alignment hint is derived.
        let kind = if parse_number(raw).is_some() {
            CellKind::Number
        } else if raw.eq_ignore_ascii_case("true") || raw.eq_ignore_ascii_case("false") {
            CellKind::Bool
        } else {
            CellKind::Text
        };
        CellDisplay { text: Cow::Borrowed(raw), kind, is_formula: false, color: None }
    }

    pub fn is_dirty(&self) -> bool {
        self.undo.last().map_or(0, |t| t.id) != self.saved_txn
    }

    pub fn mark_saved(&mut self) {
        self.saved_txn = self.undo.last().map_or(0, |t| t.id);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn has_formulas(&self) -> bool {
        self.sheets.iter().any(|s| !s.formulas().is_empty())
    }

    pub fn memory_bytes(&self) -> usize {
        self.sheets.iter().map(Sheet::memory_bytes).sum()
    }

    pub fn sheet_index(&self, name: &str) -> Option<usize> {
        self.sheets.iter().position(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// Count / numeric count / sum over a range (for the status bar).
    pub fn stats(&self, sheet: usize, range: CellRange) -> SelectionStats {
        let mut st = SelectionStats::default();
        let rows = self.sheets[sheet].rows();
        let rmax = (range.end.row as usize).min(rows.len().saturating_sub(1));
        if rows.is_empty() || range.start.row as usize > rmax {
            return st;
        }
        let fmt = &self.sheets[sheet].fmt;
        for (r, row) in rows.iter().enumerate().take(rmax + 1).skip(range.start.row as usize) {
            if fmt.is_row_hidden(r as u32) {
                continue;
            }
            for (c, (raw, _)) in row.iter().enumerate().skip(range.start.col as usize) {
                if c > range.end.col as usize {
                    break;
                }
                if raw.is_empty() {
                    continue;
                }
                st.count += 1;
                let n = if is_formula(raw) {
                    match self.values.get(&(sheet, CellPos::new(r as u32, c as u32))) {
                        Some(Value::Number(n) | Value::Date(n)) => Some(*n),
                        _ => None,
                    }
                } else {
                    parse_number(raw)
                };
                if let Some(n) = n {
                    st.numeric_count += 1;
                    st.sum += n;
                }
            }
        }
        st
    }

    /// Last non-empty cell in a direction from `from` (Ctrl+Arrow semantics).
    pub fn jump(&self, sheet: usize, from: CellPos, drow: i64, dcol: i64, max_row: u32, max_col: u32) -> CellPos {
        let filled = |p: CellPos| !self.raw(sheet, p).is_empty();
        let step = |p: CellPos| -> Option<CellPos> {
            let r = p.row as i64 + drow;
            let c = p.col as i64 + dcol;
            (r >= 0 && c >= 0 && r <= max_row as i64 && c <= max_col as i64).then(|| CellPos::new(r as u32, c as u32))
        };
        let Some(next) = step(from) else { return from };
        let mut cur;
        if filled(from) && filled(next) {
            // Run to the end of this block.
            cur = next;
            while let Some(n) = step(cur) {
                if !filled(n) {
                    break;
                }
                cur = n;
            }
            return cur;
        }
        // Skip blanks to the next filled cell (or the edge).
        cur = next;
        while !filled(cur) {
            match step(cur) {
                Some(n) => cur = n,
                None => return cur,
            }
        }
        cur
    }

    // ------------------------------------------------------------ transactions

    pub(crate) fn commit(&mut self, ops: Vec<Op>) {
        if ops.is_empty() {
            return;
        }
        if let Some(g) = &mut self.group {
            g.extend(ops);
            self.changed();
            return;
        }
        let id = self.next_txn;
        self.next_txn += 1;
        self.undo.push(Txn { id, ops });
        self.redo.clear();
        self.changed();
    }

    fn changed(&mut self) {
        self.revision += 1;
        self.recalc();
    }

    /// Start collecting changes into one undo step (nestable via `end_group`).
    pub fn begin_group(&mut self) {
        self.group_depth += 1;
        if self.group.is_none() {
            self.group = Some(Vec::new());
        }
    }

    pub fn end_group(&mut self) {
        self.group_depth = self.group_depth.saturating_sub(1);
        if self.group_depth > 0 {
            return;
        }
        if let Some(ops) = self.group.take() {
            if !ops.is_empty() {
                let id = self.next_txn;
                self.next_txn += 1;
                self.undo.push(Txn { id, ops });
                self.redo.clear();
            }
        }
    }

    /// Change a sheet's formatting as one reversible step.
    pub(crate) fn edit_format<R>(&mut self, sheet: usize, f: impl FnOnce(&mut SheetFormat, &mut StyleTable) -> R) -> R {
        let before = self.sheets[sheet].fmt.clone();
        let r = f(Arc::make_mut(&mut self.sheets[sheet].fmt), &mut self.styles);
        let after = self.sheets[sheet].fmt.clone();
        self.commit(vec![Op::Format { sheet, before, after }]);
        r
    }

    pub fn undo(&mut self) -> bool {
        if self.group.is_some() {
            self.group_depth = 1;
            self.end_group();
        }
        let Some(txn) = self.undo.pop() else { return false };
        for op in txn.ops.iter().rev() {
            self.apply_backward(op);
        }
        self.redo.push(txn);
        self.changed();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(txn) = self.redo.pop() else { return false };
        for op in &txn.ops {
            self.apply_forward(op);
        }
        self.undo.push(txn);
        self.changed();
        true
    }

    fn apply_forward(&mut self, op: &Op) {
        match op {
            Op::Set { sheet, pos, new, .. } => {
                self.sheets[*sheet].set_raw(*pos, new);
            }
            Op::InsertRows { sheet, at, rows } => self.sheets[*sheet].insert_rows(*at, rows.clone()),
            Op::RemoveRows { sheet, at, n, .. } => {
                self.sheets[*sheet].remove_rows(*at, *n);
            }
            Op::InsertCols { sheet, at, n } => self.sheets[*sheet].insert_cols(*at, &[], *n),
            Op::RemoveCols { sheet, at, n, .. } => {
                self.sheets[*sheet].remove_cols(*at, *n);
            }
            Op::ReplaceRows { sheet, start, new, .. } => {
                self.sheets[*sheet].replace_rows(*start, new.clone());
            }
            Op::AddSheet { index, sheet } => self.sheets.insert(*index, (**sheet).clone()),
            Op::RemoveSheet { index, .. } => {
                self.sheets.remove(*index);
            }
            Op::RenameSheet { index, new, .. } => self.sheets[*index].name = new.clone(),
            Op::Format { sheet, after, .. } => self.sheets[*sheet].fmt = after.clone(),
        }
    }

    fn apply_backward(&mut self, op: &Op) {
        match op {
            Op::Set { sheet, pos, old, shape, .. } => {
                let sh = &mut self.sheets[*sheet];
                sh.set_raw(*pos, old);
                sh.restore_shape(pos.row, *shape);
            }
            Op::InsertRows { sheet, at, rows } => {
                self.sheets[*sheet].remove_rows(*at, rows.len());
            }
            Op::RemoveRows { sheet, at, rows, .. } => self.sheets[*sheet].insert_rows(*at, rows.clone()),
            Op::InsertCols { sheet, at, n } => {
                self.sheets[*sheet].remove_cols(*at, *n);
            }
            Op::RemoveCols { sheet, at, n, data } => self.sheets[*sheet].insert_cols(*at, data, *n),
            Op::ReplaceRows { sheet, start, old, .. } => {
                self.sheets[*sheet].replace_rows(*start, old.clone());
            }
            Op::AddSheet { index, .. } => {
                self.sheets.remove(*index);
            }
            Op::RemoveSheet { index, sheet } => self.sheets.insert(*index, (**sheet).clone()),
            Op::RenameSheet { index, old, .. } => self.sheets[*index].name = old.clone(),
            Op::Format { sheet, before, .. } => self.sheets[*sheet].fmt = before.clone(),
        }
    }

    /// Apply a Set immediately and return the op describing it.
    fn do_set(&mut self, sheet: usize, pos: CellPos, text: &str) -> Option<Op> {
        let sh = &mut self.sheets[sheet];
        if sh.raw(pos) == text {
            return None;
        }
        let shape = sh.shape_at(pos.row);
        let old = sh.set_raw(pos, text);
        Some(Op::Set { sheet, pos, old, new: text.to_string(), shape })
    }

    // ----------------------------------------------------------------- edits

    pub fn set_cell(&mut self, sheet: usize, pos: CellPos, text: &str) {
        let mut ops: Vec<Op> = self.do_set(sheet, pos, text).into_iter().collect();
        // Typing directly below a table extends it, like a spreadsheet does.
        if !ops.is_empty() && !text.is_empty() {
            let fmt = &self.sheets[sheet].fmt;
            if let Some(i) = fmt
                .tables
                .iter()
                .position(|t| !t.total_row && pos.row == t.range.end.row + 1 && pos.col >= t.range.start.col && pos.col <= t.range.end.col)
            {
                let before = fmt.clone();
                Arc::make_mut(&mut self.sheets[sheet].fmt).tables[i].range.end.row += 1;
                ops.push(Op::Format { sheet, before, after: self.sheets[sheet].fmt.clone() });
            }
        }
        self.commit(ops);
    }

    /// Set many cells as one undoable step.
    pub fn set_cells<S: AsRef<str>>(&mut self, sheet: usize, cells: impl IntoIterator<Item = (CellPos, S)>) {
        let mut ops = Vec::new();
        for (pos, text) in cells {
            ops.extend(self.do_set(sheet, pos, text.as_ref()));
        }
        self.commit(ops);
    }

    pub fn clear_range(&mut self, sheet: usize, range: CellRange) {
        let rows = self.sheets[sheet].rows();
        let mut targets = Vec::new();
        let rmax = (range.end.row as usize).min(rows.len().saturating_sub(1));
        if !rows.is_empty() && range.start.row as usize <= rmax {
            for (r, row) in rows.iter().enumerate().take(rmax + 1).skip(range.start.row as usize) {
                for (c, (raw, _)) in row.iter().enumerate().skip(range.start.col as usize) {
                    if c > range.end.col as usize {
                        break;
                    }
                    if !raw.is_empty() {
                        targets.push(CellPos::new(r as u32, c as u32));
                    }
                }
            }
        }
        self.set_cells(sheet, targets.into_iter().map(|p| (p, "")));
    }

    /// Paste a block of raw texts at `at`. If `origin` is given (copy within
    /// rxcel), relative references in formulas are shifted like a spreadsheet.
    pub fn paste(&mut self, sheet: usize, at: CellPos, block: &[Vec<String>], origin: Option<CellPos>) {
        let mut cells = Vec::new();
        for (i, row) in block.iter().enumerate() {
            for (j, text) in row.iter().enumerate() {
                let dst = CellPos::new(at.row + i as u32, at.col + j as u32);
                let text = match origin {
                    Some(o) if is_formula(text) => {
                        shift_formula_text(text, dst.row as i64 - (o.row as i64 + i as i64), dst.col as i64 - (o.col as i64 + j as i64))
                    }
                    _ => text.clone(),
                };
                cells.push((dst, text));
            }
        }
        self.set_cells(sheet, cells);
    }

    /// Ctrl+D / Ctrl+R: copy the first row (or column) of the range across it.
    pub fn fill(&mut self, sheet: usize, range: CellRange, down: bool) {
        let mut cells = Vec::new();
        if down {
            for c in range.start.col..=range.end.col {
                let src = CellPos::new(range.start.row, c);
                let text = self.raw(sheet, src).to_string();
                for r in range.start.row + 1..=range.end.row {
                    cells.push((
                        CellPos::new(r, c),
                        if is_formula(&text) { shift_formula_text(&text, (r - src.row) as i64, 0) } else { text.clone() },
                    ));
                }
            }
        } else {
            for r in range.start.row..=range.end.row {
                let src = CellPos::new(r, range.start.col);
                let text = self.raw(sheet, src).to_string();
                for c in range.start.col + 1..=range.end.col {
                    cells.push((
                        CellPos::new(r, c),
                        if is_formula(&text) { shift_formula_text(&text, 0, (c - src.col) as i64) } else { text.clone() },
                    ));
                }
            }
        }
        self.set_cells(sheet, cells);
    }

    /// Fill-handle drag: extend `src` to cover `dst` (which contains `src` and
    /// extends it down or right). Numbers with a constant step continue as a
    /// series (1,2 -> 3,4); everything else repeats, with formulas shifted.
    pub fn fill_range(&mut self, sheet: usize, src: CellRange, dst: CellRange) {
        let down = dst.end.row > src.end.row;
        let (src_len, lanes) = if down { (src.rows(), src.start.col..=src.end.col) } else { (src.cols(), src.start.row..=src.end.row) };
        let mut cells = Vec::new();
        for lane in lanes {
            let at =
                |k: u64| if down { CellPos::new(src.start.row + k as u32, lane) } else { CellPos::new(lane, src.start.col + k as u32) };
            let texts: Vec<String> = (0..src_len).map(|k| self.raw(sheet, at(k)).to_string()).collect();
            let nums: Vec<f64> = texts.iter().filter_map(|t| crate::value::is_canonical_number(t)).collect();
            let step = (nums.len() == texts.len() && nums.len() >= 2)
                .then(|| nums[1] - nums[0])
                .filter(|s| nums.windows(2).all(|w| ((w[1] - w[0]) - s).abs() < 1e-9));
            let end = if down { dst.end.row - src.start.row } else { dst.end.col - src.start.col } as u64;
            for k in src_len..=end {
                let dstp = at(k);
                let text = match step {
                    Some(s) => crate::value::format_number(nums[nums.len() - 1] + s * (k - src_len + 1) as f64),
                    None => {
                        let srck = k % src_len;
                        let t = &texts[srck as usize];
                        if is_formula(t) {
                            let d = (k - srck) as i64;
                            if down {
                                shift_formula_text(t, d, 0)
                            } else {
                                shift_formula_text(t, 0, d)
                            }
                        } else {
                            t.clone()
                        }
                    }
                };
                cells.push((dstp, text));
            }
        }
        self.set_cells(sheet, cells);
    }

    /// Rewrite formulas everywhere for a structural change; returns the Set ops.
    fn adjust_refs(&mut self, target: usize, axis: Axis, at: u32, delta: i64) -> Vec<Op> {
        let target_name = self.sheets[target].name.clone();
        let mut edits = Vec::new();
        for (si, sh) in self.sheets.iter().enumerate() {
            for (pos, f) in sh.formulas() {
                let mut e = f.expr.clone();
                if formula::adjust_for_structure(&mut e, &sh.name, &target_name, axis, at, delta) {
                    edits.push((si, *pos, e.to_formula()));
                }
            }
        }
        edits.into_iter().filter_map(|(si, pos, text)| self.do_set(si, pos, &text)).collect()
    }

    pub fn insert_rows(&mut self, sheet: usize, at: u32, n: u32) {
        let mut ops = self.adjust_refs(sheet, Axis::Row, at, n as i64);
        let rows = vec![PackedRow::default(); n as usize];
        self.sheets[sheet].insert_rows(at as usize, rows.clone());
        ops.push(Op::InsertRows { sheet, at: at as usize, rows });
        let before = self.sheets[sheet].fmt.clone();
        Arc::make_mut(&mut self.sheets[sheet].fmt).shift(Axis::Row, at, n as i64);
        ops.push(Op::Format { sheet, before, after: self.sheets[sheet].fmt.clone() });
        self.commit(ops);
    }

    pub fn delete_rows(&mut self, sheet: usize, at: u32, n: u32) {
        let mut ops = self.adjust_refs(sheet, Axis::Row, at, -(n as i64));
        let rows = self.sheets[sheet].remove_rows(at as usize, n as usize);
        ops.push(Op::RemoveRows { sheet, at: at as usize, n: n as usize, rows });
        let before = self.sheets[sheet].fmt.clone();
        Arc::make_mut(&mut self.sheets[sheet].fmt).shift(Axis::Row, at, -(n as i64));
        ops.push(Op::Format { sheet, before, after: self.sheets[sheet].fmt.clone() });
        self.commit(ops);
    }

    pub fn insert_cols(&mut self, sheet: usize, at: u32, n: u32) {
        let mut ops = self.adjust_refs(sheet, Axis::Col, at, n as i64);
        self.sheets[sheet].insert_cols(at as usize, &[], n as usize);
        ops.push(Op::InsertCols { sheet, at: at as usize, n: n as usize });
        let before = self.sheets[sheet].fmt.clone();
        Arc::make_mut(&mut self.sheets[sheet].fmt).shift(Axis::Col, at, n as i64);
        ops.push(Op::Format { sheet, before, after: self.sheets[sheet].fmt.clone() });
        self.commit(ops);
    }

    pub fn delete_cols(&mut self, sheet: usize, at: u32, n: u32) {
        let mut ops = self.adjust_refs(sheet, Axis::Col, at, -(n as i64));
        let data = self.sheets[sheet].remove_cols(at as usize, n as usize);
        ops.push(Op::RemoveCols { sheet, at: at as usize, n: n as usize, data });
        let before = self.sheets[sheet].fmt.clone();
        Arc::make_mut(&mut self.sheets[sheet].fmt).shift(Axis::Col, at, -(n as i64));
        ops.push(Op::Format { sheet, before, after: self.sheets[sheet].fmt.clone() });
        self.commit(ops);
    }

    /// Sort whole rows `rows` (inclusive) by the value in `key_col`.
    /// Blanks always sort last; ties keep their order (stable).
    pub fn sort_rows(&mut self, sheet: usize, first_row: u32, last_row: u32, key_col: u32, ascending: bool) {
        let sh = &self.sheets[sheet];
        let last = (last_row as usize).min(sh.row_count().saturating_sub(1));
        if sh.row_count() == 0 || first_row as usize >= last {
            return;
        }
        let mut keyed: Vec<(usize, Value)> =
            (first_row as usize..=last).map(|r| (r, self.value(sheet, CellPos::new(r as u32, key_col)))).collect();
        keyed.sort_by(|(_, a), (_, b)| match (matches!(a, Value::Empty), matches!(b, Value::Empty)) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            _ if ascending => compare(a, b),
            _ => compare(b, a),
        });
        if keyed.iter().enumerate().all(|(i, (r, _))| *r == first_row as usize + i) {
            return;
        }
        let rows = sh.rows();
        let new_rows: Vec<PackedRow> = keyed
            .iter()
            .enumerate()
            .map(|(i, (old_r, _))| {
                let dst = first_row as i64 + i as i64;
                let delta = dst - *old_r as i64;
                let row = &rows[*old_r];
                if delta == 0 || !row.iter().any(|(s, _)| is_formula(s)) {
                    return row.clone();
                }
                let fields: Vec<(String, bool)> =
                    row.iter().map(|(s, q)| (if is_formula(s) { shift_formula_text(s, delta, 0) } else { s.to_string() }, q)).collect();
                PackedRow::from_fields(fields.iter().map(|(s, q)| (s.as_str(), *q)))
            })
            .collect();
        let order: Vec<usize> = keyed.iter().map(|(r, _)| *r).collect();
        let old = self.sheets[sheet].replace_rows(first_row as usize, new_rows.clone());
        let before = self.sheets[sheet].fmt.clone();
        {
            // Cell formatting and row heights travel with their rows.
            let f = Arc::make_mut(&mut self.sheets[sheet].fmt);
            let dest: HashMap<u32, u32> = order.iter().enumerate().map(|(i, old_r)| (*old_r as u32, first_row + i as u32)).collect();
            let move_row = |r: u32| dest.get(&r).copied().unwrap_or(r);
            f.cells = f.cells.iter().map(|(p, v)| (CellPos::new(move_row(p.row), p.col), *v)).collect();
            f.row_styles = f.row_styles.iter().map(|(r, v)| (move_row(*r), *v)).collect();
            f.row_heights = f.row_heights.iter().map(|(r, v)| (move_row(*r), *v)).collect();
        }
        let after = self.sheets[sheet].fmt.clone();
        self.commit(vec![Op::ReplaceRows { sheet, start: first_row as usize, old, new: new_rows }, Op::Format { sheet, before, after }]);
        self.reapply_filters(sheet);
    }

    /// Set column widths without an undo step (view-only, e.g. auto-fit on open
    /// or live while dragging; the UI records the final width with `set_col_widths`).
    pub fn col_widths_mut(&mut self, sheet: usize) -> &mut std::collections::BTreeMap<u32, f32> {
        &mut self.sheets[sheet].fmt_mut().col_widths
    }

    /// Same for row heights.
    pub fn row_heights_mut(&mut self, sheet: usize) -> &mut std::collections::BTreeMap<u32, f32> {
        &mut self.sheets[sheet].fmt_mut().row_heights
    }

    pub fn add_sheet(&mut self) -> usize {
        let mut k = self.sheets.len() + 1;
        while self.sheet_index(&format!("Sheet{k}")).is_some() {
            k += 1;
        }
        let index = self.sheets.len();
        let sheet = Sheet::new(format!("Sheet{k}"));
        self.sheets.push(sheet.clone());
        self.commit(vec![Op::AddSheet { index, sheet: Box::new(sheet) }]);
        index
    }

    pub fn remove_sheet(&mut self, index: usize) -> bool {
        if self.sheets.len() <= 1 {
            return false;
        }
        let sheet = self.sheets.remove(index);
        self.commit(vec![Op::RemoveSheet { index, sheet: Box::new(sheet) }]);
        true
    }

    pub fn rename_sheet(&mut self, index: usize, new_name: &str) -> Result<(), String> {
        let new_name = new_name.trim();
        if new_name.is_empty() || new_name.contains(['[', ']', ':', '*', '?', '/', '\\']) {
            return Err("Sheet names can't be empty or contain [ ] : * ? / \\".into());
        }
        if self.sheet_index(new_name).is_some_and(|i| i != index) {
            return Err(format!("A sheet named \"{new_name}\" already exists"));
        }
        let old = self.sheets[index].name.clone();
        if old == new_name {
            return Ok(());
        }
        let mut edits = Vec::new();
        for (si, sh) in self.sheets.iter().enumerate() {
            for (pos, f) in sh.formulas() {
                let mut e = f.expr.clone();
                if formula::rename_sheet(&mut e, &old, new_name) {
                    edits.push((si, *pos, e.to_formula()));
                }
            }
        }
        let mut ops: Vec<Op> = edits.into_iter().filter_map(|(si, pos, t)| self.do_set(si, pos, &t)).collect();
        self.sheets[index].name = new_name.to_string();
        ops.push(Op::RenameSheet { index, old, new: new_name.to_string() });
        self.commit(ops);
        Ok(())
    }

    // ------------------------------------------------------------ find/replace

    fn cell_matches(text: &str, query: &str, opts: &FindOptions) -> bool {
        if opts.whole_cell {
            if opts.match_case {
                text == query
            } else {
                text.to_lowercase() == query.to_lowercase()
            }
        } else if opts.match_case {
            text.contains(query)
        } else {
            text.to_lowercase().contains(&query.to_lowercase())
        }
    }

    /// Next cell after `from` (row-major, wrapping) whose text matches.
    pub fn find_next(&self, sheet: usize, from: CellPos, query: &str, opts: &FindOptions) -> Option<CellPos> {
        if query.is_empty() {
            return None;
        }
        let rows = self.sheets[sheet].rows();
        let n = rows.len();
        if n == 0 {
            return None;
        }
        let start = (from.row as usize).min(n - 1);
        for k in 0..=n {
            let r = (start + k) % n;
            for (c, (raw, _)) in rows[r].iter().enumerate() {
                if k == 0 && c as u32 <= from.col {
                    continue;
                }
                if k == n && c as u32 > from.col {
                    break;
                }
                if !raw.is_empty() && Self::cell_matches(raw, query, opts) {
                    return Some(CellPos::new(r as u32, c as u32));
                }
            }
        }
        None
    }

    /// Replace in all cells; returns the number of cells changed.
    pub fn replace_all(&mut self, sheet: usize, query: &str, replacement: &str, opts: &FindOptions) -> usize {
        if query.is_empty() {
            return 0;
        }
        let mut edits = Vec::new();
        for (r, row) in self.sheets[sheet].rows().iter().enumerate() {
            for (c, (raw, _)) in row.iter().enumerate() {
                if raw.is_empty() || !Self::cell_matches(raw, query, opts) {
                    continue;
                }
                let new = if opts.whole_cell {
                    replacement.to_string()
                } else if opts.match_case {
                    raw.replace(query, replacement)
                } else {
                    replace_case_insensitive(raw, query, replacement)
                };
                edits.push((CellPos::new(r as u32, c as u32), new));
            }
        }
        let n = edits.len();
        self.set_cells(sheet, edits);
        n
    }

    // ----------------------------------------------------------------- recalc

    /// Recompute every formula. Formulas are visited in row-major order so
    /// long top-down chains resolve without deep recursion; evaluation runs on
    /// a thread with a large stack for pathological bottom-up chains.
    pub fn recalc(&mut self) {
        self.values.clear();
        if !self.has_formulas() {
            return;
        }
        let now = chrono::Local::now().naive_local();
        use chrono::{Datelike, Timelike};
        let now_serial = date::serial_from_ymd(now.year() as i64, now.month() as i64, now.day() as i64)
            + date::serial_from_hms(now.hour() as f64, now.minute() as f64, now.second() as f64);
        let sheets = &self.sheets;
        let mut cache = HashMap::new();
        std::thread::scope(|s| {
            std::thread::Builder::new()
                .name("rxcel-recalc".into())
                .stack_size(1 << 30)
                .spawn_scoped(s, || {
                    let mut ev = Evaluator::new(sheets, &mut cache, now_serial);
                    for (si, sh) in sheets.iter().enumerate() {
                        for pos in sh.formulas().keys() {
                            ev.cell_value(si, *pos);
                        }
                    }
                })
                .expect("spawn recalc thread")
                .join()
                .expect("recalc thread panicked");
        });
        self.values = cache;
    }
}

pub fn kind_of(v: &Value) -> CellKind {
    match v {
        Value::Empty => CellKind::Empty,
        Value::Number(_) | Value::Date(_) => CellKind::Number,
        Value::Text(_) => CellKind::Text,
        Value::Bool(_) => CellKind::Bool,
        Value::Error(_) => CellKind::Error,
    }
}

/// Shift relative refs in formula text (copy/paste, fill, sort).
pub fn shift_formula_text(text: &str, drow: i64, dcol: i64) -> String {
    if drow == 0 && dcol == 0 {
        return text.to_string();
    }
    match formula::parse_expr(text) {
        Ok(mut e) => {
            formula::shift_relative(&mut e, drow, dcol);
            e.to_formula()
        }
        Err(_) => text.to_string(),
    }
}

fn replace_case_insensitive(hay: &str, needle: &str, rep: &str) -> String {
    let lower_hay = hay.to_lowercase();
    let lower_needle = needle.to_lowercase();
    // Lowercasing can change byte lengths for some scripts; fall back to char-wise search then.
    if lower_hay.len() != hay.len() || lower_needle.len() != needle.len() {
        return hay.replace(needle, rep);
    }
    let mut out = String::new();
    let mut last = 0;
    for (i, _) in lower_hay.match_indices(&lower_needle) {
        out.push_str(&hay[last..i]);
        out.push_str(rep);
        last = i + needle.len();
    }
    out.push_str(&hay[last..]);
    out
}

impl Workbook {
    /// Convenience for tests and scripting: evaluate a formula string in the context of a cell.
    pub fn eval_formula(&mut self, sheet: usize, pos: CellPos, text: &str) -> Value {
        let mut cache = std::mem::take(&mut self.values);
        let expr: Expr = formula::parse(text);
        let sheets = &self.sheets;
        let v = {
            let mut ev = Evaluator::new(sheets, &mut cache, 0.0);
            ev.eval_standalone(&expr, sheet, pos)
        };
        self.values = cache;
        v
    }
}

#[allow(dead_code)]
fn _assert_send() {
    fn is_send<T: Send>() {}
    is_send::<Workbook>();
    let _ = ErrorKind::Value;
}
