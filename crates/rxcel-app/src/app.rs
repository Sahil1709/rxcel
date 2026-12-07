//! Application state, commands, clipboard, files and keyboard handling.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, Modifiers};
use rxcel_core::csv;
use rxcel_core::format::TableStyle;
use rxcel_core::io::{self, FileFormat, Opened};
use rxcel_core::style::{BorderLine, BorderPreset, HAlign, Rgb, StylePatch};
use rxcel_core::{CellPos, CellRange, FilterTarget, FindOptions, SelectionStats, Workbook};

use crate::dialogs::Dialog;
use crate::filter_ui::FilterPopup;
use crate::fonts::Fonts;
use crate::theme;

pub const MAX_ROW: u32 = rxcel_core::address::MAX_INDEX;
pub const MAX_COL: u32 = rxcel_core::address::MAX_INDEX;

#[derive(Clone, Copy, Debug, Default)]
pub struct SheetView {
    /// Active cell.
    pub anchor: CellPos,
    /// Other corner of the selection.
    pub corner: CellPos,
    pub top: u32,
    pub left: u32,
}

impl SheetView {
    pub fn selection(&self) -> CellRange {
        CellRange::new(self.anchor, self.corner)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditMode {
    /// Started by typing: arrow keys commit and move (like a spreadsheet).
    Enter,
    /// Started with F2 / double-click / formula bar: arrows move the caret.
    Edit,
}

pub struct EditState {
    pub sheet: usize,
    pub pos: CellPos,
    pub text: String,
    pub mode: EditMode,
    pub in_formula_bar: bool,
    /// Frames since editing started (focus settles after the first frame).
    pub frames: u32,
    pub want_focus: bool,
    pub cursor_to_end: bool,
    /// Byte range of a reference inserted by clicking the grid while typing a formula.
    pub picked_ref: Option<(usize, usize)>,
    /// Alt+Enter pressed: insert a line break at the caret.
    pub pending_newline: bool,
}

impl EditState {
    /// Clicking the grid now should insert a reference rather than commit.
    pub fn wants_reference(&self) -> bool {
        if !self.text.starts_with('=') {
            return false;
        }
        if let Some((_, end)) = self.picked_ref {
            if end == self.text.len() {
                return true;
            }
        }
        matches!(self.text.trim_end().chars().last(), Some('=' | '(' | ',' | ';' | '+' | '-' | '*' | '/' | '^' | '&' | '<' | '>' | ':'))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RibbonTab {
    Home,
    Insert,
    Formulas,
    Data,
    View,
    TableDesign,
    PivotAnalyze,
}

pub struct ClipData {
    pub sheet: usize,
    pub range: CellRange,
    /// Raw cell text (formulas as written) for pasting inside rxcel.
    pub raw: Vec<Vec<String>>,
    /// Displayed values (for "Paste Values").
    pub shown: Vec<Vec<String>>,
    pub styles: Vec<Vec<u32>>,
    /// What went to the system clipboard (displayed values).
    pub system_text: String,
    pub cut: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteMode {
    All,
    Values,
    Formulas,
    Formatting,
}

#[derive(Default)]
pub struct FindDialog {
    pub open: bool,
    pub replace_mode: bool,
    pub query: String,
    pub replacement: String,
    pub opts: FindOptions,
    pub message: String,
    pub focus: bool,
}

#[derive(Clone, Debug)]
pub enum Pending {
    New,
    Open(Option<PathBuf>),
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    None,
    Select,
    ResizeCol { col: u32, start_x: f32, start_w: f32 },
    ResizeRow { row: u32, start_y: f32, start_h: f32 },
    Fill { src: CellRange },
    PickRef { start: CellPos },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    New,
    Open,
    Save,
    SaveAs,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste(PasteMode),
    InsertRows,
    InsertCols,
    DeleteRows,
    DeleteCols,
    Clear,
    ClearFormats,
    ClearAll,
    FillDown,
    FillRight,
    SortAsc,
    SortDesc,
    Find,
    Replace,
    GoTo,
    AutoSum(&'static str),
    InsertFunction(&'static str),
    AddSheet,
    DeleteSheet,
    RenameSheet,
    SelectAll,
    FreezeTopRow,
    FreezeFirstCol,
    FreezeAtCursor,
    Unfreeze,
    Recalc,
    InsertToday,
    AutoFitColumns,
    AutoFitRows,
    // formatting
    Format(Vec<StylePatch>),
    ToggleBold,
    ToggleItalic,
    ToggleUnderline,
    ToggleStrike,
    ToggleWrap,
    FontSizeStep(i32),
    IndentStep(i32),
    DecimalStep(i32),
    Borders(BorderPreset),
    MergeCenter,
    MergeAcross,
    MergeCells,
    Unmerge,
    FormatPainter,
    FormatCellsDialog,
    RowHeightDialog,
    ColWidthDialog,
    HideRows,
    UnhideRows,
    HideCols,
    UnhideCols,
    // data
    ToggleFilter,
    ClearFilters,
    ReapplyFilters,
    FilterBySelectedValue,
    CreateTable(Option<TableStyle>),
    InsertPivot,
    RefreshPivot,
    TogglePivotPane,
    // view
    ZoomStep(i32),
    Zoom(f32),
}

pub struct App {
    pub wb: Workbook,
    pub path: Option<PathBuf>,
    pub format: Option<FileFormat>,
    pub untitled_n: u32,
    pub active: usize,
    pub views: Vec<SheetView>,
    pub edit: Option<EditState>,
    pub ribbon_tab: RibbonTab,
    pub name_box: String,
    pub name_box_focused: bool,
    pub focus_name_box: bool,
    pub clipboard: Option<ClipData>,
    pub find: FindDialog,
    pub rename: Option<(usize, String, bool)>,
    pub pending: Option<Pending>,
    pub notes: Vec<String>,
    pub status: Option<(String, Instant)>,
    pub loading: Option<(PathBuf, Receiver<Result<Opened, String>>)>,
    pub drag: Drag,
    pub scroll_accum: egui::Vec2,
    pub stats_cache: Option<((usize, CellRange, u64), SelectionStats)>,
    pub extent_cache: Option<((usize, u64), (u32, u32))>,
    pub allow_close: bool,
    pub show_gridlines: bool,
    pub show_headings: bool,
    pub show_formula_bar: bool,
    pub visible_rows: u32,
    pub visible_cols: u32,
    pub needs_autofit: bool,
    pub autofit_rows: Option<(u32, u32)>,
    pub last_title: String,
    pub fill_preview: Option<CellRange>,
    /// Header drag: Some(true) = columns, Some(false) = rows.
    pub drag_header: Option<bool>,
    pub pending_open: Option<PathBuf>,
    pub quit_now: bool,
    pub fonts: Fonts,
    pub zoom: f32,
    pub dialog: Option<Dialog>,
    pub filter_popup: Option<FilterPopup>,
    /// Styles picked up by the Format Painter.
    pub painter_styles: Option<Vec<Vec<u32>>>,
    pub pivot_pane: bool,
    pub last_fill: Rgb,
    pub last_font_color: Rgb,
    pub last_border: BorderPreset,
    /// Screen rect of the active cell (for anchoring pop-ups).
    pub active_cell_rect: Option<egui::Rect>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Self {
        let base = theme::install_fonts(&cc.egui_ctx);
        theme::apply_style(&cc.egui_ctx);
        let mut app = Self {
            wb: Workbook::new(),
            path: None,
            format: None,
            untitled_n: 1,
            active: 0,
            views: vec![SheetView::default()],
            edit: None,
            ribbon_tab: RibbonTab::Home,
            name_box: String::new(),
            name_box_focused: false,
            focus_name_box: false,
            clipboard: None,
            find: FindDialog::default(),
            rename: None,
            pending: None,
            notes: Vec::new(),
            status: None,
            loading: None,
            drag: Drag::None,
            scroll_accum: egui::Vec2::ZERO,
            stats_cache: None,
            extent_cache: None,
            allow_close: false,
            show_gridlines: true,
            show_headings: true,
            show_formula_bar: true,
            visible_rows: 30,
            visible_cols: 10,
            needs_autofit: false,
            autofit_rows: None,
            last_title: String::new(),
            fill_preview: None,
            drag_header: None,
            pending_open: None,
            quit_now: false,
            fonts: Fonts::discover(base),
            zoom: 1.0,
            dialog: None,
            filter_popup: None,
            painter_styles: None,
            pivot_pane: true,
            last_fill: Rgb(0xFF, 0xFF, 0x00),
            last_font_color: Rgb(0xC0, 0x00, 0x00),
            last_border: BorderPreset::Bottom,
            active_cell_rect: None,
        };
        if let Some(p) = open {
            app.start_open(p, &cc.egui_ctx);
        }
        app
    }

    // ------------------------------------------------------------- accessors

    pub fn view(&self) -> &SheetView {
        &self.views[self.active]
    }

    pub fn view_mut(&mut self) -> &mut SheetView {
        &mut self.views[self.active]
    }

    pub fn frozen(&self) -> (u32, u32) {
        self.wb.sheet(self.active).fmt.frozen
    }

    pub fn doc_name(&self) -> String {
        match &self.path {
            Some(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            None => format!("Book{}", self.untitled_n),
        }
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), Instant::now()));
    }

    /// (rows, cols) in use on the active sheet, cached per revision.
    pub fn extent(&mut self) -> (u32, u32) {
        let key = (self.active, self.wb.revision);
        if let Some((k, v)) = self.extent_cache {
            if k == key {
                return v;
            }
        }
        let sh = self.wb.sheet(self.active);
        let v = (sh.row_count() as u32, sh.max_cols() as u32);
        self.extent_cache = Some((key, v));
        v
    }

    pub fn stats(&mut self) -> SelectionStats {
        let range = self.view().selection();
        let key = (self.active, range, self.wb.revision);
        if let Some((k, s)) = self.stats_cache {
            if k == key {
                return s;
            }
        }
        let s = self.wb.stats(self.active, range);
        self.stats_cache = Some((key, s));
        s
    }

    pub fn sync_views(&mut self) {
        let n = self.wb.sheet_count();
        self.views.resize_with(n, SheetView::default);
        if self.active >= n {
            self.active = n - 1;
        }
    }

    /// Clip a (possibly whole-row/column) selection to the cells actually used.
    pub fn clip_to_data(&mut self, r: CellRange) -> Option<CellRange> {
        let (rows, cols) = self.extent();
        if rows == 0 || cols == 0 || r.start.row >= rows || r.start.col >= cols {
            return None;
        }
        Some(CellRange::new(r.start, CellPos::new(r.end.row.min(rows - 1), r.end.col.min(cols - 1))))
    }

    pub fn table_at_cursor(&self) -> Option<usize> {
        self.wb.sheet(self.active).fmt.table_at(self.view().anchor)
    }

    pub fn pivot_at_cursor(&self) -> Option<usize> {
        self.wb.sheet(self.active).fmt.pivot_at(self.view().anchor)
    }

    // ------------------------------------------------------------ navigation

    pub fn select(&mut self, pos: CellPos, extend: bool) {
        let merge = self.wb.sheet(self.active).fmt.merge_at(pos);
        let v = self.view_mut();
        if extend {
            v.corner = pos;
        } else if let Some(m) = merge {
            v.anchor = m.start;
            v.corner = m.end;
        } else {
            v.anchor = pos;
            v.corner = pos;
        }
        self.ensure_visible(pos);
    }

    pub fn ensure_visible(&mut self, pos: CellPos) {
        let (fr, fc) = self.frozen();
        let (vr, vc) = (self.visible_rows.max(1), self.visible_cols.max(1));
        let v = self.view_mut();
        if pos.row >= fr {
            let span = vr.saturating_sub(fr).max(1);
            if pos.row < v.top {
                v.top = pos.row;
            } else if pos.row >= v.top + span {
                v.top = pos.row + 1 - span;
            }
            v.top = v.top.max(fr);
        }
        if pos.col >= fc {
            let span = vc.saturating_sub(fc).max(1);
            if pos.col < v.left {
                v.left = pos.col;
            } else if pos.col >= v.left + span {
                v.left = pos.col + 1 - span;
            }
            v.left = v.left.max(fc);
        }
    }

    fn move_by(&mut self, drow: i64, dcol: i64, extend: bool, jump: bool) {
        let (rows, cols) = self.extent();
        let v = *self.view();
        let from = if extend { v.corner } else { v.anchor };
        // Step out of a merged cell as a whole.
        let merge = if extend { None } else { self.wb.sheet(self.active).fmt.merge_at(from) };
        let from_edge = match merge {
            Some(m) => CellPos::new(if drow > 0 { m.end.row } else { m.start.row }, if dcol > 0 { m.end.col } else { m.start.col }),
            None => from,
        };
        let mut to = if jump {
            let max_r = rows.saturating_sub(1).max(from.row);
            let max_c = cols.saturating_sub(1).max(from.col);
            self.wb.jump(self.active, from_edge, drow.signum(), dcol.signum(), max_r, max_c)
        } else {
            from_edge.offset(drow, dcol)
        };
        // Skip hidden rows/columns.
        let fmt = self.wb.sheet(self.active).fmt.clone();
        let mut guard = 0u64;
        while fmt.is_row_hidden(to.row) && guard < 50_000_000 {
            let next = if drow < 0 { to.row.checked_sub(1) } else { to.row.checked_add(1) };
            match next {
                Some(r) if r <= MAX_ROW => to.row = r,
                _ => break,
            }
            guard += 1;
        }
        while fmt.is_col_hidden(to.col) && guard < 50_000_000 {
            let next = if dcol < 0 { to.col.checked_sub(1) } else { to.col.checked_add(1) };
            match next {
                Some(c) if c <= MAX_COL => to.col = c,
                _ => break,
            }
            guard += 1;
        }
        self.select(to, extend);
    }

    // ---------------------------------------------------------------- editing

    pub fn begin_edit(&mut self, initial: Option<String>, mode: EditMode, in_formula_bar: bool) {
        let v = *self.view();
        let text = initial.unwrap_or_else(|| self.wb.raw(self.active, v.anchor).to_string());
        self.edit = Some(EditState {
            sheet: self.active,
            pos: v.anchor,
            text,
            mode,
            in_formula_bar,
            frames: 0,
            want_focus: true,
            cursor_to_end: true,
            picked_ref: None,
            pending_newline: false,
        });
        self.ensure_visible(v.anchor);
    }

    /// Commit the edit, writing the text exactly as typed.
    pub fn commit_edit(&mut self) -> bool {
        let Some(e) = self.edit.take() else { return false };
        if e.sheet < self.wb.sheet_count() {
            self.wb.set_cell(e.sheet, e.pos, &e.text);
            if e.text.contains('\n') {
                self.autofit_rows = Some((e.pos.row, e.pos.row));
            }
        }
        true
    }

    pub fn cancel_edit(&mut self) {
        self.edit = None;
    }

    // ------------------------------------------------------------- formatting

    /// Apply style changes to the selection, reporting problems in the status bar.
    pub fn apply_format(&mut self, patches: &[StylePatch]) {
        let sel = self.view().selection();
        match self.wb.format_range(self.active, sel, patches) {
            Ok(()) => {
                if patches.iter().any(|p| matches!(p, StylePatch::SizePt(_) | StylePatch::Wrap(true) | StylePatch::Font(_)))
                    && !sel.is_whole_cols()
                {
                    let (rows, _) = self.extent();
                    let end = sel.end.row.min(rows.max(sel.start.row + 1) - 1).max(sel.start.row);
                    if end - sel.start.row < 20_000 {
                        self.autofit_rows = Some((sel.start.row, end));
                    }
                }
            }
            Err(e) => self.notes.push(e),
        }
    }

    fn cur_style(&self) -> rxcel_core::CellStyle {
        self.wb.style(self.active, self.view().anchor).clone()
    }

    // ---------------------------------------------------------------- commands

    pub fn run(&mut self, cmd: Cmd, ctx: &egui::Context) {
        if !matches!(cmd, Cmd::Undo | Cmd::Redo) {
            self.commit_edit();
        }
        let sheet = self.active;
        let sel = self.view().selection();
        match cmd {
            Cmd::New => self.request(Pending::New),
            Cmd::Open => self.request(Pending::Open(None)),
            Cmd::Save => self.save(false),
            Cmd::SaveAs => self.save(true),
            Cmd::Undo => {
                if self.edit.is_some() {
                    self.cancel_edit();
                } else if !self.wb.undo() {
                    self.set_status("Nothing to undo");
                }
                self.sync_views();
            }
            Cmd::Redo => {
                if !self.wb.redo() {
                    self.set_status("Nothing to redo");
                }
                self.sync_views();
            }
            Cmd::Copy | Cmd::Cut => self.copy(cmd == Cmd::Cut, ctx),
            Cmd::Paste(mode) => {
                if let (Some(c), true) = (&self.clipboard, mode != PasteMode::All) {
                    let t = c.system_text.clone();
                    self.paste_text(&t, mode);
                } else {
                    let text = arboard::Clipboard::new().and_then(|mut c| c.get_text()).ok();
                    match text {
                        Some(t) => self.paste_text(&t, mode),
                        None => self.set_status("The clipboard doesn't contain text"),
                    }
                }
            }
            Cmd::InsertRows => {
                let n = sel.rows().min(1_000_000) as u32;
                self.wb.insert_rows(sheet, sel.start.row, n);
                self.set_status(format!("Inserted {n} row{}", if n == 1 { "" } else { "s" }));
            }
            Cmd::DeleteRows => {
                let n = (sel.end.row - sel.start.row).saturating_add(1);
                self.wb.delete_rows(sheet, sel.start.row, n);
            }
            Cmd::InsertCols => {
                let n = sel.cols().min(16_384) as u32;
                self.wb.insert_cols(sheet, sel.start.col, n);
            }
            Cmd::DeleteCols => {
                let n = (sel.end.col - sel.start.col).saturating_add(1);
                self.wb.delete_cols(sheet, sel.start.col, n);
            }
            Cmd::Clear => self.wb.clear_range(sheet, sel),
            Cmd::ClearFormats => self.wb.clear_formats(sheet, sel),
            Cmd::ClearAll => {
                self.wb.begin_group();
                self.wb.clear_range(sheet, sel);
                self.wb.clear_formats(sheet, sel);
                self.wb.end_group();
            }
            Cmd::FillDown | Cmd::FillRight => {
                if let Some(r) = self.clip_fill_range(sel) {
                    self.wb.fill(sheet, r, cmd == Cmd::FillDown);
                }
            }
            Cmd::SortAsc | Cmd::SortDesc => self.sort(cmd == Cmd::SortAsc),
            Cmd::Find | Cmd::Replace => {
                self.find.open = true;
                self.find.replace_mode = cmd == Cmd::Replace;
                self.find.focus = true;
                self.find.message.clear();
            }
            Cmd::GoTo => self.focus_name_box = true,
            Cmd::AutoSum(func) => self.autosum(func),
            Cmd::InsertFunction(name) => self.begin_edit(Some(format!("={name}(")), EditMode::Enter, false),
            Cmd::AddSheet => {
                let i = self.wb.add_sheet();
                self.sync_views();
                self.active = i;
            }
            Cmd::DeleteSheet => {
                if !self.wb.remove_sheet(sheet) {
                    self.set_status("A workbook must contain at least one sheet");
                }
                self.sync_views();
            }
            Cmd::RenameSheet => self.rename = Some((sheet, self.wb.sheet(sheet).name.clone(), true)),
            Cmd::SelectAll => {
                let v = self.view_mut();
                v.anchor = CellPos::new(0, 0);
                v.corner = CellPos::new(MAX_ROW, MAX_COL);
            }
            Cmd::FreezeTopRow => {
                self.wb.set_frozen(sheet, 1, 0);
                let v = self.view_mut();
                v.top = v.top.max(1);
            }
            Cmd::FreezeFirstCol => {
                self.wb.set_frozen(sheet, 0, 1);
                let v = self.view_mut();
                v.left = v.left.max(1);
            }
            Cmd::FreezeAtCursor => {
                let a = self.view().anchor;
                self.wb.set_frozen(sheet, a.row, a.col);
                let v = self.view_mut();
                v.top = v.top.max(a.row);
                v.left = v.left.max(a.col);
            }
            Cmd::Unfreeze => self.wb.set_frozen(sheet, 0, 0),
            Cmd::Recalc => {
                self.wb.recalc();
                self.wb.reapply_filters(sheet);
                self.set_status("Recalculated");
            }
            Cmd::InsertToday => self.begin_edit(Some(chrono_today()), EditMode::Enter, false),
            Cmd::AutoFitColumns => self.needs_autofit = true,
            Cmd::AutoFitRows => {
                let (rows, _) = self.extent();
                let end = sel.end.row.min(rows.max(1) - 1).max(sel.start.row);
                self.autofit_rows = Some((sel.start.row, end));
            }

            // ----- formatting
            Cmd::Format(patches) => self.apply_format(&patches),
            Cmd::ToggleBold => {
                let v = !self.cur_style().bold;
                self.apply_format(&[StylePatch::Bold(v)]);
            }
            Cmd::ToggleItalic => {
                let v = !self.cur_style().italic;
                self.apply_format(&[StylePatch::Italic(v)]);
            }
            Cmd::ToggleUnderline => {
                let v = !self.cur_style().underline;
                self.apply_format(&[StylePatch::Underline(v)]);
            }
            Cmd::ToggleStrike => {
                let v = !self.cur_style().strike;
                self.apply_format(&[StylePatch::Strike(v)]);
            }
            Cmd::ToggleWrap => {
                let v = !self.cur_style().wrap;
                self.apply_format(&[StylePatch::Wrap(v)]);
            }
            Cmd::FontSizeStep(d) => {
                const SIZES: [f32; 16] = [8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0, 28.0, 36.0, 48.0, 72.0];
                let cur = self.cur_style().size_pt();
                let next = if d > 0 {
                    SIZES.iter().copied().find(|s| *s > cur + 0.01).unwrap_or(cur)
                } else {
                    SIZES.iter().rev().copied().find(|s| *s < cur - 0.01).unwrap_or(cur)
                };
                self.apply_format(&[StylePatch::SizePt(next)]);
            }
            Cmd::IndentStep(d) => {
                let cur = self.cur_style();
                let v = (cur.indent as i32 + d).clamp(0, 15) as u8;
                let mut p = vec![StylePatch::Indent(v)];
                if cur.h_align == HAlign::General || cur.h_align == HAlign::Center {
                    p.push(StylePatch::HAlign(HAlign::Left));
                }
                self.apply_format(&p);
            }
            Cmd::DecimalStep(d) => {
                let a = self.view().anchor;
                let code = match self.cur_style().num_fmt {
                    Some(c) => rxcel_core::numfmt::adjust_decimals(&c, d),
                    None => {
                        // From General: start from the decimals currently shown.
                        let shown = self.wb.display(sheet, a).text.into_owned();
                        let dec = shown.split_once('.').map_or(0, |(_, f)| f.len()) as i32;
                        let n = (dec + d).max(0) as usize;
                        if n == 0 {
                            "0".into()
                        } else {
                            format!("0.{}", "0".repeat(n))
                        }
                    }
                };
                self.apply_format(&[StylePatch::NumFmt(Some(code))]);
            }
            Cmd::Borders(preset) => {
                self.last_border = preset;
                if let Err(e) = self.wb.set_borders(sheet, sel, preset, BorderLine::Thin, Rgb::BLACK) {
                    self.notes.push(e);
                }
            }
            Cmd::MergeCenter | Cmd::MergeCells | Cmd::MergeAcross => {
                let r = self.clip_fill_range(sel).unwrap_or(sel);
                if r.is_single() {
                    return;
                }
                let lost = (r.start.row..=r.end.row)
                    .flat_map(|row| (r.start.col..=r.end.col).map(move |c| CellPos::new(row, c)))
                    .filter(|p| *p != r.start && !self.wb.raw(sheet, *p).is_empty())
                    .count();
                if lost > 0 {
                    self.dialog = Some(Dialog::ConfirmMerge { range: r, center: cmd == Cmd::MergeCenter, across: cmd == Cmd::MergeAcross });
                } else {
                    self.do_merge(r, cmd == Cmd::MergeCenter, cmd == Cmd::MergeAcross);
                }
            }
            Cmd::Unmerge => self.wb.unmerge(sheet, sel),
            Cmd::FormatPainter => {
                let r = self.clip_to_data(sel).unwrap_or(CellRange::single(sel.start));
                let r = if r.rows() * r.cols() > 100_000 { CellRange::single(sel.start) } else { r };
                self.painter_styles = Some(self.wb.style_block(sheet, r));
                self.set_status("Format Painter: select the cells to format");
            }
            Cmd::FormatCellsDialog => self.dialog = Some(Dialog::format_cells(self)),
            Cmd::RowHeightDialog => {
                let h = self.wb.sheet(sheet).fmt.row_heights.get(&sel.start.row).copied().unwrap_or(theme::ROW_H);
                self.dialog = Some(Dialog::Size { rows: true, value: format!("{}", (h * 0.75 * 100.0).round() / 100.0) });
            }
            Cmd::ColWidthDialog => {
                let w = self.wb.sheet(sheet).fmt.col_widths.get(&sel.start.col).copied().unwrap_or(theme::DEFAULT_COL_W);
                self.dialog = Some(Dialog::Size { rows: false, value: format!("{:.2}", ((w - 5.0) / 7.0).max(0.0)) });
            }
            Cmd::HideRows | Cmd::UnhideRows => {
                let r = if sel.is_whole_cols() { CellRange::single(sel.start) } else { sel };
                let (a, b) = if cmd == Cmd::UnhideRows {
                    (r.start.row.saturating_sub(1), r.end.row.saturating_add(1))
                } else {
                    (r.start.row, r.end.row)
                };
                self.wb.set_rows_hidden(sheet, a..=b.min(MAX_ROW), cmd == Cmd::HideRows);
            }
            Cmd::HideCols | Cmd::UnhideCols => {
                let r = if sel.is_whole_rows() { CellRange::single(sel.start) } else { sel };
                let (a, b) = if cmd == Cmd::UnhideCols {
                    (r.start.col.saturating_sub(1), r.end.col.saturating_add(1))
                } else {
                    (r.start.col, r.end.col)
                };
                self.wb.set_cols_hidden(sheet, a..=b.min(MAX_COL), cmd == Cmd::HideCols);
            }

            // ----- data
            Cmd::ToggleFilter => match self.wb.toggle_autofilter(sheet, sel) {
                Ok(true) => self.set_status("Filter on — use the ▼ buttons in the header row"),
                Ok(false) => self.set_status("Filter removed"),
                Err(e) => self.notes.push(e),
            },
            Cmd::ClearFilters => self.wb.clear_filters(sheet),
            Cmd::ReapplyFilters => {
                self.wb.reapply_filters(sheet);
                self.set_status("Filters reapplied");
            }
            Cmd::FilterBySelectedValue => self.filter_by_selected_value(),
            Cmd::CreateTable(style) => {
                let r = if sel.is_single() { self.wb.current_region(sheet, sel.start) } else { sel };
                let headers = self.looks_like_header_row(r);
                self.dialog = Some(Dialog::CreateTable { range: r.to_a1(), headers, style: style.unwrap_or_default() });
            }
            Cmd::InsertPivot => {
                let r = if sel.is_single() { self.wb.current_region(sheet, sel.start) } else { sel };
                let src = format!("{}!{}", rxcel_core::formula::quote_sheet(&self.wb.sheet(sheet).name), r.to_a1());
                self.dialog = Some(Dialog::CreatePivot { source: src, new_sheet: true, dest: String::new() });
            }
            Cmd::RefreshPivot => {
                if let Some(i) = self.pivot_at_cursor() {
                    self.wb.refresh_pivot(sheet, i);
                    self.set_status("PivotTable refreshed");
                } else {
                    let n = self.wb.sheet(sheet).fmt.pivots.len();
                    for i in 0..n {
                        self.wb.refresh_pivot(sheet, i);
                    }
                }
            }
            Cmd::TogglePivotPane => self.pivot_pane = !self.pivot_pane,
            Cmd::ZoomStep(d) => {
                let z = ((self.zoom * 10.0).round() + d as f32).clamp(1.0, 40.0) / 10.0;
                self.zoom = z;
            }
            Cmd::Zoom(z) => self.zoom = z.clamp(0.1, 4.0),
        }
    }

    pub fn do_merge(&mut self, r: CellRange, center: bool, across: bool) {
        if across {
            self.wb.begin_group();
            for row in r.start.row..=r.end.row {
                self.wb.merge(self.active, CellRange::new(CellPos::new(row, r.start.col), CellPos::new(row, r.end.col)), false);
            }
            self.wb.end_group();
        } else {
            self.wb.merge(self.active, r, center);
        }
        let v = self.view_mut();
        v.anchor = r.start;
        v.corner = if across { CellPos::new(r.start.row, r.end.col) } else { r.end };
    }

    fn filter_by_selected_value(&mut self) {
        let sheet = self.active;
        let a = self.view().anchor;
        let text = self.wb.display(sheet, a).text.into_owned();
        let f = &self.wb.sheet(sheet).fmt;
        let target = if let Some(t) = f.table_at(a) {
            FilterTarget::Table(t)
        } else if f.autofilter.as_ref().is_some_and(|af| af.range.start.col <= a.col && a.col <= af.range.end.col) {
            FilterTarget::AutoFilter
        } else {
            match self.wb.toggle_autofilter(sheet, CellRange::single(a)) {
                Ok(_) => FilterTarget::AutoFilter,
                Err(e) => {
                    self.notes.push(e);
                    return;
                }
            }
        };
        let filter = if text.is_empty() {
            rxcel_core::format::ColumnFilter::Values { allowed: Default::default(), blanks: true }
        } else {
            rxcel_core::format::ColumnFilter::Values { allowed: [text].into_iter().collect(), blanks: false }
        };
        self.wb.set_column_filter(sheet, target, a.col, Some(filter));
    }

    fn clip_fill_range(&mut self, sel: CellRange) -> Option<CellRange> {
        let (rows, cols) = self.extent();
        let end = CellPos::new(
            sel.end.row.min(rows.max(sel.start.row + 1).saturating_sub(1).max(sel.start.row)),
            sel.end.col.min(cols.max(sel.start.col + 1) - 1).max(sel.start.col),
        );
        let r = CellRange::new(sel.start, end);
        (!r.is_single()).then_some(r)
    }

    fn sort(&mut self, ascending: bool) {
        let (rows, _) = self.extent();
        if rows < 2 {
            return;
        }
        let v = *self.view();
        let sel = v.selection();
        let key = v.anchor.col;
        let sheet = self.active;
        // Inside a table or filter range, sort that data.
        let f = &self.wb.sheet(sheet).fmt;
        if let Some(t) = f.table_at(v.anchor) {
            self.wb.sort_filter_target(sheet, FilterTarget::Table(t), key, ascending);
            return;
        }
        if f.autofilter
            .as_ref()
            .is_some_and(|af| af.range.contains(CellPos::new(af.range.start.row, key)) && v.anchor.row >= af.range.start.row)
        {
            self.wb.sort_filter_target(sheet, FilterTarget::AutoFilter, key, ascending);
            return;
        }
        let (first, last, note) = if sel.is_single() || sel.end.row >= rows {
            let header = self.looks_like_header_row(CellRange::new(CellPos::new(0, 0), CellPos::new(0, 0))) || self.frozen().0 >= 1;
            (if header { 1 } else { 0 }, rows - 1, if header { " (row 1 kept as header)" } else { "" })
        } else {
            (sel.start.row, sel.end.row, "")
        };
        self.wb.sort_rows(sheet, first, last, key, ascending);
        self.set_status(format!(
            "Sorted rows {}–{} by column {} {}{}",
            first + 1,
            last + 1,
            rxcel_core::col_name(key),
            if ascending { "A→Z" } else { "Z→A" },
            note
        ));
    }

    /// The first row of `r` is a header if every cell in it is non-empty, non-numeric text.
    pub fn looks_like_header_row(&self, r: CellRange) -> bool {
        let sh = self.wb.sheet(self.active);
        let Some(row) = sh.row(r.start.row) else { return false };
        let cells: Vec<&str> = if r.is_single() {
            row.iter().map(|(s, _)| s).collect()
        } else {
            (r.start.col..=r.end.col).map(|c| sh.raw(CellPos::new(r.start.row, c))).collect()
        };
        !cells.is_empty() && cells.iter().all(|s| !s.is_empty() && rxcel_core::value::parse_number(s).is_none())
    }

    fn autosum(&mut self, func: &str) {
        let v = *self.view();
        let pos = v.anchor;
        let numeric =
            |wb: &Workbook, p: CellPos| matches!(wb.value(self.active, p), rxcel_core::Value::Number(_) | rxcel_core::Value::Date(_));
        let mut r = pos.row;
        while r > 0 && numeric(&self.wb, CellPos::new(r - 1, pos.col)) {
            r -= 1;
        }
        let text = if r < pos.row {
            format!("={func}({}:{})", CellPos::new(r, pos.col), CellPos::new(pos.row - 1, pos.col))
        } else {
            let mut c = pos.col;
            while c > 0 && numeric(&self.wb, CellPos::new(pos.row, c - 1)) {
                c -= 1;
            }
            if c < pos.col {
                format!("={func}({}:{})", CellPos::new(pos.row, c), CellPos::new(pos.row, pos.col - 1))
            } else {
                format!("={func}(")
            }
        };
        self.begin_edit(Some(text), EditMode::Edit, false);
    }

    // -------------------------------------------------------------- clipboard

    pub fn copy(&mut self, cut: bool, ctx: &egui::Context) {
        let sel = self.view().selection();
        let Some(r) = self.clip_to_data(sel) else {
            self.set_status("Nothing to copy");
            return;
        };
        if r.rows() * r.cols() > 20_000_000 {
            self.set_status("Selection too large to copy");
            return;
        }
        let fmt = self.wb.sheet(self.active).fmt.clone();
        let mut raw = Vec::with_capacity(r.rows() as usize);
        let mut shown = Vec::with_capacity(r.rows() as usize);
        for row in r.start.row..=r.end.row {
            // Like a spreadsheet, filtered-out rows aren't copied.
            if fmt.is_row_hidden(row) && !r.is_single() {
                continue;
            }
            let mut rr = Vec::with_capacity(r.cols() as usize);
            let mut ss = Vec::with_capacity(r.cols() as usize);
            for col in r.start.col..=r.end.col {
                let p = CellPos::new(row, col);
                rr.push(self.wb.raw(self.active, p).to_string());
                ss.push(self.wb.display(self.active, p).text.into_owned());
            }
            raw.push(rr);
            shown.push(ss);
        }
        let styles = if raw.len() as u64 == r.rows() { self.wb.style_block(self.active, r) } else { Vec::new() };
        let system_text = csv::to_clipboard(&shown);
        ctx.copy_text(system_text.clone());
        self.clipboard = Some(ClipData { sheet: self.active, range: r, raw, shown, styles, system_text, cut });
        self.set_status(format!("{} {} — select a destination and press Enter or Ctrl+V", if cut { "Cut" } else { "Copied" }, r.to_a1()));
    }

    pub fn paste_text(&mut self, text: &str, mode: PasteMode) {
        self.commit_edit();
        let at = self.view().selection().start;
        let internal = self.clipboard.as_ref().filter(|c| normalize_nl(&c.system_text) == normalize_nl(text));
        if let Some(clip) = internal {
            let (src_sheet, src, cut) = (clip.sheet, clip.range, clip.cut);
            let raw = clip.raw.clone();
            let shown = clip.shown.clone();
            let styles = clip.styles.clone();
            let (h, w) = (raw.len(), raw.first().map_or(0, Vec::len));
            self.wb.begin_group();
            match mode {
                PasteMode::Values => self.wb.paste(self.active, at, &shown, None),
                PasteMode::Formulas => self.wb.paste(self.active, at, &raw, Some(src.start)),
                PasteMode::Formatting => {
                    if !styles.is_empty() {
                        self.wb.paste_styles(self.active, at, &styles);
                    }
                }
                PasteMode::All if cut => {
                    if src_sheet == self.active {
                        let mut cells: Vec<(CellPos, String)> = Vec::new();
                        for r in src.start.row..=src.end.row {
                            for c in src.start.col..=src.end.col {
                                cells.push((CellPos::new(r, c), String::new()));
                            }
                        }
                        for (i, row) in raw.iter().enumerate() {
                            for (j, t) in row.iter().enumerate() {
                                cells.push((CellPos::new(at.row + i as u32, at.col + j as u32), t.clone()));
                            }
                        }
                        self.wb.set_cells(self.active, cells);
                        if !styles.is_empty() {
                            self.wb.clear_formats(self.active, src);
                        }
                    } else {
                        self.wb.paste(self.active, at, &raw, None);
                        self.wb.clear_range(src_sheet, src);
                    }
                    if !styles.is_empty() {
                        self.wb.paste_styles(self.active, at, &styles);
                    }
                    self.clipboard = None;
                }
                PasteMode::All => {
                    self.wb.paste(self.active, at, &raw, Some(src.start));
                    if !styles.is_empty() {
                        self.wb.paste_styles(self.active, at, &styles);
                    }
                }
            }
            self.wb.end_group();
            self.select_block(at, h, w);
        } else {
            let block = csv::parse_clipboard(text);
            self.wb.paste(self.active, at, &block, None);
            self.select_block(at, block.len(), block.iter().map(Vec::len).max().unwrap_or(0));
        }
    }

    fn select_block(&mut self, at: CellPos, rows: usize, cols: usize) {
        if rows == 0 || cols == 0 {
            return;
        }
        let v = self.view_mut();
        v.anchor = at;
        v.corner = CellPos::new(at.row + rows as u32 - 1, at.col + cols as u32 - 1);
    }

    /// Format Painter: apply the picked-up styles at the new selection.
    pub fn finish_format_painter(&mut self) {
        if let Some(block) = self.painter_styles.take() {
            let sel = self.view().selection();
            let (h, w) = (block.len().max(1), block.first().map_or(1, Vec::len).max(1));
            let rows = sel.rows().max(h as u64).min(100_000) as usize;
            let cols = sel.cols().max(w as u64).min(1_000) as usize;
            let tiled: Vec<Vec<u32>> = (0..rows).map(|i| (0..cols).map(|j| block[i % h][j % w]).collect()).collect();
            self.wb.paste_styles(self.active, sel.start, &tiled);
            self.set_status("Formatting applied");
        }
    }

    // ------------------------------------------------------------------- files

    pub fn request(&mut self, p: Pending) {
        if self.wb.is_dirty() {
            self.pending = Some(p);
        } else {
            self.perform(p);
        }
    }

    pub fn perform(&mut self, p: Pending) {
        match p {
            Pending::New => self.reset(Workbook::new(), None, None, true),
            Pending::Open(path) => {
                let path = path.or_else(|| {
                    rfd::FileDialog::new()
                        .add_filter("All spreadsheets", &["csv", "tsv", "tab", "txt", "xlsx", "xlsm", "xls", "xlsb", "ods"])
                        .add_filter("CSV / text", &["csv", "tsv", "tab", "txt"])
                        .add_filter("Excel / OpenDocument", &["xlsx", "xlsm", "xls", "xlsb", "ods"])
                        .add_filter("All files", &["*"])
                        .pick_file()
                });
                if let Some(path) = path {
                    self.pending_open = Some(path);
                }
            }
            Pending::Quit => {
                self.allow_close = true;
                self.quit_now = true;
            }
        }
    }

    fn reset(&mut self, wb: Workbook, path: Option<PathBuf>, format: Option<FileFormat>, new_untitled: bool) {
        self.wb = wb;
        if new_untitled && path.is_none() {
            self.untitled_n += 1;
        }
        self.path = path;
        self.format = format;
        self.active = 0;
        self.views = vec![SheetView::default(); self.wb.sheet_count()];
        for (i, v) in self.views.iter_mut().enumerate() {
            let (fr, fc) = self.wb.sheet(i).fmt.frozen;
            v.top = fr;
            v.left = fc;
        }
        self.edit = None;
        self.clipboard = None;
        self.stats_cache = None;
        self.extent_cache = None;
        self.filter_popup = None;
        self.dialog = None;
    }

    pub fn start_open(&mut self, path: PathBuf, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let p = path.clone();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("rxcel-open".into())
            .spawn(move || {
                let res = io::open(&p);
                let _ = tx.send(res);
                ctx.request_repaint();
            })
            .expect("spawn open thread");
        self.loading = Some((path, rx));
    }

    fn poll_loading(&mut self) {
        let Some((path, rx)) = &self.loading else { return };
        match rx.try_recv() {
            Ok(Ok(opened)) => {
                let path = path.clone();
                self.loading = None;
                let rows: usize = opened.workbook.sheets().iter().map(|s| s.row_count()).sum();
                let is_csv = matches!(opened.format, FileFormat::Csv(_));
                self.reset(opened.workbook, Some(path), Some(opened.format), false);
                self.notes.extend(opened.notes);
                self.needs_autofit = is_csv;
                self.set_status(format!("Opened {} rows", fmt_int(rows as u64)));
            }
            Ok(Err(e)) => {
                self.loading = None;
                self.notes.push(e);
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.loading = None;
                self.notes.push("Opening the file failed unexpectedly.".into());
            }
        }
    }

    pub fn save(&mut self, save_as: bool) {
        let read_only_src = self.path.as_ref().is_some_and(|p| {
            matches!(p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(), Some("xls" | "xlsb" | "ods"))
        });
        let path = match (&self.path, save_as || read_only_src) {
            (Some(p), false) => Some(p.clone()),
            _ => {
                let default_name = match &self.path {
                    Some(p) => p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                    None => self.doc_name(),
                };
                let is_csv = matches!(self.format, Some(FileFormat::Csv(_)));
                let mut dlg = rfd::FileDialog::new();
                dlg = if is_csv {
                    dlg.add_filter("CSV (*.csv)", &["csv"]).add_filter("Excel Workbook (*.xlsx)", &["xlsx"])
                } else {
                    dlg.add_filter("Excel Workbook (*.xlsx)", &["xlsx"]).add_filter("CSV (*.csv)", &["csv"])
                };
                dlg = dlg
                    .add_filter("Tab-separated (*.tsv)", &["tsv"])
                    .set_file_name(format!("{default_name}.{}", if is_csv { "csv" } else { "xlsx" }));
                if let Some(dir) = self.path.as_ref().and_then(|p| p.parent()) {
                    dlg = dlg.set_directory(dir);
                }
                dlg.save_file()
            }
        };
        let Some(path) = path else { return };
        let format = FileFormat::for_save_path(&path, self.format.as_ref());
        // Saving formatting into CSV would lose it: ask first, like a spreadsheet does.
        if matches!(format, FileFormat::Csv(_)) && self.wb.sheets().iter().any(|s| s.fmt.has_formatting()) {
            self.dialog = Some(Dialog::CsvFormatting { path });
            return;
        }
        self.save_to(path, format);
    }

    pub fn save_to(&mut self, path: PathBuf, format: FileFormat) {
        match io::save(&self.wb, self.active, &path, &format) {
            Ok(saved) => {
                self.wb.mark_saved();
                self.format = Some(saved.format);
                self.path = Some(path);
                self.notes.extend(saved.notes.into_iter().filter(|n| !n.starts_with("CSV files can't store formatting")));
                self.set_status(format!("Saved {}", self.doc_name()));
            }
            Err(e) => self.notes.push(e),
        }
    }

    // -------------------------------------------------------------- frame loop

    pub fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.sync_views();
        self.poll_loading();
        if let Some(p) = self.pending_open.take() {
            self.start_open(p, &ctx);
        }
        if self.quit_now {
            self.quit_now = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        let title = format!("{}{} - rxcel", if self.wb.is_dirty() { "● " } else { "" }, self.doc_name());
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }

        if ctx.input(|i| i.viewport().close_requested()) && self.wb.is_dirty() && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending = Some(Pending::Quit);
        }

        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if let Some(p) = dropped.into_iter().find(|p| !p.as_os_str().is_empty()) {
            self.request(Pending::Open(Some(p)));
        }

        // Contextual ribbon tabs follow the active cell, like a spreadsheet.
        let in_table = self.table_at_cursor().is_some();
        let in_pivot = self.pivot_at_cursor().is_some();
        if self.ribbon_tab == RibbonTab::TableDesign && !in_table || self.ribbon_tab == RibbonTab::PivotAnalyze && !in_pivot {
            self.ribbon_tab = RibbonTab::Home;
        }

        self.handle_keys(&ctx);

        crate::ribbon::top_panels(self, ui);
        crate::ribbon::bottom_panels(self, ui);
        if in_pivot && self.pivot_pane {
            crate::pivot_ui::pane(self, ui);
        }
        egui::CentralPanel::no_frame().show(ui, |ui| crate::grid::grid(self, ui));

        crate::filter_ui::show(self, &ctx);
        crate::dialogs::show(self, &ctx);
        self.fonts.flush(&ctx);
        if let Some((_, t)) = &self.status {
            if t.elapsed() > Duration::from_secs(6) {
                self.status = None;
            } else {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }
        if let Some(e) = &mut self.edit {
            e.frames += 1;
        }
    }

    pub fn modal_open(&self) -> bool {
        self.pending.is_some()
            || !self.notes.is_empty()
            || self.loading.is_some()
            || self.rename.is_some()
            || self.dialog.as_ref().is_some_and(Dialog::is_modal)
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if self.modal_open() || self.filter_popup.is_some() {
            return;
        }
        let focused = ctx.memory(|m| m.focused());
        let editor_ids = [crate::grid::cell_editor_id(), crate::ribbon::formula_bar_id()];
        let editing = self.edit.is_some();
        let editor_focused = focused.is_some_and(|f| editor_ids.contains(&f));
        let other_widget_focused = focused.is_some() && !editor_focused;

        // Shortcuts that work everywhere except foreign text fields.
        if !other_widget_focused {
            let mut cmds = Vec::new();
            ctx.input_mut(|i| {
                let c = Modifiers::COMMAND;
                let cs = Modifiers::COMMAND | Modifiers::SHIFT;
                if i.consume_key(c, Key::S) {
                    cmds.push(Cmd::Save);
                }
                if i.consume_key(cs, Key::S) || i.consume_key(Modifiers::NONE, Key::F12) {
                    cmds.push(Cmd::SaveAs);
                }
                if i.consume_key(c, Key::O) {
                    cmds.push(Cmd::Open);
                }
                if i.consume_key(c, Key::N) {
                    cmds.push(Cmd::New);
                }
                if i.consume_key(c, Key::F) {
                    cmds.push(Cmd::Find);
                }
                if i.consume_key(c, Key::H) {
                    cmds.push(Cmd::Replace);
                }
                if i.consume_key(c, Key::G) || i.consume_key(Modifiers::NONE, Key::F5) {
                    cmds.push(Cmd::GoTo);
                }
                if i.consume_key(Modifiers::NONE, Key::F9) {
                    cmds.push(Cmd::Recalc);
                }
            });
            for c in cmds {
                self.run(c, ctx);
            }
            // Ctrl + mouse wheel zooms.
            let (zoom_delta, cmd_held) = ctx.input(|i| (i.zoom_delta(), i.modifiers.command));
            if cmd_held && (zoom_delta - 1.0).abs() > 0.001 {
                self.zoom = (self.zoom * zoom_delta).clamp(0.1, 4.0);
            }
        }

        if editing {
            self.handle_edit_keys(ctx, editor_focused);
            return;
        }
        if focused.is_some() {
            return;
        }
        self.handle_grid_keys(ctx);
    }

    fn handle_edit_keys(&mut self, ctx: &egui::Context, editor_focused: bool) {
        let Some(e) = &self.edit else { return };
        if !editor_focused && e.frames > 2 {
            // Focus went elsewhere (clicked away): keep the typed text.
            self.commit_edit();
            return;
        }
        let mode = e.mode;
        enum After {
            None,
            Commit(i64, i64),
            Cancel,
        }
        let mut after = After::None;
        let mut newline = false;
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::ALT, Key::Enter) {
                newline = true;
            } else if i.consume_key(Modifiers::SHIFT, Key::Enter) {
                after = After::Commit(-1, 0);
            } else if i.consume_key(Modifiers::NONE, Key::Enter) {
                after = After::Commit(1, 0);
            } else if i.consume_key(Modifiers::SHIFT, Key::Tab) {
                after = After::Commit(0, -1);
            } else if i.consume_key(Modifiers::NONE, Key::Tab) {
                after = After::Commit(0, 1);
            } else if i.consume_key(Modifiers::NONE, Key::Escape) {
                after = After::Cancel;
            } else if mode == EditMode::Enter {
                for (k, dr, dc) in [(Key::ArrowDown, 1, 0), (Key::ArrowUp, -1, 0), (Key::ArrowLeft, 0, -1), (Key::ArrowRight, 0, 1)] {
                    if i.consume_key(Modifiers::NONE, k) {
                        after = After::Commit(dr, dc);
                    }
                }
            }
            if i.consume_key(Modifiers::NONE, Key::F2) {
                after = After::None;
                if let Some(e) = &mut self.edit {
                    e.mode = if e.mode == EditMode::Enter { EditMode::Edit } else { EditMode::Enter };
                }
            }
        });
        if newline {
            if let Some(e) = &mut self.edit {
                if e.in_formula_bar {
                    e.text.push('\n');
                    e.cursor_to_end = true;
                } else {
                    e.pending_newline = true;
                }
            }
        }
        match after {
            After::None => {}
            After::Cancel => self.cancel_edit(),
            After::Commit(dr, dc) => {
                self.commit_edit();
                self.move_by(dr, dc, false, false);
            }
        }
    }

    fn handle_grid_keys(&mut self, ctx: &egui::Context) {
        let page = self.visible_rows.saturating_sub(2).max(1) as i64;
        let mut cmds = Vec::new();
        let mut moves: Vec<(i64, i64, bool, bool)> = Vec::new();
        let mut start_edit: Option<(Option<String>, EditMode)> = None;
        let mut paste: Option<String> = None;
        let mut home: Option<(bool, bool)> = None;
        let mut ctrl_end = false;
        let mut sel_col = false;
        let mut sel_row = false;
        let mut open_filter = false;
        let mut cancel = false;
        ctx.input_mut(|i| {
            let events = std::mem::take(&mut i.events);
            let mut keep = Vec::new();
            for ev in events {
                match &ev {
                    egui::Event::Copy => cmds.push(Cmd::Copy),
                    egui::Event::Cut => cmds.push(Cmd::Cut),
                    egui::Event::Paste(t) => paste = Some(t.clone()),
                    egui::Event::Text(t) if !i.modifiers.command && !i.modifiers.ctrl => {
                        if t == " " && i.modifiers.shift {
                            sel_row = true;
                            continue;
                        }
                        if start_edit.is_none() {
                            start_edit = Some((Some(t.clone()), EditMode::Enter));
                        } else if let Some((Some(s), _)) = &mut start_edit {
                            s.push_str(t);
                        }
                    }
                    egui::Event::Key { key, pressed: true, modifiers, .. } => {
                        let m = *modifiers;
                        let shift = m.shift;
                        let cmd = m.command;
                        let mut used = true;
                        match key {
                            Key::ArrowDown if m.alt => open_filter = true,
                            Key::ArrowDown => moves.push((1, 0, shift, cmd)),
                            Key::ArrowUp => moves.push((-1, 0, shift, cmd)),
                            Key::ArrowLeft => moves.push((0, -1, shift, cmd)),
                            Key::ArrowRight => moves.push((0, 1, shift, cmd)),
                            Key::PageDown => moves.push((page, 0, shift, false)),
                            Key::PageUp => moves.push((-page, 0, shift, false)),
                            Key::Enter => moves.push((if shift { -1 } else { 1 }, 0, false, false)),
                            Key::Tab => moves.push((0, if shift { -1 } else { 1 }, false, false)),
                            Key::Home => home = Some((cmd, shift)),
                            Key::End if cmd => ctrl_end = true,
                            Key::F2 => start_edit = Some((None, EditMode::Edit)),
                            Key::Delete => cmds.push(Cmd::Clear),
                            Key::Backspace => start_edit = Some((Some(String::new()), EditMode::Enter)),
                            Key::Escape => cancel = true,
                            Key::Z if cmd && shift => cmds.push(Cmd::Redo),
                            Key::Z if cmd => cmds.push(Cmd::Undo),
                            Key::Y if cmd => cmds.push(Cmd::Redo),
                            Key::A if cmd => cmds.push(Cmd::SelectAll),
                            Key::D if cmd => cmds.push(Cmd::FillDown),
                            Key::R if cmd => cmds.push(Cmd::FillRight),
                            Key::B if cmd => cmds.push(Cmd::ToggleBold),
                            Key::I if cmd => cmds.push(Cmd::ToggleItalic),
                            Key::U if cmd => cmds.push(Cmd::ToggleUnderline),
                            Key::L if cmd && shift => cmds.push(Cmd::ToggleFilter),
                            Key::T | Key::L if cmd => cmds.push(Cmd::CreateTable(None)),
                            Key::Num1 if cmd && shift => cmds.push(Cmd::Format(vec![StylePatch::NumFmt(Some("#,##0.00".into()))])),
                            Key::Num1 if cmd => cmds.push(Cmd::FormatCellsDialog),
                            Key::Num3 if cmd && shift => cmds.push(Cmd::Format(vec![StylePatch::NumFmt(Some("d-mmm-yy".into()))])),
                            Key::Num4 if cmd && shift => cmds.push(Cmd::Format(vec![StylePatch::NumFmt(Some("$#,##0.00".into()))])),
                            Key::Num5 if cmd && shift => cmds.push(Cmd::Format(vec![StylePatch::NumFmt(Some("0%".into()))])),
                            Key::Num5 if cmd => cmds.push(Cmd::ToggleStrike),
                            Key::Backtick if cmd && shift => cmds.push(Cmd::Format(vec![StylePatch::NumFmt(None)])),
                            Key::Num9 if cmd && shift => cmds.push(Cmd::UnhideRows),
                            Key::Num9 if cmd => cmds.push(Cmd::HideRows),
                            Key::Num0 if cmd && shift => cmds.push(Cmd::UnhideCols),
                            Key::Num0 if cmd => cmds.push(Cmd::HideCols),
                            Key::Space if cmd => sel_col = true,
                            Key::Equals if m.alt => cmds.push(Cmd::AutoSum("SUM")),
                            Key::Plus if cmd => cmds.push(Cmd::InsertRows),
                            Key::Equals if cmd && shift => cmds.push(Cmd::InsertRows),
                            Key::Minus if cmd => cmds.push(Cmd::DeleteRows),
                            Key::Semicolon if cmd => cmds.push(Cmd::InsertToday),
                            _ => used = false,
                        }
                        if !used {
                            keep.push(ev);
                        }
                    }
                    _ => keep.push(ev),
                }
            }
            i.events = keep;
        });
        for c in cmds {
            self.run(c, ctx);
        }
        if cancel {
            self.clipboard = None;
            self.painter_styles = None;
        }
        if let Some(t) = paste {
            self.paste_text(&t, PasteMode::All);
        }
        for (dr, dc, shift, jump) in moves {
            self.move_by(dr, dc, shift, jump);
        }
        if let Some((ctrl, shift)) = home {
            let v = *self.view();
            let from = if shift { v.corner } else { v.anchor };
            let to = if ctrl { CellPos::new(0, 0) } else { CellPos::new(from.row, 0) };
            self.select(to, shift);
        }
        if ctrl_end {
            let (rows, cols) = self.extent();
            self.select(CellPos::new(rows.saturating_sub(1), cols.saturating_sub(1)), false);
        }
        if sel_col {
            let v = self.view_mut();
            v.anchor.row = 0;
            v.corner = CellPos::new(MAX_ROW, v.corner.col);
        }
        if sel_row {
            let v = self.view_mut();
            v.anchor.col = 0;
            v.corner = CellPos::new(v.corner.row, MAX_COL);
        }
        if open_filter {
            let a = self.view().anchor;
            if let Some(t) = self.wb.filter_button_at(self.active, a) {
                self.filter_popup = Some(FilterPopup::new(self, t, a.col, None));
            }
        }
        if let Some((text, mode)) = start_edit {
            self.begin_edit(text, mode, false);
        }
    }

    // ------------------------------------------------------------ find/replace

    pub fn find_window(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let mut action = None;
        egui::Window::new(if self.find.replace_mode { "Find and Replace" } else { "Find" })
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-24.0, 170.0))
            .show(ctx, |ui| {
                egui::Grid::new("find_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label("Find what:");
                    let r = ui.add(egui::TextEdit::singleline(&mut self.find.query).desired_width(220.0));
                    if self.find.focus {
                        r.request_focus();
                        self.find.focus = false;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        action = Some("next");
                    }
                    ui.end_row();
                    if self.find.replace_mode {
                        ui.label("Replace with:");
                        ui.add(egui::TextEdit::singleline(&mut self.find.replacement).desired_width(220.0));
                        ui.end_row();
                    }
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.find.opts.match_case, "Match case");
                    ui.checkbox(&mut self.find.opts.whole_cell, "Match entire cell");
                });
                ui.horizontal(|ui| {
                    if self.find.replace_mode {
                        if ui.button("Replace All").clicked() {
                            action = Some("all");
                        }
                        if ui.button("Replace").clicked() {
                            action = Some("one");
                        }
                    } else if ui.button("Replace…").clicked() {
                        self.find.replace_mode = true;
                    }
                    if ui.button("Find Next").clicked() {
                        action = Some("next");
                    }
                });
                if !self.find.message.is_empty() {
                    ui.colored_label(theme::MUTED, &self.find.message);
                }
            });
        if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.find.open = false;
        }
        let sheet = self.active;
        match action {
            Some("next") => self.find_next(),
            Some("one") => {
                let pos = self.view().anchor;
                let raw = self.wb.raw(sheet, pos).to_string();
                let q = &self.find.query;
                let hit = if self.find.opts.match_case { raw.contains(q.as_str()) } else { raw.to_lowercase().contains(&q.to_lowercase()) };
                if hit && !q.is_empty() {
                    let new = if self.find.opts.whole_cell {
                        self.find.replacement.clone()
                    } else if self.find.opts.match_case {
                        raw.replacen(q.as_str(), &self.find.replacement, 1)
                    } else {
                        let lower = raw.to_lowercase();
                        match lower.find(&q.to_lowercase()).filter(|_| lower.len() == raw.len()) {
                            Some(i) => format!("{}{}{}", &raw[..i], self.find.replacement, &raw[i + q.len()..]),
                            None => raw.clone(),
                        }
                    };
                    self.wb.set_cell(sheet, pos, &new);
                }
                self.find_next();
            }
            Some("all") => {
                let n = self.wb.replace_all(sheet, &self.find.query.clone(), &self.find.replacement.clone(), &self.find.opts.clone());
                self.find.message = format!("Replaced {} cell{}.", fmt_int(n as u64), if n == 1 { "" } else { "s" });
            }
            _ => {}
        }
    }

    fn find_next(&mut self) {
        let from = self.view().anchor;
        match self.wb.find_next(self.active, from, &self.find.query, &self.find.opts) {
            Some(p) => {
                self.select(p, false);
                self.find.message.clear();
            }
            None => self.find.message = "No matches.".into(),
        }
    }
}

fn normalize_nl(s: &str) -> String {
    s.replace("\r\n", "\n").trim_end_matches('\n').to_string()
}

pub fn fmt_int(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Today's local date as unambiguous ISO text.
fn chrono_today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

pub fn path_display(p: &Path) -> String {
    p.display().to_string()
}
