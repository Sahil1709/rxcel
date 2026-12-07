//! Pivot tables: group the rows of a source range by one or more fields and
//! aggregate value fields. The result is written into ordinary cells (so it
//! saves anywhere and never touches the source data) and can be refreshed.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use crate::address::{CellPos, CellRange};
use crate::value::{compare_text, format_number, parse_number, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Agg {
    Sum,
    Count,
    Average,
    Min,
    Max,
}

impl Agg {
    pub const ALL: [Agg; 5] = [Agg::Sum, Agg::Count, Agg::Average, Agg::Min, Agg::Max];

    pub fn label(self) -> &'static str {
        match self {
            Agg::Sum => "Sum",
            Agg::Count => "Count",
            Agg::Average => "Average",
            Agg::Min => "Min",
            Agg::Max => "Max",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PivotValue {
    /// Field = column offset within the source range.
    pub field: u32,
    pub agg: Agg,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PivotDef {
    pub name: String,
    pub source_sheet: String,
    /// Source data including its header row.
    pub source: CellRange,
    /// Top-left cell of the output on the sheet that owns this pivot.
    pub anchor: CellPos,
    pub rows: Vec<u32>,
    pub cols: Vec<u32>,
    pub values: Vec<PivotValue>,
    /// Report filters: field and the values to keep (empty = all).
    pub filters: Vec<(u32, BTreeSet<String>)>,
    /// Cells covered by the last output.
    pub extent: Option<CellRange>,
}

impl PivotDef {
    pub fn new(name: String, source_sheet: String, source: CellRange, anchor: CellPos) -> Self {
        PivotDef { name, source_sheet, source, anchor, rows: vec![], cols: vec![], values: vec![], filters: vec![], extent: None }
    }

    pub fn field_count(&self) -> u32 {
        self.source.end.col - self.source.start.col + 1
    }

    /// Fields used anywhere in the layout.
    pub fn uses(&self, f: u32) -> bool {
        self.rows.contains(&f)
            || self.cols.contains(&f)
            || self.values.iter().any(|v| v.field == f)
            || self.filters.iter().any(|(x, _)| *x == f)
    }
}

/// Running aggregate for one value field. Sums use Neumaier compensation so
/// totals over millions of rows don't pick up float noise.
#[derive(Clone, Copy, Default)]
struct Acc {
    sum: f64,
    comp: f64,
    count: u64,
    nums: u64,
    min: f64,
    max: f64,
}

impl Acc {
    fn add(&mut self, v: &Value) {
        let n = match v {
            Value::Empty => return,
            Value::Text(t) if t.is_empty() => return,
            Value::Number(n) | Value::Date(n) => Some(*n),
            Value::Text(t) => parse_number(t),
            _ => None,
        };
        self.count += 1;
        if let Some(n) = n {
            if self.nums == 0 {
                self.min = n;
                self.max = n;
            } else {
                self.min = self.min.min(n);
                self.max = self.max.max(n);
            }
            self.nums += 1;
            self.add_sum(n);
        }
    }

    fn add_sum(&mut self, n: f64) {
        let t = self.sum + n;
        if self.sum.abs() >= n.abs() {
            self.comp += (self.sum - t) + n;
        } else {
            self.comp += (n - t) + self.sum;
        }
        self.sum = t;
    }

    fn total(&self) -> f64 {
        self.sum + self.comp
    }

    fn result(&self, agg: Agg) -> String {
        match agg {
            Agg::Count => self.count.to_string(),
            _ if self.nums == 0 => String::new(),
            Agg::Sum => format_number(self.total()),
            Agg::Average => format_number(self.total() / self.nums as f64),
            Agg::Min => format_number(self.min),
            Agg::Max => format_number(self.max),
        }
    }
}

/// The computed grid plus layout hints for styling.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PivotOutput {
    pub cells: Vec<Vec<String>>,
    pub header_rows: usize,
    pub total_row: Option<usize>,
    pub row_label_cols: usize,
}

const BLANK: &str = "(blank)";

fn key_cmp(a: &[String], b: &[String]) -> std::cmp::Ordering {
    for (x, y) in a.iter().zip(b) {
        let o = match (x == BLANK, y == BLANK) {
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            _ => match (parse_number(x), parse_number(y)) {
                (Some(p), Some(q)) => p.partial_cmp(&q).unwrap_or(std::cmp::Ordering::Equal),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                _ => compare_text(x, y),
            },
        };
        if o != std::cmp::Ordering::Equal {
            return o;
        }
    }
    a.len().cmp(&b.len())
}

/// Turns item text into small ids. Items match case-insensitively (like a
/// spreadsheet's pivot); the first spelling seen becomes the label.
#[derive(Default)]
struct Interner {
    exact: HashMap<String, u32>,
    lower: HashMap<String, u32>,
    labels: Vec<String>,
}

impl Interner {
    fn id(&mut self, text: &str) -> u32 {
        let text = if text.is_empty() { BLANK } else { text };
        if let Some(id) = self.exact.get(text) {
            return *id;
        }
        let low = text.to_lowercase();
        let id = match self.lower.get(&low) {
            Some(id) => *id,
            None => {
                let id = self.labels.len() as u32;
                self.labels.push(text.to_string());
                self.lower.insert(low, id);
                id
            }
        };
        self.exact.insert(text.to_string(), id);
        id
    }
}

/// Compute a pivot in one pass over the source. `text(pos)` gives a cell as
/// displayed (used for row/column/filter items); `value(pos)` its value (used
/// for aggregation).
pub fn compute<'w>(def: &PivotDef, mut text: impl FnMut(CellPos) -> Cow<'w, str>, mut value: impl FnMut(CellPos) -> Value) -> PivotOutput {
    let src = def.source;
    let at = |r: u32, f: u32| CellPos::new(r, src.start.col + f);
    let mut name = |f: u32| {
        let t = text(at(src.start.row, f)).into_owned();
        if t.is_empty() {
            format!("Column{}", f + 1)
        } else {
            t
        }
    };
    let row_names: Vec<String> = def.rows.iter().map(|f| name(*f)).collect();
    let value_labels: Vec<String> = def.values.iter().map(|v| format!("{} of {}", v.agg.label(), name(v.field))).collect();
    let nv = def.values.len();

    // One interner per field used as an item (rows, columns, filters).
    let mut interners: HashMap<u32, Interner> = HashMap::new();
    let filters: Vec<(u32, std::collections::HashSet<String>)> =
        def.filters.iter().filter(|(_, a)| !a.is_empty()).map(|(f, a)| (*f, a.iter().map(|s| s.to_lowercase()).collect())).collect();
    let mut filter_ok: HashMap<(u32, u32), bool> = HashMap::new();

    let mut groups: HashMap<(Vec<u32>, Vec<u32>), Vec<Acc>> = HashMap::new();
    let mut row_tot: HashMap<Vec<u32>, Vec<Acc>> = HashMap::new();
    let mut col_tot: HashMap<Vec<u32>, Vec<Acc>> = HashMap::new();
    let mut grand = vec![Acc::default(); nv];
    let mut vals: Vec<Value> = Vec::with_capacity(nv);

    'rows: for r in src.start.row + 1..=src.end.row {
        for (f, allowed) in &filters {
            let t = text(at(r, *f));
            let id = interners.entry(*f).or_default().id(&t);
            let ok = *filter_ok.entry((*f, id)).or_insert_with(|| allowed.contains(&interners[f].labels[id as usize].to_lowercase()));
            if !ok {
                continue 'rows;
            }
        }
        let rk: Vec<u32> = def.rows.iter().map(|f| interners.entry(*f).or_default().id(&text(at(r, *f)))).collect();
        let ck: Vec<u32> = def.cols.iter().map(|f| interners.entry(*f).or_default().id(&text(at(r, *f)))).collect();
        vals.clear();
        vals.extend(def.values.iter().map(|v| value(at(r, v.field))));
        let add = |accs: &mut Vec<Acc>, vals: &[Value]| {
            for (a, v) in accs.iter_mut().zip(vals) {
                a.add(v);
            }
        };
        add(groups.entry((rk.clone(), ck.clone())).or_insert_with(|| vec![Acc::default(); nv]), &vals);
        add(row_tot.entry(rk).or_insert_with(|| vec![Acc::default(); nv]), &vals);
        add(col_tot.entry(ck).or_insert_with(|| vec![Acc::default(); nv]), &vals);
        add(&mut grand, &vals);
    }

    let labels = |field: u32, id: u32| interners.get(&field).map(|i| i.labels[id as usize].clone()).unwrap_or_default();
    let to_labels = |fields: &[u32], k: &[u32]| -> Vec<String> { fields.iter().zip(k).map(|(f, id)| labels(*f, *id)).collect() };
    let mut row_keys: Vec<(Vec<String>, Vec<u32>)> = row_tot.keys().map(|k| (to_labels(&def.rows, k), k.clone())).collect();
    row_keys.sort_by(|a, b| key_cmp(&a.0, &b.0));
    let mut col_keys: Vec<(Vec<String>, Vec<u32>)> = col_tot.keys().map(|k| (to_labels(&def.cols, k), k.clone())).collect();
    col_keys.sort_by(|a, b| key_cmp(&a.0, &b.0));

    let mut out = PivotOutput { row_label_cols: def.rows.len().max(1), ..Default::default() };
    let label_cols = out.row_label_cols;
    let has_cols = !def.cols.is_empty();

    if has_cols {
        let mut h1 = vec![String::new(); label_cols];
        h1[0] = if nv == 1 { value_labels[0].clone() } else { "Values".into() };
        h1.push("Column Labels".into());
        out.cells.push(h1);
        let mut h2: Vec<String> = if def.rows.is_empty() { vec![String::new()] } else { row_names.clone() };
        for (ck, _) in &col_keys {
            for lbl in &value_labels {
                let k = ck.join(" / ");
                h2.push(if nv == 1 { k } else { format!("{k} - {lbl}") });
            }
        }
        for lbl in &value_labels {
            h2.push(if nv == 1 { "Grand Total".into() } else { format!("Total {lbl}") });
        }
        out.cells.push(h2);
        out.header_rows = 2;
    } else {
        let mut h: Vec<String> = if def.rows.is_empty() { vec![String::new()] } else { row_names.clone() };
        h.extend(value_labels.iter().cloned());
        out.cells.push(h);
        out.header_rows = 1;
    }

    if !def.rows.is_empty() {
        for (rl, rk) in &row_keys {
            let mut line = rl.clone();
            if has_cols {
                for (_, ck) in &col_keys {
                    let acc = groups.get(&(rk.clone(), ck.clone()));
                    for (i, v) in def.values.iter().enumerate() {
                        line.push(acc.map(|a| a[i].result(v.agg)).unwrap_or_default());
                    }
                }
            }
            let t = &row_tot[rk];
            for (i, v) in def.values.iter().enumerate() {
                line.push(t[i].result(v.agg));
            }
            out.cells.push(line);
        }
    }

    let mut gt = vec![String::new(); label_cols];
    gt[0] = "Grand Total".into();
    if has_cols {
        for (_, ck) in &col_keys {
            let t = &col_tot[ck];
            for (i, v) in def.values.iter().enumerate() {
                gt.push(t[i].result(v.agg));
            }
        }
    }
    for (i, v) in def.values.iter().enumerate() {
        gt.push(grand[i].result(v.agg));
    }
    if nv > 0 || !def.rows.is_empty() {
        out.total_row = Some(out.cells.len());
        out.cells.push(gt);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> Vec<Vec<&'static str>> {
        vec![
            vec!["Region", "Product", "Sales"],
            vec!["North", "A", "10"],
            vec!["South", "A", "5"],
            vec!["North", "B", "7"],
            vec!["North", "A", "3"],
            vec!["", "B", "1"],
        ]
    }

    fn run(def: &PivotDef) -> PivotOutput {
        let g = grid();
        let get = |p: CellPos| g.get(p.row as usize).and_then(|r| r.get(p.col as usize)).copied().unwrap_or("");
        compute(def, |p| Cow::Borrowed(get(p)), |p| crate::value::interpret_literal(get(p)))
    }

    #[test]
    fn rows_and_sum() {
        let mut d = PivotDef::new("P".into(), "S".into(), CellRange::new(CellPos::new(0, 0), CellPos::new(5, 2)), CellPos::new(0, 5));
        d.rows = vec![0];
        d.values = vec![PivotValue { field: 2, agg: Agg::Sum }];
        let o = run(&d);
        assert_eq!(o.cells[0], vec!["Region", "Sum of Sales"]);
        assert_eq!(o.cells[1], vec!["North", "20"]);
        assert_eq!(o.cells[2], vec!["South", "5"]);
        assert_eq!(o.cells[3], vec!["(blank)", "1"]);
        assert_eq!(o.cells[4], vec!["Grand Total", "26"]);
    }

    #[test]
    fn rows_cols_count() {
        let mut d = PivotDef::new("P".into(), "S".into(), CellRange::new(CellPos::new(0, 0), CellPos::new(5, 2)), CellPos::new(0, 5));
        d.rows = vec![0];
        d.cols = vec![1];
        d.values = vec![PivotValue { field: 2, agg: Agg::Count }];
        let o = run(&d);
        assert_eq!(o.cells[1], vec!["Region", "A", "B", "Grand Total"]);
        assert_eq!(o.cells[2], vec!["North", "2", "1", "3"]);
        assert_eq!(o.cells.last().unwrap(), &vec!["Grand Total", "3", "2", "5"]);
        d.filters = vec![(1, ["A".to_string()].into_iter().collect())];
        let o = run(&d);
        assert_eq!(o.cells.last().unwrap(), &vec!["Grand Total", "3", "3"]);
    }
}
