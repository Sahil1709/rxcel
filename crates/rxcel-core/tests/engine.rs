use rxcel_core::csv;
use rxcel_core::{parse_a1, CellPos, CellRange, ErrorKind, Value, Workbook};

fn p(a: &str) -> CellPos {
    parse_a1(a).unwrap()
}

fn book(cells: &[(&str, &str)]) -> Workbook {
    let mut wb = Workbook::new();
    wb.set_cells(0, cells.iter().map(|(a, t)| (p(a), *t)));
    wb
}

fn v(wb: &Workbook, a: &str) -> Value {
    wb.value(0, p(a))
}

fn n(x: f64) -> Value {
    Value::Number(x)
}

fn eval(wb: &mut Workbook, f: &str) -> Value {
    wb.eval_formula(0, p("Z1000"), f)
}

#[test]
fn arithmetic_and_precedence() {
    let mut wb = book(&[("A1", "2"), ("A2", "3"), ("A3", "true"), ("A4", "007"), ("A5", "hello")]);
    assert_eq!(eval(&mut wb, "=A1+A2*2"), n(8.0));
    assert_eq!(eval(&mut wb, "=-A1^2"), n(4.0));
    assert_eq!(eval(&mut wb, "=2^3^2"), n(64.0));
    assert_eq!(eval(&mut wb, "=A3+1"), n(2.0));
    assert_eq!(eval(&mut wb, "=A4*2"), n(14.0));
    assert_eq!(eval(&mut wb, "=A5+1"), Value::Error(ErrorKind::Value));
    assert_eq!(eval(&mut wb, "=1/0"), Value::Error(ErrorKind::Div0));
    assert_eq!(eval(&mut wb, "=10%"), n(0.1));
    assert_eq!(eval(&mut wb, "=\"a\"&1&TRUE"), Value::text("a1TRUE"));
    assert_eq!(eval(&mut wb, "=\"abc\"=\"ABC\""), Value::Bool(true));
    assert_eq!(eval(&mut wb, "=0.1+0.2=0.3"), Value::Bool(false), "honest float compare");
    // Stored text is never changed by evaluation.
    assert_eq!(wb.raw(0, p("A3")), "true");
    assert_eq!(wb.raw(0, p("A4")), "007");
}

#[test]
fn aggregates_ignore_text_in_ranges() {
    let mut wb = book(&[("A1", "1"), ("A2", "2"), ("A3", "x"), ("A4", ""), ("A5", "4"), ("B1", "=SUM(A1:A5)")]);
    assert_eq!(v(&wb, "B1"), n(7.0));
    assert_eq!(eval(&mut wb, "=AVERAGE(A:A)"), n(7.0 / 3.0));
    assert_eq!(eval(&mut wb, "=COUNT(A1:A5)"), n(3.0));
    assert_eq!(eval(&mut wb, "=COUNTA(A1:A5)"), n(4.0));
    assert_eq!(eval(&mut wb, "=COUNTBLANK(A1:A5)"), n(1.0));
    assert_eq!(eval(&mut wb, "=MAX(A1:A5,10)"), n(10.0));
    assert_eq!(eval(&mut wb, "=MIN(A:A)"), n(1.0));
    assert_eq!(eval(&mut wb, "=SUM(\"5\",1)"), n(6.0));
    assert_eq!(eval(&mut wb, "=MEDIAN(1,3,2,4)"), n(2.5));
}

#[test]
fn logic_and_text() {
    let mut wb = book(&[("A1", "Año Nuevo"), ("A2", "  lots   of  space ")]);
    assert_eq!(eval(&mut wb, "=IF(1>2,\"y\",\"n\")"), Value::text("n"));
    assert_eq!(eval(&mut wb, "=IF(TRUE,1)"), n(1.0));
    assert_eq!(eval(&mut wb, "=IFERROR(1/0,\"oops\")"), Value::text("oops"));
    assert_eq!(eval(&mut wb, "=AND(TRUE,1,\"true\"=\"TRUE\")"), Value::Bool(true));
    assert_eq!(eval(&mut wb, "=LEN(A1)"), n(9.0), "chars, not bytes");
    assert_eq!(eval(&mut wb, "=UPPER(A1)"), Value::text("AÑO NUEVO"));
    assert_eq!(eval(&mut wb, "=LEFT(A1,3)"), Value::text("Año"));
    assert_eq!(eval(&mut wb, "=MID(A1,5,5)"), Value::text("Nuevo"));
    assert_eq!(eval(&mut wb, "=TRIM(A2)"), Value::text("lots of space"));
    assert_eq!(eval(&mut wb, "=FIND(\"N\",A1)"), n(5.0));
    assert_eq!(eval(&mut wb, "=SEARCH(\"nue\",A1)"), n(5.0));
    assert_eq!(eval(&mut wb, "=SUBSTITUTE(\"a-b-c\",\"-\",\"+\",2)"), Value::text("a-b+c"));
    assert_eq!(eval(&mut wb, "=TEXTJOIN(\", \",TRUE,\"a\",\"\",\"b\")"), Value::text("a, b"));
    assert_eq!(eval(&mut wb, "=PROPER(\"hello wORLD\")"), Value::text("Hello World"));
    assert_eq!(eval(&mut wb, "=TEXT(1234.567,\"#,##0.00\")"), Value::text("1,234.57"));
    assert_eq!(eval(&mut wb, "=ROUND(2.675,2)"), n(2.68));
}

#[test]
fn dates_are_iso_and_unambiguous() {
    let mut wb = book(&[("A1", "2024-01-31"), ("A2", "3/4/5")]);
    assert_eq!(eval(&mut wb, "=DATE(2024,1,31)").display(), "2024-01-31");
    assert_eq!(eval(&mut wb, "=A1+1").display(), "45323", "text date + n is a number");
    assert_eq!(eval(&mut wb, "=DATE(2024,1,31)+1").display(), "2024-02-01");
    assert_eq!(eval(&mut wb, "=YEAR(A1)"), n(2024.0));
    assert_eq!(eval(&mut wb, "=EOMONTH(A1,1)").display(), "2024-02-29");
    assert_eq!(eval(&mut wb, "=A2+1"), Value::Error(ErrorKind::Value), "ambiguous dates are not guessed");
    assert_eq!(eval(&mut wb, "=WEEKDAY(A1)"), n(4.0));
    assert_eq!(eval(&mut wb, "=DAYS(\"2024-03-01\",A1)"), n(30.0));
}

#[test]
fn lookups_and_conditionals() {
    let mut wb = book(&[
        ("A1", "apple"),
        ("B1", "3"),
        ("A2", "banana"),
        ("B2", "5"),
        ("A3", "cherry"),
        ("B3", "7"),
        ("D1", "10"),
        ("D2", "20"),
        ("D3", "30"),
        ("E1", "low"),
        ("E2", "mid"),
        ("E3", "high"),
    ]);
    assert_eq!(eval(&mut wb, "=VLOOKUP(\"BANANA\",A1:B3,2,FALSE)"), n(5.0));
    assert_eq!(eval(&mut wb, "=VLOOKUP(\"b*\",A1:B3,2,FALSE)"), n(5.0));
    assert_eq!(eval(&mut wb, "=VLOOKUP(\"kiwi\",A1:B3,2,FALSE)"), Value::Error(ErrorKind::NA));
    assert_eq!(eval(&mut wb, "=VLOOKUP(25,D1:E3,2)"), Value::text("mid"));
    assert_eq!(eval(&mut wb, "=VLOOKUP(\"x\",A1:B3,3,FALSE)"), Value::Error(ErrorKind::Ref));
    assert_eq!(eval(&mut wb, "=INDEX(A1:B3,3,2)"), n(7.0));
    assert_eq!(eval(&mut wb, "=MATCH(\"cherry\",A:A,0)"), n(3.0));
    assert_eq!(eval(&mut wb, "=XLOOKUP(\"cherry\",A1:A3,B1:B3)"), n(7.0));
    assert_eq!(eval(&mut wb, "=XLOOKUP(\"nope\",A1:A3,B1:B3,\"none\")"), Value::text("none"));
    assert_eq!(eval(&mut wb, "=COUNTIF(B1:B3,\">4\")"), n(2.0));
    assert_eq!(eval(&mut wb, "=COUNTIF(A:A,\"*an*\")"), n(1.0));
    assert_eq!(eval(&mut wb, "=SUMIF(A1:A3,\"<>apple\",B1:B3)"), n(12.0));
    assert_eq!(eval(&mut wb, "=SUMIFS(B1:B3,B1:B3,\">=3\",A1:A3,\"c*\")"), n(7.0));
    assert_eq!(eval(&mut wb, "=AVERAGEIF(B1:B3,\">3\")"), n(6.0));
}

#[test]
fn circular_and_bad_formulas_are_reported() {
    let wb = book(&[("A1", "=B1"), ("B1", "=A1+1"), ("C1", "=SUM(1,"), ("D1", "=NOPE(1)"), ("E1", "=Missing!A1")]);
    assert_eq!(v(&wb, "A1"), Value::Error(ErrorKind::Circ));
    assert_eq!(v(&wb, "C1"), Value::Error(ErrorKind::Parse));
    assert_eq!(v(&wb, "D1"), Value::Error(ErrorKind::Name));
    assert_eq!(v(&wb, "E1"), Value::Error(ErrorKind::Ref));
    assert_eq!(wb.raw(0, p("C1")), "=SUM(1,", "bad formula text is kept for fixing");
}

#[test]
fn cross_sheet_and_rename() {
    let mut wb = book(&[("A1", "=Data!B2*2")]);
    let s = wb.add_sheet();
    wb.rename_sheet(s, "Data").unwrap();
    wb.set_cell(s, p("B2"), "21");
    assert_eq!(v(&wb, "A1"), n(42.0));
    wb.rename_sheet(s, "My Data").unwrap();
    assert_eq!(wb.raw(0, p("A1")), "='My Data'!B2*2");
    assert_eq!(v(&wb, "A1"), n(42.0));
    wb.undo();
    assert_eq!(wb.raw(0, p("A1")), "=Data!B2*2");
}

#[test]
fn insert_and_delete_rows_rewrite_references() {
    let mut wb = book(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("B1", "=SUM(A1:A3)"), ("C1", "=A3*10"), ("D1", "=$A$2")]);
    wb.insert_rows(0, 1, 2); // insert 2 rows before row 2
    assert_eq!(wb.raw(0, p("B1")), "=SUM(A1:A5)");
    assert_eq!(wb.raw(0, p("C1")), "=A5*10");
    assert_eq!(wb.raw(0, p("D1")), "=$A$4");
    assert_eq!(v(&wb, "B1"), n(6.0));
    wb.delete_rows(0, 4, 1); // delete row 5 (old A3)
    assert_eq!(wb.raw(0, p("C1")), "=#REF!*10");
    assert_eq!(wb.raw(0, p("B1")), "=SUM(A1:A4)");
    assert_eq!(v(&wb, "B1"), n(3.0));
    // Undo everything: exact original state.
    wb.undo();
    wb.undo();
    assert_eq!(wb.raw(0, p("B1")), "=SUM(A1:A3)");
    assert_eq!(wb.raw(0, p("C1")), "=A3*10");
    assert_eq!(v(&wb, "C1"), n(30.0));
    wb.redo();
    assert_eq!(wb.raw(0, p("B1")), "=SUM(A1:A5)");
}

#[test]
fn insert_and_delete_columns() {
    let mut wb = book(&[("A1", "1"), ("B1", "2"), ("C1", "=A1+B1")]);
    wb.insert_cols(0, 1, 1);
    assert_eq!(wb.raw(0, p("D1")), "=A1+C1");
    assert_eq!(v(&wb, "D1"), n(3.0));
    wb.delete_cols(0, 0, 1);
    assert_eq!(wb.raw(0, p("C1")), "=#REF!+B1");
    wb.undo();
    wb.undo();
    assert_eq!(wb.raw(0, p("C1")), "=A1+B1");
}

#[test]
fn paste_and_fill_shift_relative_refs() {
    let mut wb = book(&[("A1", "1"), ("A2", "2"), ("A3", "3"), ("B1", "=A1*$A$1")]);
    wb.fill(0, CellRange::new(p("B1"), p("B3")), true);
    assert_eq!(wb.raw(0, p("B3")), "=A3*$A$1");
    assert_eq!(v(&wb, "B3"), n(3.0));
    wb.paste(0, p("D2"), &[vec!["=A1*$A$1".into()]], Some(p("B1")));
    assert_eq!(wb.raw(0, p("D2")), "=C2*$A$1");
}

#[test]
fn sort_keeps_rows_together_and_blanks_last() {
    let mut wb =
        book(&[("A1", "name"), ("B1", "n"), ("A2", "b"), ("B2", "2"), ("A3", ""), ("B3", "9"), ("A4", "a"), ("B4", "10"), ("C2", "=B2*2")]);
    wb.sort_rows(0, 1, 3, 0, true);
    assert_eq!(wb.raw(0, p("A2")), "a");
    assert_eq!(wb.raw(0, p("B2")), "10");
    assert_eq!(wb.raw(0, p("A3")), "b");
    assert_eq!(wb.raw(0, p("C3")), "=B3*2", "formula moved with its row");
    assert_eq!(v(&wb, "C3"), n(4.0));
    assert_eq!(wb.raw(0, p("B4")), "9", "blank key sorted last");
    wb.sort_rows(0, 1, 3, 1, false);
    assert_eq!(wb.raw(0, p("B2")), "10", "numeric, not text, order");
    wb.undo();
    wb.undo();
    assert_eq!(wb.raw(0, p("A2")), "b");
}

#[test]
fn undo_restores_exact_csv_bytes() {
    let src = b"a,b\n1,2\n";
    let (sheet, d, _) = csv::read(src, "t", None);
    let mut wb = Workbook::from_sheets(vec![sheet]);
    wb.set_cell(0, p("E1"), "far away");
    wb.set_cell(0, p("A10"), "way down");
    assert!(wb.is_dirty());
    wb.undo();
    wb.undo();
    assert!(!wb.is_dirty());
    let (out, _) = csv::write(wb.sheet(0), &d);
    assert_eq!(out, src);
}

#[test]
fn find_and_replace() {
    let mut wb = book(&[("A1", "Señor"), ("B1", "x"), ("A2", "señora"), ("C3", "SEÑOR")]);
    let opts = rxcel_core::FindOptions::default();
    let a = wb.find_next(0, p("A1"), "señor", &opts).unwrap();
    assert_eq!(a, p("A2"));
    let b = wb.find_next(0, a, "señor", &opts).unwrap();
    assert_eq!(b, p("C3"));
    assert_eq!(wb.find_next(0, b, "señor", &opts).unwrap(), p("A1"), "wraps");
    let k = wb.replace_all(0, "x", "y", &opts);
    assert_eq!(k, 1);
    assert_eq!(wb.raw(0, p("B1")), "y");
}

#[test]
fn more_rows_than_excel() {
    // 1.5 million rows — Excel stops at 1,048,576.
    let rows = 1_500_000;
    let mut text = String::with_capacity(rows * 12);
    text.push_str("id,val\n");
    for i in 0..rows {
        text.push_str(&format!("{i},{}\n", i % 10));
    }
    let (sheet, d, _) = csv::read(text.as_bytes(), "big", None);
    assert_eq!(sheet.row_count(), rows + 1);
    let mut wb = Workbook::from_sheets(vec![sheet]);
    wb.set_cell(0, CellPos::new(0, 3), "=SUM(B:B)");
    assert_eq!(wb.value(0, CellPos::new(0, 3)), n(4.5 * rows as f64));
    wb.set_cell(0, CellPos::new(1_400_000, 1), "100");
    assert_eq!(wb.raw(0, CellPos::new(1_400_000, 1)), "100");
    let per_row = wb.memory_bytes() as f64 / rows as f64;
    assert!(per_row < 40.0, "compact storage: {per_row:.1} bytes/row");
    wb.undo();
    wb.undo();
    let (out, _) = csv::write(wb.sheet(0), &d);
    assert!(out == text.as_bytes(), "undo restores the exact original bytes");
}

#[test]
fn fill_handle_series_and_repeat() {
    let mut wb = book(&[("A1", "1"), ("A2", "3"), ("B1", "x"), ("C1", "=A1*2")]);
    wb.fill_range(0, CellRange::new(p("A1"), p("C2")), CellRange::new(p("A1"), p("C5")));
    assert_eq!(wb.raw(0, p("A3")), "5");
    assert_eq!(wb.raw(0, p("A5")), "9");
    assert_eq!(wb.raw(0, p("B3")), "x");
    assert_eq!(wb.raw(0, p("C3")), "=A3*2");
    assert_eq!(v(&wb, "C5"), n(18.0));
}
