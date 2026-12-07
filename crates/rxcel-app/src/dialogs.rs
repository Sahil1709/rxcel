//! Dialog windows: Format Cells, Create Table, Create PivotTable, Custom
//! AutoFilter, row/column size, confirmations and messages.

use std::path::PathBuf;

use eframe::egui::{self, Key, RichText};
use rxcel_core::format::{ColumnFilter, Criterion, FilterOp, TableStyle};
use rxcel_core::io::FileFormat;
use rxcel_core::numfmt::NumFormat;
use rxcel_core::style::{BorderLine, BorderPreset, CellStyle, HAlign, Rgb, StylePatch, VAlign};
use rxcel_core::{CellRange, FilterTarget};

use crate::app::App;
use crate::theme::MUTED;
use crate::widgets::{c32, color_grid};

pub struct FormatDlg {
    tab: usize,
    orig: CellStyle,
    s: CellStyle,
    category: usize,
    decimals: u32,
    thousands: bool,
    symbol: usize,
    code: String,
    borders: Vec<BorderPreset>,
    line: BorderLine,
    border_color: Rgb,
    merge: bool,
    merge_orig: bool,
    sample: rxcel_core::Value,
    /// The code the Number tab produced when the dialog opened (unchanged = keep the cell's format).
    initial_code: Option<String>,
}

pub enum Dialog {
    FormatCells(Box<FormatDlg>),
    CreateTable { range: String, headers: bool, style: TableStyle },
    CreatePivot { source: String, new_sheet: bool, dest: String },
    Size { rows: bool, value: String },
    ConfirmMerge { range: CellRange, center: bool, across: bool },
    CustomFilter { target: FilterTarget, col: u32, header: String, op1: FilterOp, v1: String, and: bool, op2: Option<FilterOp>, v2: String },
    CsvFormatting { path: PathBuf },
}

const CATEGORIES: [&str; 10] =
    ["General", "Number", "Currency", "Accounting", "Date", "Time", "Percentage", "Scientific", "Text", "Custom"];
const SYMBOLS: [&str; 6] = ["$", "€", "£", "¥", "₹", "None"];
const DATE_FORMATS: [&str; 8] =
    ["yyyy-mm-dd", "m/d/yyyy", "d/m/yyyy", "d-mmm-yy", "d-mmm-yyyy", "mmm d, yyyy", "dddd, mmmm d, yyyy", "mmmm yyyy"];
const TIME_FORMATS: [&str; 5] = ["h:mm", "h:mm:ss", "h:mm AM/PM", "h:mm:ss AM/PM", "yyyy-mm-dd h:mm"];
const CUSTOM_FORMATS: [&str; 12] =
    ["General", "0", "0.00", "#,##0", "#,##0.00", "#,##0;[Red]-#,##0", "0%", "0.00%", "0.00E+00", "@", "000000", "#,##0,\"K\""];

fn guess_category(code: Option<&str>) -> usize {
    let Some(c) = code else { return 0 };
    let nf = NumFormat::parse(c);
    if nf.is_date() {
        return if c.contains('d') || c.contains('y') { 4 } else { 5 };
    }
    if c == "@" {
        return 8;
    }
    if c.contains('%') {
        return 6;
    }
    if c.contains("E+") || c.contains("E-") {
        return 7;
    }
    if c.contains("_(") {
        return 3;
    }
    if SYMBOLS.iter().any(|s| *s != "None" && c.contains(*s)) {
        return 2;
    }
    if c.chars().all(|ch| "0#,.;-[]Red()".contains(ch)) {
        return 1;
    }
    9
}

impl FormatDlg {
    fn build_code(&self) -> Option<String> {
        let dec = if self.decimals > 0 { format!(".{}", "0".repeat(self.decimals as usize)) } else { String::new() };
        let sym = SYMBOLS[self.symbol];
        let sym = if sym == "None" { "" } else { sym };
        Some(match self.category {
            0 => return None,
            1 => format!("{}0{dec}", if self.thousands { "#,##" } else { "" }),
            2 => format!("{sym}#,##0{dec}"),
            3 => format!("_({sym}* #,##0{dec}_);_({sym}* (#,##0{dec});_({sym}* \"-\"??_);_(@_)"),
            6 => format!("0{dec}%"),
            7 => format!("0{dec}E+00"),
            8 => "@".into(),
            _ => self.code.clone(),
        })
    }
}

impl Dialog {
    pub fn format_cells(app: &App) -> Dialog {
        let a = app.view().anchor;
        let s = app.wb.style(app.active, a).clone();
        let category = guess_category(s.num_fmt.as_deref());
        let decimals = s.num_fmt.as_deref().and_then(|c| NumFormat::parse(c).decimals()).unwrap_or(2) as u32;
        let merged = app.wb.sheet(app.active).fmt.merge_at(a).is_some();
        let sample = app.wb.value(app.active, a);
        let mut d = Box::new(FormatDlg {
            tab: 0,
            orig: s.clone(),
            code: s.num_fmt.clone().unwrap_or_else(|| "General".into()),
            thousands: s.num_fmt.as_deref().is_some_and(|c| c.contains(',')),
            symbol: SYMBOLS.iter().position(|x| s.num_fmt.as_deref().is_some_and(|c| c.contains(*x))).unwrap_or(0),
            s,
            category,
            decimals,
            borders: vec![],
            line: BorderLine::Thin,
            border_color: Rgb::BLACK,
            merge: merged,
            merge_orig: merged,
            sample,
            initial_code: None,
        });
        d.initial_code = d.build_code();
        Dialog::FormatCells(d)
    }

    pub fn is_modal(&self) -> bool {
        true
    }
}

/// Draw every open dialog/modal.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if let Some((path, _)) = &app.loading {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        egui::Modal::new(egui::Id::unique("loading")).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Opening {name}…"));
            });
        });
    }

    if let Some(p) = app.pending.clone() {
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("save_changes")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading("rxcel");
            ui.add_space(6.0);
            ui.label(format!("Do you want to save the changes you made to {}?", app.doc_name()));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("  Save  ").clicked() {
                    choice = Some(0);
                }
                if ui.button("Don't Save").clicked() {
                    choice = Some(1);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(2);
                }
            });
        });
        match choice {
            Some(0) => {
                app.pending = None;
                app.save(false);
                if !app.wb.is_dirty() {
                    app.perform(p);
                }
            }
            Some(1) => {
                app.pending = None;
                app.perform(p);
            }
            Some(2) => app.pending = None,
            _ => {}
        }
    }

    if !app.notes.is_empty() {
        let mut close = false;
        egui::Modal::new(egui::Id::unique("notes")).show(ctx, |ui| {
            ui.set_max_width(480.0);
            for n in &app.notes {
                ui.label(n);
                ui.add_space(4.0);
            }
            ui.add_space(6.0);
            if ui.button("  OK  ").clicked() || ui.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Escape)) {
                close = true;
            }
        });
        if close {
            app.notes.clear();
        }
    }

    if let Some((idx, mut name, first)) = app.rename.take() {
        let mut done = None;
        egui::Modal::new(egui::Id::unique("rename")).show(ctx, |ui| {
            ui.label("Sheet name:");
            let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(240.0));
            if first {
                r.request_focus();
            }
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    done = Some(false);
                }
            });
        });
        match done {
            Some(true) => {
                if let Err(e) = app.wb.rename_sheet(idx, &name) {
                    app.notes.push(e);
                }
            }
            Some(false) => {}
            None => app.rename = Some((idx, name, false)),
        }
    }

    if app.find.open {
        app.find_window(ctx);
    }

    let Some(dialog) = app.dialog.take() else { return };
    app.dialog = match dialog {
        Dialog::FormatCells(d) => format_cells(app, ctx, d),
        Dialog::CreateTable { mut range, mut headers, style } => {
            let mut done = None;
            egui::Modal::new(egui::Id::unique("create_table")).show(ctx, |ui| {
                ui.heading("Create Table");
                ui.label("Where is the data for your table?");
                ui.add(egui::TextEdit::singleline(&mut range).desired_width(260.0));
                ui.checkbox(&mut headers, "My table has headers");
                ui.add_space(6.0);
                ok_cancel(ui, &mut done);
            });
            match done {
                Some(true) => {
                    match rxcel_core::parse_range(&range) {
                        Some(r) => match app.wb.create_table(app.active, r, headers, style) {
                            Ok(_) => {
                                app.ribbon_tab = crate::app::RibbonTab::TableDesign;
                                app.needs_autofit = true;
                            }
                            Err(e) => app.notes.push(e),
                        },
                        None => app.notes.push(format!("\"{range}\" isn't a valid range.")),
                    }
                    None
                }
                Some(false) => None,
                None => Some(Dialog::CreateTable { range, headers, style }),
            }
        }
        Dialog::CreatePivot { mut source, mut new_sheet, mut dest } => {
            let mut done = None;
            egui::Modal::new(egui::Id::unique("create_pivot")).show(ctx, |ui| {
                ui.heading("Create PivotTable");
                ui.label("Select a table or range:");
                ui.add(egui::TextEdit::singleline(&mut source).desired_width(300.0));
                ui.add_space(6.0);
                ui.label("Choose where you want the PivotTable to be placed:");
                ui.radio_value(&mut new_sheet, true, "New Worksheet");
                ui.radio_value(&mut new_sheet, false, "Existing Worksheet");
                if !new_sheet {
                    ui.horizontal(|ui| {
                        ui.label("Location:");
                        ui.add(egui::TextEdit::singleline(&mut dest).hint_text("e.g. H2").desired_width(160.0));
                    });
                }
                ui.add_space(6.0);
                ok_cancel(ui, &mut done);
            });
            match done {
                Some(true) => {
                    create_pivot(app, &source, new_sheet, &dest);
                    None
                }
                Some(false) => None,
                None => Some(Dialog::CreatePivot { source, new_sheet, dest }),
            }
        }
        Dialog::Size { rows, mut value } => {
            let mut done = None;
            egui::Modal::new(egui::Id::unique("size")).show(ctx, |ui| {
                ui.heading(if rows { "Row Height" } else { "Column Width" });
                ui.horizontal(|ui| {
                    ui.label(if rows { "Row height (points):" } else { "Column width (characters):" });
                    let r = ui.add(egui::TextEdit::singleline(&mut value).desired_width(80.0));
                    r.request_focus();
                });
                ui.add_space(6.0);
                ok_cancel(ui, &mut done);
            });
            match done {
                Some(true) => {
                    if let Ok(v) = value.trim().parse::<f32>() {
                        let sel = app.view().selection();
                        if rows {
                            let px = (v / 0.75).max(0.0);
                            let end = if sel.is_whole_cols() { sel.start.row } else { sel.end.row };
                            app.wb.set_row_heights(app.active, sel.start.row..=end.min(sel.start.row + 1_000_000), Some(px));
                        } else {
                            let px = (v * 7.0 + 5.0).max(0.0);
                            let end = if sel.is_whole_rows() { sel.start.col } else { sel.end.col };
                            app.wb.set_col_widths(app.active, sel.start.col..=end.min(sel.start.col + 16_384), Some(px));
                        }
                    }
                    None
                }
                Some(false) => None,
                None => Some(Dialog::Size { rows, value }),
            }
        }
        Dialog::ConfirmMerge { range, center, across } => {
            let mut done = None;
            egui::Modal::new(egui::Id::unique("merge")).show(ctx, |ui| {
                ui.set_max_width(380.0);
                ui.label("Merging cells only keeps the upper-left value and discards other values.");
                ui.add_space(6.0);
                ok_cancel(ui, &mut done);
            });
            match done {
                Some(true) => {
                    app.do_merge(range, center, across);
                    None
                }
                Some(false) => None,
                None => Some(Dialog::ConfirmMerge { range, center, across }),
            }
        }
        Dialog::CustomFilter { target, col, header, mut op1, mut v1, mut and, mut op2, mut v2 } => {
            let mut done = None;
            egui::Modal::new(egui::Id::unique("custom_filter")).show(ctx, |ui| {
                ui.heading("Custom AutoFilter");
                ui.label(format!("Show rows where \"{header}\":"));
                op_row(ui, "op1", &mut op1, &mut v1);
                ui.horizontal(|ui| {
                    ui.radio_value(&mut and, true, "And");
                    ui.radio_value(&mut and, false, "Or");
                });
                let mut o2 = op2.unwrap_or(FilterOp::LessOrEqual);
                op_row(ui, "op2", &mut o2, &mut v2);
                op2 = (!v2.trim().is_empty()).then_some(o2);
                ui.label(RichText::new("Use ? for any single character, * for any series of characters.").size(11.0).color(MUTED));
                ui.add_space(6.0);
                ok_cancel(ui, &mut done);
            });
            match done {
                Some(true) => {
                    let first = Criterion { op: op1, value: v1.trim().to_string() };
                    let second = op2.map(|o| (and, Criterion { op: o, value: v2.trim().to_string() }));
                    app.wb.set_column_filter(app.active, target, col, Some(ColumnFilter::Custom { first, second }));
                    None
                }
                Some(false) => None,
                None => Some(Dialog::CustomFilter { target, col, header, op1, v1, and, op2, v2 }),
            }
        }
        Dialog::CsvFormatting { path } => {
            let mut choice = None;
            egui::Modal::new(egui::Id::unique("csv_fmt")).show(ctx, |ui| {
                ui.set_max_width(440.0);
                ui.heading("Keep using CSV?");
                ui.label("This workbook has formatting, tables or filters. CSV files can only store the data — your values are saved exactly as typed, but the formatting will be lost when you reopen the file.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Keep CSV (data only)").clicked() {
                        choice = Some(0);
                    }
                    if ui.button("Save as Excel Workbook…").clicked() {
                        choice = Some(1);
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some(2);
                    }
                });
            });
            match choice {
                Some(0) => {
                    let format = FileFormat::for_save_path(&path, app.format.as_ref());
                    app.save_to(path, format);
                    None
                }
                Some(1) => {
                    let xl = path.with_extension("xlsx");
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("Excel Workbook (*.xlsx)", &["xlsx"])
                        .set_file_name(xl.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                        .save_file()
                    {
                        app.save_to(p, FileFormat::Xlsx);
                    }
                    None
                }
                Some(2) => None,
                _ => Some(Dialog::CsvFormatting { path }),
            }
        }
    };
}

fn ok_cancel(ui: &mut egui::Ui, done: &mut Option<bool>) {
    ui.horizontal(|ui| {
        if ui.button("   OK   ").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
            *done = Some(true);
        }
        if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
            *done = Some(false);
        }
    });
}

fn op_row(ui: &mut egui::Ui, id: &str, op: &mut FilterOp, value: &mut String) {
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(id).width(200.0).selected_text(op.label()).show_ui(ui, |ui| {
            for o in FilterOp::ALL {
                ui.selectable_value(op, o, o.label());
            }
        });
        ui.add(egui::TextEdit::singleline(value).desired_width(150.0));
    });
}

fn create_pivot(app: &mut App, source: &str, new_sheet: bool, dest: &str) {
    let (sheet_name, range_text) = match source.rsplit_once('!') {
        Some((s, r)) => (Some(s.trim_matches('\'').replace("''", "'")), r),
        None => (None, source),
    };
    let src_sheet = match sheet_name {
        Some(n) => match app.wb.sheet_index(&n) {
            Some(i) => i,
            None => {
                app.notes.push(format!("There's no sheet named \"{n}\"."));
                return;
            }
        },
        None => app.active,
    };
    let Some(range) = rxcel_core::parse_range(range_text) else {
        app.notes.push(format!("\"{range_text}\" isn't a valid range."));
        return;
    };
    let dest = if new_sheet {
        None
    } else {
        match rxcel_core::parse_a1(dest) {
            Some(p) => Some((app.active, p)),
            None => {
                app.notes.push("Enter a destination cell such as H2.".into());
                return;
            }
        }
    };
    match app.wb.create_pivot(src_sheet, range, dest) {
        Ok((sheet, idx)) => {
            app.sync_views();
            app.active = sheet;
            let anchor = app.wb.sheet(sheet).fmt.pivots[idx].anchor;
            app.select(anchor, false);
            app.pivot_pane = true;
            app.ribbon_tab = crate::app::RibbonTab::PivotAnalyze;
        }
        Err(e) => app.notes.push(e),
    }
}

fn format_cells(app: &mut App, ctx: &egui::Context, mut d: Box<FormatDlg>) -> Option<Dialog> {
    let mut done = None;
    let font_names = app.fonts.names();
    let default_font = app.fonts.default_family.clone();
    egui::Modal::new(egui::Id::unique("format_cells")).show(ctx, |ui| {
        ui.set_width(520.0);
        ui.heading("Format Cells");
        ui.horizontal(|ui| {
            for (i, t) in ["Number", "Alignment", "Font", "Border", "Fill"].iter().enumerate() {
                ui.selectable_value(&mut d.tab, i, *t);
            }
        });
        ui.separator();
        ui.set_min_height(300.0);
        match d.tab {
            0 => {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.label("Category:");
                        egui::Frame::new().stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(200))).inner_margin(4).show(ui, |ui| {
                            ui.set_width(130.0);
                            for (i, c) in CATEGORIES.iter().enumerate() {
                                ui.selectable_value(&mut d.category, i, *c);
                            }
                        });
                    });
                    ui.vertical(|ui| {
                        let code = d.build_code();
                        let shown = match &code {
                            Some(c) => {
                                let nf = NumFormat::parse(c);
                                let v = match &d.sample {
                                    rxcel_core::Value::Text(t) if nf.is_date() => {
                                        rxcel_core::date::parse_iso(t).map(rxcel_core::Value::Date).unwrap_or(d.sample.clone())
                                    }
                                    v => v.clone(),
                                };
                                nf.format(&v).map(|(t, _)| t).unwrap_or_else(|| v.display())
                            }
                            None => d.sample.display(),
                        };
                        ui.label(RichText::new("Sample").color(MUTED));
                        ui.label(RichText::new(if shown.is_empty() { " ".into() } else { shown }).strong());
                        ui.add_space(6.0);
                        match d.category {
                            0 => {
                                ui.label("General format cells have no specific number format.");
                            }
                            1 | 2 | 3 | 6 | 7 => {
                                ui.horizontal(|ui| {
                                    ui.label("Decimal places:");
                                    ui.add(egui::DragValue::new(&mut d.decimals).range(0..=15));
                                });
                                if d.category == 1 {
                                    ui.checkbox(&mut d.thousands, "Use 1000 Separator (,)");
                                }
                                if d.category == 2 || d.category == 3 {
                                    egui::ComboBox::from_label("Symbol").selected_text(SYMBOLS[d.symbol]).show_ui(ui, |ui| {
                                        for (i, s) in SYMBOLS.iter().enumerate() {
                                            ui.selectable_value(&mut d.symbol, i, *s);
                                        }
                                    });
                                }
                            }
                            4 | 5 => {
                                ui.label("Type:");
                                let list: &[&str] = if d.category == 4 { &DATE_FORMATS } else { &TIME_FORMATS };
                                for f in list {
                                    let example = NumFormat::parse(f).format_number(45322.5625).0;
                                    if ui.selectable_label(d.code == *f, format!("{example}    ({f})")).clicked() {
                                        d.code = f.to_string();
                                    }
                                }
                            }
                            8 => {
                                ui.label("Text format cells are shown exactly as entered.");
                            }
                            _ => {
                                ui.label("Type:");
                                ui.add(egui::TextEdit::singleline(&mut d.code).desired_width(260.0));
                                egui::ScrollArea::vertical().max_height(170.0).show(ui, |ui| {
                                    for f in CUSTOM_FORMATS {
                                        if ui.selectable_label(d.code == f, f).clicked() {
                                            d.code = f.to_string();
                                        }
                                    }
                                });
                            }
                        }
                    });
                });
            }
            1 => {
                egui::Grid::new("align_grid").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                    ui.label("Horizontal:");
                    egui::ComboBox::from_id_salt("halign").selected_text(format!("{:?}", d.s.h_align)).show_ui(ui, |ui| {
                        for a in [HAlign::General, HAlign::Left, HAlign::Center, HAlign::Right] {
                            ui.selectable_value(&mut d.s.h_align, a, format!("{a:?}"));
                        }
                    });
                    ui.end_row();
                    ui.label("Vertical:");
                    egui::ComboBox::from_id_salt("valign").selected_text(format!("{:?}", d.s.v_align)).show_ui(ui, |ui| {
                        for a in [VAlign::Top, VAlign::Center, VAlign::Bottom] {
                            ui.selectable_value(&mut d.s.v_align, a, format!("{a:?}"));
                        }
                    });
                    ui.end_row();
                    ui.label("Indent:");
                    ui.add(egui::DragValue::new(&mut d.s.indent).range(0..=15));
                    ui.end_row();
                });
                ui.add_space(6.0);
                ui.label(RichText::new("Text control").strong());
                ui.checkbox(&mut d.s.wrap, "Wrap text");
                ui.checkbox(&mut d.merge, "Merge cells");
            }
            2 => {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.label("Font:");
                        let cur = d.s.font.clone().unwrap_or(default_font.clone());
                        egui::ScrollArea::vertical().id_salt("font_list").max_height(200.0).show(ui, |ui| {
                            ui.set_width(180.0);
                            for n in &font_names {
                                if ui.selectable_label(*n == cur, n).clicked() {
                                    d.s.font = if *n == default_font { None } else { Some(n.clone()) };
                                }
                            }
                        });
                    });
                    ui.vertical(|ui| {
                        ui.label("Font style:");
                        for (b, i, label) in
                            [(false, false, "Regular"), (false, true, "Italic"), (true, false, "Bold"), (true, true, "Bold Italic")]
                        {
                            if ui.selectable_label(d.s.bold == b && d.s.italic == i, label).clicked() {
                                d.s.bold = b;
                                d.s.italic = i;
                            }
                        }
                        ui.add_space(6.0);
                        ui.label("Size:");
                        let mut size = d.s.size_pt();
                        if ui.add(egui::DragValue::new(&mut size).range(1.0..=409.0).speed(0.5)).changed() {
                            StylePatch::SizePt(size).apply(&mut d.s);
                        }
                        ui.add_space(6.0);
                        ui.checkbox(&mut d.s.underline, "Underline");
                        ui.checkbox(&mut d.s.strike, "Strikethrough");
                    });
                    ui.vertical(|ui| {
                        ui.label("Color:");
                        if let Some(c) = color_grid(ui, "Automatic") {
                            d.s.color = c;
                        }
                    });
                });
                let preview_color = d.s.color.map(c32).unwrap_or(egui::Color32::BLACK);
                let mut t = RichText::new("AaBbCcYyZz").size(d.s.size_pt() * 1.33).color(preview_color);
                if d.s.bold {
                    t = t.strong();
                }
                if d.s.italic {
                    t = t.italics();
                }
                if d.s.underline {
                    t = t.underline();
                }
                if d.s.strike {
                    t = t.strikethrough();
                }
                ui.add_space(6.0);
                ui.label(RichText::new("Preview").color(MUTED));
                ui.label(t);
            }
            3 => {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Presets").strong());
                        ui.horizontal(|ui| {
                            for (p, label) in [
                                (BorderPreset::None, "None"),
                                (BorderPreset::Outside, "Outline"),
                                (BorderPreset::Inside, "Inside"),
                                (BorderPreset::All, "All"),
                            ] {
                                if ui.button(label).clicked() {
                                    d.borders.push(p);
                                }
                            }
                        });
                        ui.label(RichText::new("Border").strong());
                        ui.horizontal(|ui| {
                            for (p, label) in [
                                (BorderPreset::Top, "Top"),
                                (BorderPreset::Bottom, "Bottom"),
                                (BorderPreset::Left, "Left"),
                                (BorderPreset::Right, "Right"),
                            ] {
                                if ui.button(label).clicked() {
                                    d.borders.push(p);
                                }
                            }
                        });
                        ui.add_space(6.0);
                        if !d.borders.is_empty() {
                            ui.label(
                                RichText::new(format!("{} border change(s) will be applied", d.borders.len())).size(11.0).color(MUTED),
                            );
                        }
                    });
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Line").strong());
                        for (l, label) in [
                            (BorderLine::Thin, "Thin"),
                            (BorderLine::Medium, "Medium"),
                            (BorderLine::Thick, "Thick"),
                            (BorderLine::Dashed, "Dashed"),
                            (BorderLine::Dotted, "Dotted"),
                            (BorderLine::Double, "Double"),
                        ] {
                            ui.radio_value(&mut d.line, l, label);
                        }
                    });
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Color").strong());
                        if let Some(c) = color_grid(ui, "Automatic") {
                            d.border_color = c.unwrap_or(Rgb::BLACK);
                        }
                    });
                });
            }
            _ => {
                ui.label(RichText::new("Background Color").strong());
                if let Some(c) = color_grid(ui, "No Color") {
                    d.s.fill = c;
                }
                ui.add_space(6.0);
                let (r, _) = ui.allocate_exact_size(egui::vec2(200.0, 30.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 0.0, d.s.fill.map(c32).unwrap_or(egui::Color32::WHITE));
                ui.painter().rect_stroke(r, 0.0, egui::Stroke::new(1.0, egui::Color32::from_gray(180)), egui::StrokeKind::Inside);
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("   OK   ").clicked() {
                done = Some(true);
            }
            if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                done = Some(false);
            }
        });
    });
    match done {
        Some(true) => {
            let mut patches = Vec::new();
            let (o, s) = (&d.orig, &d.s);
            let new_code = d.build_code();
            if new_code != d.initial_code && new_code != o.num_fmt {
                patches.push(StylePatch::NumFmt(new_code));
            }
            if s.font != o.font {
                patches.push(StylePatch::Font(s.font.clone()));
            }
            if s.size_tenths != o.size_tenths {
                patches.push(StylePatch::SizePt(s.size_pt()));
            }
            if s.bold != o.bold {
                patches.push(StylePatch::Bold(s.bold));
            }
            if s.italic != o.italic {
                patches.push(StylePatch::Italic(s.italic));
            }
            if s.underline != o.underline {
                patches.push(StylePatch::Underline(s.underline));
            }
            if s.strike != o.strike {
                patches.push(StylePatch::Strike(s.strike));
            }
            if s.color != o.color {
                patches.push(StylePatch::Color(s.color));
            }
            if s.fill != o.fill {
                patches.push(StylePatch::Fill(s.fill));
            }
            if s.h_align != o.h_align {
                patches.push(StylePatch::HAlign(s.h_align));
            }
            if s.v_align != o.v_align {
                patches.push(StylePatch::VAlign(s.v_align));
            }
            if s.wrap != o.wrap {
                patches.push(StylePatch::Wrap(s.wrap));
            }
            if s.indent != o.indent {
                patches.push(StylePatch::Indent(s.indent));
            }
            app.wb.begin_group();
            if !patches.is_empty() {
                app.apply_format(&patches);
            }
            let sel = app.view().selection();
            for b in &d.borders {
                if let Err(e) = app.wb.set_borders(app.active, sel, *b, d.line, d.border_color) {
                    app.notes.push(e);
                }
            }
            if d.merge != d.merge_orig {
                if d.merge {
                    app.wb.merge(app.active, sel, false);
                } else {
                    app.wb.unmerge(app.active, sel);
                }
            }
            app.wb.end_group();
            None
        }
        Some(false) => None,
        None => Some(Dialog::FormatCells(d)),
    }
}
