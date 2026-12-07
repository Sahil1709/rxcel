//! Reads the parts of an `.xlsx` that calamine doesn't expose: column widths,
//! row heights, hidden rows/columns, frozen panes, the AutoFilter (with its
//! conditions) and tables (with their style options).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use crate::address::{parse_range, CellRange};
use crate::format::{ColumnFilter, Criterion, FilterOp, Table, TableStyle, TableTone};

#[derive(Debug, Default, Clone)]
pub struct SheetLayout {
    pub col_widths: BTreeMap<u32, f32>,
    pub hidden_cols: BTreeSet<u32>,
    pub row_heights: BTreeMap<u32, f32>,
    pub hidden_rows: BTreeSet<u32>,
    pub frozen: (u32, u32),
    pub autofilter: Option<(CellRange, BTreeMap<u32, ColumnFilter>)>,
    pub tables: Vec<Table>,
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn attrs(e: &BytesStart) -> HashMap<String, String> {
    e.attributes()
        .flatten()
        .map(|a| {
            let key = a.key.local_name().as_ref().to_string();
            (key, unescape(&a.value))
        })
        .collect()
}

fn read_part(zip: &mut zip::ZipArchive<BufReader<File>>, name: &str) -> Option<Vec<u8>> {
    let mut f = zip.by_name(name).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// Resolve a relationship target relative to the part that owns it.
fn resolve(base_dir: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut parts: Vec<&str> = base_dir.split('/').filter(|s| !s.is_empty()).collect();
    for seg in target.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn rels(zip: &mut zip::ZipArchive<BufReader<File>>, part: &str) -> Vec<(String, String, String)> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let rels_path = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
    let Some(xml) = read_part(zip, &rels_path) else { return vec![] };
    let mut r = Reader::from_reader(xml.as_slice());
    let mut buf = Vec::new();
    let mut out = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(e) | Event::Start(e) if e.local_name().as_ref() == "Relationship" => {
                let a = attrs(&e);
                out.push((
                    a.get("Id").cloned().unwrap_or_default(),
                    a.get("Type").cloned().unwrap_or_default(),
                    resolve(dir, a.get("Target").map_or("", |s| s)),
                ));
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn filter_op(s: &str) -> FilterOp {
    match s {
        "notEqual" => FilterOp::NotEquals,
        "greaterThan" => FilterOp::Greater,
        "greaterThanOrEqual" => FilterOp::GreaterOrEqual,
        "lessThan" => FilterOp::Less,
        "lessThanOrEqual" => FilterOp::LessOrEqual,
        _ => FilterOp::Equals,
    }
}

/// Parse `<autoFilter>` children (filterColumn…) from the reader positioned
/// just after the `<autoFilter>` start tag.
fn parse_filter_columns<R: std::io::BufRead>(r: &mut Reader<R>, first_col: u32) -> BTreeMap<u32, ColumnFilter> {
    let mut out = BTreeMap::new();
    let mut buf = Vec::new();
    let mut col: Option<u32> = None;
    let mut values: BTreeSet<String> = BTreeSet::new();
    let mut blanks = false;
    let mut is_values = false;
    let mut customs: Vec<Criterion> = Vec::new();
    let mut and = false;
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(e) | Event::Empty(e) => {
                let a = attrs(&e);
                match e.local_name().as_ref() {
                    "filterColumn" => {
                        col = a.get("colId").and_then(|v| v.parse::<u32>().ok()).map(|c| c + first_col);
                        values.clear();
                        customs.clear();
                        blanks = false;
                        is_values = false;
                        and = false;
                    }
                    "filters" => {
                        is_values = true;
                        blanks = a.get("blank").is_some_and(|v| v == "1" || v == "true");
                    }
                    "filter" => {
                        if let Some(v) = a.get("val") {
                            values.insert(v.clone());
                        }
                    }
                    "customFilters" => and = a.get("and").is_some_and(|v| v == "1" || v == "true"),
                    "customFilter" => {
                        let mut op = filter_op(a.get("operator").map_or("equal", |s| s));
                        let mut val = a.get("val").cloned().unwrap_or_default();
                        // Excel encodes "contains x" as "*x*" etc.
                        if matches!(op, FilterOp::Equals | FilterOp::NotEquals) {
                            let (s, e) = (val.starts_with('*'), val.ends_with('*') && val.len() > 1);
                            let not = op == FilterOp::NotEquals;
                            if s && e {
                                op = if not { FilterOp::NotContains } else { FilterOp::Contains };
                                val = val[1..val.len() - 1].to_string();
                            } else if e && !not {
                                op = FilterOp::BeginsWith;
                                val.pop();
                            } else if s && !not {
                                op = FilterOp::EndsWith;
                                val.remove(0);
                            }
                        }
                        customs.push(Criterion { op, value: val });
                    }
                    _ => {}
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                "filterColumn" => {
                    if let Some(c) = col.take() {
                        if is_values {
                            out.insert(c, ColumnFilter::Values { allowed: values.clone(), blanks });
                        } else if let Some(first) = customs.first().cloned() {
                            out.insert(c, ColumnFilter::Custom { first, second: customs.get(1).cloned().map(|x| (and, x)) });
                        }
                    }
                }
                "autoFilter" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn parse_sheet(xml: &[u8]) -> SheetLayout {
    let mut out = SheetLayout::default();
    let mut r = Reader::from_reader(xml);
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let is_start = matches!(ev, Event::Start(_));
                match e.local_name().as_ref() {
                    "pane" => {
                        let a = attrs(e);
                        if a.get("state").is_some_and(|s| s == "frozen" || s == "frozenSplit") {
                            let num = |k: &str| a.get(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) as u32;
                            out.frozen = (num("ySplit"), num("xSplit"));
                        }
                    }
                    "col" => {
                        let a = attrs(e);
                        let min = a.get("min").and_then(|v| v.parse::<u32>().ok()).unwrap_or(1);
                        let max = a.get("max").and_then(|v| v.parse::<u32>().ok()).unwrap_or(min).min(min + 16_384);
                        let hidden = a.get("hidden").is_some_and(|v| v == "1" || v == "true");
                        let width = a.get("width").and_then(|v| v.parse::<f32>().ok());
                        let custom = a.get("customWidth").is_some_and(|v| v == "1" || v == "true");
                        for c in min.saturating_sub(1)..max {
                            if hidden {
                                out.hidden_cols.insert(c);
                            }
                            if let (Some(w), true) = (width, custom || width.is_some()) {
                                // Stored widths include padding: pixels = width × max digit width (7).
                                out.col_widths.insert(c, (w * 7.0).round());
                            }
                        }
                    }
                    "row" => {
                        let a = attrs(e);
                        if let Some(rn) = a.get("r").and_then(|v| v.parse::<u32>().ok()) {
                            let row = rn - 1;
                            if a.get("hidden").is_some_and(|v| v == "1" || v == "true") {
                                out.hidden_rows.insert(row);
                            }
                            if a.get("customHeight").is_some_and(|v| v == "1" || v == "true") {
                                if let Some(ht) = a.get("ht").and_then(|v| v.parse::<f32>().ok()) {
                                    out.row_heights.insert(row, (ht * 4.0 / 3.0).round());
                                }
                            }
                        }
                    }
                    "autoFilter" => {
                        let a = attrs(e);
                        if let Some(range) = a.get("ref").and_then(|v| parse_range(v)) {
                            let cols = if is_start { parse_filter_columns(&mut r, range.start.col) } else { BTreeMap::new() };
                            out.autofilter = Some((range, cols));
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn parse_table(xml: &[u8]) -> Option<Table> {
    let mut r = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut table: Option<Table> = None;
    loop {
        let ev = r.read_event_into(&mut buf).ok()?;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let is_start = matches!(ev, Event::Start(_));
                let a = attrs(e);
                match e.local_name().as_ref() {
                    "table" => {
                        let range = parse_range(a.get("ref")?)?;
                        let name = a.get("displayName").or_else(|| a.get("name")).cloned().unwrap_or_else(|| "Table1".into());
                        let mut t = Table::new(name, range);
                        t.total_row = a.get("totalsRowCount").is_some_and(|v| v != "0");
                        t.filter_buttons = false;
                        table = Some(t);
                    }
                    "autoFilter" => {
                        if let Some(t) = table.as_mut() {
                            t.filter_buttons = true;
                            if is_start {
                                t.filters = parse_filter_columns(&mut r, t.range.start.col);
                            }
                        }
                    }
                    "tableStyleInfo" => {
                        if let Some(t) = table.as_mut() {
                            let flag = |k: &str| a.get(k).is_some_and(|v| v == "1" || v == "true");
                            t.banded_rows = flag("showRowStripes");
                            t.banded_cols = flag("showColumnStripes");
                            t.first_col = flag("showFirstColumn");
                            t.last_col = flag("showLastColumn");
                            if let Some(n) = a.get("name") {
                                let (tone, rest) = if let Some(x) = n.strip_prefix("TableStyleLight") {
                                    (TableTone::Light, x)
                                } else if let Some(x) = n.strip_prefix("TableStyleDark") {
                                    (TableTone::Dark, x)
                                } else {
                                    (TableTone::Medium, n.strip_prefix("TableStyleMedium").unwrap_or("2"))
                                };
                                let k: u8 = rest.parse().unwrap_or(2);
                                t.style = TableStyle { tone, color: (k.saturating_sub(1)) % 7 };
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    table
}

/// Layout for every worksheet, keyed by sheet name.
pub fn read_layouts(path: &Path) -> HashMap<String, SheetLayout> {
    let mut out = HashMap::new();
    let Ok(file) = File::open(path) else { return out };
    let Ok(mut zip) = zip::ZipArchive::new(BufReader::new(file)) else { return out };
    let Some(wb_xml) = read_part(&mut zip, "xl/workbook.xml") else { return out };
    let wb_rels = rels(&mut zip, "xl/workbook.xml");
    let mut sheets: Vec<(String, String)> = Vec::new();
    let mut r = Reader::from_reader(wb_xml.as_slice());
    let mut buf = Vec::new();
    while let Ok(ev) = r.read_event_into(&mut buf) {
        match ev {
            Event::Empty(e) | Event::Start(e) if e.local_name().as_ref() == "sheet" => {
                let a = attrs(&e);
                if let (Some(name), Some(id)) = (a.get("name"), a.get("id")) {
                    if let Some((_, _, target)) = wb_rels.iter().find(|(rid, _, _)| rid == id) {
                        sheets.push((name.clone(), target.clone()));
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    for (name, part) in sheets {
        let Some(xml) = read_part(&mut zip, &part) else { continue };
        let mut layout = parse_sheet(&xml);
        for (_, typ, target) in rels(&mut zip, &part) {
            if typ.ends_with("/table") {
                if let Some(t) = read_part(&mut zip, &target).and_then(|x| parse_table(&x)) {
                    layout.tables.push(t);
                }
            }
        }
        out.insert(name, layout);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_targets() {
        assert_eq!(resolve("xl", "worksheets/sheet1.xml"), "xl/worksheets/sheet1.xml");
        assert_eq!(resolve("xl/worksheets", "../tables/table1.xml"), "xl/tables/table1.xml");
        assert_eq!(resolve("xl", "/xl/worksheets/sheet2.xml"), "xl/worksheets/sheet2.xml");
    }

    #[test]
    fn sheet_xml() {
        let xml = br#"<worksheet><sheetViews><sheetView><pane xSplit="1" ySplit="2" state="frozen"/></sheetView></sheetViews>
<cols><col min="2" max="3" width="20" customWidth="1"/><col min="5" max="5" hidden="1" width="9"/></cols>
<sheetData><row r="4" ht="30" customHeight="1"/><row r="7" hidden="1"/></sheetData>
<autoFilter ref="A1:C9"><filterColumn colId="1"><filters blank="1"><filter val="A &amp; B"/></filters></filterColumn>
<filterColumn colId="2"><customFilters><customFilter operator="greaterThan" val="5"/></customFilters></filterColumn></autoFilter></worksheet>"#;
        let l = parse_sheet(xml);
        assert_eq!(l.frozen, (2, 1));
        assert_eq!(l.col_widths.get(&1), Some(&140.0));
        assert!(l.hidden_cols.contains(&4));
        assert_eq!(l.row_heights.get(&3), Some(&40.0));
        assert!(l.hidden_rows.contains(&6));
        let (range, cols) = l.autofilter.unwrap();
        assert_eq!(range, parse_range("A1:C9").unwrap());
        assert_eq!(cols.get(&1), Some(&ColumnFilter::Values { allowed: ["A & B".to_string()].into_iter().collect(), blanks: true }));
        assert!(matches!(cols.get(&2), Some(ColumnFilter::Custom { .. })));
    }
}
