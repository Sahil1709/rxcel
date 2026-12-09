//! The spreadsheet grid: custom-painted and virtualised. Only visible cells
//! are touched each frame and scrolling is by row/column index, so a sheet
//! with millions of rows scrolls like one with ten.

use eframe::egui::{
    self, text::CCursor, text::CCursorRange, Align2, Color32, CursorIcon, FontId, Id, Pos2, Rect, Sense, Shape, Stroke, StrokeKind,
    UiBuilder, Vec2,
};
use rxcel_core::format::{SheetFormat, TableLook};
use rxcel_core::style::{BorderLine, CellStyle, HAlign, VAlign};
use rxcel_core::workbook::CellKind;
use rxcel_core::{col_name, CellPos, CellRange, FilterTarget};

use crate::app::{App, Cmd, Drag, EditMode, PasteMode, MAX_COL, MAX_ROW};
use crate::filter_ui::FilterPopup;
use crate::theme::*;
use crate::widgets::c32;

pub fn cell_editor_id() -> Id {
    Id::unique("rxcel-cell-editor")
}

struct Layout {
    cells: Rect,
    header_w: f32,
    header_h: f32,
    /// (row, top y, height)
    rows: Vec<(u32, f32, f32)>,
    /// (col, left x, width)
    cols: Vec<(u32, f32, f32)>,
    frozen: (u32, u32),
    zoom: f32,
}

impl Layout {
    fn row_at(&self, y: f32) -> Option<u32> {
        self.rows.iter().rev().find(|(_, top, _)| y >= *top).map(|(r, _, _)| *r)
    }

    fn col_at(&self, x: f32) -> Option<u32> {
        self.cols.iter().rev().find(|(_, left, _)| x >= *left).map(|(c, _, _)| *c)
    }

    fn row_y(&self, r: u32) -> Option<(f32, f32)> {
        self.rows.iter().find(|(rr, _, _)| *rr == r).map(|(_, y, h)| (*y, *h))
    }

    fn col_x(&self, c: u32) -> Option<(f32, f32)> {
        self.cols.iter().find(|(cc, _, _)| *cc == c).map(|(_, x, w)| (*x, *w))
    }

    fn cell_rect(&self, p: CellPos) -> Option<Rect> {
        let (y, h) = self.row_y(p.row)?;
        let (x, w) = self.col_x(p.col)?;
        Some(Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h)))
    }

    /// Screen rect of a range, clipped to what's visible.
    fn range_rect(&self, r: CellRange) -> Option<Rect> {
        let rs: Vec<&(u32, f32, f32)> = self.rows.iter().filter(|(row, _, _)| *row >= r.start.row && *row <= r.end.row).collect();
        let cs: Vec<&(u32, f32, f32)> = self.cols.iter().filter(|(c, _, _)| *c >= r.start.col && *c <= r.end.col).collect();
        if rs.is_empty() || cs.is_empty() {
            return None;
        }
        let top = rs.iter().map(|(_, y, _)| *y).fold(f32::MAX, f32::min);
        let bottom = rs.iter().map(|(_, y, h)| y + h).fold(f32::MIN, f32::max);
        let left = cs.iter().map(|(_, x, _)| *x).fold(f32::MAX, f32::min);
        let right = cs.iter().map(|(_, x, w)| x + w).fold(f32::MIN, f32::max);
        Some(Rect::from_min_max(Pos2::new(left, top), Pos2::new(right, bottom)))
    }

    fn frozen_bottom(&self) -> f32 {
        self.rows.iter().filter(|(r, _, _)| *r < self.frozen.0).map(|(_, y, h)| y + h).fold(self.cells.top(), f32::max)
    }

    fn frozen_right(&self) -> f32 {
        self.cols.iter().filter(|(c, _, _)| *c < self.frozen.1).map(|(_, x, w)| x + w).fold(self.cells.left(), f32::max)
    }
}

pub fn col_width(app: &App, c: u32) -> f32 {
    app.wb.sheet(app.active).fmt.col_widths.get(&c).copied().unwrap_or(DEFAULT_COL_W)
}

pub fn row_height(app: &App, r: u32) -> f32 {
    app.wb.sheet(app.active).fmt.row_heights.get(&r).copied().unwrap_or(ROW_H)
}

fn build_layout(app: &App, full: Rect, painter: &egui::Painter) -> Layout {
    let v = app.view();
    let fmt = &app.wb.sheet(app.active).fmt;
    let z = app.zoom;
    let frozen = fmt.frozen;
    let header_h = if app.show_headings { COL_HEADER_H * z.max(0.7) } else { 0.0 };
    let max_row_shown = v.top as u64 + (full.height() / (ROW_H * z)) as u64 + 2;
    // Size the row-number column from the real width of the widest label it can show (all 8s are as
    // wide as any digit string), so 7- and 10-digit row numbers are never clipped.
    let header_w = if app.show_headings {
        let hz = z.max(0.7);
        let widest = "8".repeat(max_row_shown.to_string().len());
        let text_w = painter.layout_no_wrap(widest, FontId::proportional(12.5 * hz), HEADER_TEXT).size().x;
        (text_w + 14.0 * hz).max(36.0 * hz).ceil()
    } else {
        0.0
    };
    let cells = Rect::from_min_max(
        Pos2::new(full.left() + header_w, full.top() + header_h),
        Pos2::new(full.right() - SCROLLBAR, full.bottom() - SCROLLBAR),
    );

    let mut rows = Vec::new();
    let mut y = cells.top();
    let mut push_row = |r: u32, y: &mut f32| {
        let h = fmt.row_heights.get(&r).copied().unwrap_or(ROW_H) * z;
        rows.push((r, *y, h));
        *y += h;
    };
    for r in 0..frozen.0 {
        if y > cells.bottom() {
            break;
        }
        if !fmt.is_row_hidden(r) {
            push_row(r, &mut y);
        }
    }
    let mut r = v.top.max(frozen.0) as u64;
    while y <= cells.bottom() && r <= MAX_ROW as u64 {
        if !fmt.is_row_hidden(r as u32) {
            push_row(r as u32, &mut y);
        }
        r += 1;
    }

    let mut cols = Vec::new();
    let mut x = cells.left();
    let mut push_col = |c: u32, x: &mut f32| {
        let w = fmt.col_widths.get(&c).copied().unwrap_or(DEFAULT_COL_W) * z;
        cols.push((c, *x, w));
        *x += w;
    };
    for c in 0..frozen.1 {
        if x > cells.right() {
            break;
        }
        if !fmt.is_col_hidden(c) {
            push_col(c, &mut x);
        }
    }
    let mut c = v.left.max(frozen.1) as u64;
    while x <= cells.right() && c <= MAX_COL as u64 {
        if !fmt.is_col_hidden(c as u32) {
            push_col(c as u32, &mut x);
        }
        c += 1;
    }
    Layout { cells, header_w, header_h, rows, cols, frozen, zoom: z }
}

pub fn grid(app: &mut App, ui: &mut egui::Ui) {
    let full = ui.available_rect_before_wrap();
    let resp = ui.allocate_rect(full, Sense::click_and_drag());
    let lay = build_layout(app, full, ui.painter());
    app.visible_rows = (lay.rows.len() as u32).saturating_sub(1).max(1);
    app.visible_cols = (lay.cols.len() as u32).saturating_sub(1).max(1);

    if app.needs_autofit {
        app.needs_autofit = false;
        autofit(app, ui);
    }
    if let Some((a, b)) = app.autofit_rows.take() {
        autofit_rows(app, ui, a, b);
    }

    scrollbars(app, ui, &lay, full);
    handle_wheel(app, ui, &resp);
    handle_pointer(app, ui, &resp, &lay);

    app.active_cell_rect = lay.cell_rect(app.view().anchor);
    let painter = ui.painter_at(full);
    draw_cells(app, &painter, &lay);
    draw_selection(app, &painter, &lay);
    draw_headers(app, &painter, &lay, full);
    draw_editor(app, ui, &lay);
    context_menu(app, &resp);
}

// ------------------------------------------------------------------ input

fn handle_wheel(app: &mut App, ui: &egui::Ui, resp: &egui::Response) {
    if !resp.hovered() || ui.input(|i| i.modifiers.command) {
        return;
    }
    let delta = ui.input(|i| i.smooth_scroll_delta);
    if delta == Vec2::ZERO {
        return;
    }
    app.scroll_accum += delta;
    let step_y = ROW_H * app.zoom;
    let step_x = DEFAULT_COL_W * app.zoom;
    let drows = (-app.scroll_accum.y / step_y).trunc();
    let dcols = (-app.scroll_accum.x / step_x).trunc();
    app.scroll_accum.y += drows * step_y;
    app.scroll_accum.x += dcols * step_x;
    let (fr, fc) = app.frozen();
    let fmt = app.wb.sheet(app.active).fmt.clone();
    let v = app.view_mut();
    // Scroll by visible rows so filtered sheets move one shown row per notch.
    let mut top = v.top as i64;
    let mut n = drows as i64;
    while n != 0 {
        let next = top + n.signum();
        if next < fr as i64 || next > MAX_ROW as i64 {
            break;
        }
        top = next;
        if !fmt.is_row_hidden(top as u32) {
            n -= n.signum();
        }
    }
    v.top = top.max(fr as i64) as u32;
    v.left = (v.left as i64 + dcols as i64).clamp(fc as i64, MAX_COL as i64) as u32;
}

enum Hit {
    Corner,
    ColHeader(u32, Option<u32>),
    RowHeader(u32, Option<u32>),
    FillHandle,
    FilterButton(FilterTarget, u32, Rect),
    Cell(CellPos),
    None,
}

fn filter_button_rect(cell: Rect, z: f32) -> Rect {
    let s = (16.0 * z.max(0.6)).min(cell.height() - 2.0).max(10.0);
    Rect::from_min_size(Pos2::new(cell.right() - s - 2.0, cell.bottom() - s - 2.0), Vec2::splat(s))
}

fn hit_test(app: &App, lay: &Layout, p: Pos2) -> Hit {
    let in_header_row = p.y < lay.cells.top() && lay.header_h > 0.0;
    let in_header_col = p.x < lay.cells.left() && lay.header_w > 0.0;
    if in_header_row && in_header_col {
        return Hit::Corner;
    }
    if in_header_row {
        let border = lay.cols.iter().find(|(_, x, w)| (p.x - (x + w)).abs() <= 4.0).map(|(c, _, _)| *c);
        return match lay.col_at(p.x) {
            Some(c) => Hit::ColHeader(c, border),
            None => Hit::None,
        };
    }
    if in_header_col {
        let border = lay.rows.iter().find(|(_, y, h)| (p.y - (y + h)).abs() <= 3.0).map(|(r, _, _)| *r);
        return lay.row_at(p.y).map_or(Hit::None, |r| Hit::RowHeader(r, border));
    }
    if !lay.cells.contains(p) {
        return Hit::None;
    }
    if let Some(r) = lay.range_rect(app.view().selection()) {
        if app.edit.is_none() && Rect::from_center_size(r.right_bottom(), Vec2::splat(9.0)).contains(p) {
            return Hit::FillHandle;
        }
    }
    match (lay.row_at(p.y), lay.col_at(p.x)) {
        (Some(r), Some(c)) => {
            let pos = CellPos::new(r, c);
            if let Some(t) = app.wb.filter_button_at(app.active, pos) {
                if let Some(cell) = lay.cell_rect(pos) {
                    let b = filter_button_rect(cell, lay.zoom);
                    if b.contains(p) {
                        return Hit::FilterButton(t, c, b);
                    }
                }
            }
            Hit::Cell(pos)
        }
        _ => Hit::None,
    }
}

/// Cell under the pointer while dragging, auto-scrolling past the edges.
fn drag_cell(app: &mut App, lay: &Layout, p: Pos2) -> CellPos {
    let v = *app.view();
    let (fr, fc) = lay.frozen;
    let mut row = lay.row_at(p.y.max(lay.cells.top())).unwrap_or(v.top);
    let mut col = lay.col_at(p.x.max(lay.cells.left())).unwrap_or(v.left);
    if p.y > lay.cells.bottom() {
        let vm = app.view_mut();
        vm.top = vm.top.saturating_add(1).min(MAX_ROW);
        row = lay.rows.last().map_or(row, |(r, _, _)| r.saturating_add(1));
    } else if p.y < lay.cells.top() && v.top > fr {
        app.view_mut().top -= 1;
        row = v.top - 1;
    }
    if p.x > lay.cells.right() {
        let vm = app.view_mut();
        vm.left = vm.left.saturating_add(1).min(MAX_COL);
        col = lay.cols.last().map_or(col, |(c, _, _)| c.saturating_add(1));
    } else if p.x < lay.cells.left() && v.left > fc {
        app.view_mut().left -= 1;
        col = v.left - 1;
    }
    CellPos::new(row, col)
}

fn handle_pointer(app: &mut App, ui: &egui::Ui, resp: &egui::Response, lay: &Layout) {
    let ctx = ui.ctx().clone();
    let (pressed, down, released, shift, pos) = ui.input(|i| {
        (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released(), i.modifiers.shift, i.pointer.interact_pos())
    });
    let Some(pos) = pos else { return };
    let z = app.zoom;

    if resp.hovered() && app.drag == Drag::None {
        match hit_test(app, lay, pos) {
            Hit::ColHeader(_, Some(_)) => ctx.set_cursor_icon(CursorIcon::ResizeColumn),
            Hit::RowHeader(_, Some(_)) => ctx.set_cursor_icon(CursorIcon::ResizeRow),
            Hit::FillHandle => ctx.set_cursor_icon(CursorIcon::Crosshair),
            Hit::FilterButton(..) => ctx.set_cursor_icon(CursorIcon::PointingHand),
            Hit::Cell(_) if app.painter_styles.is_some() => ctx.set_cursor_icon(CursorIcon::Copy),
            Hit::Cell(_) => ctx.set_cursor_icon(CursorIcon::Cell),
            _ => {}
        }
    }

    if resp.double_clicked() {
        match hit_test(app, lay, pos) {
            Hit::ColHeader(_, Some(c)) => {
                autofit_col(app, ui, c);
                app.drag = Drag::None;
                return;
            }
            Hit::RowHeader(_, Some(r)) => {
                autofit_rows(app, ui, r, r);
                app.drag = Drag::None;
                return;
            }
            Hit::Cell(p) if app.edit.is_none() => {
                app.select(p, false);
                app.begin_edit(None, EditMode::Edit, false);
                app.drag = Drag::None;
                return;
            }
            _ => {}
        }
    }

    if pressed && resp.hovered() {
        let hit = hit_test(app, lay, pos);
        let picking = app.edit.as_ref().is_some_and(|e| e.wants_reference());
        if let (Hit::Cell(p), true) = (&hit, picking) {
            app.drag = Drag::PickRef { start: *p };
            insert_ref(app, CellRange::single(*p));
            return;
        }
        if !matches!(hit, Hit::None) {
            app.commit_edit();
        }
        match hit {
            Hit::Corner => app.run(Cmd::SelectAll, &ctx),
            Hit::ColHeader(_, Some(c)) => app.drag = Drag::ResizeCol { col: c, start_x: pos.x, start_w: col_width(app, c) },
            Hit::RowHeader(_, Some(r)) => app.drag = Drag::ResizeRow { row: r, start_y: pos.y, start_h: row_height(app, r) },
            Hit::ColHeader(c, None) => {
                let v = app.view_mut();
                if !shift {
                    v.anchor = CellPos::new(0, c);
                }
                v.corner = CellPos::new(MAX_ROW, c);
                app.drag = Drag::Select;
                app.drag_header = Some(true);
            }
            Hit::RowHeader(r, None) => {
                let v = app.view_mut();
                if !shift {
                    v.anchor = CellPos::new(r, 0);
                }
                v.corner = CellPos::new(r, MAX_COL);
                app.drag = Drag::Select;
                app.drag_header = Some(false);
            }
            Hit::FillHandle => {
                let src = app.clip_to_data(app.view().selection()).unwrap_or(app.view().selection());
                app.drag = Drag::Fill { src };
            }
            Hit::FilterButton(t, c, rect) => {
                app.select(CellPos::new(app.wb.filter_spec(app.active, t).map_or(0, |(r, _)| r.start.row), c), false);
                let open_same = app.filter_popup.as_ref().is_some_and(|p| p.target == t && p.col == c);
                app.filter_popup = if open_same { None } else { Some(FilterPopup::new(app, t, c, Some(rect.left_bottom()))) };
            }
            Hit::Cell(p) => {
                app.select(p, shift);
                app.drag = Drag::Select;
                app.drag_header = None;
            }
            Hit::None => {}
        }
        return;
    }

    if down {
        match app.drag {
            Drag::Select => {
                let p = drag_cell(app, lay, pos);
                let header = app.drag_header;
                let v = app.view_mut();
                match header {
                    Some(true) => v.corner = CellPos::new(MAX_ROW, p.col),
                    Some(false) => v.corner = CellPos::new(p.row, MAX_COL),
                    None => v.corner = p,
                }
                ctx.request_repaint();
            }
            Drag::ResizeCol { col, start_x, start_w } => {
                let w = (start_w + (pos.x - start_x) / z).max(MIN_COL_W);
                app.wb.col_widths_mut(app.active).insert(col, w);
            }
            Drag::ResizeRow { row, start_y, start_h } => {
                let h = (start_h + (pos.y - start_y) / z).max(4.0);
                app.wb.row_heights_mut(app.active).insert(row, h);
            }
            Drag::Fill { src } => {
                let p = drag_cell(app, lay, pos);
                let down_extent = p.row.saturating_sub(src.end.row);
                let right_extent = p.col.saturating_sub(src.end.col);
                app.fill_preview = if down_extent >= right_extent && down_extent > 0 {
                    Some(CellRange::new(src.start, CellPos::new(p.row, src.end.col)))
                } else if right_extent > 0 {
                    Some(CellRange::new(src.start, CellPos::new(src.end.row, p.col)))
                } else {
                    None
                };
                ctx.request_repaint();
            }
            Drag::PickRef { start } => {
                let p = drag_cell(app, lay, pos);
                insert_ref(app, CellRange::new(start, p));
                ctx.request_repaint();
            }
            Drag::None => {}
        }
    }

    if released {
        match app.drag {
            Drag::Fill { src } => {
                if let Some(dst) = app.fill_preview.take() {
                    app.wb.fill_range(app.active, src, dst);
                    let v = app.view_mut();
                    v.anchor = dst.start;
                    v.corner = dst.end;
                }
            }
            Drag::ResizeCol { col, start_w, .. } => {
                let w = col_width(app, col);
                app.wb.col_widths_mut(app.active).insert(col, start_w);
                // Resizing one of several selected columns resizes them all.
                let sel = app.view().selection();
                let cols =
                    if sel.is_whole_cols() && sel.start.col <= col && col <= sel.end.col { sel.start.col..=sel.end.col } else { col..=col };
                app.wb.set_col_widths(app.active, cols, Some(w));
            }
            Drag::ResizeRow { row, start_h, .. } => {
                let h = row_height(app, row);
                app.wb.row_heights_mut(app.active).insert(row, start_h);
                let sel = app.view().selection();
                let rows =
                    if sel.is_whole_rows() && sel.start.row <= row && row <= sel.end.row { sel.start.row..=sel.end.row } else { row..=row };
                app.wb.set_row_heights(app.active, rows, Some(h));
            }
            Drag::Select if app.painter_styles.is_some() => app.finish_format_painter(),
            _ => {}
        }
        app.drag = Drag::None;
    }
}

fn insert_ref(app: &mut App, r: CellRange) {
    let active = app.active;
    let sheet_name = app.wb.sheet(active).name.clone();
    let Some(e) = &mut app.edit else { return };
    let mut text = if r.is_single() { r.start.to_a1() } else { r.to_a1() };
    if e.sheet != active {
        text = format!("{}!{}", rxcel_core::formula::quote_sheet(&sheet_name), text);
    }
    match e.picked_ref {
        Some((s, en)) if en <= e.text.len() => {
            e.text.replace_range(s..en, &text);
            e.picked_ref = Some((s, s + text.len()));
        }
        _ => {
            let s = e.text.len();
            e.text.push_str(&text);
            e.picked_ref = Some((s, s + text.len()));
        }
    }
    e.want_focus = true;
    e.cursor_to_end = true;
}

// ------------------------------------------------------------- scrollbars

fn scrollbars(app: &mut App, ui: &egui::Ui, lay: &Layout, full: Rect) {
    let (rows, cols) = app.extent();
    let v = *app.view();
    let vis_r = app.visible_rows as u64;
    let vis_c = app.visible_cols as u64;
    let total_r = (rows as u64).max(v.top as u64 + vis_r).max(v.anchor.row as u64 + 1) + vis_r;
    let total_c = (cols as u64).max(v.left as u64 + vis_c).max(v.anchor.col as u64 + 1) + vis_c;
    let painter = ui.painter_at(full);
    painter.rect_filled(full, 0.0, HEADER_BG);

    let vtrack = Rect::from_min_max(Pos2::new(lay.cells.right(), lay.cells.top()), Pos2::new(full.right(), lay.cells.bottom()));
    let htrack = Rect::from_min_max(Pos2::new(lay.cells.left(), lay.cells.bottom()), Pos2::new(lay.cells.right(), full.bottom()));

    let thumb = |track: Rect, vertical: bool, pos: u64, visible: u64, total: u64| -> Rect {
        let len = if vertical { track.height() } else { track.width() };
        let tl = (len * (visible as f32 / total as f32)).clamp(24.0, len);
        let start = (len - tl) * (pos as f64 / (total - visible).max(1) as f64).min(1.0) as f32;
        if vertical {
            Rect::from_min_size(Pos2::new(track.left() + 3.0, track.top() + start), Vec2::new(track.width() - 6.0, tl))
        } else {
            Rect::from_min_size(Pos2::new(track.left() + start, track.top() + 3.0), Vec2::new(tl, track.height() - 6.0))
        }
    };

    for (vertical, track) in [(true, vtrack), (false, htrack)] {
        let id = Id::unique(("rxcel-scroll", vertical));
        let resp = ui.interact(track, id, Sense::click_and_drag());
        let (pos, visible, total) = if vertical { (v.top as u64, vis_r, total_r) } else { (v.left as u64, vis_c, total_c) };
        let th = thumb(track, vertical, pos, visible, total);
        let color = if resp.dragged() || resp.hovered() { Color32::from_gray(150) } else { Color32::from_gray(190) };
        painter.rect_filled(th, 4.0, color);
        if let Some(p) = resp.interact_pointer_pos() {
            if resp.dragged() || resp.clicked() {
                let (len, tl, off) = if vertical {
                    (track.height(), th.height(), p.y - track.top())
                } else {
                    (track.width(), th.width(), p.x - track.left())
                };
                let frac = ((off - tl / 2.0) / (len - tl).max(1.0)).clamp(0.0, 1.0) as f64;
                let target = (frac * (total - visible) as f64).round() as u64;
                let (fr, fc) = lay.frozen;
                let vm = app.view_mut();
                if vertical {
                    vm.top = (target as u32).max(fr);
                } else {
                    vm.left = (target as u32).max(fc);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- drawing

struct Look {
    font: FontId,
    color: Color32,
    fill: Option<Color32>,
    style: CellStyle,
}

fn look_for(app: &mut App, fmt: &SheetFormat, pos: CellPos, num_color: Option<rxcel_core::Rgb>) -> Look {
    let style = app.wb.style(app.active, pos).clone();
    let table: TableLook = fmt.table_at(pos).map(|i| fmt.tables[i].look(pos)).unwrap_or_default();
    let bold = style.bold || table.bold;
    let size = style.size_pt() * PT_PX * app.zoom;
    let font = app.fonts.font_id(style.font.as_deref(), bold, style.italic, size);
    let color = num_color.or(style.color).or(table.color).map(c32).unwrap_or(CELL_TEXT);
    let fill = style.fill.or(table.fill).map(c32);
    Look { font, color, fill, style }
}

fn border_stroke(b: (BorderLine, rxcel_core::Rgb), z: f32) -> Stroke {
    Stroke::new((b.0.width() * z.max(0.75)).max(1.0), c32(b.1))
}

fn draw_cells(app: &mut App, painter: &egui::Painter, lay: &Layout) {
    painter.rect_filled(lay.cells, 0.0, Color32::WHITE);
    let p = painter.with_clip_rect(lay.cells);
    let sheet = app.active;
    let fmt = app.wb.sheet(sheet).fmt.clone();
    let editing_pos = app.edit.as_ref().filter(|e| e.sheet == sheet).map(|e| e.pos);
    let z = app.zoom;

    if app.show_gridlines {
        for (_, y, h) in &lay.rows {
            let y = y + h - 0.5;
            p.line_segment([Pos2::new(lay.cells.left(), y), Pos2::new(lay.cells.right(), y)], Stroke::new(1.0, GRID_LINE));
        }
        for (_, x, w) in &lay.cols {
            let x = x + w - 0.5;
            p.line_segment([Pos2::new(x, lay.cells.top()), Pos2::new(x, lay.cells.bottom())], Stroke::new(1.0, GRID_LINE));
        }
    }

    // Visible merges (rects) so covered cells are skipped and the anchor draws across.
    let merges: Vec<(CellRange, Rect)> = fmt.merges.iter().filter_map(|m| lay.range_rect(*m).map(|r| (*m, r))).collect();
    let covered = |pos: CellPos| merges.iter().any(|(m, _)| m.contains(pos) && m.start != pos);
    let has_styles = !fmt.cells.is_empty() || !fmt.row_styles.is_empty() || !fmt.col_styles.is_empty() || !fmt.tables.is_empty();

    // Pass 1: fills (they hide gridlines) and borders.
    if has_styles {
        for (r, y, h) in &lay.rows {
            for (c, x, w) in &lay.cols {
                let pos = CellPos::new(*r, *c);
                if covered(pos) {
                    continue;
                }
                let sid = fmt.style_id(pos);
                if sid == 0 && fmt.tables.is_empty() {
                    continue;
                }
                let rect = merges
                    .iter()
                    .find(|(m, _)| m.start == pos)
                    .map(|(_, r)| *r)
                    .unwrap_or(Rect::from_min_size(Pos2::new(*x, *y), Vec2::new(*w, *h)));
                let st = app.wb.styles.get(sid);
                let tl = fmt.table_at(pos).map(|i| fmt.tables[i].look(pos)).unwrap_or_default();
                if let Some(f) = st.fill.or(tl.fill) {
                    p.rect_filled(rect, 0.0, c32(f));
                }
                let edge = |b: Option<(BorderLine, rxcel_core::Rgb)>, a: Pos2, bb: Pos2| {
                    let Some(b) = b else { return };
                    match b.0 {
                        BorderLine::Double => {
                            // Two thin lines, offset across the edge.
                            let along = (bb - a).normalized();
                            let off = Vec2::new(-along.y, along.x) * 1.5;
                            let s = Stroke::new(1.0, c32(b.1));
                            p.line_segment([a - off, bb - off], s);
                            p.line_segment([a + off, bb + off], s);
                        }
                        BorderLine::Dashed | BorderLine::Dotted => {
                            let (dash, gap) = if b.0 == BorderLine::Dashed { (4.0, 2.0) } else { (1.0, 2.0) };
                            p.extend(Shape::dashed_line(&[a, bb], border_stroke(b, z), dash, gap));
                        }
                        _ => {
                            p.line_segment([a, bb], border_stroke(b, z));
                        }
                    }
                };
                edge(st.border_top.or(tl.border_top.map(|c| (BorderLine::Thin, c))), rect.left_top(), rect.right_top());
                edge(
                    st.border_bottom.or(tl.border_bottom.map(|c| (BorderLine::Thin, c))),
                    rect.left_bottom() - Vec2::new(0.0, 0.5),
                    rect.right_bottom() - Vec2::new(0.0, 0.5),
                );
                edge(st.border_left, rect.left_top(), rect.left_bottom());
                edge(st.border_right, rect.right_top() - Vec2::new(0.5, 0.0), rect.right_bottom() - Vec2::new(0.5, 0.0));
            }
        }
    }
    // Merged areas without a fill still hide their inner gridlines.
    for (m, rect) in &merges {
        let st = app.wb.style(sheet, m.start);
        if st.fill.is_none() {
            p.rect_filled(*rect, 0.0, Color32::WHITE);
            if app.show_gridlines {
                p.rect_stroke(*rect, 0.0, Stroke::new(1.0, GRID_LINE), StrokeKind::Inside);
            }
        }
    }

    // Pass 2: text.
    let pad = 3.0 * z.max(0.6);
    for (r, y, h) in &lay.rows {
        let Some(row) = app.wb.sheet(sheet).row(*r) else { continue };
        if row.is_empty() {
            continue;
        }
        for (ci, (c, x, w)) in lay.cols.iter().enumerate() {
            let pos = CellPos::new(*r, *c);
            if Some(pos) == editing_pos || covered(pos) {
                continue;
            }
            let d = app.wb.display(sheet, pos);
            if d.text.is_empty() {
                continue;
            }
            let (text, kind, is_formula, num_color) = (d.text.into_owned(), d.kind, d.is_formula, d.color);
            let look = look_for(app, &fmt, pos, num_color);
            let rect = merges
                .iter()
                .find(|(m, _)| m.start == pos)
                .map(|(_, r)| *r)
                .unwrap_or(Rect::from_min_size(Pos2::new(*x, *y), Vec2::new(*w, *h)));
            let color = if kind == CellKind::Error { ERROR_TEXT } else { look.color };
            let st = &look.style;
            let halign = match st.h_align {
                HAlign::General => match kind {
                    CellKind::Number => HAlign::Right,
                    CellKind::Bool | CellKind::Error => HAlign::Center,
                    _ => HAlign::Left,
                },
                a => a,
            };
            let indent = st.indent as f32 * 9.0 * z;
            let avail = rect.width() - pad * 2.0 - indent;
            let galley = if st.wrap {
                painter.layout(text.clone(), look.font.clone(), color, avail.max(4.0))
            } else {
                let one_line = if text.contains(['\n', '\r']) { text.replace(['\n', '\r'], " ") } else { text.clone() };
                painter.layout_no_wrap(one_line, look.font.clone(), color)
            };
            let tw = galley.size().x;
            let th = galley.size().y;
            let ty = match st.v_align {
                VAlign::Top => rect.top() + 1.0,
                VAlign::Center => rect.center().y - th / 2.0,
                VAlign::Bottom => rect.bottom() - th - 1.0,
            };
            let mut clip = rect;
            let tx;
            if kind == CellKind::Number && !st.wrap && tw > avail {
                // Never show a truncated number: computed values drop decimals, others show ###.
                let fitted = if is_formula {
                    match app.wb.value(sheet, pos) {
                        rxcel_core::Value::Number(n) => fit_number(painter, n, avail, &look.font),
                        _ => None,
                    }
                } else {
                    None
                };
                let t = fitted.unwrap_or_else(|| "#".repeat(((avail) / (7.0 * z)).max(1.0) as usize));
                let g2 = painter.layout_no_wrap(t, look.font.clone(), color);
                let x2 = rect.right() - pad - g2.size().x;
                p.with_clip_rect(rect.intersect(lay.cells)).galley(Pos2::new(x2, ty), g2, color);
                continue;
            }
            match halign {
                HAlign::Right => tx = rect.right() - pad - tw - indent,
                HAlign::Center => tx = rect.center().x - tw / 2.0,
                _ => {
                    tx = rect.left() + pad + indent;
                    // Text overflows into empty neighbours to the right.
                    if !st.wrap && tw > avail && !merges.iter().any(|(m, _)| m.start == pos) {
                        for (c2, x2, w2) in lay.cols.iter().skip(ci + 1) {
                            let np = CellPos::new(*r, *c2);
                            if !app.wb.raw(sheet, np).is_empty() || Some(np) == editing_pos || covered(np) {
                                break;
                            }
                            clip.max.x = x2 + w2;
                            if clip.width() >= tw + pad * 2.0 + indent {
                                break;
                            }
                        }
                        if clip.width() > rect.width() && look.fill.is_none() {
                            p.rect_filled(
                                Rect::from_min_max(
                                    Pos2::new(rect.right() - 1.0, rect.top()),
                                    Pos2::new(clip.right() - 1.0, rect.bottom() - 1.0),
                                ),
                                0.0,
                                Color32::WHITE,
                            );
                        }
                    }
                }
            }
            if halign == HAlign::Center && !st.wrap && tw > avail {
                // Centred text spills both ways over empty neighbours.
                clip = clip.expand2(Vec2::new((tw - avail) / 2.0 + pad, 0.0));
            }
            let painter2 = p.with_clip_rect(clip.intersect(lay.cells));
            let origin = Pos2::new(tx, ty);
            painter2.galley(origin, galley, color);
            if st.underline || st.strike {
                let base = origin.y + th - 2.0 * z.max(0.6);
                let width = tw.min(clip.right() - origin.x);
                if st.underline {
                    painter2.line_segment([Pos2::new(origin.x, base), Pos2::new(origin.x + width, base)], Stroke::new(1.0, color));
                }
                if st.strike {
                    let mid = origin.y + th * 0.55;
                    painter2.line_segment([Pos2::new(origin.x, mid), Pos2::new(origin.x + width, mid)], Stroke::new(1.0, color));
                }
            }
        }
    }

    // Filter buttons.
    let mut headers: Vec<(FilterTarget, u32, u32, bool)> = Vec::new();
    if let Some(af) = &fmt.autofilter {
        for c in af.range.start.col..=af.range.end.col {
            headers.push((FilterTarget::AutoFilter, af.range.start.row, c, af.columns.contains_key(&c)));
        }
    }
    for (i, t) in fmt.tables.iter().enumerate() {
        if t.filter_buttons {
            for c in t.range.start.col..=t.range.end.col {
                headers.push((FilterTarget::Table(i), t.header_row(), c, t.filters.contains_key(&c)));
            }
        }
    }
    for (_, row, col, active) in headers {
        if let Some(cell) = lay.cell_rect(CellPos::new(row, col)) {
            let b = filter_button_rect(cell, z);
            p.rect_filled(b, 2.0, Color32::from_gray(250));
            p.rect_stroke(b, 2.0, Stroke::new(1.0, Color32::from_gray(160)), StrokeKind::Inside);
            if active {
                crate::widgets::paint_icon(&p, b.shrink(1.0), crate::widgets::Icon::Filter, None);
            } else {
                let c = b.center();
                let s = b.width() * 0.22;
                p.add(Shape::convex_polygon(
                    vec![Pos2::new(c.x - s, c.y - s * 0.5), Pos2::new(c.x + s, c.y - s * 0.5), Pos2::new(c.x, c.y + s * 0.7)],
                    Color32::from_gray(70),
                    Stroke::NONE,
                ));
            }
        }
    }

    if lay.frozen.0 > 0 {
        let y = lay.frozen_bottom();
        painter.line_segment([Pos2::new(lay.cells.left(), y), Pos2::new(lay.cells.right(), y)], Stroke::new(1.5, Color32::from_gray(120)));
    }
    if lay.frozen.1 > 0 {
        let x = lay.frozen_right();
        painter.line_segment([Pos2::new(x, lay.cells.top()), Pos2::new(x, lay.cells.bottom())], Stroke::new(1.5, Color32::from_gray(120)));
    }
}

/// Shortest rounding of `n` that fits in `max_w` (never changes the integer part).
fn fit_number(painter: &egui::Painter, n: f64, max_w: f32, font: &FontId) -> Option<String> {
    let width = |s: &str| painter.layout_no_wrap(s.to_string(), font.clone(), CELL_TEXT).size().x;
    for decimals in (0..10).rev() {
        let s = format!("{n:.decimals$}");
        let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
        if width(&s) <= max_w {
            return Some(s);
        }
    }
    let sci = format!("{n:.2E}");
    (width(&sci) <= max_w).then_some(sci)
}

fn draw_selection(app: &mut App, painter: &egui::Painter, lay: &Layout) {
    let v = *app.view();
    let sel = v.selection();
    let p = painter.with_clip_rect(lay.cells);
    let fmt = app.wb.sheet(app.active).fmt.clone();
    if let Some(r) = lay.range_rect(sel) {
        let active_rect = fmt.merge_at(v.anchor).and_then(|m| lay.range_rect(m)).or_else(|| lay.cell_rect(v.anchor));
        let single = sel.is_single() || fmt.merge_at(v.anchor).is_some_and(|m| m == sel);
        if !single {
            p.rect_filled(r, 0.0, SELECTION_FILL);
            if let Some(a) = active_rect {
                // Show the active cell un-tinted, with its own fill and text.
                let look = look_for(app, &fmt, v.anchor, None);
                p.rect_filled(a.shrink(0.5), 0.0, look.fill.unwrap_or(Color32::WHITE));
                let d = app.wb.display(app.active, v.anchor);
                if !d.text.is_empty() && app.edit.is_none() {
                    let color = d.color.map(c32).unwrap_or(look.color);
                    let al = match (look.style.h_align, d.kind) {
                        (HAlign::Right, _) | (HAlign::General, CellKind::Number) => Align2::RIGHT_CENTER,
                        (HAlign::Center, _) | (HAlign::General, CellKind::Bool | CellKind::Error) => Align2::CENTER_CENTER,
                        _ => Align2::LEFT_CENTER,
                    };
                    let x = match al {
                        Align2::RIGHT_CENTER => a.right() - 3.0,
                        Align2::CENTER_CENTER => a.center().x,
                        _ => a.left() + 3.0,
                    };
                    p.with_clip_rect(a.intersect(lay.cells)).text(
                        Pos2::new(x, a.center().y),
                        al,
                        d.text.replace('\n', " "),
                        look.font.clone(),
                        color,
                    );
                }
            }
        }
        let frame = if single { active_rect.unwrap_or(r) } else { r };
        p.rect_stroke(frame.shrink(0.5), 0.0, Stroke::new(2.0, ACCENT), StrokeKind::Middle);
        if app.edit.is_none() {
            let h = Rect::from_center_size(frame.right_bottom(), Vec2::splat(6.0));
            p.rect_filled(h.expand(1.0), 0.0, Color32::WHITE);
            p.rect_filled(h, 0.0, ACCENT);
        }
    }
    if let Some(clip) = &app.clipboard {
        if clip.sheet == app.active {
            if let Some(r) = lay.range_rect(clip.range) {
                let r = r.shrink(1.0);
                let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                p.extend(Shape::dashed_line(&pts, Stroke::new(1.5, ACCENT_DARK), 4.0, 3.0));
            }
        }
    }
    if let Some(fp) = app.fill_preview {
        if let Some(r) = lay.range_rect(fp) {
            let r = r.shrink(0.5);
            let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            p.extend(Shape::dashed_line(&pts, Stroke::new(1.0, Color32::from_gray(90)), 3.0, 2.0));
        }
    }
    if let Some(e) = &app.edit {
        if let Some((s, en)) = e.picked_ref {
            if let Some(range) = e.text.get(s..en).and_then(|t| rxcel_core::parse_range(t.rsplit('!').next().unwrap_or(t))) {
                if let Some(r) = lay.range_rect(range) {
                    let r = r.shrink(1.0);
                    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                    p.extend(Shape::dashed_line(&pts, Stroke::new(1.5, Color32::from_rgb(0x2B, 0x5C, 0xD6)), 4.0, 3.0));
                }
            }
        }
    }
}

fn draw_headers(app: &App, painter: &egui::Painter, lay: &Layout, full: Rect) {
    if !app.show_headings {
        return;
    }
    let sel = app.view().selection();
    let all_rows = sel.start.row == 0 && sel.end.row == MAX_ROW;
    let all_cols = sel.start.col == 0 && sel.end.col == MAX_COL;
    let z = app.zoom.max(0.7);
    let font = FontId::proportional(12.5 * z);
    let col_bar = Rect::from_min_max(Pos2::new(lay.cells.left(), full.top()), Pos2::new(lay.cells.right(), lay.cells.top()));
    let row_bar = Rect::from_min_max(Pos2::new(full.left(), lay.cells.top()), Pos2::new(lay.cells.left(), lay.cells.bottom()));
    painter.rect_filled(col_bar, 0.0, HEADER_BG);
    painter.rect_filled(row_bar, 0.0, HEADER_BG);
    let filtered = !app.wb.sheet(app.active).fmt.filtered.is_empty();

    let pc = painter.with_clip_rect(col_bar);
    let mut prev: Option<u32> = None;
    for (c, x, w) in &lay.cols {
        let rect = Rect::from_min_size(Pos2::new(*x, full.top()), Vec2::new(*w, lay.header_h));
        let selected = *c >= sel.start.col && *c <= sel.end.col;
        if selected {
            pc.rect_filled(rect, 0.0, if all_rows { ACCENT_LIGHT } else { Color32::from_rgb(0xE2, 0xE2, 0xE2) });
            pc.line_segment(
                [rect.left_bottom() + Vec2::new(0.0, -1.0), rect.right_bottom() + Vec2::new(0.0, -1.0)],
                Stroke::new(2.0, ACCENT),
            );
        }
        if prev.is_some_and(|p| *c > p + 1) {
            // Hidden columns: a double line marks the spot.
            pc.line_segment(
                [Pos2::new(rect.left() + 1.5, rect.top()), Pos2::new(rect.left() + 1.5, rect.bottom())],
                Stroke::new(1.0, HEADER_LINE),
            );
        }
        prev = Some(*c);
        pc.line_segment(
            [Pos2::new(rect.right() - 0.5, rect.top()), Pos2::new(rect.right() - 0.5, rect.bottom())],
            Stroke::new(1.0, HEADER_LINE),
        );
        let color = if selected { ACCENT_DARK } else { HEADER_TEXT };
        pc.text(rect.center(), Align2::CENTER_CENTER, col_name(*c), font.clone(), color);
    }
    let pr = painter.with_clip_rect(row_bar);
    let mut prev: Option<u32> = None;
    for (r, y, h) in &lay.rows {
        let rect = Rect::from_min_size(Pos2::new(full.left(), *y), Vec2::new(lay.header_w, *h));
        let selected = *r >= sel.start.row && *r <= sel.end.row;
        if selected {
            pr.rect_filled(rect, 0.0, if all_cols { ACCENT_LIGHT } else { Color32::from_rgb(0xE2, 0xE2, 0xE2) });
            pr.line_segment(
                [rect.right_top() + Vec2::new(-1.0, 0.0), rect.right_bottom() + Vec2::new(-1.0, 0.0)],
                Stroke::new(2.0, ACCENT),
            );
        }
        if prev.is_some_and(|p| *r > p + 1) {
            pr.line_segment(
                [Pos2::new(rect.left(), rect.top() + 1.5), Pos2::new(rect.right(), rect.top() + 1.5)],
                Stroke::new(1.0, HEADER_LINE),
            );
        }
        prev = Some(*r);
        pr.line_segment(
            [Pos2::new(rect.left(), rect.bottom() - 0.5), Pos2::new(rect.right(), rect.bottom() - 0.5)],
            Stroke::new(1.0, HEADER_LINE),
        );
        // Like a spreadsheet, row numbers turn blue while a filter is hiding rows.
        let color = if selected {
            ACCENT_DARK
        } else if filtered {
            Color32::from_rgb(0x1F, 0x5F, 0xBF)
        } else {
            HEADER_TEXT
        };
        pr.text(Pos2::new(rect.right() - 6.0, rect.center().y), Align2::RIGHT_CENTER, (*r as u64 + 1).to_string(), font.clone(), color);
    }
    let corner = Rect::from_min_max(full.min, Pos2::new(lay.cells.left(), lay.cells.top()));
    painter.rect_filled(corner, 0.0, HEADER_BG);
    let tri = vec![
        Pos2::new(corner.right() - 4.0, corner.top() + 6.0),
        Pos2::new(corner.right() - 4.0, corner.bottom() - 4.0),
        Pos2::new(corner.right() - corner.height() + 6.0, corner.bottom() - 4.0),
    ];
    painter.add(Shape::convex_polygon(tri, Color32::from_gray(185), Stroke::NONE));
    painter.line_segment(
        [Pos2::new(full.left(), lay.cells.top() - 0.5), Pos2::new(lay.cells.right(), lay.cells.top() - 0.5)],
        Stroke::new(1.0, HEADER_LINE),
    );
    painter.line_segment(
        [Pos2::new(lay.cells.left() - 0.5, full.top()), Pos2::new(lay.cells.left() - 0.5, lay.cells.bottom())],
        Stroke::new(1.0, HEADER_LINE),
    );
}

fn draw_editor(app: &mut App, ui: &mut egui::Ui, lay: &Layout) {
    let active = app.active;
    let Some(pos) = app.edit.as_ref().filter(|e| e.sheet == active).map(|e| e.pos) else { return };
    let fmt = app.wb.sheet(active).fmt.clone();
    let Some(cell) = fmt.merge_at(pos).and_then(|m| lay.range_rect(m)).or_else(|| lay.cell_rect(pos)) else { return };
    let look = look_for(app, &fmt, pos, None);
    let Some(e) = &mut app.edit else { return };
    let font = look.font.clone();
    let galley = ui.painter().layout_no_wrap(e.text.clone(), font.clone(), look.color);
    let line_h = ui.painter().layout_no_wrap("Ag".into(), font.clone(), look.color).size().y + 2.0;
    let lines = e.text.matches('\n').count() as f32 + 1.0;
    let w = (galley.size().x + 16.0).max(cell.width()).min((lay.cells.right() - cell.left()).max(cell.width()));
    let rect = Rect::from_min_size(cell.min, Vec2::new(w, (line_h * lines + 4.0).max(cell.height())));
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, look.fill.unwrap_or(Color32::WHITE));
    painter.rect_stroke(rect.expand(1.0), 0.0, Stroke::new(2.0, ACCENT), StrokeKind::Middle);

    if e.in_formula_bar {
        painter.with_clip_rect(rect).text(
            Pos2::new(rect.left() + 3.0, rect.center().y),
            Align2::LEFT_CENTER,
            e.text.replace('\n', " "),
            font,
            look.color,
        );
        return;
    }

    let id = cell_editor_id();
    if e.pending_newline {
        e.pending_newline = false;
        let idx = egui::text_edit::TextEditState::load(ui.ctx(), id)
            .and_then(|s| s.cursor.char_range())
            .map(|r| r.primary.index.0)
            .unwrap_or_else(|| e.text.chars().count());
        let byte = e.text.char_indices().nth(idx).map_or(e.text.len(), |(b, _)| b);
        e.text.insert(byte, '\n');
        if let Some(mut st) = egui::text_edit::TextEditState::load(ui.ctx(), id) {
            st.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(idx + 1))));
            st.store(ui.ctx(), id);
        }
    }
    let out = ui
        .scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            egui::TextEdit::multiline(&mut e.text)
                .id(id)
                .font(font)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::symmetric(3, 2))
                .desired_width(rect.width())
                .desired_rows(1)
                .text_color(look.color)
                .show(ui)
        })
        .inner;
    if e.want_focus {
        out.response.response.request_focus();
        e.want_focus = false;
    }
    if e.cursor_to_end {
        e.cursor_to_end = false;
        let mut st = out.state;
        st.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(e.text.chars().count()))));
        st.store(ui.ctx(), id);
    }
    if let Some((_, en)) = e.picked_ref {
        if en != e.text.len() {
            e.picked_ref = None;
        }
    }
}

fn context_menu(app: &mut App, resp: &egui::Response) {
    let ctx = resp.ctx.clone();
    resp.context_menu(|ui| {
        let mut cmd = None;
        fn item(ui: &mut egui::Ui, cmd: &mut Option<Cmd>, label: &str, c: Cmd) {
            if ui.button(label).clicked() {
                *cmd = Some(c);
            }
        }
        item(ui, &mut cmd, "✂  Cut", Cmd::Cut);
        item(ui, &mut cmd, "📄  Copy", Cmd::Copy);
        item(ui, &mut cmd, "📋  Paste", Cmd::Paste(PasteMode::All));
        ui.menu_button("Paste Special", |ui| {
            if ui.button("Values").clicked() {
                cmd = Some(Cmd::Paste(PasteMode::Values));
            }
            if ui.button("Formulas").clicked() {
                cmd = Some(Cmd::Paste(PasteMode::Formulas));
            }
            if ui.button("Formatting").clicked() {
                cmd = Some(Cmd::Paste(PasteMode::Formatting));
            }
        });
        ui.separator();
        item(ui, &mut cmd, "Insert rows above", Cmd::InsertRows);
        item(ui, &mut cmd, "Insert columns left", Cmd::InsertCols);
        item(ui, &mut cmd, "Delete rows", Cmd::DeleteRows);
        item(ui, &mut cmd, "Delete columns", Cmd::DeleteCols);
        item(ui, &mut cmd, "Clear contents", Cmd::Clear);
        ui.separator();
        ui.menu_button("Filter", |ui| {
            if ui.button("Filter by selected cell's value").clicked() {
                cmd = Some(Cmd::FilterBySelectedValue);
            }
            if ui.button("Clear all filters").clicked() {
                cmd = Some(Cmd::ClearFilters);
            }
            if ui.button("Reapply").clicked() {
                cmd = Some(Cmd::ReapplyFilters);
            }
        });
        ui.menu_button("Sort", |ui| {
            if ui.button("Sort A → Z").clicked() {
                cmd = Some(Cmd::SortAsc);
            }
            if ui.button("Sort Z → A").clicked() {
                cmd = Some(Cmd::SortDesc);
            }
        });
        ui.separator();
        item(ui, &mut cmd, "Format Cells…", Cmd::FormatCellsDialog);
        item(ui, &mut cmd, "Row Height…", Cmd::RowHeightDialog);
        item(ui, &mut cmd, "Column Width…", Cmd::ColWidthDialog);
        ui.menu_button("Hide & Unhide", |ui| {
            for (label, c) in [
                ("Hide Rows", Cmd::HideRows),
                ("Unhide Rows", Cmd::UnhideRows),
                ("Hide Columns", Cmd::HideCols),
                ("Unhide Columns", Cmd::UnhideCols),
            ] {
                if ui.button(label).clicked() {
                    cmd = Some(c);
                }
            }
        });
        if let Some(c) = cmd {
            app.run(c, &ctx);
            ui.close();
        }
    });
}

// ---------------------------------------------------------------- autofit

fn text_size(app: &mut App, ui: &egui::Ui, pos: CellPos, wrap_width: Option<f32>) -> Vec2 {
    let fmt = app.wb.sheet(app.active).fmt.clone();
    let text: String = app.wb.display(app.active, pos).text.chars().take(2000).collect();
    if text.is_empty() {
        return Vec2::ZERO;
    }
    let look = look_for(app, &fmt, pos, None);
    let g = match wrap_width {
        Some(w) => ui.painter().layout(text, look.font, CELL_TEXT, w),
        None => ui.painter().layout(text, look.font, CELL_TEXT, f32::INFINITY),
    };
    g.size() / app.zoom
}

fn measure_col(app: &mut App, ui: &egui::Ui, c: u32, rows: usize) -> f32 {
    let n = app.wb.sheet(app.active).row_count().min(rows);
    let mut best: f32 = 0.0;
    for r in 0..n {
        let pos = CellPos::new(r as u32, c);
        if app.wb.raw(app.active, pos).is_empty() || app.wb.sheet(app.active).fmt.merge_at(pos).is_some() {
            continue;
        }
        let filter_btn = if app.wb.filter_button_at(app.active, pos).is_some() { 18.0 } else { 0.0 };
        best = best.max(text_size(app, ui, pos, None).x + filter_btn);
    }
    best + 12.0
}

fn autofit_col(app: &mut App, ui: &egui::Ui, c: u32) {
    let w = measure_col(app, ui, c, 5_000).clamp(24.0, 600.0);
    let sel = app.view().selection();
    let cols = if sel.is_whole_cols() && sel.start.col <= c && c <= sel.end.col { sel.start.col..=sel.end.col } else { c..=c };
    if cols.clone().count() == 1 {
        app.wb.set_col_width(app.active, c, Some(w));
    } else {
        app.wb.begin_group();
        for col in cols {
            let w = measure_col(app, ui, col, 5_000).clamp(24.0, 600.0);
            app.wb.set_col_width(app.active, col, Some(w));
        }
        app.wb.end_group();
    }
}

/// Size columns to their content (first 300 rows) on open. View-only: not an undo step.
fn autofit(app: &mut App, ui: &egui::Ui) {
    let (_, cols) = app.extent();
    for c in 0..cols.min(200) {
        let w = measure_col(app, ui, c, 300);
        if w > DEFAULT_COL_W {
            app.wb.col_widths_mut(app.active).insert(c, w.min(320.0));
        }
    }
}

/// Fit row heights to their content (wrapped text, larger fonts, line breaks).
pub fn autofit_rows(app: &mut App, ui: &egui::Ui, a: u32, b: u32) {
    let mut changes = Vec::new();
    for r in a..=b {
        let Some(len) = app.wb.sheet(app.active).row(r).map(|row| row.len()) else { continue };
        let mut need: f32 = 0.0;
        for c in 0..len as u32 {
            let pos = CellPos::new(r, c);
            if app.wb.raw(app.active, pos).is_empty() {
                continue;
            }
            let st = app.wb.style(app.active, pos).clone();
            let wrap = st.wrap.then(|| (col_width(app, c) - 6.0) * app.zoom);
            need = need.max(text_size(app, ui, pos, wrap).y + 5.0);
        }
        let need = need.max(ROW_H).round();
        let cur = app.wb.sheet(app.active).fmt.row_heights.get(&r).copied();
        let new = if (need - ROW_H).abs() < 0.5 { None } else { Some(need) };
        if cur != new {
            changes.push((r, new));
        }
    }
    if !changes.is_empty() {
        app.wb.set_row_heights_each(app.active, &changes);
    }
}
