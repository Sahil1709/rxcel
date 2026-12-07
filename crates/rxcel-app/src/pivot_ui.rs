//! The "PivotTable Fields" pane: tick fields or drag them between the
//! Filters / Columns / Rows / Values areas.

use std::collections::BTreeSet;

use eframe::egui::{self, Color32, RichText, Stroke};
use rxcel_core::pivot::{Agg, PivotDef, PivotValue};

use crate::app::App;
use crate::theme::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Area {
    List,
    Filters,
    Columns,
    Rows,
    Values,
}

#[derive(Clone, Copy, Debug)]
struct Drag {
    field: u32,
    from: Area,
    index: usize,
}

enum Change {
    Toggle(u32, bool),
    Move { field: u32, from: Area, index: usize, to: Area },
    Remove(Area, usize),
    Up(Area, usize),
    Agg(usize, Agg),
    FilterValues(usize, BTreeSet<String>),
}

fn list(def: &PivotDef, a: Area) -> Vec<u32> {
    match a {
        Area::Filters => def.filters.iter().map(|(f, _)| *f).collect(),
        Area::Columns => def.cols.clone(),
        Area::Rows => def.rows.clone(),
        Area::Values => def.values.iter().map(|v| v.field).collect(),
        Area::List => vec![],
    }
}

fn remove(def: &mut PivotDef, a: Area, i: usize) {
    match a {
        Area::Filters if i < def.filters.len() => {
            def.filters.remove(i);
        }
        Area::Columns if i < def.cols.len() => {
            def.cols.remove(i);
        }
        Area::Rows if i < def.rows.len() => {
            def.rows.remove(i);
        }
        Area::Values if i < def.values.len() => {
            def.values.remove(i);
        }
        _ => {}
    }
}

fn add(def: &mut PivotDef, a: Area, field: u32, numeric: bool) {
    // A field lives in one of Filters/Columns/Rows at a time (Values may repeat it).
    if a != Area::Values {
        def.filters.retain(|(f, _)| *f != field);
        def.cols.retain(|f| *f != field);
        def.rows.retain(|f| *f != field);
    }
    match a {
        Area::Filters => def.filters.push((field, BTreeSet::new())),
        Area::Columns => def.cols.push(field),
        Area::Rows => def.rows.push(field),
        Area::Values => def.values.push(PivotValue { field, agg: if numeric { Agg::Sum } else { Agg::Count } }),
        Area::List => {}
    }
}

fn apply(def: &mut PivotDef, change: Change, numeric: &[bool]) {
    let is_num = |f: u32| numeric.get(f as usize).copied().unwrap_or(false);
    match change {
        Change::Toggle(f, on) => {
            if on {
                add(def, if is_num(f) { Area::Values } else { Area::Rows }, f, is_num(f));
            } else {
                def.filters.retain(|(x, _)| *x != f);
                def.cols.retain(|x| *x != f);
                def.rows.retain(|x| *x != f);
                def.values.retain(|v| v.field != f);
            }
        }
        Change::Move { field, from, index, to } => {
            if from == to {
                return;
            }
            if from != Area::List {
                remove(def, from, index);
            }
            if to != Area::List {
                add(def, to, field, is_num(field));
            }
        }
        Change::Remove(a, i) => remove(def, a, i),
        Change::Up(a, i) => {
            if i == 0 {
                return;
            }
            match a {
                Area::Filters => def.filters.swap(i, i - 1),
                Area::Columns => def.cols.swap(i, i - 1),
                Area::Rows => def.rows.swap(i, i - 1),
                Area::Values => def.values.swap(i, i - 1),
                Area::List => {}
            }
        }
        Change::Agg(i, agg) => {
            if let Some(v) = def.values.get_mut(i) {
                v.agg = agg;
            }
        }
        Change::FilterValues(i, set) => {
            if let Some(f) = def.filters.get_mut(i) {
                f.1 = set;
            }
        }
    }
}

pub fn pane(app: &mut App, ui: &mut egui::Ui) {
    prime_caches(app, ui.ctx());
    let sheet = app.active;
    let Some(idx) = app.pivot_at_cursor() else { return };
    let def = app.wb.sheet(sheet).fmt.pivots[idx].clone();
    let names = app.wb.pivot_fields(&def);
    let numeric: Vec<bool> = (0..def.field_count())
        .map(|f| {
            let Some(s) = app.wb.sheet_index(&def.source_sheet) else { return false };
            let rows = (def.source.start.row + 1..=def.source.end.row).take(50);
            let (mut nums, mut total) = (0, 0);
            for r in rows {
                let t = app.wb.display(s, rxcel_core::CellPos::new(r, def.source.start.col + f)).text.into_owned();
                if !t.is_empty() {
                    total += 1;
                    if rxcel_core::value::parse_number(&t).is_some() {
                        nums += 1;
                    }
                }
            }
            total > 0 && nums * 2 >= total
        })
        .collect();
    let mut change: Option<Change> = None;
    let mut close = false;
    let mut refresh = false;

    egui::Panel::right("pivot_pane")
        .default_size(270.0)
        .resizable(true)
        .frame(egui::Frame::new().fill(RIBBON_BG).inner_margin(10).stroke(Stroke::new(1.0, RIBBON_BORDER)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("PivotTable Fields").size(15.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("✕").on_hover_text("Close (PivotTable Analyze ▸ Field List reopens it)").clicked() {
                        close = true;
                    }
                });
            });
            ui.label(RichText::new("Choose fields to add to report:").size(12.0).color(MUTED));
            egui::Frame::new().fill(Color32::WHITE).stroke(Stroke::new(1.0, RIBBON_BORDER)).inner_margin(6).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("pv_fields").max_height(200.0).auto_shrink([false, true]).show(ui, |ui| {
                    for (f, name) in names.iter().enumerate() {
                        let f = f as u32;
                        let mut on = def.uses(f);
                        let id = egui::Id::unique(("pv_field", f));
                        ui.horizontal(|ui| {
                            if ui.checkbox(&mut on, "").changed() {
                                change = Some(Change::Toggle(f, on));
                            }
                            // The name is the drag handle; the box stays clickable.
                            ui.dnd_drag_source(id, Drag { field: f, from: Area::List, index: 0 }, |ui| {
                                ui.label(name.as_str());
                            });
                        });
                    }
                });
            });
            ui.add_space(6.0);
            ui.label(RichText::new("Drag fields between areas below:").size(12.0).color(MUTED));
            let area_box = |ui: &mut egui::Ui, area: Area, title: &str, change: &mut Option<Change>| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(title).size(12.0).strong());
                    let frame = egui::Frame::new().fill(Color32::WHITE).stroke(Stroke::new(1.0, RIBBON_BORDER)).inner_margin(4);
                    let (_, dropped) = ui.dnd_drop_zone::<Drag, ()>(frame, |ui| {
                        ui.set_min_size(egui::vec2(112.0, 90.0));
                        let items = list(&def, area);
                        for (i, f) in items.iter().enumerate() {
                            let label = match area {
                                Area::Values => {
                                    let v = &def.values[i];
                                    format!("{} of {}", v.agg.label(), names.get(*f as usize).cloned().unwrap_or_default())
                                }
                                _ => names.get(*f as usize).cloned().unwrap_or_default(),
                            };
                            let id = egui::Id::unique(("pv_item", area as u8, i));
                            egui::Frame::new().fill(ACCENT_LIGHT).corner_radius(3).inner_margin(egui::Margin::symmetric(5, 2)).show(
                                ui,
                                |ui| {
                                    ui.horizontal(|ui| {
                                        ui.dnd_drag_source(id, Drag { field: *f, from: area, index: i }, |ui| {
                                            ui.label(RichText::new(label).size(12.0));
                                        });
                                        ui.menu_button("▾", |ui| {
                                            if area == Area::Values {
                                                ui.label(RichText::new("Summarize value field by").size(11.5).color(MUTED));
                                                for a in Agg::ALL {
                                                    if ui.button(a.label()).clicked() {
                                                        *change = Some(Change::Agg(i, a));
                                                        ui.close();
                                                    }
                                                }
                                                ui.separator();
                                            }
                                            if area == Area::Filters {
                                                let values = app_values_cache(ui, &def, *f);
                                                let mut set = def.filters[i].1.clone();
                                                let mut all = set.is_empty();
                                                if ui.checkbox(&mut all, "(All)").changed() && all {
                                                    set.clear();
                                                    *change = Some(Change::FilterValues(i, set.clone()));
                                                }
                                                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                                                    for v in &values {
                                                        let mut on = set.is_empty() || set.contains(v);
                                                        if ui.checkbox(&mut on, v.as_str()).changed() {
                                                            if set.is_empty() {
                                                                set = values.iter().cloned().collect();
                                                            }
                                                            if on {
                                                                set.insert(v.clone());
                                                            } else {
                                                                set.remove(v);
                                                            }
                                                            if set.len() == values.len() {
                                                                set.clear();
                                                            }
                                                            *change = Some(Change::FilterValues(i, set.clone()));
                                                        }
                                                    }
                                                });
                                                ui.separator();
                                            }
                                            if ui.button("Move Up").clicked() {
                                                *change = Some(Change::Up(area, i));
                                                ui.close();
                                            }
                                            for (to, l) in [
                                                (Area::Filters, "Move to Report Filter"),
                                                (Area::Rows, "Move to Row Labels"),
                                                (Area::Columns, "Move to Column Labels"),
                                                (Area::Values, "Move to Values"),
                                            ] {
                                                if to != area && ui.button(l).clicked() {
                                                    *change = Some(Change::Move { field: *f, from: area, index: i, to });
                                                    ui.close();
                                                }
                                            }
                                            if ui.button("Remove Field").clicked() {
                                                *change = Some(Change::Remove(area, i));
                                                ui.close();
                                            }
                                        });
                                    });
                                },
                            );
                        }
                    });
                    if let Some(d) = dropped {
                        *change = Some(Change::Move { field: d.field, from: d.from, index: d.index, to: area });
                    }
                });
            };
            ui.horizontal_top(|ui| {
                area_box(ui, Area::Filters, "▼ Filters", &mut change);
                area_box(ui, Area::Columns, "|| Columns", &mut change);
            });
            ui.horizontal_top(|ui| {
                area_box(ui, Area::Rows, "≡ Rows", &mut change);
                area_box(ui, Area::Values, "Σ Values", &mut change);
            });
            ui.add_space(8.0);
            if ui.button("⟳ Refresh").on_hover_text("Re-read the source data").clicked() {
                refresh = true;
            }
            ui.label(RichText::new(format!("Source: {}!{}", def.source_sheet, def.source.to_a1())).size(11.0).color(MUTED));
        });

    if close {
        app.pivot_pane = false;
    }
    if refresh {
        app.wb.refresh_pivot(sheet, idx);
    }
    if let Some(c) = change {
        app.wb.update_pivot(sheet, idx, |d| apply(d, c, &numeric));
    }
}

/// Distinct values of a field for the report-filter checklist (cached per frame in egui memory).
fn app_values_cache(ui: &egui::Ui, def: &PivotDef, field: u32) -> Vec<String> {
    let id = egui::Id::unique(("pv_values", def.name.as_str(), field));
    ui.ctx().data(|d| d.get_temp::<Vec<String>>(id)).unwrap_or_default()
}

/// Fill the value caches used by the report-filter checklists.
pub fn prime_caches(app: &App, ctx: &egui::Context) {
    let Some(idx) = app.pivot_at_cursor() else { return };
    let def = &app.wb.sheet(app.active).fmt.pivots[idx];
    for (f, _) in &def.filters {
        let id = egui::Id::unique(("pv_values", def.name.as_str(), *f));
        let key = egui::Id::unique(("pv_values_rev", def.name.as_str(), *f));
        let rev = app.wb.revision;
        if ctx.data(|d| d.get_temp::<u64>(key)) != Some(rev) {
            let values = app.wb.pivot_field_values(def, *f, 2_000);
            ctx.data_mut(|d| {
                d.insert_temp(id, values);
                d.insert_temp(key, rev);
            });
        }
    }
}
