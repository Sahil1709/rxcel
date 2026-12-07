//! Ribbon, formula bar, sheet tabs and status bar — laid out like the
//! spreadsheet people already know.

use eframe::egui::{self, Align, Align2, Color32, FontId, Id, Layout, Rect, Response, RichText, Sense, Stroke, StrokeKind, Vec2};
use rxcel_core::io::FileFormat;
use rxcel_core::numfmt::COMMON_FORMATS;
use rxcel_core::style::{BorderPreset, HAlign, StylePatch, VAlign};

use crate::app::{fmt_int, App, Cmd, EditMode, PasteMode, RibbonTab, MAX_COL, MAX_ROW};
use crate::theme::*;
use crate::widgets::{c32, cell_style_gallery, color_grid, icon_button, icon_button_accent, table_gallery, Icon};

pub fn formula_bar_id() -> Id {
    Id::unique("rxcel-formula-bar")
}

fn name_box_id() -> Id {
    Id::unique("rxcel-name-box")
}

/// A large ribbon button: icon on top, label below.
fn big_button(ui: &mut egui::Ui, icon: &str, label: &str, tip: &str) -> Response {
    let text_w = label
        .split('\n')
        .map(|l| ui.painter().layout_no_wrap(l.to_string(), FontId::proportional(11.5), CELL_TEXT).size().x)
        .fold(0.0, f32::max);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new((text_w + 12.0).max(52.0), 66.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 3.0, Color32::from_rgb(0xE3, 0xE3, 0xE3));
    }
    ui.painter().text(rect.center_top() + Vec2::new(0.0, 19.0), Align2::CENTER_CENTER, icon, FontId::proportional(24.0), ACCENT_DARK);
    for (i, l) in label.split('\n').enumerate() {
        ui.painter().text(
            rect.center_top() + Vec2::new(0.0, 42.0 + i as f32 * 13.0),
            Align2::CENTER_CENTER,
            l,
            FontId::proportional(11.5),
            CELL_TEXT,
        );
    }
    resp.on_hover_text(tip)
}

/// A small ribbon button: icon + label on one line.
fn small_button(ui: &mut egui::Ui, icon: &str, label: &str, tip: &str) -> Response {
    let font = FontId::proportional(12.0);
    let w = ui.painter().layout_no_wrap(label.to_string(), font.clone(), CELL_TEXT).size().x + 30.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w.max(56.0), 21.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 3.0, Color32::from_rgb(0xE3, 0xE3, 0xE3));
    }
    ui.painter().text(rect.left_center() + Vec2::new(11.0, 0.0), Align2::CENTER_CENTER, icon, FontId::proportional(13.0), ACCENT_DARK);
    ui.painter().text(rect.left_center() + Vec2::new(24.0, 0.0), Align2::LEFT_CENTER, label, font, CELL_TEXT);
    resp.on_hover_text(tip)
}

/// A narrow "▾" button that opens a menu.
fn arrow(ui: &mut egui::Ui, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(12.0, 22.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 2.0, Color32::from_rgb(0xE3, 0xE3, 0xE3));
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "▾", FontId::proportional(10.0), Color32::from_gray(70));
    resp.on_hover_text(tip)
}

/// A labelled ribbon group with a separator after it.
fn group(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        let content = ui.horizontal(|ui| {
            ui.set_min_height(70.0);
            add(ui);
        });
        let w = content.response.rect.width().max(40.0);
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 15.0), Sense::hover());
        ui.painter().text(r.center(), Align2::CENTER_CENTER, label, FontId::proportional(11.0), MUTED);
    });
    let (r, _) = ui.allocate_exact_size(Vec2::new(9.0, 86.0), Sense::hover());
    ui.painter()
        .line_segment([r.center_top() + Vec2::new(0.0, 4.0), r.center_bottom() - Vec2::new(0.0, 4.0)], Stroke::new(1.0, RIBBON_BORDER));
}

fn rows(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui);
    });
}

fn row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        add(ui);
    });
}

fn menu_items(ui: &mut egui::Ui, cmd: &mut Option<Cmd>, items: &[(&str, Cmd)]) {
    for (label, c) in items {
        if ui.button(*label).clicked() {
            *cmd = Some(c.clone());
            ui.close();
        }
    }
}

fn num_format_name(code: Option<&str>) -> &'static str {
    match code {
        None => "General",
        Some(c) => COMMON_FORMATS.iter().find(|(_, f)| *f == c).map(|(n, _)| *n).unwrap_or_else(|| {
            let nf = rxcel_core::numfmt::NumFormat::parse(c);
            if nf.is_date() {
                "Date"
            } else if c.contains('%') {
                "Percentage"
            } else if c.contains('$') || c.contains('€') || c.contains('£') {
                "Currency"
            } else if c == "@" {
                "Text"
            } else if c.chars().any(|ch| ch == '0' || ch == '#') {
                "Number"
            } else {
                "Custom"
            }
        }),
    }
}

pub fn top_panels(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let mut cmd: Option<Cmd> = None;
    let in_table = app.table_at_cursor();
    let in_pivot = app.pivot_at_cursor();

    // ---- Tab strip with File menu and quick access buttons
    egui::Panel::top("ribbon_tabs")
        .frame(egui::Frame::new().fill(RIBBON_BG).inner_margin(egui::Margin { left: 8, right: 8, top: 4, bottom: 0 }))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let file = ui.add(egui::Button::new(RichText::new("  File  ").color(Color32::WHITE)).fill(ACCENT));
                egui::Popup::menu(&file).show(|ui| {
                    ui.set_min_width(220.0);
                    let items: [(&str, &str, Cmd); 4] = [
                        ("New", "Ctrl+N", Cmd::New),
                        ("Open…", "Ctrl+O", Cmd::Open),
                        ("Save", "Ctrl+S", Cmd::Save),
                        ("Save As…", "F12", Cmd::SaveAs),
                    ];
                    for (label, key, c) in items {
                        if ui.add(egui::Button::new(label).shortcut_text(key)).clicked() {
                            cmd = Some(c);
                            ui.close();
                        }
                    }
                    ui.separator();
                    if let Some(f) = &app.format {
                        ui.label(RichText::new(f.describe()).size(11.5).color(MUTED));
                    }
                    if let Some(p) = &app.path {
                        ui.label(RichText::new(crate::app::path_display(p)).size(11.0).color(MUTED));
                    }
                });
                let mut tabs = vec![
                    (RibbonTab::Home, "Home"),
                    (RibbonTab::Insert, "Insert"),
                    (RibbonTab::Formulas, "Formulas"),
                    (RibbonTab::Data, "Data"),
                    (RibbonTab::View, "View"),
                ];
                if in_table.is_some() {
                    tabs.push((RibbonTab::TableDesign, "Table Design"));
                }
                if in_pivot.is_some() {
                    tabs.push((RibbonTab::PivotAnalyze, "PivotTable Analyze"));
                }
                for (tab, label) in tabs {
                    let selected = app.ribbon_tab == tab;
                    let contextual = matches!(tab, RibbonTab::TableDesign | RibbonTab::PivotAnalyze);
                    let font = FontId::proportional(13.5);
                    let w = ui.painter().layout_no_wrap(label.into(), font.clone(), CELL_TEXT).size().x + 22.0;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::click());
                    if resp.hovered() && !selected {
                        ui.painter().rect_filled(rect, 3.0, Color32::from_rgb(0xE6, 0xE6, 0xE6));
                    }
                    let color = if selected || contextual { ACCENT_DARK } else { CELL_TEXT };
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, font, color);
                    if selected {
                        let y = rect.bottom() - 2.0;
                        ui.painter()
                            .line_segment([egui::pos2(rect.left() + 8.0, y), egui::pos2(rect.right() - 8.0, y)], Stroke::new(3.0, ACCENT));
                    }
                    if resp.clicked() {
                        app.ribbon_tab = tab;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(egui::Button::new("⟳").frame(false)).on_hover_text("Redo (Ctrl+Y)").clicked() {
                        cmd = Some(Cmd::Redo);
                    }
                    if ui.add(egui::Button::new("⟲").frame(false)).on_hover_text("Undo (Ctrl+Z)").clicked() {
                        cmd = Some(Cmd::Undo);
                    }
                    if ui.add(egui::Button::new("💾").frame(false)).on_hover_text("Save (Ctrl+S)").clicked() {
                        cmd = Some(Cmd::Save);
                    }
                });
            });
        });

    // ---- Ribbon body
    egui::Panel::top("ribbon_body")
        .frame(
            egui::Frame::new()
                .fill(RIBBON_BG)
                .inner_margin(egui::Margin { left: 8, right: 8, top: 2, bottom: 3 })
                .stroke(Stroke::new(1.0, RIBBON_BORDER)),
        )
        .show(ui, |ui| {
            egui::ScrollArea::horizontal().id_salt("ribbon_scroll").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    match app.ribbon_tab {
                        RibbonTab::Home => home_tab(app, ui, &mut cmd),
                        RibbonTab::Insert => insert_tab(ui, &mut cmd),
                        RibbonTab::Formulas => formulas_tab(ui, &mut cmd),
                        RibbonTab::Data => data_tab(app, ui, &mut cmd),
                        RibbonTab::View => view_tab(app, ui, &mut cmd),
                        RibbonTab::TableDesign => table_tab(app, ui),
                        RibbonTab::PivotAnalyze => pivot_tab(app, ui, &mut cmd),
                    }
                });
            });
        });

    if app.show_formula_bar {
        formula_bar(app, ui, &mut cmd);
    }

    if let Some(c) = cmd {
        app.run(c, &ctx);
    }
}

fn home_tab(app: &mut App, ui: &mut egui::Ui, cmd: &mut Option<Cmd>) {
    let st = app.wb.style(app.active, app.view().anchor).clone();
    let merged = app.wb.sheet(app.active).fmt.merge_at(app.view().anchor).is_some();

    group(ui, "Clipboard", |ui| {
        if big_button(ui, "📋", "Paste", "Paste (Ctrl+V)").clicked() {
            *cmd = Some(Cmd::Paste(PasteMode::All));
        }
        let pa = arrow(ui, "Paste options");
        egui::Popup::menu(&pa).show(|ui| {
            menu_items(
                ui,
                cmd,
                &[
                    ("Paste", Cmd::Paste(PasteMode::All)),
                    ("Paste Values", Cmd::Paste(PasteMode::Values)),
                    ("Paste Formulas", Cmd::Paste(PasteMode::Formulas)),
                    ("Paste Formatting", Cmd::Paste(PasteMode::Formatting)),
                ],
            );
        });
        rows(ui, |ui| {
            if small_button(ui, "✂", "Cut", "Cut (Ctrl+X)").clicked() {
                *cmd = Some(Cmd::Cut);
            }
            if small_button(ui, "📄", "Copy", "Copy (Ctrl+C)").clicked() {
                *cmd = Some(Cmd::Copy);
            }
            row(ui, |ui| {
                if icon_button(ui, Icon::Painter, "Format Painter: copy formatting to other cells", app.painter_styles.is_some()).clicked()
                {
                    *cmd = Some(Cmd::FormatPainter);
                }
                ui.label(RichText::new("Format Painter").size(12.0));
            });
        });
    });

    group(ui, "Font", |ui| {
        rows(ui, |ui| {
            row(ui, |ui| {
                let names = app.fonts.names();
                let cur = st.font.clone().unwrap_or_else(|| app.fonts.default_family.clone());
                egui::ComboBox::from_id_salt("font_name").width(128.0).selected_text(RichText::new(&cur).size(12.5)).show_ui(ui, |ui| {
                    for n in names {
                        if ui.selectable_label(n == cur, &n).clicked() {
                            let v = if n == app.fonts.default_family { None } else { Some(n.clone()) };
                            *cmd = Some(Cmd::Format(vec![StylePatch::Font(v)]));
                        }
                    }
                });
                let size = st.size_pt();
                egui::ComboBox::from_id_salt("font_size")
                    .width(42.0)
                    .selected_text(RichText::new(format!("{}", (size * 10.0).round() / 10.0)).size(12.5))
                    .show_ui(ui, |ui| {
                        for s in [8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0, 28.0, 36.0, 48.0, 72.0] {
                            if ui.selectable_label((s - size).abs() < 0.05, format!("{s}")).clicked() {
                                *cmd = Some(Cmd::Format(vec![StylePatch::SizePt(s)]));
                            }
                        }
                    });
                if icon_button(ui, Icon::Grow, "Increase Font Size", false).clicked() {
                    *cmd = Some(Cmd::FontSizeStep(1));
                }
                if icon_button(ui, Icon::Shrink, "Decrease Font Size", false).clicked() {
                    *cmd = Some(Cmd::FontSizeStep(-1));
                }
            });
            row(ui, |ui| {
                if icon_button(ui, Icon::Bold, "Bold (Ctrl+B)", st.bold).clicked() {
                    *cmd = Some(Cmd::ToggleBold);
                }
                if icon_button(ui, Icon::Italic, "Italic (Ctrl+I)", st.italic).clicked() {
                    *cmd = Some(Cmd::ToggleItalic);
                }
                if icon_button(ui, Icon::Underline, "Underline (Ctrl+U)", st.underline).clicked() {
                    *cmd = Some(Cmd::ToggleUnderline);
                }
                if icon_button(ui, Icon::Strike, "Strikethrough (Ctrl+5)", st.strike).clicked() {
                    *cmd = Some(Cmd::ToggleStrike);
                }
                ui.add_space(4.0);
                if icon_button(ui, Icon::Borders, "Borders", false).clicked() {
                    *cmd = Some(Cmd::Borders(app.last_border));
                }
                let b = arrow(ui, "Border options");
                egui::Popup::menu(&b).show(|ui| {
                    for (p, l) in [
                        (BorderPreset::Bottom, "Bottom Border"),
                        (BorderPreset::Top, "Top Border"),
                        (BorderPreset::Left, "Left Border"),
                        (BorderPreset::Right, "Right Border"),
                        (BorderPreset::None, "No Border"),
                        (BorderPreset::All, "All Borders"),
                        (BorderPreset::Outside, "Outside Borders"),
                        (BorderPreset::ThickOutside, "Thick Outside Borders"),
                        (BorderPreset::Inside, "Inside Borders"),
                        (BorderPreset::DoubleBottom, "Bottom Double Border"),
                        (BorderPreset::ThickBottom, "Thick Bottom Border"),
                        (BorderPreset::TopAndBottom, "Top and Bottom Border"),
                    ] {
                        if ui.button(l).clicked() {
                            *cmd = Some(Cmd::Borders(p));
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.button("More Borders…").clicked() {
                        *cmd = Some(Cmd::FormatCellsDialog);
                        ui.close();
                    }
                });
                ui.add_space(4.0);
                if icon_button_accent(ui, Icon::Fill, "Fill Color", false, Some(c32(app.last_fill))).clicked() {
                    *cmd = Some(Cmd::Format(vec![StylePatch::Fill(Some(app.last_fill))]));
                }
                let f = arrow(ui, "Fill Color");
                egui::Popup::menu(&f).show(|ui| {
                    if let Some(c) = color_grid(ui, "No Fill") {
                        if let Some(c) = c {
                            app.last_fill = c;
                        }
                        *cmd = Some(Cmd::Format(vec![StylePatch::Fill(c)]));
                        ui.close();
                    }
                });
                if icon_button_accent(ui, Icon::FontColor, "Font Color", false, Some(c32(app.last_font_color))).clicked() {
                    *cmd = Some(Cmd::Format(vec![StylePatch::Color(Some(app.last_font_color))]));
                }
                let fc = arrow(ui, "Font Color");
                egui::Popup::menu(&fc).show(|ui| {
                    if let Some(c) = color_grid(ui, "Automatic") {
                        if let Some(c) = c {
                            app.last_font_color = c;
                        }
                        *cmd = Some(Cmd::Format(vec![StylePatch::Color(c)]));
                        ui.close();
                    }
                });
            });
        });
    });

    group(ui, "Alignment", |ui| {
        rows(ui, |ui| {
            row(ui, |ui| {
                for (icon, a, tip) in [
                    (Icon::AlignTop, VAlign::Top, "Top Align"),
                    (Icon::AlignMiddle, VAlign::Center, "Middle Align"),
                    (Icon::AlignBottom, VAlign::Bottom, "Bottom Align"),
                ] {
                    if icon_button(ui, icon, tip, st.v_align == a && a != VAlign::Bottom).clicked() {
                        *cmd = Some(Cmd::Format(vec![StylePatch::VAlign(a)]));
                    }
                }
                ui.add_space(4.0);
                if icon_button(ui, Icon::Wrap, "Wrap Text: show long text on multiple lines", st.wrap).clicked() {
                    *cmd = Some(Cmd::ToggleWrap);
                }
                ui.label(RichText::new("Wrap Text").size(12.0));
            });
            row(ui, |ui| {
                for (icon, a, tip) in [
                    (Icon::AlignLeft, HAlign::Left, "Align Left"),
                    (Icon::AlignCenter, HAlign::Center, "Center"),
                    (Icon::AlignRight, HAlign::Right, "Align Right"),
                ] {
                    if icon_button(ui, icon, tip, st.h_align == a).clicked() {
                        let v = if st.h_align == a { HAlign::General } else { a };
                        *cmd = Some(Cmd::Format(vec![StylePatch::HAlign(v)]));
                    }
                }
                ui.add_space(4.0);
                if icon_button(ui, Icon::IndentDec, "Decrease Indent", false).clicked() {
                    *cmd = Some(Cmd::IndentStep(-1));
                }
                if icon_button(ui, Icon::IndentInc, "Increase Indent", false).clicked() {
                    *cmd = Some(Cmd::IndentStep(1));
                }
                ui.add_space(4.0);
                if icon_button(ui, Icon::Merge, "Merge & Center", merged).clicked() {
                    *cmd = Some(if merged { Cmd::Unmerge } else { Cmd::MergeCenter });
                }
                ui.label(RichText::new("Merge & Center").size(12.0));
                let m = arrow(ui, "Merge options");
                egui::Popup::menu(&m).show(|ui| {
                    menu_items(
                        ui,
                        cmd,
                        &[
                            ("Merge & Center", Cmd::MergeCenter),
                            ("Merge Across", Cmd::MergeAcross),
                            ("Merge Cells", Cmd::MergeCells),
                            ("Unmerge Cells", Cmd::Unmerge),
                        ],
                    );
                });
            });
        });
    });

    group(ui, "Number", |ui| {
        rows(ui, |ui| {
            let cur = num_format_name(st.num_fmt.as_deref());
            egui::ComboBox::from_id_salt("num_fmt").width(132.0).selected_text(RichText::new(cur).size(12.5)).show_ui(ui, |ui| {
                let a = app.view().anchor;
                let v = app.wb.value(app.active, a);
                for (name, code) in COMMON_FORMATS {
                    let nf = rxcel_core::numfmt::NumFormat::parse(code);
                    let v = match &v {
                        rxcel_core::Value::Text(t) if nf.is_date() => {
                            rxcel_core::date::parse_iso(t).map(rxcel_core::Value::Date).unwrap_or(v.clone())
                        }
                        v => v.clone(),
                    };
                    let example = if *name == "General" { v.display() } else { nf.format(&v).map(|x| x.0).unwrap_or_default() };
                    let label = format!("{name}    {}", example.chars().take(24).collect::<String>());
                    if ui.selectable_label(cur == *name, label).clicked() {
                        *cmd = Some(Cmd::Format(vec![StylePatch::NumFmt(if *name == "General" { None } else { Some(code.to_string()) })]));
                    }
                }
                ui.separator();
                if ui.button("More Number Formats…").clicked() {
                    *cmd = Some(Cmd::FormatCellsDialog);
                }
            });
            row(ui, |ui| {
                if icon_button(ui, Icon::Currency, "Accounting Number Format", false).clicked() {
                    *cmd = Some(Cmd::Format(vec![StylePatch::NumFmt(Some("_($* #,##0.00_);_($* (#,##0.00);_($* \"-\"??_);_(@_)".into()))]));
                }
                if icon_button(ui, Icon::Percent, "Percent Style (Ctrl+Shift+%)", false).clicked() {
                    *cmd = Some(Cmd::Format(vec![StylePatch::NumFmt(Some("0%".into()))]));
                }
                if icon_button(ui, Icon::Comma, "Comma Style", false).clicked() {
                    *cmd = Some(Cmd::Format(vec![StylePatch::NumFmt(Some("#,##0.00".into()))]));
                }
                ui.add_space(4.0);
                if icon_button(ui, Icon::IncDecimal, "Increase Decimal", false).clicked() {
                    *cmd = Some(Cmd::DecimalStep(1));
                }
                if icon_button(ui, Icon::DecDecimal, "Decrease Decimal", false).clicked() {
                    *cmd = Some(Cmd::DecimalStep(-1));
                }
            });
        });
    });

    group(ui, "Styles", |ui| {
        let t = big_button(ui, "▦", "Format as\nTable", "Format as Table (Ctrl+T)");
        egui::Popup::menu(&t).width(420.0).show(|ui| {
            if let Some(s) = table_gallery(ui) {
                *cmd = Some(Cmd::CreateTable(Some(s)));
                ui.close();
            }
        });
        let s = big_button(ui, "🖌", "Cell\nStyles", "Cell Styles");
        egui::Popup::menu(&s).width(420.0).show(|ui| {
            if let Some(st) = cell_style_gallery(ui) {
                *cmd = Some(Cmd::Format(vec![StylePatch::Preset(Box::new(st))]));
                ui.close();
            }
        });
    });

    group(ui, "Cells", |ui| {
        let i = big_button(ui, "➕", "Insert", "Insert cells, rows, columns or sheets");
        egui::Popup::menu(&i).show(|ui| {
            menu_items(
                ui,
                cmd,
                &[("Insert Sheet Rows", Cmd::InsertRows), ("Insert Sheet Columns", Cmd::InsertCols), ("Insert Sheet", Cmd::AddSheet)],
            );
        });
        let d = big_button(ui, "➖", "Delete", "Delete rows, columns or sheets");
        egui::Popup::menu(&d).show(|ui| {
            menu_items(
                ui,
                cmd,
                &[("Delete Sheet Rows", Cmd::DeleteRows), ("Delete Sheet Columns", Cmd::DeleteCols), ("Delete Sheet", Cmd::DeleteSheet)],
            );
        });
        let f = big_button(ui, "⚙", "Format", "Row height, column width, hide and unhide");
        egui::Popup::menu(&f).show(|ui| {
            ui.label(RichText::new("Cell Size").size(11.5).color(MUTED));
            menu_items(
                ui,
                cmd,
                &[
                    ("Row Height…", Cmd::RowHeightDialog),
                    ("AutoFit Row Height", Cmd::AutoFitRows),
                    ("Column Width…", Cmd::ColWidthDialog),
                    ("AutoFit Column Width", Cmd::AutoFitColumns),
                ],
            );
            ui.label(RichText::new("Visibility").size(11.5).color(MUTED));
            menu_items(
                ui,
                cmd,
                &[
                    ("Hide Rows", Cmd::HideRows),
                    ("Hide Columns", Cmd::HideCols),
                    ("Unhide Rows", Cmd::UnhideRows),
                    ("Unhide Columns", Cmd::UnhideCols),
                ],
            );
            ui.label(RichText::new("Organize Sheets").size(11.5).color(MUTED));
            menu_items(ui, cmd, &[("Rename Sheet", Cmd::RenameSheet)]);
            ui.separator();
            menu_items(ui, cmd, &[("Format Cells…", Cmd::FormatCellsDialog)]);
        });
    });

    group(ui, "Editing", |ui| {
        rows(ui, |ui| {
            row(ui, |ui| {
                if small_button(ui, "Σ", "AutoSum", "Sum the numbers above or to the left (Alt+=)").clicked() {
                    *cmd = Some(Cmd::AutoSum("SUM"));
                }
                let a = arrow(ui, "More functions");
                egui::Popup::menu(&a).show(|ui| {
                    menu_items(
                        ui,
                        cmd,
                        &[
                            ("Sum", Cmd::AutoSum("SUM")),
                            ("Average", Cmd::AutoSum("AVERAGE")),
                            ("Count Numbers", Cmd::AutoSum("COUNT")),
                            ("Max", Cmd::AutoSum("MAX")),
                            ("Min", Cmd::AutoSum("MIN")),
                        ],
                    );
                });
            });
            let f = small_button(ui, "⬇", "Fill ▾", "Fill");
            egui::Popup::menu(&f).show(|ui| {
                menu_items(ui, cmd, &[("Down (Ctrl+D)", Cmd::FillDown), ("Right (Ctrl+R)", Cmd::FillRight)]);
            });
            let c = small_button(ui, "🗑", "Clear ▾", "Clear");
            egui::Popup::menu(&c).show(|ui| {
                menu_items(ui, cmd, &[("Clear All", Cmd::ClearAll), ("Clear Formats", Cmd::ClearFormats), ("Clear Contents", Cmd::Clear)]);
            });
        });
        let s = big_button(ui, "⇅", "Sort &\nFilter", "Sort and filter your data");
        egui::Popup::menu(&s).show(|ui| {
            menu_items(
                ui,
                cmd,
                &[
                    ("↑  Sort A to Z", Cmd::SortAsc),
                    ("↓  Sort Z to A", Cmd::SortDesc),
                    ("⏷  Filter  (Ctrl+Shift+L)", Cmd::ToggleFilter),
                    ("Clear", Cmd::ClearFilters),
                    ("Reapply", Cmd::ReapplyFilters),
                ],
            );
        });
        let f = big_button(ui, "🔍", "Find &\nSelect", "Find, replace and go to");
        egui::Popup::menu(&f).show(|ui| {
            menu_items(ui, cmd, &[("Find…  (Ctrl+F)", Cmd::Find), ("Replace…  (Ctrl+H)", Cmd::Replace), ("Go To…  (Ctrl+G)", Cmd::GoTo)]);
        });
    });
}

fn insert_tab(ui: &mut egui::Ui, cmd: &mut Option<Cmd>) {
    group(ui, "Tables", |ui| {
        if big_button(ui, "⊞", "PivotTable", "Summarize data with a PivotTable").clicked() {
            *cmd = Some(Cmd::InsertPivot);
        }
        if big_button(ui, "▦", "Table", "Create a table (Ctrl+T)").clicked() {
            *cmd = Some(Cmd::CreateTable(None));
        }
    });
    group(ui, "Cells", |ui| {
        if big_button(ui, "☰", "Rows", "Insert rows above the selection").clicked() {
            *cmd = Some(Cmd::InsertRows);
        }
        if big_button(ui, "▥", "Columns", "Insert columns left of the selection").clicked() {
            *cmd = Some(Cmd::InsertCols);
        }
        if big_button(ui, "➕", "Sheet", "Add a new sheet").clicked() {
            *cmd = Some(Cmd::AddSheet);
        }
    });
    group(ui, "Values", |ui| {
        if big_button(ui, "📅", "Today", "Insert today's date as YYYY-MM-DD (Ctrl+;)").clicked() {
            *cmd = Some(Cmd::InsertToday);
        }
        function_menu(ui, cmd);
    });
}

fn formulas_tab(ui: &mut egui::Ui, cmd: &mut Option<Cmd>) {
    group(ui, "AutoSum", |ui| {
        if big_button(ui, "Σ", "AutoSum", "SUM of the numbers above/left").clicked() {
            *cmd = Some(Cmd::AutoSum("SUM"));
        }
        rows(ui, |ui| {
            for (f, label) in [("AVERAGE", "Average"), ("COUNT", "Count Numbers"), ("MAX", "Max")] {
                if small_button(ui, "Σ", label, f).clicked() {
                    *cmd = Some(Cmd::AutoSum(f));
                }
            }
        });
    });
    group(ui, "Function Library", |ui| function_menu(ui, cmd));
    group(ui, "Calculation", |ui| {
        if big_button(ui, "⟳", "Calculate\nNow", "Recalculate now (F9)").clicked() {
            *cmd = Some(Cmd::Recalc);
        }
    });
}

fn data_tab(app: &mut App, ui: &mut egui::Ui, cmd: &mut Option<Cmd>) {
    let filter_on = app.wb.sheet(app.active).fmt.autofilter.is_some();
    group(ui, "Sort & Filter", |ui| {
        rows(ui, |ui| {
            if small_button(ui, "↑", "Sort A to Z", "Sort ascending by the active column").clicked() {
                *cmd = Some(Cmd::SortAsc);
            }
            if small_button(ui, "↓", "Sort Z to A", "Sort descending by the active column").clicked() {
                *cmd = Some(Cmd::SortDesc);
            }
        });
        let r = big_button(ui, "⏷", "Filter", "Turn filtering on or off (Ctrl+Shift+L)");
        if filter_on {
            ui.painter().rect_stroke(r.rect, 3.0, Stroke::new(1.0, ACCENT), StrokeKind::Inside);
        }
        if r.clicked() {
            *cmd = Some(Cmd::ToggleFilter);
        }
        rows(ui, |ui| {
            if small_button(ui, "✕", "Clear", "Clear all filters").clicked() {
                *cmd = Some(Cmd::ClearFilters);
            }
            if small_button(ui, "⟳", "Reapply", "Reapply filters to changed data").clicked() {
                *cmd = Some(Cmd::ReapplyFilters);
            }
        });
    });
    group(ui, "Tools", |ui| {
        if big_button(ui, "⊞", "PivotTable", "Summarize with a PivotTable").clicked() {
            *cmd = Some(Cmd::InsertPivot);
        }
        if big_button(ui, "🔍", "Find", "Find (Ctrl+F)").clicked() {
            *cmd = Some(Cmd::Find);
        }
    });
    group(ui, "File", |ui| {
        ui.vertical(|ui| {
            let fmt = app.format.as_ref().map_or("New workbook (not saved yet)".to_string(), FileFormat::describe);
            ui.label(RichText::new(fmt).size(12.0));
            ui.label(
                RichText::new("Data is saved exactly as typed: same encoding,\ndelimiter, quoting and line endings.")
                    .size(11.0)
                    .color(MUTED),
            );
        });
    });
}

fn view_tab(app: &mut App, ui: &mut egui::Ui, cmd: &mut Option<Cmd>) {
    group(ui, "Window", |ui| {
        let f = big_button(ui, "❄", "Freeze\nPanes", "Keep rows and columns visible while scrolling");
        egui::Popup::menu(&f).show(|ui| {
            menu_items(
                ui,
                cmd,
                &[
                    ("Freeze Panes (at selection)", Cmd::FreezeAtCursor),
                    ("Freeze Top Row", Cmd::FreezeTopRow),
                    ("Freeze First Column", Cmd::FreezeFirstCol),
                    ("Unfreeze Panes", Cmd::Unfreeze),
                ],
            );
        });
    });
    group(ui, "Show", |ui| {
        rows(ui, |ui| {
            ui.checkbox(&mut app.show_formula_bar, "Formula Bar");
            ui.checkbox(&mut app.show_gridlines, "Gridlines");
            ui.checkbox(&mut app.show_headings, "Headings");
        });
    });
    group(ui, "Zoom", |ui| {
        if big_button(ui, "🔍", "Zoom In", "Zoom in (Ctrl + mouse wheel)").clicked() {
            *cmd = Some(Cmd::ZoomStep(1));
        }
        if big_button(ui, "🔎", "Zoom Out", "Zoom out (Ctrl + mouse wheel)").clicked() {
            *cmd = Some(Cmd::ZoomStep(-1));
        }
        if big_button(ui, "1:1", "100%", "Zoom to 100%").clicked() {
            *cmd = Some(Cmd::Zoom(1.0));
        }
    });
    group(ui, "Columns", |ui| {
        if big_button(ui, "↔", "AutoFit", "Size all columns to fit their contents").clicked() {
            *cmd = Some(Cmd::AutoFitColumns);
        }
    });
}

fn table_tab(app: &mut App, ui: &mut egui::Ui) {
    let sheet = app.active;
    let Some(idx) = app.table_at_cursor() else { return };
    let t = app.wb.sheet(sheet).fmt.tables[idx].clone();
    group(ui, "Properties", |ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new("Table Name:").size(12.0));
            let id = Id::unique(("table_name", idx));
            let mut name: String = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| t.name.clone());
            let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(120.0));
            if r.lost_focus() {
                let clean: String = name.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
                if !clean.is_empty() && clean != t.name {
                    app.wb.update_table(sheet, idx, |t| t.name = clean.clone());
                }
                ui.data_mut(|d| d.remove::<String>(id));
            } else if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, name));
            }
            ui.label(RichText::new(t.range.to_a1()).size(11.0).color(MUTED));
        });
    });
    group(ui, "Tools", |ui| {
        if big_button(ui, "⊞", "Summarize with\nPivotTable", "Create a PivotTable from this table").clicked() {
            let src = format!("{}!{}", rxcel_core::formula::quote_sheet(&app.wb.sheet(sheet).name), t.range.to_a1());
            app.dialog = Some(crate::dialogs::Dialog::CreatePivot { source: src, new_sheet: true, dest: String::new() });
        }
        if big_button(ui, "↺", "Convert\nto Range", "Turn the table back into a normal range").clicked() {
            app.wb.remove_table(sheet, idx);
        }
    });
    group(ui, "Table Style Options", |ui| {
        let mut tt = t.clone();
        rows(ui, |ui| {
            let mut total = t.total_row;
            if ui.checkbox(&mut total, "Total Row").changed() {
                app.wb.set_table_total_row(sheet, idx, total);
            }
            ui.checkbox(&mut tt.banded_rows, "Banded Rows");
            ui.checkbox(&mut tt.banded_cols, "Banded Columns");
        });
        rows(ui, |ui| {
            ui.checkbox(&mut tt.first_col, "First Column");
            ui.checkbox(&mut tt.last_col, "Last Column");
            ui.checkbox(&mut tt.filter_buttons, "Filter Button");
        });
        if (tt.banded_rows, tt.banded_cols, tt.first_col, tt.last_col, tt.filter_buttons)
            != (t.banded_rows, t.banded_cols, t.first_col, t.last_col, t.filter_buttons)
        {
            app.wb.update_table(sheet, idx, |x| {
                x.banded_rows = tt.banded_rows;
                x.banded_cols = tt.banded_cols;
                x.first_col = tt.first_col;
                x.last_col = tt.last_col;
                x.filter_buttons = tt.filter_buttons;
                if !tt.filter_buttons {
                    x.filters.clear();
                }
            });
        }
    });
    group(ui, "Table Styles", |ui| {
        ui.horizontal(|ui| {
            for color in 0..7 {
                let st = rxcel_core::format::TableStyle { tone: t.style.tone, color };
                if crate::widgets::table_swatch(ui, st).clicked() {
                    app.wb.update_table(sheet, idx, |x| x.style = st);
                }
            }
        });
        let more = arrow(ui, "More styles");
        egui::Popup::menu(&more).width(420.0).show(|ui| {
            if let Some(s) = table_gallery(ui) {
                app.wb.update_table(sheet, idx, |x| x.style = s);
                ui.close();
            }
        });
    });
}

fn pivot_tab(app: &mut App, ui: &mut egui::Ui, cmd: &mut Option<Cmd>) {
    let sheet = app.active;
    let Some(idx) = app.pivot_at_cursor() else { return };
    let def = app.wb.sheet(sheet).fmt.pivots[idx].clone();
    group(ui, "PivotTable", |ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new("PivotTable Name:").size(12.0));
            ui.label(RichText::new(&def.name).strong());
            ui.label(RichText::new(format!("Source: {}!{}", def.source_sheet, def.source.to_a1())).size(11.0).color(MUTED));
        });
    });
    group(ui, "Data", |ui| {
        if big_button(ui, "⟳", "Refresh", "Re-read the source data").clicked() {
            *cmd = Some(Cmd::RefreshPivot);
        }
    });
    group(ui, "Actions", |ui| {
        if big_button(ui, "✕", "Delete", "Delete this PivotTable").clicked() {
            app.wb.remove_pivot(sheet, idx);
        }
    });
    group(ui, "Show", |ui| {
        let r = big_button(ui, "☰", "Field\nList", "Show or hide the PivotTable Fields pane");
        if app.pivot_pane {
            ui.painter().rect_stroke(r.rect, 3.0, Stroke::new(1.0, ACCENT), StrokeKind::Inside);
        }
        if r.clicked() {
            *cmd = Some(Cmd::TogglePivotPane);
        }
    });
}

fn function_menu(ui: &mut egui::Ui, cmd: &mut Option<Cmd>) {
    let cats: [(&str, &[&'static str]); 6] = [
        (
            "Math",
            &[
                "SUM",
                "AVERAGE",
                "MIN",
                "MAX",
                "COUNT",
                "COUNTA",
                "ROUND",
                "ROUNDUP",
                "ROUNDDOWN",
                "INT",
                "ABS",
                "MOD",
                "POWER",
                "SQRT",
                "PRODUCT",
                "MEDIAN",
                "SUBTOTAL",
            ],
        ),
        ("Logical", &["IF", "IFS", "IFERROR", "IFNA", "AND", "OR", "NOT", "XOR", "ISBLANK", "ISNUMBER", "ISTEXT", "ISERROR"]),
        (
            "Text",
            &[
                "CONCAT",
                "TEXTJOIN",
                "LEFT",
                "RIGHT",
                "MID",
                "LEN",
                "UPPER",
                "LOWER",
                "PROPER",
                "TRIM",
                "FIND",
                "SEARCH",
                "SUBSTITUTE",
                "REPLACE",
                "TEXT",
                "VALUE",
            ],
        ),
        ("Lookup", &["XLOOKUP", "VLOOKUP", "HLOOKUP", "INDEX", "MATCH", "ROW", "COLUMN", "ROWS", "COLUMNS"]),
        (
            "Date & Time",
            &["TODAY", "NOW", "DATE", "YEAR", "MONTH", "DAY", "WEEKDAY", "EDATE", "EOMONTH", "DAYS", "DATEVALUE", "TIME", "HOUR", "MINUTE"],
        ),
        ("Conditional", &["COUNTIF", "COUNTIFS", "SUMIF", "SUMIFS", "AVERAGEIF", "AVERAGEIFS"]),
    ];
    for chunk in cats.chunks(3) {
        rows(ui, |ui| {
            for (cat, fns) in chunk {
                let r = small_button(ui, "ƒ", cat, &format!("{cat} functions"));
                egui::Popup::menu(&r).show(|ui| {
                    for f in *fns {
                        if ui.button(*f).clicked() {
                            *cmd = Some(Cmd::InsertFunction(f));
                            ui.close();
                        }
                    }
                });
            }
        });
    }
}

fn formula_bar(app: &mut App, ui: &mut egui::Ui, cmd: &mut Option<Cmd>) {
    egui::Panel::top("formula_bar")
        .frame(egui::Frame::new().fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(6, 4)).stroke(Stroke::new(1.0, RIBBON_BORDER)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let sel = app.view().selection();
                let sel_text = if sel.start.row == 0 && sel.end.row == MAX_ROW && sel.start.col == 0 && sel.end.col == MAX_COL {
                    "All".to_string()
                } else if sel.end.row == MAX_ROW && sel.start.row == 0 {
                    format!("{}:{}", rxcel_core::col_name(sel.start.col), rxcel_core::col_name(sel.end.col))
                } else if sel.end.col == MAX_COL {
                    format!("{}:{}", sel.start.row as u64 + 1, sel.end.row as u64 + 1)
                } else {
                    // A table's name shows when the whole table is selected.
                    let f = &app.wb.sheet(app.active).fmt;
                    f.tables.iter().find(|t| t.range == sel).map(|t| t.name.clone()).unwrap_or_else(|| app.view().anchor.to_a1())
                };
                if !app.name_box_focused {
                    app.name_box = sel_text;
                }
                let nb = ui.add(
                    egui::TextEdit::singleline(&mut app.name_box).id(name_box_id()).desired_width(96.0).font(FontId::proportional(13.0)),
                );
                if app.focus_name_box {
                    nb.request_focus();
                    app.focus_name_box = false;
                }
                app.name_box_focused = nb.has_focus();
                if nb.lost_focus() {
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let text = app.name_box.trim().to_string();
                        let table =
                            app.wb.sheet(app.active).fmt.tables.iter().find(|t| t.name.eq_ignore_ascii_case(&text)).map(|t| t.range);
                        match table.or_else(|| rxcel_core::parse_range(&text)) {
                            Some(r) => {
                                app.commit_edit();
                                app.select(r.start, false);
                                app.view_mut().corner = r.end;
                            }
                            None => app.set_status(format!("\"{text}\" isn't a cell reference")),
                        }
                    }
                    app.name_box_focused = false;
                }

                let editing = app.edit.is_some();
                let icon_color = if editing { CELL_TEXT } else { Color32::from_gray(170) };
                if ui
                    .add(egui::Label::new(RichText::new(" ✖ ").color(icon_color)).sense(Sense::click()))
                    .on_hover_text("Cancel (Esc)")
                    .clicked()
                    && editing
                {
                    app.cancel_edit();
                }
                if ui.add(egui::Label::new(RichText::new(" ✔ ").color(icon_color)).sense(Sense::click())).on_hover_text("Enter").clicked()
                    && editing
                {
                    app.commit_edit();
                }
                let fx = ui
                    .add(egui::Label::new(RichText::new(" fx ").italics().color(MUTED)).sense(Sense::click()))
                    .on_hover_text("Insert Function");
                egui::Popup::menu(&fx).show(|ui| {
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for f in rxcel_core::formula::FUNCTIONS {
                            if ui.button(*f).clicked() {
                                *cmd = Some(Cmd::InsertFunction(f));
                                ui.close();
                            }
                        }
                    });
                });

                let id = formula_bar_id();
                let width = ui.available_width();
                let lines = app.edit.as_ref().map_or(1, |e| e.text.matches('\n').count() + 1).min(5);
                match &mut app.edit {
                    Some(e) => {
                        let out = egui::TextEdit::multiline(&mut e.text)
                            .id(id)
                            .desired_width(width)
                            .desired_rows(lines)
                            .font(FontId::proportional(13.5))
                            .show(ui);
                        if out.response.response.has_focus() && !e.in_formula_bar {
                            e.in_formula_bar = true;
                            e.mode = EditMode::Edit;
                        }
                        if e.in_formula_bar && e.want_focus {
                            out.response.response.request_focus();
                            e.want_focus = false;
                        }
                        if e.in_formula_bar && e.cursor_to_end {
                            e.cursor_to_end = false;
                            let mut st = out.state;
                            st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(e.text.chars().count()))));
                            st.store(ui.ctx(), id);
                        }
                    }
                    None => {
                        let anchor = app.view().anchor;
                        let mut text = app.wb.raw(app.active, anchor).to_string();
                        let before = text.clone();
                        let resp = egui::TextEdit::multiline(&mut text)
                            .id(id)
                            .desired_width(width)
                            .desired_rows(1)
                            .font(FontId::proportional(13.5))
                            .show(ui)
                            .response
                            .response;
                        if resp.has_focus() {
                            app.begin_edit(Some(text), EditMode::Edit, true);
                            if let Some(e) = &mut app.edit {
                                e.want_focus = false;
                                e.cursor_to_end = before.is_empty();
                            }
                        }
                    }
                }
            });
        });
}

pub fn bottom_panels(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    // ---- Status bar
    egui::Panel::bottom("status_bar")
        .exact_size(26.0)
        .frame(egui::Frame::new().fill(RIBBON_BG).inner_margin(egui::Margin::symmetric(10, 3)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let mode = match &app.edit {
                    Some(e) if e.wants_reference() => "Point",
                    Some(e) if e.mode == EditMode::Enter => "Enter",
                    Some(_) => "Edit",
                    None => "Ready",
                };
                ui.label(RichText::new(mode).size(12.0));
                // "X of Y records found" while a filter hides rows.
                let fmt = app.wb.sheet(app.active).fmt.clone();
                if !fmt.filtered.is_empty() {
                    let target = fmt
                        .table_at(app.view().anchor)
                        .map(rxcel_core::FilterTarget::Table)
                        .or(fmt.autofilter.as_ref().map(|_| rxcel_core::FilterTarget::AutoFilter));
                    if let Some(t) = target {
                        let (shown, total) = app.wb.filter_counts(app.active, t);
                        ui.separator();
                        ui.label(RichText::new(format!("{} of {} records found", fmt_int(shown), fmt_int(total))).size(12.0));
                    }
                }
                if let Some((msg, _)) = &app.status {
                    ui.separator();
                    ui.label(RichText::new(msg.clone()).size(12.0).color(MUTED));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("{:.0}%", app.zoom * 100.0)).size(12.0));
                    if ui.small_button("+").clicked() {
                        app.zoom = (app.zoom + 0.1).min(4.0);
                    }
                    let mut z = app.zoom;
                    if ui.add(egui::Slider::new(&mut z, 0.1..=4.0).show_value(false).logarithmic(true)).changed() {
                        app.zoom = (z * 20.0).round() / 20.0;
                    }
                    if ui.small_button("−").clicked() {
                        app.zoom = (app.zoom - 0.1).max(0.1);
                    }
                    ui.separator();
                    let (rows, _) = app.extent();
                    ui.label(RichText::new(format!("{} rows", fmt_int(rows as u64))).size(12.0).color(MUTED));
                    if let Some(f) = &app.format {
                        ui.separator();
                        ui.label(RichText::new(f.describe()).size(12.0).color(MUTED));
                    }
                    let st = app.stats();
                    if st.count > 1 {
                        ui.separator();
                        ui.label(RichText::new(format!("Count: {}", fmt_int(st.count))).size(12.0));
                        if st.numeric_count > 0 {
                            ui.label(RichText::new(format!("Sum: {}", rxcel_core::value::format_number(st.sum))).size(12.0));
                            ui.label(
                                RichText::new(format!("Average: {}", rxcel_core::value::format_number(st.sum / st.numeric_count as f64)))
                                    .size(12.0),
                            );
                        }
                    }
                });
            });
        });

    // ---- Sheet tabs
    egui::Panel::bottom("sheet_tabs")
        .exact_size(28.0)
        .frame(egui::Frame::new().fill(RIBBON_BG).inner_margin(egui::Margin::symmetric(6, 0)).stroke(Stroke::new(1.0, RIBBON_BORDER)))
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let mut switch_to = None;
                let mut cmd = None;
                for i in 0..app.wb.sheet_count() {
                    let name = app.wb.sheet(i).name.clone();
                    let selected = i == app.active;
                    let font = FontId::proportional(13.0);
                    let w = ui.painter().layout_no_wrap(name.clone(), font.clone(), CELL_TEXT).size().x + 28.0;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::click());
                    let painter = ui.painter();
                    if selected {
                        painter.rect_filled(rect, 0.0, Color32::WHITE);
                        painter.line_segment(
                            [rect.left_bottom() + Vec2::new(6.0, -2.0), rect.right_bottom() + Vec2::new(-6.0, -2.0)],
                            Stroke::new(2.5, ACCENT),
                        );
                    } else if resp.hovered() {
                        painter.rect_filled(rect, 0.0, Color32::from_rgb(0xE6, 0xE6, 0xE6));
                    }
                    painter.rect_stroke(
                        Rect::from_min_max(rect.right_top(), rect.right_bottom()),
                        0.0,
                        Stroke::new(1.0, RIBBON_BORDER),
                        StrokeKind::Inside,
                    );
                    painter.text(rect.center(), Align2::CENTER_CENTER, &name, font, if selected { ACCENT_DARK } else { CELL_TEXT });
                    if resp.clicked() {
                        switch_to = Some(i);
                    }
                    if resp.double_clicked() {
                        switch_to = Some(i);
                        cmd = Some(Cmd::RenameSheet);
                    }
                    resp.context_menu(|ui| {
                        if ui.button("Rename").clicked() {
                            switch_to = Some(i);
                            cmd = Some(Cmd::RenameSheet);
                            ui.close();
                        }
                        if ui.button("Delete").clicked() {
                            switch_to = Some(i);
                            cmd = Some(Cmd::DeleteSheet);
                            ui.close();
                        }
                        if ui.button("Insert sheet").clicked() {
                            cmd = Some(Cmd::AddSheet);
                            ui.close();
                        }
                    });
                }
                ui.add_space(6.0);
                if ui.add(egui::Button::new(RichText::new(" ⊕ ").size(15.0)).frame(false)).on_hover_text("New sheet").clicked() {
                    cmd = Some(Cmd::AddSheet);
                }
                if let Some(i) = switch_to {
                    if i != app.active {
                        match &mut app.edit {
                            Some(e) if e.wants_reference() => {
                                e.in_formula_bar = true;
                                e.want_focus = true;
                            }
                            _ => {
                                app.commit_edit();
                            }
                        }
                        app.active = i;
                        app.filter_popup = None;
                    }
                }
                if let Some(c) = cmd {
                    app.run(c, &ctx);
                }
            });
        });
}
