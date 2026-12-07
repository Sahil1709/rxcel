use std::collections::BTreeSet;

use rxcel_core::csv;
use rxcel_core::format::{ColumnFilter, Criterion, FilterOp, TableStyle};
use rxcel_core::pivot::{Agg, PivotValue};
use rxcel_core::style::{BorderLine, BorderPreset};
use rxcel_core::{parse_a1, parse_range, CellPos, FilterTarget, Rgb, StylePatch, Value, Workbook};

fn p(a: &str) -> CellPos {
    parse_a1(a).unwrap()
}

fn sales() -> Workbook {
    let src = "Region,Product,Sales,Date\nNorth,A,10,2024-01-05\nSouth,A,5,2024-02-10\nNorth,B,7,2024-02-11\nNorth,A,3,2024-03-01\nWest,B,1,2024-03-15\n";
    let (sheet, _, _) = csv::read(src.as_bytes(), "Data", None);
    Workbook::from_sheets(vec![sheet])
}

#[test]
fn formatting_is_display_only_and_undoable() {
    let src = b"amount,flag\n1250.5,true\n0.25,false\n";
    let (sheet, d, _) = csv::read(src, "t", None);
    let mut wb = Workbook::from_sheets(vec![sheet]);
    wb.format_range(0, parse_range("A2").unwrap(), &[StylePatch::NumFmt(Some("$#,##0.00".into())), StylePatch::Bold(true)]).unwrap();
    wb.format_range(0, parse_range("A3").unwrap(), &[StylePatch::NumFmt(Some("0%".into()))]).unwrap();
    assert_eq!(wb.display(0, p("A2")).text, "$1,250.50");
    assert_eq!(wb.display(0, p("A3")).text, "25%");
    assert!(wb.style(0, p("A2")).bold);
    // The file still holds exactly what was there.
    let (out, _) = csv::write(wb.sheet(0), &d);
    assert_eq!(out, src);
    wb.undo();
    assert_eq!(wb.display(0, p("A3")).text, "0.25");
    wb.undo();
    assert!(!wb.style(0, p("A2")).bold);
    wb.redo();
    assert!(wb.style(0, p("A2")).bold);
}

#[test]
fn date_formats_apply_to_iso_text() {
    let mut wb = sales();
    wb.format_range(0, parse_range("D2:D6").unwrap(), &[StylePatch::NumFmt(Some("dddd, mmmm d, yyyy".into()))]).unwrap();
    assert_eq!(wb.display(0, p("D2")).text, "Friday, January 5, 2024");
    assert_eq!(wb.raw(0, p("D2")), "2024-01-05");
}

#[test]
fn whole_column_styles_and_structure() {
    let mut wb = sales();
    let col_c = rxcel_core::CellRange::new(CellPos::new(0, 2), CellPos::new(rxcel_core::address::MAX_INDEX, 2));
    wb.format_range(0, col_c, &[StylePatch::Fill(Some(Rgb(255, 255, 0)))]).unwrap();
    assert_eq!(wb.style(0, p("C1000000")).fill, Some(Rgb(255, 255, 0)));
    assert_eq!(wb.sheet(0).fmt.cells.len(), 0, "stored once as a column style");
    wb.insert_cols(0, 0, 1);
    assert_eq!(wb.style(0, p("D5")).fill, Some(Rgb(255, 255, 0)), "formatting moves with inserted columns");
    wb.undo();
    assert_eq!(wb.style(0, p("C5")).fill, Some(Rgb(255, 255, 0)));
    wb.set_borders(0, parse_range("A1:B2").unwrap(), BorderPreset::Outside, BorderLine::Thin, Rgb::BLACK).unwrap();
    assert!(wb.style(0, p("A1")).border_top.is_some() && wb.style(0, p("A1")).border_bottom.is_none());
    assert!(wb.style(0, p("B2")).border_right.is_some());
}

#[test]
fn autofilter_hides_rows_and_subtotal_ignores_them() {
    let mut wb = sales();
    assert!(wb.toggle_autofilter(0, parse_range("A1").unwrap()).unwrap());
    let (vals, blanks, _) = wb.filter_values(0, FilterTarget::AutoFilter, 0, 1000);
    assert_eq!(vals, vec!["North", "South", "West"]);
    assert!(!blanks);
    let allowed: BTreeSet<String> = ["North".to_string()].into_iter().collect();
    wb.set_column_filter(0, FilterTarget::AutoFilter, 0, Some(ColumnFilter::Values { allowed, blanks: false }));
    let f = &wb.sheet(0).fmt;
    assert!(!f.is_row_hidden(1) && f.is_row_hidden(2) && !f.is_row_hidden(3) && f.is_row_hidden(5));
    assert_eq!(wb.filter_counts(0, FilterTarget::AutoFilter), (3, 5));
    wb.set_cell(0, p("F1"), "=SUBTOTAL(109,C2:C6)");
    wb.set_cell(0, p("F2"), "=SUM(C2:C6)");
    assert_eq!(wb.value(0, p("F1")), Value::Number(20.0));
    assert_eq!(wb.value(0, p("F2")), Value::Number(26.0));
    // Second condition on another column narrows further.
    wb.set_column_filter(
        0,
        FilterTarget::AutoFilter,
        2,
        Some(ColumnFilter::Custom { first: Criterion { op: FilterOp::Greater, value: "5".into() }, second: None }),
    );
    assert_eq!(wb.filter_counts(0, FilterTarget::AutoFilter), (2, 5));
    let (vals, _, _) = wb.filter_values(0, FilterTarget::AutoFilter, 2, 1000);
    assert_eq!(vals, vec!["3", "7", "10"], "values offered honour the other columns' filters, sorted numerically");
    wb.clear_filters(0);
    assert_eq!(wb.filter_counts(0, FilterTarget::AutoFilter), (5, 5));
    wb.undo();
    assert_eq!(wb.filter_counts(0, FilterTarget::AutoFilter), (2, 5));
    // Sorting from the filter menu sorts data rows only.
    wb.sort_filter_target(0, FilterTarget::AutoFilter, 2, false);
    assert_eq!(wb.raw(0, p("A1")), "Region");
    assert_eq!(wb.raw(0, p("C2")), "10");
}

#[test]
fn tables_with_total_row_and_auto_extend() {
    let mut wb = sales();
    let t = wb.create_table(0, parse_range("B3").unwrap(), true, TableStyle::default()).unwrap();
    let table = wb.sheet(0).fmt.tables[t].clone();
    assert_eq!(table.range, parse_range("A1:D6").unwrap());
    assert_eq!(table.name, "Table1");
    assert!(table.look(p("A1")).bold);
    wb.set_table_total_row(0, t, true);
    assert_eq!(wb.raw(0, p("A7")), "Total");
    assert_eq!(wb.raw(0, p("C7")), "=SUBTOTAL(109,C2:C6)");
    assert_eq!(wb.value(0, p("C7")), Value::Number(26.0));
    let allowed: BTreeSet<String> = ["B".to_string()].into_iter().collect();
    wb.set_column_filter(0, FilterTarget::Table(t), 1, Some(ColumnFilter::Values { allowed, blanks: false }));
    assert_eq!(wb.value(0, p("C7")), Value::Number(8.0), "total row follows the filter");
    wb.set_table_total_row(0, t, false);
    wb.set_cell(0, p("A7"), "East");
    assert_eq!(wb.sheet(0).fmt.tables[t].range.end.row, 6, "typing below the table extends it");
    // Headers are made unique and non-empty.
    let mut wb2 = Workbook::new();
    wb2.set_cells(0, [(p("A1"), "x"), (p("B1"), "x"), (p("A2"), "1"), (p("B2"), "2")]);
    wb2.create_table(0, parse_range("A1:C2").unwrap(), true, TableStyle::default()).unwrap();
    assert_eq!(wb2.raw(0, p("B1")), "Column2");
    assert_eq!(wb2.raw(0, p("C1")), "Column3");
}

#[test]
fn pivot_table_end_to_end() {
    let mut wb = sales();
    let (ps, pi) = wb.create_pivot(0, parse_range("A1").unwrap(), None).unwrap();
    assert_eq!(wb.sheet(ps).name, "Pivot1");
    wb.update_pivot(ps, pi, |d| {
        d.rows = vec![0];
        d.values = vec![PivotValue { field: 2, agg: Agg::Sum }];
    });
    let at = |a: &str| wb.raw(ps, p(a)).to_string();
    assert_eq!(at("A3"), "Region");
    assert_eq!(at("B3"), "Sum of Sales");
    assert_eq!((at("A4"), at("B4")), ("North".into(), "20".into()));
    assert_eq!((at("A7"), at("B7")), ("Grand Total".into(), "26".into()));
    assert!(wb.style(ps, p("A7")).bold);
    // Change the source and refresh.
    wb.set_cell(0, p("C2"), "100");
    wb.refresh_pivot(ps, pi);
    assert_eq!(wb.raw(ps, p("B4")), "110");
    // Columns + count; old output cells are cleared.
    wb.update_pivot(ps, pi, |d| {
        d.cols = vec![1];
        d.values = vec![PivotValue { field: 2, agg: Agg::Count }];
    });
    assert_eq!(wb.raw(ps, p("A3")), "Count of Sales");
    assert_eq!(wb.raw(ps, p("B4")), "A");
    wb.undo();
    assert_eq!(wb.raw(ps, p("B3")), "Sum of Sales");
}

#[test]
fn merge_keeps_top_left_value() {
    let mut wb = Workbook::new();
    wb.set_cells(0, [(p("A1"), "Title"), (p("B1"), "gone")]);
    wb.merge(0, parse_range("A1:C1").unwrap(), true);
    assert_eq!(wb.raw(0, p("B1")), "");
    assert_eq!(wb.sheet(0).fmt.merge_at(p("C1")), Some(parse_range("A1:C1").unwrap()));
    wb.undo();
    assert_eq!(wb.raw(0, p("B1")), "gone");
    assert!(wb.sheet(0).fmt.merges.is_empty());
}

#[test]
fn xlsx_roundtrip_keeps_formatting_tables_and_filters() {
    let mut wb = sales();
    wb.format_range(0, parse_range("A1:D1").unwrap(), &[StylePatch::Bold(true), StylePatch::Fill(Some(Rgb(0xC6, 0xEF, 0xCE)))]).unwrap();
    wb.format_range(0, parse_range("C2:C6").unwrap(), &[StylePatch::NumFmt(Some("$#,##0.00".into())), StylePatch::Italic(true)]).unwrap();
    wb.format_range(0, parse_range("D2:D6").unwrap(), &[StylePatch::NumFmt(Some("d-mmm-yy".into()))]).unwrap();
    wb.set_borders(0, parse_range("A1:D6").unwrap(), BorderPreset::Outside, BorderLine::Medium, Rgb(0x15, 0x60, 0x82)).unwrap();
    wb.set_col_width(0, 1, Some(150.0));
    wb.set_row_heights(0, 0..=0, Some(32.0));
    wb.set_frozen(0, 1, 0);
    wb.toggle_autofilter(0, parse_range("A1").unwrap()).unwrap();
    let allowed: BTreeSet<String> = ["North".to_string()].into_iter().collect();
    wb.set_column_filter(0, FilterTarget::AutoFilter, 0, Some(ColumnFilter::Values { allowed, blanks: false }));
    let s2 = wb.add_sheet();
    wb.set_cells(s2, [(p("A1"), "Name"), (p("B1"), "Score"), (p("A2"), "Ana"), (p("B2"), "9"), (p("A3"), "Peña"), (p("B3"), "7")]);
    wb.create_table(s2, parse_range("A1").unwrap(), true, TableStyle { tone: rxcel_core::format::TableTone::Medium, color: 2 }).unwrap();
    wb.merge(s2, parse_range("D1:F1").unwrap(), true);

    let dir = std::env::temp_dir().join(format!("rxcel-fmt-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("fmt.xlsx");
    rxcel_core::xlsx::write(&wb, &path).unwrap();
    let back = rxcel_core::xlsx::read(&path).unwrap();

    let st = back.style(0, p("A1"));
    assert!(st.bold);
    assert_eq!(st.fill, Some(Rgb(0xC6, 0xEF, 0xCE)));
    assert!(st.border_top.is_some() && st.border_left.is_some());
    assert_eq!(back.display(0, p("C2")).text, "$10.00");
    assert!(back.style(0, p("C2")).italic);
    assert_eq!(back.display(0, p("D2")).text, "5-Jan-24");
    assert_eq!(back.raw(0, p("D2")), "2024-01-05");
    let f = &back.sheet(0).fmt;
    assert_eq!(f.col_widths.get(&1).map(|w| w.round()), Some(150.0));
    assert_eq!(f.row_heights.get(&0).map(|h| h.round()), Some(32.0));
    assert_eq!(f.frozen, (1, 0));
    assert!(f.autofilter.as_ref().is_some_and(|a| a.columns.contains_key(&0)));
    assert!(f.is_row_hidden(2) && !f.is_row_hidden(1), "filtered rows come back hidden by the filter");
    assert!(f.hidden_rows.is_empty(), "…not as manually hidden rows");
    let t = &back.sheet(1).fmt.tables[0];
    assert_eq!(t.range, parse_range("A1:B3").unwrap());
    assert_eq!(t.style.color, 2);
    assert_eq!(back.sheet(1).fmt.merges, vec![parse_range("D1:F1").unwrap()]);
    assert_eq!(back.raw(1, p("A3")), "Peña");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn filters_and_pivots_group_case_insensitively() {
    let src = "k,v\ntrue,1\nTRUE,2\nFalse,3\n";
    let (sheet, _, _) = csv::read(src.as_bytes(), "t", None);
    let mut wb = Workbook::from_sheets(vec![sheet]);
    wb.toggle_autofilter(0, parse_range("A1").unwrap()).unwrap();
    let (vals, _, _) = wb.filter_values(0, FilterTarget::AutoFilter, 0, 100);
    assert_eq!(vals.len(), 2, "{vals:?}");
    wb.set_column_filter(
        0,
        FilterTarget::AutoFilter,
        0,
        Some(ColumnFilter::Values { allowed: ["true".to_string()].into_iter().collect(), blanks: false }),
    );
    assert_eq!(wb.filter_counts(0, FilterTarget::AutoFilter), (2, 3));
    assert_eq!(wb.raw(0, p("A3")), "TRUE", "text untouched");
    let (ps, pi) = wb.create_pivot(0, parse_range("A1").unwrap(), None).unwrap();
    wb.update_pivot(ps, pi, |d| {
        d.rows = vec![0];
        d.values = vec![PivotValue { field: 1, agg: Agg::Sum }];
    });
    assert_eq!(wb.raw(ps, p("A4")), "False");
    assert_eq!((wb.raw(ps, p("A5")), wb.raw(ps, p("B5"))), ("true", "3"));
}
