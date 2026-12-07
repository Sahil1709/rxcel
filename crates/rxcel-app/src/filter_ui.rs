//! The filter drop-down shown from a header's ▼ button.

use std::collections::BTreeSet;

use eframe::egui::{self, Pos2, RichText};
use rxcel_core::format::{ColumnFilter, FilterOp};
use rxcel_core::{CellPos, FilterTarget};

use crate::app::App;
use crate::dialogs::Dialog;
use crate::theme::MUTED;

const MAX_VALUES: usize = 10_000;

pub struct FilterPopup {
    pub target: FilterTarget,
    pub col: u32,
    pos: Pos2,
    header: String,
    numeric: bool,
    items: Vec<(String, bool)>,
    blanks: Option<bool>,
    truncated: bool,
    search: String,
    active: bool,
    opened: u32,
    focus_search: bool,
}

impl FilterPopup {
    pub fn new(app: &App, target: FilterTarget, col: u32, anchor: Option<Pos2>) -> Self {
        let sheet = app.active;
        let (values, has_blanks, truncated) = app.wb.filter_values(sheet, target, col, MAX_VALUES);
        let spec = app.wb.filter_spec(sheet, target);
        let current = spec.as_ref().and_then(|(_, cols)| cols.get(&col).cloned());
        let header_row = spec.map_or(0, |(r, _)| r.start.row);
        let header = app.wb.display(sheet, CellPos::new(header_row, col)).text.into_owned();
        let numeric = !values.is_empty()
            && values.iter().take(50).filter(|v| rxcel_core::value::parse_number(v).is_some()).count() * 2 > values.len().min(50);
        let (items, blanks) = match &current {
            Some(ColumnFilter::Values { allowed, blanks }) => {
                // Values hidden by this filter are still offered (unchecked).
                let lower: std::collections::HashSet<String> = allowed.iter().map(|a| a.to_lowercase()).collect();
                let present: std::collections::HashSet<String> = values.iter().map(|v| v.to_lowercase()).collect();
                let mut v: Vec<String> = values.clone();
                for a in allowed {
                    if !present.contains(&a.to_lowercase()) {
                        v.push(a.clone());
                    }
                }
                (
                    v.into_iter()
                        .map(|s| {
                            let on = lower.contains(&s.to_lowercase());
                            (s, on)
                        })
                        .collect(),
                    (has_blanks || *blanks).then_some(*blanks),
                )
            }
            _ => (values.into_iter().map(|s| (s, true)).collect(), has_blanks.then_some(true)),
        };
        let pos = anchor.or_else(|| app.active_cell_rect.map(|r| r.left_bottom())).unwrap_or(Pos2::new(200.0, 200.0));
        FilterPopup {
            target,
            col,
            pos,
            header,
            numeric,
            items,
            blanks,
            truncated,
            search: String::new(),
            active: current.is_some(),
            opened: 0,
            focus_search: true,
        }
    }
}

enum Action {
    None,
    Close,
    Apply(Option<ColumnFilter>),
    Sort(bool),
    Custom(FilterOp),
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut pop) = app.filter_popup.take() else { return };
    pop.opened += 1;
    let mut action = Action::None;
    let area = egui::Area::new(egui::Id::unique("rxcel-filter-popup"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos_clamped(ctx, pop.pos))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(270.0);
                ui.spacing_mut().item_spacing.y = 3.0;
                let (a, z) =
                    if pop.numeric { ("Sort Smallest to Largest", "Sort Largest to Smallest") } else { ("Sort A to Z", "Sort Z to A") };
                if ui.add(egui::Button::new(format!("↑  {a}")).frame(false)).clicked() {
                    action = Action::Sort(true);
                }
                if ui.add(egui::Button::new(format!("↓  {z}")).frame(false)).clicked() {
                    action = Action::Sort(false);
                }
                ui.separator();
                let clear = ui.add_enabled(pop.active, egui::Button::new(format!("Clear Filter From \"{}\"", pop.header)).frame(false));
                if clear.clicked() {
                    action = Action::Apply(None);
                }
                ui.menu_button(if pop.numeric { "Number Filters  ▸" } else { "Text Filters  ▸" }, |ui| {
                    let ops: &[(FilterOp, &str)] = if pop.numeric {
                        &[
                            (FilterOp::Equals, "Equals…"),
                            (FilterOp::NotEquals, "Does Not Equal…"),
                            (FilterOp::Greater, "Greater Than…"),
                            (FilterOp::GreaterOrEqual, "Greater Than Or Equal To…"),
                            (FilterOp::Less, "Less Than…"),
                            (FilterOp::LessOrEqual, "Less Than Or Equal To…"),
                            (FilterOp::GreaterOrEqual, "Between…"),
                        ]
                    } else {
                        &[
                            (FilterOp::Equals, "Equals…"),
                            (FilterOp::NotEquals, "Does Not Equal…"),
                            (FilterOp::BeginsWith, "Begins With…"),
                            (FilterOp::EndsWith, "Ends With…"),
                            (FilterOp::Contains, "Contains…"),
                            (FilterOp::NotContains, "Does Not Contain…"),
                        ]
                    };
                    for (op, label) in ops {
                        if ui.button(*label).clicked() {
                            action = Action::Custom(*op);
                            ui.close();
                        }
                    }
                });
                ui.add_space(2.0);
                let s = ui.add(egui::TextEdit::singleline(&mut pop.search).hint_text("🔍 Search").desired_width(f32::INFINITY));
                if pop.focus_search {
                    s.request_focus();
                    pop.focus_search = false;
                }
                let needle = pop.search.to_lowercase();
                let visible: Vec<usize> =
                    (0..pop.items.len()).filter(|i| needle.is_empty() || pop.items[*i].0.to_lowercase().contains(&needle)).collect();
                egui::Frame::new().stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(200))).inner_margin(4).show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(230.0).auto_shrink([false, true]).show(ui, |ui| {
                        let all = visible.iter().all(|i| pop.items[*i].1) && pop.blanks.is_none_or(|b| b || !needle.is_empty());
                        let mut all_v = all;
                        if ui.checkbox(&mut all_v, if needle.is_empty() { "(Select All)" } else { "(Select All Search Results)" }).changed()
                        {
                            for i in &visible {
                                pop.items[*i].1 = all_v;
                            }
                            if needle.is_empty() {
                                if let Some(b) = &mut pop.blanks {
                                    *b = all_v;
                                }
                            }
                        }
                        for i in &visible {
                            let (label, on) = &mut pop.items[*i];
                            ui.checkbox(on, label.as_str());
                        }
                        if let (Some(b), true) = (&mut pop.blanks, needle.is_empty()) {
                            ui.checkbox(b, "(Blanks)");
                        }
                        if pop.truncated {
                            ui.label(
                                RichText::new(format!("Only the first {MAX_VALUES} unique values are listed — use Search."))
                                    .size(11.0)
                                    .color(MUTED),
                            );
                        }
                    });
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Cancel").clicked() {
                            action = Action::Close;
                        }
                        let any = visible.iter().any(|i| pop.items[*i].1) || pop.blanks.unwrap_or(false);
                        if ui.add_enabled(any, egui::Button::new("   OK   ")).clicked() {
                            action = Action::Apply(build_filter(&pop, &needle));
                        }
                    });
                });
            });
        });
    // Close on Escape or a click outside the popup (not on the frame it opened).
    let clicked_outside = ctx.input(|i| i.pointer.any_pressed()) && !area.response.contains_pointer() && pop.opened > 2;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || (clicked_outside && matches!(action, Action::None) && !ui_menu_open(ctx)) {
        action = Action::Close;
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Enter)) && matches!(action, Action::None) {
        let needle = pop.search.to_lowercase();
        action = Action::Apply(build_filter(&pop, &needle));
    }
    let sheet = app.active;
    match action {
        Action::None => app.filter_popup = Some(pop),
        Action::Close => {}
        Action::Apply(f) => {
            app.wb.set_column_filter(sheet, pop.target, pop.col, f);
            let (shown, total) = app.wb.filter_counts(sheet, pop.target);
            app.set_status(format!("{} of {} records found", crate::app::fmt_int(shown), crate::app::fmt_int(total)));
        }
        Action::Sort(asc) => app.wb.sort_filter_target(sheet, pop.target, pop.col, asc),
        Action::Custom(op) => {
            app.dialog = Some(Dialog::CustomFilter {
                target: pop.target,
                col: pop.col,
                header: pop.header.clone(),
                op1: op,
                v1: String::new(),
                and: true,
                op2: None,
                v2: String::new(),
            });
        }
    }
}

fn ui_menu_open(ctx: &egui::Context) -> bool {
    egui::Popup::is_any_open(ctx)
}

fn pos_clamped(ctx: &egui::Context, p: Pos2) -> Pos2 {
    let screen = ctx.content_rect();
    Pos2::new(p.x.min(screen.right() - 290.0).max(screen.left()), p.y.min(screen.bottom() - 460.0).max(screen.top()))
}

fn build_filter(pop: &FilterPopup, needle: &str) -> Option<ColumnFilter> {
    let searching = !needle.is_empty();
    let allowed: BTreeSet<String> =
        pop.items.iter().filter(|(s, on)| *on && (!searching || s.to_lowercase().contains(needle))).map(|(s, _)| s.clone()).collect();
    let blanks = !searching && pop.blanks.unwrap_or(false);
    let everything = !searching && allowed.len() == pop.items.len() && pop.blanks.is_none_or(|b| b) && !pop.truncated;
    if everything {
        None
    } else {
        Some(ColumnFilter::Values { allowed, blanks })
    }
}
