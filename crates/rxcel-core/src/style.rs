//! Cell formatting. Formatting is *display only*: it never changes the text
//! stored in a cell, so a formatted CSV still saves exactly what was typed.

use std::collections::HashMap;
use std::sync::Arc;

use crate::numfmt::NumFormat;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const BLACK: Rgb = Rgb(0, 0, 0);
    pub const WHITE: Rgb = Rgb(255, 255, 255);

    pub fn to_u32(self) -> u32 {
        ((self.0 as u32) << 16) | ((self.1 as u32) << 8) | self.2 as u32
    }

    pub fn from_u32(v: u32) -> Self {
        Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    /// Parse `#RRGGBB` / `RRGGBB` / `AARRGGBB`.
    pub fn parse_hex(s: &str) -> Option<Self> {
        let s = s.trim_start_matches('#');
        let s = if s.len() == 8 { &s[2..] } else { s };
        (s.len() == 6).then(|| u32::from_str_radix(s, 16).ok().map(Self::from_u32)).flatten()
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }

    /// Mix towards white by `t` (0 = unchanged, 1 = white).
    pub fn tint(self, t: f32) -> Self {
        let f = |c: u8| (c as f32 + (255.0 - c as f32) * t).round() as u8;
        Rgb(f(self.0), f(self.1), f(self.2))
    }

    /// Mix towards black by `t`.
    pub fn shade(self, t: f32) -> Self {
        let f = |c: u8| (c as f32 * (1.0 - t)).round() as u8;
        Rgb(f(self.0), f(self.1), f(self.2))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum HAlign {
    /// Text left, numbers right, booleans/errors centred.
    #[default]
    General,
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum VAlign {
    Top,
    Center,
    #[default]
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BorderLine {
    Thin,
    Medium,
    Thick,
    Dashed,
    Dotted,
    Double,
}

impl BorderLine {
    pub fn width(self) -> f32 {
        match self {
            BorderLine::Thin | BorderLine::Dashed | BorderLine::Dotted => 1.0,
            BorderLine::Medium => 2.0,
            BorderLine::Thick | BorderLine::Double => 3.0,
        }
    }
}

pub type Border = Option<(BorderLine, Rgb)>;

/// The full formatting of a cell. `Default` is the workbook's normal style.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct CellStyle {
    pub font: Option<String>,
    /// Font size in tenths of a point; 0 means the default (11 pt).
    pub size_tenths: u16,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: Option<Rgb>,
    pub fill: Option<Rgb>,
    pub h_align: HAlign,
    pub v_align: VAlign,
    pub wrap: bool,
    pub indent: u8,
    pub num_fmt: Option<String>,
    pub border_top: Border,
    pub border_bottom: Border,
    pub border_left: Border,
    pub border_right: Border,
}

pub const DEFAULT_FONT_PT: f32 = 11.0;

impl CellStyle {
    pub fn size_pt(&self) -> f32 {
        if self.size_tenths == 0 {
            DEFAULT_FONT_PT
        } else {
            self.size_tenths as f32 / 10.0
        }
    }

    pub fn is_default(&self) -> bool {
        *self == CellStyle::default()
    }
}

/// One change to apply to a style ("make it bold", "fill yellow"…).
#[derive(Clone, Debug, PartialEq)]
pub enum StylePatch {
    Bold(bool),
    Italic(bool),
    Underline(bool),
    Strike(bool),
    Font(Option<String>),
    SizePt(f32),
    Color(Option<Rgb>),
    Fill(Option<Rgb>),
    HAlign(HAlign),
    VAlign(VAlign),
    Wrap(bool),
    Indent(u8),
    NumFmt(Option<String>),
    BorderTop(Border),
    BorderBottom(Border),
    BorderLeft(Border),
    BorderRight(Border),
    /// Replace everything (used by Cell Styles presets and "Clear Formats").
    Replace(Box<CellStyle>),
    /// Merge only the fields set in a preset (keeps number format).
    Preset(Box<CellStyle>),
}

impl StylePatch {
    pub fn apply(&self, s: &mut CellStyle) {
        match self {
            StylePatch::Bold(v) => s.bold = *v,
            StylePatch::Italic(v) => s.italic = *v,
            StylePatch::Underline(v) => s.underline = *v,
            StylePatch::Strike(v) => s.strike = *v,
            StylePatch::Font(v) => s.font = v.clone(),
            StylePatch::SizePt(v) => {
                s.size_tenths = if (*v - DEFAULT_FONT_PT).abs() < 0.05 { 0 } else { (v * 10.0).round().clamp(10.0, 4090.0) as u16 }
            }
            StylePatch::Color(v) => s.color = *v,
            StylePatch::Fill(v) => s.fill = *v,
            StylePatch::HAlign(v) => s.h_align = *v,
            StylePatch::VAlign(v) => s.v_align = *v,
            StylePatch::Wrap(v) => s.wrap = *v,
            StylePatch::Indent(v) => s.indent = *v,
            StylePatch::NumFmt(v) => s.num_fmt = v.clone().filter(|f| !f.eq_ignore_ascii_case("general")),
            StylePatch::BorderTop(v) => s.border_top = *v,
            StylePatch::BorderBottom(v) => s.border_bottom = *v,
            StylePatch::BorderLeft(v) => s.border_left = *v,
            StylePatch::BorderRight(v) => s.border_right = *v,
            StylePatch::Replace(v) => *s = (**v).clone(),
            StylePatch::Preset(p) => {
                let fmt = s.num_fmt.take();
                *s = (**p).clone();
                if s.num_fmt.is_none() {
                    s.num_fmt = fmt;
                }
            }
        }
    }
}

/// Which borders a border command draws over a range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderPreset {
    None,
    All,
    Outside,
    ThickOutside,
    Inside,
    Top,
    Bottom,
    Left,
    Right,
    ThickBottom,
    DoubleBottom,
    TopAndBottom,
}

/// Interned styles. Ids are stable (the table only grows), so formatting
/// snapshots used for undo stay valid.
#[derive(Clone, Debug)]
pub struct StyleTable {
    styles: Vec<CellStyle>,
    parsed: Vec<Option<Arc<NumFormat>>>,
    index: HashMap<CellStyle, u32>,
}

impl Default for StyleTable {
    fn default() -> Self {
        let mut t = Self { styles: Vec::new(), parsed: Vec::new(), index: HashMap::new() };
        t.intern(CellStyle::default());
        t
    }
}

impl StyleTable {
    pub fn intern(&mut self, s: CellStyle) -> u32 {
        if let Some(&id) = self.index.get(&s) {
            return id;
        }
        let id = self.styles.len() as u32;
        self.parsed.push(s.num_fmt.as_deref().map(|f| Arc::new(NumFormat::parse(f))));
        self.index.insert(s.clone(), id);
        self.styles.push(s);
        id
    }

    pub fn get(&self, id: u32) -> &CellStyle {
        self.styles.get(id as usize).unwrap_or(&self.styles[0])
    }

    pub fn num_format(&self, id: u32) -> Option<&NumFormat> {
        self.parsed.get(id as usize).and_then(|p| p.as_deref())
    }

    /// Apply a patch to style `id`, returning the id of the result.
    pub fn patched(&mut self, id: u32, patch: &StylePatch) -> u32 {
        let mut s = self.get(id).clone();
        patch.apply(&mut s);
        self.intern(s)
    }

    pub fn len(&self) -> usize {
        self.styles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }
}

/// Named presets shown in the Cell Styles gallery.
pub fn cell_style_presets() -> Vec<(&'static str, CellStyle)> {
    let base = CellStyle::default();
    let fill = |bg: Rgb, fg: Rgb| CellStyle { fill: Some(bg), color: Some(fg), ..base.clone() };
    let line = |w: BorderLine, c: Rgb| Some((w, c));
    vec![
        ("Normal", base.clone()),
        ("Good", fill(Rgb(0xC6, 0xEF, 0xCE), Rgb(0x00, 0x61, 0x00))),
        ("Bad", fill(Rgb(0xFF, 0xC7, 0xCE), Rgb(0x9C, 0x00, 0x06))),
        ("Neutral", fill(Rgb(0xFF, 0xEB, 0x9C), Rgb(0x9C, 0x57, 0x00))),
        ("Title", CellStyle { size_tenths: 180, color: Some(Rgb(0x0E, 0x28, 0x41)), ..base.clone() }),
        (
            "Heading 1",
            CellStyle {
                size_tenths: 150,
                bold: true,
                color: Some(Rgb(0x0E, 0x28, 0x41)),
                border_bottom: line(BorderLine::Thick, Rgb(0x15, 0x60, 0x82)),
                ..base.clone()
            },
        ),
        (
            "Heading 2",
            CellStyle {
                size_tenths: 130,
                bold: true,
                color: Some(Rgb(0x0E, 0x28, 0x41)),
                border_bottom: line(BorderLine::Thick, Rgb(0xA0, 0xC4, 0xDA)),
                ..base.clone()
            },
        ),
        (
            "Heading 3",
            CellStyle {
                bold: true,
                color: Some(Rgb(0x0E, 0x28, 0x41)),
                border_bottom: line(BorderLine::Medium, Rgb(0x8E, 0xB4, 0xCF)),
                ..base.clone()
            },
        ),
        (
            "Total",
            CellStyle {
                bold: true,
                border_top: line(BorderLine::Thin, Rgb(0x15, 0x60, 0x82)),
                border_bottom: line(BorderLine::Double, Rgb(0x15, 0x60, 0x82)),
                ..base.clone()
            },
        ),
        (
            "Input",
            CellStyle { fill: Some(Rgb(0xFF, 0xCC, 0x99)), color: Some(Rgb(0x3F, 0x3F, 0x76)), ..all_borders(Rgb(0x7F, 0x7F, 0x7F)) },
        ),
        (
            "Output",
            CellStyle {
                fill: Some(Rgb(0xF2, 0xF2, 0xF2)),
                color: Some(Rgb(0x3F, 0x3F, 0x3F)),
                bold: true,
                ..all_borders(Rgb(0x3F, 0x3F, 0x3F))
            },
        ),
        (
            "Calculation",
            CellStyle {
                fill: Some(Rgb(0xF2, 0xF2, 0xF2)),
                color: Some(Rgb(0xFA, 0x7D, 0x00)),
                bold: true,
                ..all_borders(Rgb(0x7F, 0x7F, 0x7F))
            },
        ),
        ("Note", CellStyle { fill: Some(Rgb(0xFF, 0xFF, 0xCC)), ..all_borders(Rgb(0xB2, 0xB2, 0xB2)) }),
        ("Warning Text", CellStyle { color: Some(Rgb(0xFF, 0x00, 0x00)), ..base }),
    ]
}

fn all_borders(c: Rgb) -> CellStyle {
    let b = Some((BorderLine::Thin, c));
    CellStyle { border_top: b, border_bottom: b, border_left: b, border_right: b, ..CellStyle::default() }
}

/// The colour grid of the font/fill colour pickers: theme colours in tints
/// and shades, then a row of standard colours.
pub fn theme_palette() -> (Vec<Vec<Rgb>>, Vec<Rgb>) {
    let theme = [
        Rgb(0xFF, 0xFF, 0xFF),
        Rgb(0x00, 0x00, 0x00),
        Rgb(0xE8, 0xE8, 0xE8),
        Rgb(0x0E, 0x28, 0x41),
        Rgb(0x15, 0x60, 0x82),
        Rgb(0xE9, 0x71, 0x32),
        Rgb(0x19, 0x6B, 0x24),
        Rgb(0x0F, 0x9E, 0xD5),
        Rgb(0xA0, 0x2B, 0x93),
        Rgb(0x4E, 0xA7, 0x2E),
    ];
    let mut rows = vec![theme.to_vec()];
    for (i, t) in [0.8f32, 0.6, 0.4].iter().enumerate() {
        rows.push(
            theme
                .iter()
                .enumerate()
                .map(|(k, c)| {
                    if k == 0 {
                        c.shade(0.05 * (i + 1) as f32)
                    } else if k == 1 {
                        c.tint(0.5 - 0.15 * i as f32)
                    } else {
                        c.tint(*t)
                    }
                })
                .collect(),
        );
    }
    for t in [0.25f32, 0.5] {
        rows.push(theme.iter().enumerate().map(|(k, c)| if k == 1 { c.tint(0.1 * t) } else { c.shade(t) }).collect());
    }
    let standard = vec![
        Rgb(0xC0, 0x00, 0x00),
        Rgb(0xFF, 0x00, 0x00),
        Rgb(0xFF, 0xC0, 0x00),
        Rgb(0xFF, 0xFF, 0x00),
        Rgb(0x92, 0xD0, 0x50),
        Rgb(0x00, 0xB0, 0x50),
        Rgb(0x00, 0xB0, 0xF0),
        Rgb(0x00, 0x70, 0xC0),
        Rgb(0x00, 0x20, 0x60),
        Rgb(0x70, 0x30, 0xA0),
    ];
    (rows, standard)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interning_is_stable() {
        let mut t = StyleTable::default();
        let bold = t.patched(0, &StylePatch::Bold(true));
        assert_ne!(bold, 0);
        assert_eq!(t.patched(0, &StylePatch::Bold(true)), bold);
        let back = t.patched(bold, &StylePatch::Bold(false));
        assert_eq!(back, 0);
        let pct = t.patched(0, &StylePatch::NumFmt(Some("0%".into())));
        assert!(t.num_format(pct).is_some());
        assert_eq!(t.patched(pct, &StylePatch::NumFmt(Some("General".into()))), 0);
    }

    #[test]
    fn hex() {
        assert_eq!(Rgb::parse_hex("FF00FF00"), Some(Rgb(0, 255, 0)));
        assert_eq!(Rgb(1, 2, 3).to_hex(), "#010203");
    }
}
