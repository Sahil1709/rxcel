//! Colours, metrics and fonts. The palette follows the familiar spreadsheet
//! look (white grid, light-grey headers, green accent) without copying any
//! vendor artwork.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily};

pub const ACCENT: Color32 = Color32::from_rgb(0x1E, 0x7E, 0x4A);
pub const ACCENT_DARK: Color32 = Color32::from_rgb(0x15, 0x5F, 0x37);
pub const ACCENT_LIGHT: Color32 = Color32::from_rgb(0xD5, 0xEC, 0xDE);
pub const SELECTION_FILL: Color32 = Color32::from_rgba_premultiplied(0x1E, 0x40, 0x2A, 0x24);
pub const GRID_LINE: Color32 = Color32::from_rgb(0xE1, 0xE1, 0xE1);
pub const HEADER_BG: Color32 = Color32::from_rgb(0xF5, 0xF5, 0xF5);
pub const HEADER_LINE: Color32 = Color32::from_rgb(0xD0, 0xD0, 0xD0);
pub const HEADER_TEXT: Color32 = Color32::from_rgb(0x44, 0x44, 0x44);
pub const RIBBON_BG: Color32 = Color32::from_rgb(0xF3, 0xF3, 0xF3);
pub const RIBBON_BORDER: Color32 = Color32::from_rgb(0xDA, 0xDA, 0xDA);
pub const CELL_TEXT: Color32 = Color32::from_rgb(0x1A, 0x1A, 0x1A);
pub const ERROR_TEXT: Color32 = Color32::from_rgb(0xC0, 0x1C, 0x1C);
pub const MUTED: Color32 = Color32::from_rgb(0x6A, 0x6A, 0x6A);

pub const ROW_H: f32 = 20.0;
pub const COL_HEADER_H: f32 = 20.0;
pub const DEFAULT_COL_W: f32 = 64.0;
pub const MIN_COL_W: f32 = 8.0;
pub const SCROLLBAR: f32 = 14.0;
/// Points to screen pixels at 100% zoom (96 dpi).
pub const PT_PX: f32 = 4.0 / 3.0;

/// Load a system UI font if one is available (we never ship vendor fonts),
/// keeping egui's bundled fonts as fallbacks for symbols and emoji.
/// Install the UI font; returns the definitions so cell fonts can extend them.
pub fn install_fonts(ctx: &egui::Context) -> FontDefinitions {
    let candidates: &[&str] = if cfg!(target_os = "windows") {
        &["C:\\Windows\\Fonts\\segoeui.ttf", "C:\\Windows\\Fonts\\arial.ttf"]
    } else if cfg!(target_os = "macos") {
        &["/System/Library/Fonts/Supplemental/Arial.ttf", "/Library/Fonts/Arial.ttf", "/System/Library/Fonts/Helvetica.ttc"]
    } else {
        &[
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        ]
    };
    let mut fonts = FontDefinitions::default();
    if let Some(bytes) = candidates.iter().find_map(|p| std::fs::read(p).ok()) {
        fonts.font_data.insert("system-ui".into(), std::sync::Arc::new(FontData::from_owned(bytes)));
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "system-ui".into());
    }
    ctx.set_fonts(fonts.clone());
    fonts
}

pub fn apply_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Light);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(6.0, 4.0);
        style.spacing.button_padding = egui::vec2(6.0, 3.0);
        style.visuals.selection.bg_fill = ACCENT_LIGHT;
        style.visuals.selection.stroke = egui::Stroke::new(1.0, ACCENT_DARK);
        style.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0xE6, 0xE6, 0xE6);
        style.visuals.widgets.active.weak_bg_fill = Color32::from_rgb(0xD6, 0xD6, 0xD6);
        style.visuals.panel_fill = Color32::WHITE;
        style.visuals.window_fill = Color32::WHITE;
        style.visuals.text_edit_bg_color = Some(Color32::WHITE);
    });
}
