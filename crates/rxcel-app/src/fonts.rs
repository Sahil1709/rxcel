//! Cell fonts. Installed system fonts are discovered (never bundled) and
//! loaded lazily the first time a cell uses them; bold and italic use the
//! real bold/italic files so text looks like it does in other spreadsheets.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{self, FontData, FontDefinitions, FontFamily, FontId};

#[derive(Clone, Debug, Default)]
struct FamilyFiles {
    regular: Option<PathBuf>,
    bold: Option<PathBuf>,
    italic: Option<PathBuf>,
    bold_italic: Option<PathBuf>,
}

pub struct Fonts {
    families: BTreeMap<String, FamilyFiles>,
    /// Display name -> family actually used (e.g. Calibri -> Carlito on Linux).
    aliases: BTreeMap<String, String>,
    pub default_family: String,
    defs: FontDefinitions,
    loaded: HashSet<String>,
    dirty: bool,
}

fn font_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if cfg!(target_os = "windows") {
        v.push(PathBuf::from("C:\\Windows\\Fonts"));
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            v.push(PathBuf::from(local).join("Microsoft\\Windows\\Fonts"));
        }
    } else if cfg!(target_os = "macos") {
        v.push(PathBuf::from("/System/Library/Fonts/Supplemental"));
        v.push(PathBuf::from("/System/Library/Fonts"));
        v.push(PathBuf::from("/Library/Fonts"));
        if let Ok(home) = std::env::var("HOME") {
            v.push(PathBuf::from(home).join("Library/Fonts"));
        }
    } else {
        for d in [
            "/usr/share/fonts/truetype/liberation",
            "/usr/share/fonts/truetype/liberation2",
            "/usr/share/fonts/liberation-sans",
            "/usr/share/fonts/liberation-serif",
            "/usr/share/fonts/liberation-mono",
            "/usr/share/fonts/TTF",
            "/usr/share/fonts/truetype/dejavu",
            "/usr/share/fonts/dejavu-sans-fonts",
            "/usr/share/fonts/truetype/crosextra",
            "/usr/share/fonts/crosextra",
            "/usr/share/fonts/truetype/noto",
            "/usr/share/fonts/noto",
            "/usr/share/fonts/truetype/msttcorefonts",
        ] {
            v.push(PathBuf::from(d));
        }
        if let Ok(home) = std::env::var("HOME") {
            v.push(PathBuf::from(&home).join(".local/share/fonts"));
            v.push(PathBuf::from(home).join(".fonts"));
        }
    }
    v
}

/// (family, regular, bold, italic, bold italic) file names to look for.
fn candidates() -> Vec<(&'static str, [&'static str; 4])> {
    if cfg!(target_os = "windows") {
        vec![
            ("Calibri", ["calibri.ttf", "calibrib.ttf", "calibrii.ttf", "calibriz.ttf"]),
            ("Aptos", ["aptos.ttf", "aptos-bold.ttf", "aptos-italic.ttf", "aptos-bold-italic.ttf"]),
            ("Arial", ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"]),
            ("Times New Roman", ["times.ttf", "timesbd.ttf", "timesi.ttf", "timesbi.ttf"]),
            ("Courier New", ["cour.ttf", "courbd.ttf", "couri.ttf", "courbi.ttf"]),
            ("Segoe UI", ["segoeui.ttf", "segoeuib.ttf", "segoeuii.ttf", "segoeuiz.ttf"]),
            ("Consolas", ["consola.ttf", "consolab.ttf", "consolai.ttf", "consolaz.ttf"]),
            ("Verdana", ["verdana.ttf", "verdanab.ttf", "verdanai.ttf", "verdanaz.ttf"]),
            ("Georgia", ["georgia.ttf", "georgiab.ttf", "georgiai.ttf", "georgiaz.ttf"]),
            ("Tahoma", ["tahoma.ttf", "tahomabd.ttf", "", ""]),
            ("Trebuchet MS", ["trebuc.ttf", "trebucbd.ttf", "trebucit.ttf", "trebucbi.ttf"]),
            ("Candara", ["Candara.ttf", "Candarab.ttf", "Candarai.ttf", "Candaraz.ttf"]),
            ("Comic Sans MS", ["comic.ttf", "comicbd.ttf", "comici.ttf", "comicz.ttf"]),
        ]
    } else if cfg!(target_os = "macos") {
        vec![
            ("Arial", ["Arial.ttf", "Arial Bold.ttf", "Arial Italic.ttf", "Arial Bold Italic.ttf"]),
            ("Calibri", ["Calibri.ttf", "Calibri Bold.ttf", "Calibri Italic.ttf", "Calibri Bold Italic.ttf"]),
            (
                "Times New Roman",
                ["Times New Roman.ttf", "Times New Roman Bold.ttf", "Times New Roman Italic.ttf", "Times New Roman Bold Italic.ttf"],
            ),
            ("Courier New", ["Courier New.ttf", "Courier New Bold.ttf", "Courier New Italic.ttf", "Courier New Bold Italic.ttf"]),
            ("Verdana", ["Verdana.ttf", "Verdana Bold.ttf", "Verdana Italic.ttf", "Verdana Bold Italic.ttf"]),
            ("Georgia", ["Georgia.ttf", "Georgia Bold.ttf", "Georgia Italic.ttf", "Georgia Bold Italic.ttf"]),
            ("Trebuchet MS", ["Trebuchet MS.ttf", "Trebuchet MS Bold.ttf", "Trebuchet MS Italic.ttf", "Trebuchet MS Bold Italic.ttf"]),
            ("Tahoma", ["Tahoma.ttf", "Tahoma Bold.ttf", "", ""]),
            ("Comic Sans MS", ["Comic Sans MS.ttf", "Comic Sans MS Bold.ttf", "", ""]),
        ]
    } else {
        vec![
            ("Carlito", ["Carlito-Regular.ttf", "Carlito-Bold.ttf", "Carlito-Italic.ttf", "Carlito-BoldItalic.ttf"]),
            (
                "Liberation Sans",
                ["LiberationSans-Regular.ttf", "LiberationSans-Bold.ttf", "LiberationSans-Italic.ttf", "LiberationSans-BoldItalic.ttf"],
            ),
            (
                "Liberation Serif",
                ["LiberationSerif-Regular.ttf", "LiberationSerif-Bold.ttf", "LiberationSerif-Italic.ttf", "LiberationSerif-BoldItalic.ttf"],
            ),
            (
                "Liberation Mono",
                ["LiberationMono-Regular.ttf", "LiberationMono-Bold.ttf", "LiberationMono-Italic.ttf", "LiberationMono-BoldItalic.ttf"],
            ),
            ("DejaVu Sans", ["DejaVuSans.ttf", "DejaVuSans-Bold.ttf", "DejaVuSans-Oblique.ttf", "DejaVuSans-BoldOblique.ttf"]),
            ("DejaVu Serif", ["DejaVuSerif.ttf", "DejaVuSerif-Bold.ttf", "DejaVuSerif-Italic.ttf", "DejaVuSerif-BoldItalic.ttf"]),
            ("Noto Sans", ["NotoSans-Regular.ttf", "NotoSans-Bold.ttf", "NotoSans-Italic.ttf", "NotoSans-BoldItalic.ttf"]),
            ("Arial", ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"]),
            ("Times New Roman", ["times.ttf", "timesbd.ttf", "timesi.ttf", "timesbi.ttf"]),
            ("Courier New", ["cour.ttf", "courbd.ttf", "couri.ttf", "courbi.ttf"]),
        ]
    }
}

/// Some office fonts (Calibri, Cambria…) embed small black-and-white bitmap
/// strikes for screen sizes. egui treats those as colour glyphs and renders
/// them blank, so rename the bitmap tables away: the vector outlines are then
/// used at every size.
fn hide_bitmap_strikes(font: &mut [u8]) {
    if font.len() < 12 {
        return;
    }
    let num_tables = u16::from_be_bytes([font[4], font[5]]) as usize;
    for i in 0..num_tables {
        let at = 12 + i * 16;
        if at + 4 > font.len() {
            break;
        }
        let tag = &mut font[at..at + 4];
        if tag == b"EBDT" || tag == b"EBLC" || tag == b"EBSC" {
            tag[0] = b'x';
        }
    }
}

impl Fonts {
    pub fn discover(base: FontDefinitions) -> Self {
        let dirs = font_dirs();
        let find = |name: &str| -> Option<PathBuf> {
            if name.is_empty() {
                return None;
            }
            dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
        };
        let mut families = BTreeMap::new();
        for (fam, files) in candidates() {
            let ff = FamilyFiles { regular: find(files[0]), bold: find(files[1]), italic: find(files[2]), bold_italic: find(files[3]) };
            if ff.regular.is_some() {
                families.insert(fam.to_string(), ff);
            }
        }
        // Metric-compatible stand-ins so imported workbooks keep their layout.
        let mut aliases = BTreeMap::new();
        for (want, have) in [
            ("Calibri", "Carlito"),
            ("Arial", "Liberation Sans"),
            ("Helvetica", "Arial"),
            ("Helvetica", "Liberation Sans"),
            ("Times New Roman", "Liberation Serif"),
            ("Courier New", "Liberation Mono"),
            ("Aptos", "Calibri"),
            ("Aptos Narrow", "Calibri"),
            ("Calibri", "Arial"),
            ("Calibri", "DejaVu Sans"),
        ] {
            if !families.contains_key(want) && !aliases.contains_key(want) && families.contains_key(have) {
                aliases.insert(want.to_string(), have.to_string());
            }
        }
        let preferred = std::env::var("RXCEL_DEFAULT_FONT").ok();
        let default_family = preferred
            .iter()
            .map(String::as_str)
            .chain(["Calibri", "Aptos", "Carlito", "Arial", "Liberation Sans", "DejaVu Sans", "Noto Sans", "Segoe UI"])
            .find(|f| families.contains_key(*f))
            .map(|s| s.to_string())
            .unwrap_or_default();
        Fonts { families, aliases, default_family, defs: base, loaded: HashSet::new(), dirty: false }
    }

    /// Font names offered in the font box.
    pub fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.families.keys().cloned().collect();
        for a in self.aliases.keys() {
            if !v.contains(a) {
                v.push(a.clone());
            }
        }
        v.sort();
        v
    }

    fn resolve(&self, name: Option<&str>) -> Option<String> {
        let n = name.filter(|n| !n.is_empty()).unwrap_or(&self.default_family);
        if self.families.contains_key(n) {
            return Some(n.to_string());
        }
        if let Some(a) = self.aliases.get(n) {
            return Some(a.clone());
        }
        if self.families.contains_key(&self.default_family) {
            return Some(self.default_family.clone());
        }
        None
    }

    /// FontId for a cell's font. Loads the font on first use (shown from the next frame).
    pub fn font_id(&mut self, name: Option<&str>, bold: bool, italic: bool, size: f32) -> FontId {
        let Some(fam) = self.resolve(name) else { return FontId::proportional(size) };
        let key = format!("{fam}|{}{}", if bold { "b" } else { "" }, if italic { "i" } else { "" });
        if self.loaded.contains(&key) {
            return FontId::new(size, FontFamily::Name(key.into()));
        }
        let files = &self.families[&fam];
        let path = match (bold, italic) {
            (true, true) => files.bold_italic.as_ref().or(files.bold.as_ref()),
            (true, false) => files.bold.as_ref(),
            (false, true) => files.italic.as_ref(),
            _ => None,
        }
        .or(files.regular.as_ref())
        .cloned();
        if let Some(mut bytes) = path.and_then(|p| std::fs::read(p).ok()) {
            hide_bitmap_strikes(&mut bytes);
            self.defs.font_data.insert(key.clone(), Arc::new(FontData::from_owned(bytes)));
            let mut chain = vec![key.clone()];
            // Fall back to the UI fonts for symbols/emoji the cell font lacks.
            chain.extend(self.defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
            self.defs.families.insert(FontFamily::Name(key.clone().into()), chain);
            self.dirty = true;
            self.loaded.insert(key);
        } else {
            // Unreadable file: remember, and keep using the default UI font.
            self.families.remove(&fam);
        }
        FontId::proportional(size)
    }

    /// Apply newly loaded fonts (call once per frame).
    pub fn flush(&mut self, ctx: &egui::Context) {
        if self.dirty {
            self.dirty = false;
            ctx.set_fonts(self.defs.clone());
            ctx.request_repaint();
        }
    }
}
