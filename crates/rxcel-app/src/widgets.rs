//! Small drawn widgets: ribbon icon buttons, colour palettes and galleries.

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Vec2};
use rxcel_core::format::{Table, TableStyle, TableTone};
use rxcel_core::style::{cell_style_presets, theme_palette, CellStyle, Rgb};
use rxcel_core::{CellPos, CellRange};

use crate::theme::*;

pub fn c32(c: Rgb) -> Color32 {
    Color32::from_rgb(c.0, c.1, c.2)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    AlignLeft,
    AlignCenter,
    AlignRight,
    AlignTop,
    AlignMiddle,
    AlignBottom,
    Wrap,
    Merge,
    IndentDec,
    IndentInc,
    Borders,
    Fill,
    FontColor,
    Bold,
    Italic,
    Underline,
    Strike,
    Grow,
    Shrink,
    Currency,
    Percent,
    Comma,
    IncDecimal,
    DecDecimal,
    Painter,
    Filter,
}

/// Draw an icon into `r` (about 16×16).
pub fn paint_icon(p: &egui::Painter, r: Rect, icon: Icon, accent: Option<Color32>) {
    let ink = Color32::from_gray(60);
    let s = Stroke::new(1.4, ink);
    let c = r.center();
    let line = |y: f32, x0: f32, x1: f32| p.line_segment([Pos2::new(x0, y), Pos2::new(x1, y)], s);
    let text = |t: &str, font: FontId, col: Color32| {
        p.text(c - Vec2::new(0.0, 1.5), Align2::CENTER_CENTER, t, font, col);
    };
    match icon {
        Icon::AlignLeft | Icon::AlignCenter | Icon::AlignRight => {
            for (i, w) in [12.0, 8.0, 12.0, 8.0].iter().enumerate() {
                let y = r.top() + 3.0 + i as f32 * 3.5;
                let (x0, x1) = match icon {
                    Icon::AlignLeft => (r.left() + 2.0, r.left() + 2.0 + w),
                    Icon::AlignRight => (r.right() - 2.0 - w, r.right() - 2.0),
                    _ => (c.x - w / 2.0, c.x + w / 2.0),
                };
                line(y, x0, x1);
            }
        }
        Icon::AlignTop | Icon::AlignMiddle | Icon::AlignBottom => {
            let (y0, ybar) = match icon {
                Icon::AlignTop => (r.top() + 5.0, r.top() + 2.0),
                Icon::AlignMiddle => (c.y - 3.0, c.y),
                _ => (r.bottom() - 9.0, r.bottom() - 2.0),
            };
            p.line_segment([Pos2::new(r.left() + 1.0, ybar), Pos2::new(r.right() - 1.0, ybar)], Stroke::new(1.0, ACCENT_DARK));
            for i in 0..2 {
                let y = y0 + i as f32 * 3.5;
                line(y, r.left() + 4.0, r.right() - 4.0);
            }
        }
        Icon::Wrap => {
            line(r.top() + 4.0, r.left() + 2.0, r.right() - 2.0);
            p.line_segment([Pos2::new(r.left() + 2.0, r.top() + 8.0), Pos2::new(r.right() - 4.0, r.top() + 8.0)], s);
            p.line_segment([Pos2::new(r.right() - 4.0, r.top() + 8.0), Pos2::new(r.right() - 4.0, r.top() + 12.0)], s);
            p.line_segment([Pos2::new(r.right() - 4.0, r.top() + 12.0), Pos2::new(r.left() + 7.0, r.top() + 12.0)], s);
            p.line_segment([Pos2::new(r.left() + 7.0, r.top() + 12.0), Pos2::new(r.left() + 9.0, r.top() + 10.0)], s);
            p.line_segment([Pos2::new(r.left() + 7.0, r.top() + 12.0), Pos2::new(r.left() + 9.0, r.top() + 14.0)], s);
        }
        Icon::Merge => {
            p.rect_stroke(r.shrink(2.0), 1.0, s, StrokeKind::Inside);
            p.line_segment([Pos2::new(r.left() + 4.0, c.y), Pos2::new(r.right() - 4.0, c.y)], Stroke::new(1.4, ACCENT_DARK));
            p.line_segment([Pos2::new(r.left() + 4.0, c.y), Pos2::new(r.left() + 6.5, c.y - 2.5)], Stroke::new(1.4, ACCENT_DARK));
            p.line_segment([Pos2::new(r.right() - 4.0, c.y), Pos2::new(r.right() - 6.5, c.y - 2.5)], Stroke::new(1.4, ACCENT_DARK));
        }
        Icon::IndentDec | Icon::IndentInc => {
            for i in 0..4 {
                let y = r.top() + 3.0 + i as f32 * 3.5;
                line(y, r.left() + if i == 0 || i == 3 { 2.0 } else { 8.0 }, r.right() - 2.0);
            }
            let (tip, base) = if icon == Icon::IndentInc { (r.left() + 6.0, r.left() + 2.0) } else { (r.left() + 2.0, r.left() + 6.0) };
            p.add(egui::Shape::convex_polygon(
                vec![Pos2::new(tip, c.y), Pos2::new(base, c.y - 3.0), Pos2::new(base, c.y + 3.0)],
                ACCENT_DARK,
                Stroke::NONE,
            ));
        }
        Icon::Borders => {
            let b = r.shrink(2.0);
            p.rect_stroke(b, 0.0, Stroke::new(1.0, Color32::from_gray(150)), StrokeKind::Inside);
            p.line_segment(
                [Pos2::new(b.center().x, b.top()), Pos2::new(b.center().x, b.bottom())],
                Stroke::new(1.0, Color32::from_gray(150)),
            );
            p.line_segment(
                [Pos2::new(b.left(), b.center().y), Pos2::new(b.right(), b.center().y)],
                Stroke::new(1.0, Color32::from_gray(150)),
            );
            p.line_segment([b.left_bottom(), b.right_bottom()], Stroke::new(2.0, ink));
        }
        Icon::Fill => {
            // A tilted bucket with a drop, over the colour bar.
            let pts = vec![
                Pos2::new(c.x - 5.0, c.y - 3.0),
                Pos2::new(c.x, c.y - 7.0),
                Pos2::new(c.x + 5.0, c.y - 2.0),
                Pos2::new(c.x, c.y + 3.0),
            ];
            p.add(egui::Shape::convex_polygon(pts, Color32::WHITE, s));
            p.circle_filled(Pos2::new(c.x + 6.0, c.y + 1.0), 1.6, ink);
            p.rect_filled(
                Rect::from_min_size(Pos2::new(r.left() + 1.0, r.bottom() - 4.0), Vec2::new(r.width() - 2.0, 4.0)),
                0.0,
                accent.unwrap_or(Color32::YELLOW),
            );
        }
        Icon::FontColor => {
            p.text(Pos2::new(c.x, c.y - 3.0), Align2::CENTER_CENTER, "A", FontId::proportional(13.0), ink);
            p.rect_filled(
                Rect::from_min_size(Pos2::new(r.left() + 1.0, r.bottom() - 4.0), Vec2::new(r.width() - 2.0, 4.0)),
                0.0,
                accent.unwrap_or(Color32::RED),
            );
        }
        Icon::Bold => text("B", FontId::proportional(15.0), ink),
        Icon::Italic => text("I", FontId::new(15.0, egui::FontFamily::Proportional), ink),
        Icon::Underline => {
            text("U", FontId::proportional(14.0), ink);
            line(r.bottom() - 2.0, c.x - 5.0, c.x + 5.0);
        }
        Icon::Strike => {
            text("ab", FontId::proportional(12.0), ink);
            line(c.y, c.x - 7.0, c.x + 7.0);
        }
        Icon::Grow | Icon::Shrink => {
            p.text(
                Pos2::new(c.x - 3.0, c.y),
                Align2::CENTER_CENTER,
                "A",
                FontId::proportional(if icon == Icon::Grow { 15.0 } else { 11.0 }),
                ink,
            );
            p.text(
                Pos2::new(c.x + 6.0, c.y - 4.0),
                Align2::CENTER_CENTER,
                if icon == Icon::Grow { "▲" } else { "▼" },
                FontId::proportional(7.0),
                ACCENT_DARK,
            );
        }
        Icon::Currency => text("$", FontId::proportional(14.0), ink),
        Icon::Percent => text("%", FontId::proportional(14.0), ink),
        Icon::Comma => text(",", FontId::proportional(16.0), ink),
        Icon::IncDecimal => {
            p.text(c, Align2::CENTER_CENTER, ".0", FontId::proportional(9.0), ink);
            p.text(Pos2::new(c.x, c.y + 6.0), Align2::CENTER_CENTER, ".00", FontId::proportional(8.0), ACCENT_DARK);
        }
        Icon::DecDecimal => {
            p.text(c, Align2::CENTER_CENTER, ".00", FontId::proportional(9.0), ink);
            p.text(Pos2::new(c.x, c.y + 6.0), Align2::CENTER_CENTER, ".0", FontId::proportional(8.0), ACCENT_DARK);
        }
        Icon::Painter => {
            p.rect_filled(
                Rect::from_min_size(Pos2::new(r.left() + 2.0, r.top() + 2.0), Vec2::new(10.0, 5.0)),
                1.0,
                Color32::from_rgb(0xE9, 0xA2, 0x32),
            );
            p.line_segment([Pos2::new(r.left() + 12.0, r.top() + 4.5), Pos2::new(r.left() + 14.0, r.top() + 4.5)], s);
            p.line_segment([Pos2::new(r.left() + 14.0, r.top() + 4.5), Pos2::new(r.left() + 14.0, r.top() + 9.0)], s);
            p.line_segment([Pos2::new(r.left() + 14.0, r.top() + 9.0), Pos2::new(r.left() + 7.0, r.top() + 9.0)], s);
            p.line_segment([Pos2::new(r.left() + 7.0, r.top() + 9.0), Pos2::new(r.left() + 7.0, r.bottom() - 1.0)], Stroke::new(2.5, ink));
        }
        Icon::Filter => {
            let pts = vec![
                Pos2::new(c.x - 6.0, c.y - 5.0),
                Pos2::new(c.x + 6.0, c.y - 5.0),
                Pos2::new(c.x + 1.5, c.y + 1.0),
                Pos2::new(c.x - 1.5, c.y + 1.0),
            ];
            p.add(egui::Shape::convex_polygon(pts, Color32::from_gray(90), Stroke::NONE));
            p.rect_filled(Rect::from_min_max(Pos2::new(c.x - 1.5, c.y), Pos2::new(c.x + 1.5, c.y + 6.0)), 0.0, Color32::from_gray(90));
        }
    }
}

/// A 24×22 toolbar button with an icon; `on` draws it pressed.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, tip: &str, on: bool) -> Response {
    icon_button_accent(ui, icon, tip, on, None)
}

pub fn icon_button_accent(ui: &mut egui::Ui, icon: Icon, tip: &str, on: bool, accent: Option<Color32>) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0, 22.0), Sense::click());
    if on {
        ui.painter().rect_filled(rect, 3.0, Color32::from_rgb(0xCC, 0xE0, 0xD3));
        ui.painter().rect_stroke(rect, 3.0, Stroke::new(1.0, Color32::from_rgb(0x9C, 0xC5, 0xAA)), StrokeKind::Inside);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 3.0, Color32::from_rgb(0xE3, 0xE3, 0xE3));
    }
    paint_icon(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(16.0)), icon, accent);
    resp.on_hover_text(tip)
}

/// Theme + standard colour grid. Returns `Some(choice)` when clicked
/// (`None` inside = "No Fill"/"Automatic").
pub fn color_grid(ui: &mut egui::Ui, none_label: &str) -> Option<Option<Rgb>> {
    let mut out = None;
    let (rows, standard) = theme_palette();
    if ui.button(none_label).clicked() {
        out = Some(None);
    }
    ui.label(egui::RichText::new("Theme Colors").size(11.5).color(MUTED));
    let swatch = |ui: &mut egui::Ui, c: Rgb, out: &mut Option<Option<Rgb>>| {
        let (r, resp) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
        ui.painter().rect_filled(r, 0.0, c32(c));
        ui.painter().rect_stroke(
            r,
            0.0,
            Stroke::new(1.0, if resp.hovered() { Color32::from_rgb(0xE9, 0x71, 0x32) } else { Color32::from_gray(200) }),
            StrokeKind::Inside,
        );
        if resp.on_hover_text(c.to_hex()).clicked() {
            *out = Some(Some(c));
        }
    };
    ui.spacing_mut().item_spacing = Vec2::new(3.0, 2.0);
    for row in rows {
        ui.horizontal(|ui| {
            for c in row {
                swatch(ui, c, &mut out);
            }
        });
    }
    ui.add_space(4.0);
    ui.label(egui::RichText::new("Standard Colors").size(11.5).color(MUTED));
    ui.horizontal(|ui| {
        for c in standard {
            swatch(ui, c, &mut out);
        }
    });
    out
}

/// A miniature table drawn in a given style (for the Format as Table gallery).
pub fn table_swatch(ui: &mut egui::Ui, style: TableStyle) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(52.0, 40.0), Sense::click());
    let t = Table { style, ..Table::new(String::new(), CellRange::new(CellPos::new(0, 0), CellPos::new(4, 3))) };
    let cw = rect.width() / 4.0;
    let ch = rect.height() / 5.0;
    for r in 0..5u32 {
        for c in 0..4u32 {
            let look = t.look(CellPos::new(r, c));
            let cell = Rect::from_min_size(Pos2::new(rect.left() + c as f32 * cw, rect.top() + r as f32 * ch), Vec2::new(cw, ch));
            ui.painter().rect_filled(cell, 0.0, look.fill.map(c32).unwrap_or(Color32::WHITE));
            if let Some(b) = look.border_bottom {
                ui.painter().line_segment([cell.left_bottom(), cell.right_bottom()], Stroke::new(1.0, c32(b)));
            }
            let ink = look.color.map(c32).unwrap_or(Color32::from_gray(90));
            ui.painter().line_segment(
                [Pos2::new(cell.left() + 2.0, cell.center().y), Pos2::new(cell.right() - 3.0, cell.center().y)],
                Stroke::new(if look.bold { 1.6 } else { 0.8 }, ink),
            );
        }
    }
    let border = if resp.hovered() { Color32::from_rgb(0xE9, 0x71, 0x32) } else { Color32::from_gray(200) };
    ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, border), StrokeKind::Outside);
    resp.on_hover_text(style.name())
}

/// The Format as Table gallery; returns the chosen style.
pub fn table_gallery(ui: &mut egui::Ui) -> Option<TableStyle> {
    let mut out = None;
    for (tone, label) in [(TableTone::Light, "Light"), (TableTone::Medium, "Medium"), (TableTone::Dark, "Dark")] {
        ui.label(egui::RichText::new(label).size(11.5).color(MUTED));
        ui.horizontal(|ui| {
            for color in 0..7 {
                let st = TableStyle { tone, color };
                if table_swatch(ui, st).clicked() {
                    out = Some(st);
                }
            }
        });
    }
    out
}

/// The Cell Styles gallery; returns the chosen preset.
pub fn cell_style_gallery(ui: &mut egui::Ui) -> Option<CellStyle> {
    let mut out = None;
    let presets = cell_style_presets();
    for chunk in presets.chunks(4) {
        ui.horizontal(|ui| {
            for (name, st) in chunk {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(96.0, 26.0), Sense::click());
                ui.painter().rect_filled(rect, 0.0, st.fill.map(c32).unwrap_or(Color32::WHITE));
                let size = (st.size_pt() * 1.1).min(16.0);
                ui.painter().text(
                    rect.left_center() + Vec2::new(5.0, 0.0),
                    Align2::LEFT_CENTER,
                    *name,
                    FontId::proportional(size),
                    st.color.map(c32).unwrap_or(CELL_TEXT),
                );
                if let Some((_, c)) = st.border_bottom {
                    ui.painter().line_segment(
                        [rect.left_bottom() + Vec2::new(0.0, -1.0), rect.right_bottom() + Vec2::new(0.0, -1.0)],
                        Stroke::new(2.0, c32(c)),
                    );
                }
                let b = if resp.hovered() { Color32::from_rgb(0xE9, 0x71, 0x32) } else { Color32::from_gray(210) };
                ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, b), StrokeKind::Inside);
                if resp.clicked() {
                    out = Some(st.clone());
                }
            }
        });
    }
    out
}
