//! Excel workbook import (`.xlsx`, `.xlsm`, `.xls`, `.ods` via calamine) and
//! `.xlsx` export (via rust_xlsxwriter).
//!
//! Import turns every value into the text Excel would show (dates as ISO
//! text), so nothing is lost or reinterpreted afterwards. Export writes text
//! back as numbers/booleans/dates *only* when doing so cannot change how it
//! looks: `007`, `1.50`, `true` and 20-digit IDs stay strings.

use std::path::Path;

use calamine::{open_workbook_auto, Data, Reader};
use rust_xlsxwriter::{Format, Formula, Workbook as XlsxWorkbook};

use crate::address::{CellPos, CellRange};
use crate::date;
use crate::format::{AutoFilter, ColumnFilter, FilterOp, TableTone};
use crate::sheet::{is_formula, PackedRow, Sheet};
use crate::style::{BorderLine, CellStyle, HAlign, Rgb, VAlign};
use crate::value::{format_number, is_canonical_number};
use crate::workbook::Workbook;

pub const XLSX_MAX_ROWS: usize = 1_048_576;
pub const XLSX_MAX_COLS: usize = 16_384;

fn data_to_text(d: &Data) -> String {
    match d {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) => format_number(*f),
        Data::Bool(true) => "TRUE".into(),
        Data::Bool(false) => "FALSE".into(),
        Data::DateTime(dt) => {
            let serial = dt.as_f64();
            if dt.is_duration() {
                format_duration(serial)
            } else if (0.0..1.0).contains(&serial) && serial != 0.0 {
                let (h, m, s) = date::hms_from_serial(serial);
                format!("{h:02}:{m:02}:{s:02}")
            } else {
                date::format_serial(serial)
            }
        }
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => e.to_string(),
    }
}

fn format_duration(serial: f64) -> String {
    let total = (serial * 86_400.0).round() as i64;
    let sign = if total < 0 { "-" } else { "" };
    let t = total.abs();
    format!("{sign}{}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60)
}

fn rgb(c: &calamine::Color) -> Rgb {
    Rgb(c.red, c.green, c.blue)
}

fn border(b: &calamine::Border) -> crate::style::Border {
    use calamine::BorderStyle as B;
    let line = match b.style {
        B::None => return None,
        B::Thin | B::Hair => BorderLine::Thin,
        B::Medium | B::MediumDashed | B::MediumDashDot | B::MediumDashDotDot => BorderLine::Medium,
        B::Thick => BorderLine::Thick,
        B::Double => BorderLine::Double,
        B::Dashed | B::DashDot | B::DashDotDot | B::SlantDashDot => BorderLine::Dashed,
        B::Dotted => BorderLine::Dotted,
        _ => BorderLine::Thin,
    };
    Some((line, b.color.as_ref().map(rgb).unwrap_or(Rgb::BLACK)))
}

/// Convert a calamine cell style to ours.
fn convert_style(s: &calamine::Style) -> CellStyle {
    let mut cs = CellStyle::default();
    if let Some(f) = &s.font {
        if let Some(n) = &f.name {
            if !matches!(n.as_str(), "Calibri" | "Aptos" | "Aptos Narrow" | "Calibri Light") {
                cs.font = Some(n.clone());
            }
        }
        if let Some(sz) = f.size {
            if (sz - 11.0).abs() > 0.01 {
                cs.size_tenths = (sz * 10.0).round().clamp(10.0, 4090.0) as u16;
            }
        }
        cs.bold = f.is_bold();
        cs.italic = f.is_italic();
        cs.underline = f.has_underline();
        cs.strike = f.has_strikethrough();
        if let Some(c) = &f.color {
            if !c.is_black() {
                cs.color = Some(rgb(c));
            }
        }
    }
    if let Some(fill) = &s.fill {
        if fill.pattern != calamine::FillPattern::None {
            if let Some(c) = fill.get_color() {
                cs.fill = Some(rgb(&c));
            }
        }
    }
    if let Some(a) = &s.alignment {
        use calamine::HorizontalAlignment as H;
        use calamine::VerticalAlignment as V;
        cs.h_align = match a.horizontal {
            H::Left => HAlign::Left,
            H::Center | H::CenterContinuous => HAlign::Center,
            H::Right => HAlign::Right,
            _ => HAlign::General,
        };
        cs.v_align = match a.vertical {
            V::Top => VAlign::Top,
            V::Center => VAlign::Center,
            _ => VAlign::Bottom,
        };
        cs.wrap = a.wrap_text;
        cs.indent = a.indent.unwrap_or(0);
    }
    if let Some(nf) = &s.number_format {
        if !nf.format_code.is_empty() && !nf.format_code.eq_ignore_ascii_case("general") {
            cs.num_fmt = Some(nf.format_code.clone());
        }
    }
    if let Some(b) = &s.borders {
        cs.border_top = border(&b.top);
        cs.border_bottom = border(&b.bottom);
        cs.border_left = border(&b.left);
        cs.border_right = border(&b.right);
    }
    cs
}

pub fn read(path: &Path) -> Result<Workbook, String> {
    let mut book = open_workbook_auto(path).map_err(|e| format!("Couldn't open workbook: {e}"))?;
    let names = book.sheet_names();
    let mut sheets = Vec::with_capacity(names.len());
    let mut styles: Vec<Option<calamine::StyleRange>> = Vec::new();
    let mut merges: Vec<Vec<CellRange>> = Vec::new();
    for name in &names {
        let range = book.worksheet_range(name).map_err(|e| format!("Couldn't read sheet \"{name}\": {e}"))?;
        let formulas = book.worksheet_formula(name).ok();

        let mut grid: Vec<Vec<String>> = Vec::new();
        let mut put = |r: usize, c: usize, text: String| {
            if text.is_empty() {
                return;
            }
            if grid.len() <= r {
                grid.resize_with(r + 1, Vec::new);
            }
            let row = &mut grid[r];
            if row.len() <= c {
                row.resize(c + 1, String::new());
            }
            row[c] = text;
        };
        if let Some((r0, c0)) = range.start() {
            for (r, c, d) in range.used_cells() {
                put(r0 as usize + r, c0 as usize + c, data_to_text(d));
            }
        }
        if let Some(fr) = &formulas {
            if let Some((r0, c0)) = fr.start() {
                for (r, c, f) in fr.used_cells() {
                    if !f.is_empty() {
                        put(r0 as usize + r, c0 as usize + c, format!("={f}"));
                    }
                }
            }
        }
        let rows = grid.iter().map(|r| PackedRow::from_strs(r.iter().map(String::as_str))).collect();
        sheets.push(Sheet::from_rows(name.clone(), rows));
        match &mut book {
            calamine::Sheets::Xlsx(x) => {
                styles.push(x.worksheet_style(name).ok());
                let m = x.merge_cells_by_sheet_name(name).unwrap_or_default();
                merges.push(m.iter().map(|d| CellRange::new(CellPos::new(d.start.0, d.start.1), CellPos::new(d.end.0, d.end.1))).collect());
            }
            _ => {
                styles.push(None);
                merges.push(Vec::new());
            }
        }
    }
    let mut wb = Workbook::from_sheets(sheets);
    let layouts = if styles.iter().any(Option::is_some) { crate::xlsx_layout::read_layouts(path) } else { Default::default() };
    for (si, name) in names.iter().enumerate() {
        let mut ids: std::collections::HashMap<*const calamine::Style, u32> = std::collections::HashMap::new();
        let mut cells = std::collections::HashMap::new();
        if let Some(sr) = &styles[si] {
            for (r, c, st) in sr.cells() {
                let key = st as *const calamine::Style;
                let id = match ids.get(&key) {
                    Some(id) => *id,
                    None => {
                        let id = wb.styles.intern(convert_style(st));
                        ids.insert(key, id);
                        id
                    }
                };
                if id != 0 {
                    cells.insert(CellPos::new(r, c), id);
                }
            }
        }
        let f = wb.sheets[si].fmt_mut();
        f.cells = cells;
        f.merges = std::mem::take(&mut merges[si]).into_iter().filter(|m| !m.is_single()).collect();
        if let Some(l) = layouts.get(name) {
            f.col_widths = l.col_widths.clone();
            f.row_heights = l.row_heights.clone();
            f.hidden_cols = l.hidden_cols.clone();
            f.frozen = l.frozen;
            f.tables = l.tables.clone();
            f.autofilter = l.autofilter.clone().map(|(range, columns)| AutoFilter { range, columns });
            // Rows the file hid because of a filter are re-derived from the filter itself.
            let filtered_area = |r: u32| {
                l.autofilter.as_ref().is_some_and(|(a, cols)| !cols.is_empty() && r > a.start.row && r <= a.end.row)
                    || l.tables.iter().any(|t| !t.filters.is_empty() && t.data_rows().contains(&r))
            };
            f.hidden_rows = l.hidden_rows.iter().copied().filter(|r| !filtered_area(*r)).collect();
        }
        wb.reapply_filters(si);
    }
    Ok(wb)
}

fn to_format(s: &CellStyle) -> Format {
    use rust_xlsxwriter::{Color, FormatAlign, FormatBorder, FormatPattern, FormatUnderline};
    let mut f = Format::new();
    if let Some(n) = &s.font {
        f = f.set_font_name(n);
    }
    if s.size_tenths != 0 {
        f = f.set_font_size(s.size_pt() as f64);
    }
    if s.bold {
        f = f.set_bold();
    }
    if s.italic {
        f = f.set_italic();
    }
    if s.underline {
        f = f.set_underline(FormatUnderline::Single);
    }
    if s.strike {
        f = f.set_font_strikethrough();
    }
    if let Some(c) = s.color {
        f = f.set_font_color(Color::RGB(c.to_u32()));
    }
    if let Some(c) = s.fill {
        f = f.set_background_color(Color::RGB(c.to_u32())).set_pattern(FormatPattern::Solid);
    }
    f = match s.h_align {
        HAlign::Left => f.set_align(FormatAlign::Left),
        HAlign::Center => f.set_align(FormatAlign::Center),
        HAlign::Right => f.set_align(FormatAlign::Right),
        HAlign::General => f,
    };
    f = match s.v_align {
        VAlign::Top => f.set_align(FormatAlign::Top),
        VAlign::Center => f.set_align(FormatAlign::VerticalCenter),
        VAlign::Bottom => f,
    };
    if s.wrap {
        f = f.set_text_wrap();
    }
    if s.indent > 0 {
        f = f.set_indent(s.indent);
    }
    if let Some(n) = &s.num_fmt {
        f = f.set_num_format(n);
    }
    let line = |l: BorderLine| match l {
        BorderLine::Thin => FormatBorder::Thin,
        BorderLine::Medium => FormatBorder::Medium,
        BorderLine::Thick => FormatBorder::Thick,
        BorderLine::Dashed => FormatBorder::Dashed,
        BorderLine::Dotted => FormatBorder::Dotted,
        BorderLine::Double => FormatBorder::Double,
    };
    if let Some((l, c)) = s.border_top {
        f = f.set_border_top(line(l)).set_border_top_color(Color::RGB(c.to_u32()));
    }
    if let Some((l, c)) = s.border_bottom {
        f = f.set_border_bottom(line(l)).set_border_bottom_color(Color::RGB(c.to_u32()));
    }
    if let Some((l, c)) = s.border_left {
        f = f.set_border_left(line(l)).set_border_left_color(Color::RGB(c.to_u32()));
    }
    if let Some((l, c)) = s.border_right {
        f = f.set_border_right(line(l)).set_border_right_color(Color::RGB(c.to_u32()));
    }
    f
}

fn table_style(t: &crate::format::TableStyle) -> rust_xlsxwriter::TableStyle {
    use rust_xlsxwriter::TableStyle as T;
    let k = t.excel_index();
    match (t.tone, k) {
        (TableTone::Light, 1) => T::Light1,
        (TableTone::Light, 2) => T::Light2,
        (TableTone::Light, 3) => T::Light3,
        (TableTone::Light, 4) => T::Light4,
        (TableTone::Light, 5) => T::Light5,
        (TableTone::Light, 6) => T::Light6,
        (TableTone::Light, _) => T::Light7,
        (TableTone::Dark, 1) => T::Dark1,
        (TableTone::Dark, 2) => T::Dark2,
        (TableTone::Dark, 3) => T::Dark3,
        (TableTone::Dark, 4) => T::Dark4,
        (TableTone::Dark, 5) => T::Dark5,
        (TableTone::Dark, 6) => T::Dark6,
        (TableTone::Dark, _) => T::Dark7,
        (TableTone::Medium, 1) => T::Medium1,
        (TableTone::Medium, 2) => T::Medium2,
        (TableTone::Medium, 3) => T::Medium3,
        (TableTone::Medium, 4) => T::Medium4,
        (TableTone::Medium, 5) => T::Medium5,
        (TableTone::Medium, 6) => T::Medium6,
        (TableTone::Medium, _) => T::Medium7,
    }
}

fn filter_condition(f: &ColumnFilter) -> rust_xlsxwriter::FilterCondition {
    use rust_xlsxwriter::{FilterCondition, FilterCriteria as C};
    match f {
        ColumnFilter::Values { allowed, blanks } => {
            let mut fc = FilterCondition::new();
            for v in allowed {
                fc = fc.add_list_filter(v.as_str());
            }
            if *blanks {
                fc = fc.add_list_blanks_filter();
            }
            fc
        }
        ColumnFilter::Custom { first, second } => {
            let crit = |c: &crate::format::Criterion| match c.op {
                FilterOp::Equals => C::EqualTo,
                FilterOp::NotEquals => C::NotEqualTo,
                FilterOp::Greater => C::GreaterThan,
                FilterOp::GreaterOrEqual => C::GreaterThanOrEqualTo,
                FilterOp::Less => C::LessThan,
                FilterOp::LessOrEqual => C::LessThanOrEqualTo,
                FilterOp::BeginsWith => C::BeginsWith,
                FilterOp::EndsWith => C::EndsWith,
                FilterOp::Contains => C::Contains,
                FilterOp::NotContains => C::DoesNotContain,
            };
            let add = |fc: FilterCondition, c: &crate::format::Criterion| match crate::value::parse_number(&c.value) {
                Some(n) if !matches!(c.op, FilterOp::BeginsWith | FilterOp::EndsWith | FilterOp::Contains | FilterOp::NotContains) => {
                    fc.add_custom_filter(crit(c), n)
                }
                _ => fc.add_custom_filter(crit(c), c.value.as_str()),
            };
            let mut fc = add(FilterCondition::new(), first);
            if let Some((and, c)) = second {
                if !and {
                    fc = fc.add_custom_boolean_or();
                }
                fc = add(fc, c);
            }
            fc
        }
    }
}

pub fn write(wb: &Workbook, path: &Path) -> Result<(), String> {
    let mut out = XlsxWorkbook::new();
    let mut formats: std::collections::HashMap<(u32, u8), Format> = std::collections::HashMap::new();
    // kind: 0 = as styled, 1 = with yyyy-mm-dd, 2 = with yyyy-mm-dd hh:mm:ss
    let mut fmt_for = |id: u32, kind: u8| -> Format {
        formats
            .entry((id, kind))
            .or_insert_with(|| {
                let mut s = wb.styles.get(id).clone();
                if kind > 0 && s.num_fmt.is_none() {
                    s.num_fmt = Some(if kind == 1 { "yyyy-mm-dd".into() } else { "yyyy-mm-dd hh:mm:ss".into() });
                }
                to_format(&s)
            })
            .clone()
    };
    let err = |sheet: &str, e: rust_xlsxwriter::XlsxError| format!("{sheet}: {e}");
    for (si, sheet) in wb.sheets().iter().enumerate() {
        if sheet.row_count() > XLSX_MAX_ROWS || sheet.max_cols() > XLSX_MAX_COLS {
            return Err(format!(
                "Sheet \"{}\" has {} rows. The .xlsx file format itself can't hold more than {} rows × {} columns — save it as CSV instead (rxcel has no limit).",
                sheet.name,
                sheet.row_count(),
                XLSX_MAX_ROWS,
                XLSX_MAX_COLS
            ));
        }
        let fm = &sheet.fmt;
        let name = sheet.name.clone();
        let ws = out.add_worksheet();
        ws.set_name(&sheet.name).map_err(|e| e.to_string())?;
        for (&col, &w) in &fm.col_widths {
            if (col as usize) < XLSX_MAX_COLS {
                ws.set_column_width_pixels(col as u16, w.round().max(0.0) as u32).map_err(|e| err(&name, e))?;
            }
        }
        for (&col, &id) in &fm.col_styles {
            if (col as usize) < XLSX_MAX_COLS {
                ws.set_column_format(col as u16, &fmt_for(id, 0)).map_err(|e| err(&name, e))?;
            }
        }
        for &col in &fm.hidden_cols {
            if (col as usize) < XLSX_MAX_COLS {
                ws.set_column_hidden(col as u16).map_err(|e| err(&name, e))?;
            }
        }
        for (&row, &h) in &fm.row_heights {
            if (row as usize) < XLSX_MAX_ROWS {
                ws.set_row_height_pixels(row, h.round().max(0.0) as u32).map_err(|e| err(&name, e))?;
            }
        }
        for (&row, &id) in &fm.row_styles {
            if (row as usize) < XLSX_MAX_ROWS {
                ws.set_row_format(row, &fmt_for(id, 0)).map_err(|e| err(&name, e))?;
            }
        }
        for m in &fm.merges {
            let anchor = fm.style_id(m.start);
            ws.merge_range(m.start.row, m.start.col as u16, m.end.row, m.end.col as u16, "", &fmt_for(anchor, 0))
                .map_err(|e| err(&name, e))?;
        }
        for (r, row) in sheet.rows().iter().enumerate() {
            for (c, (raw, _)) in row.iter().enumerate() {
                if raw.is_empty() {
                    continue;
                }
                let (r32, c16) = (r as u32, c as u16);
                let pos = CellPos::new(r32, c as u32);
                let id = fm.style_id(pos);
                let has_nf = wb.styles.get(id).num_fmt.is_some();
                let res = if is_formula(raw) {
                    let cached = wb.value(si, pos).display();
                    ws.write_formula_with_format(r32, c16, Formula::new(raw).set_result(cached), &fmt_for(id, 0))
                } else if let Some(n) = is_canonical_number(raw) {
                    ws.write_number_with_format(r32, c16, n, &fmt_for(id, 0))
                } else if raw == "TRUE" || raw == "FALSE" {
                    ws.write_boolean_with_format(r32, c16, raw == "TRUE", &fmt_for(id, 0))
                } else if let Some(serial) = iso_exact(raw) {
                    let kind = if has_nf {
                        0
                    } else if raw.len() == 10 {
                        1
                    } else {
                        2
                    };
                    ws.write_number_with_format(r32, c16, serial, &fmt_for(id, kind))
                } else {
                    ws.write_string_with_format(r32, c16, raw, &fmt_for(id, 0))
                };
                res.map_err(|e| format!("{}!{}: {e}", sheet.name, pos))?;
            }
        }
        // Formatted empty cells (fills, borders) still need to be written.
        for (pos, id) in &fm.cells {
            if *id != 0
                && sheet.raw(*pos).is_empty()
                && fm.merge_at(*pos).is_none_or(|m| m.start == *pos)
                && (pos.row as usize) < XLSX_MAX_ROWS
            {
                ws.write_blank(pos.row, pos.col as u16, &fmt_for(*id, 0)).map_err(|e| err(&name, e))?;
            }
        }
        let mut hidden: std::collections::BTreeSet<u32> = fm.hidden_rows.clone();
        let (rows, _) = (sheet.row_count() as u32, 0);
        for r in 0..rows {
            if fm.filtered.get(r) {
                hidden.insert(r);
            }
        }
        for t in &fm.tables {
            let headers: Vec<rust_xlsxwriter::TableColumn> = (t.range.start.col..=t.range.end.col)
                .map(|c| rust_xlsxwriter::TableColumn::new().set_header(wb.display(si, CellPos::new(t.header_row(), c)).text.into_owned()))
                .collect();
            let table = rust_xlsxwriter::Table::new()
                .set_name(&t.name)
                .set_style(table_style(&t.style))
                .set_banded_rows(t.banded_rows)
                .set_banded_columns(t.banded_cols)
                .set_first_column(t.first_col)
                .set_last_column(t.last_col)
                .set_autofilter(t.filter_buttons)
                .set_total_row(t.total_row)
                .set_columns(&headers);
            ws.add_table(t.range.start.row, t.range.start.col as u16, t.range.end.row, t.range.end.col as u16, &table)
                .map_err(|e| err(&name, e))?;
        }
        if let Some(af) = &fm.autofilter {
            ws.autofilter(af.range.start.row, af.range.start.col as u16, af.range.end.row, af.range.end.col as u16)
                .map_err(|e| err(&name, e))?;
            for (col, f) in &af.columns {
                ws.filter_column(*col as u16, &filter_condition(f)).map_err(|e| err(&name, e))?;
            }
            ws.filter_automatic_off();
        }
        for r in hidden {
            if (r as usize) < XLSX_MAX_ROWS {
                ws.set_row_hidden(r).map_err(|e| err(&name, e))?;
            }
        }
        if fm.frozen != (0, 0) {
            ws.set_freeze_panes(fm.frozen.0, fm.frozen.1 as u16).map_err(|e| err(&name, e))?;
        }
    }
    out.save(path).map_err(|e| format!("Couldn't save: {e}"))
}

/// Exactly `YYYY-MM-DD` or `YYYY-MM-DD HH:MM:SS` (formats we can reproduce in Excel).
fn iso_exact(s: &str) -> Option<f64> {
    let ok_shape = match s.len() {
        10 => true,
        19 => s.as_bytes()[10] == b' ',
        _ => false,
    };
    if !ok_shape || s.as_bytes()[4] != b'-' {
        return None;
    }
    let serial = date::parse_iso(s)?;
    (date::format_serial(serial) == s || (s.ends_with("00:00:00") && date::format_serial(serial) == s[..10])).then_some(serial)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xlsx_roundtrip_preserves_text() {
        let dir = std::env::temp_dir().join(format!("rxcel-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.xlsx");
        let mut wb = Workbook::new();
        let cells = [
            ("A1", "007"),
            ("B1", "true"),
            ("C1", "TRUE"),
            ("D1", "42"),
            ("E1", "2024-01-31"),
            ("F1", "Año ñandú"),
            ("G1", "=D1*2"),
            ("H1", "4111111111111111"),
            ("I1", "1/2"),
        ];
        for (a, t) in cells {
            wb.set_cell(0, crate::parse_a1(a).unwrap(), t);
        }
        write(&wb, &path).unwrap();
        let back = read(&path).unwrap();
        for (a, t) in cells {
            assert_eq!(back.raw(0, crate::parse_a1(a).unwrap()), t, "{a}");
        }
        assert_eq!(back.value(0, crate::parse_a1("G1").unwrap()), crate::Value::Number(84.0));
        std::fs::remove_dir_all(&dir).ok();
    }
}
