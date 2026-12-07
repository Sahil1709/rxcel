//! Open/save by file extension, with atomic writes.

use std::path::Path;

use crate::csv::{self, CsvDialect};
use crate::workbook::Workbook;
use crate::xlsx;

#[derive(Clone, Debug, PartialEq)]
pub enum FileFormat {
    Csv(CsvDialect),
    Xlsx,
}

impl FileFormat {
    pub fn describe(&self) -> String {
        match self {
            FileFormat::Csv(d) => format!("CSV · {}", d.describe()),
            FileFormat::Xlsx => "Excel Workbook (.xlsx)".into(),
        }
    }

    /// Format to use when saving to `path` (keeps the CSV dialect if we already have one).
    pub fn for_save_path(path: &Path, current: Option<&FileFormat>) -> FileFormat {
        match ext(path).as_str() {
            "xlsx" | "xlsm" => FileFormat::Xlsx,
            "tsv" | "tab" => match current {
                Some(FileFormat::Csv(d)) if d.delimiter == b'\t' => FileFormat::Csv(d.clone()),
                _ => FileFormat::Csv(CsvDialect::tsv()),
            },
            _ => match current {
                Some(FileFormat::Csv(d)) => FileFormat::Csv(d.clone()),
                _ => FileFormat::Csv(CsvDialect::default()),
            },
        }
    }
}

pub struct Opened {
    pub workbook: Workbook,
    pub format: FileFormat,
    /// Things the user should know (encoding problems, read-only formats…).
    pub notes: Vec<String>,
}

pub struct Saved {
    /// The format actually used (may differ, e.g. encoding fallback).
    pub format: FileFormat,
    pub notes: Vec<String>,
}

fn ext(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

fn sheet_name_for(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Sheet1");
    let clean: String = stem.chars().filter(|c| !"[]:*?/\\".contains(*c)).take(31).collect();
    if clean.trim().is_empty() {
        "Sheet1".into()
    } else {
        clean
    }
}

pub fn open(path: &Path) -> Result<Opened, String> {
    match ext(path).as_str() {
        "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => {
            let workbook = xlsx::read(path)?;
            let mut notes = Vec::new();
            if ext(path) != "xlsx" && ext(path) != "xlsm" {
                notes.push("This file type is opened read-only; Save will create an .xlsx copy.".into());
            }
            Ok(Opened { workbook, format: FileFormat::Xlsx, notes })
        }
        e => {
            let bytes = std::fs::read(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
            let hint = matches!(e, "tsv" | "tab").then_some(b'\t');
            let (sheet, dialect, report) = csv::read_owned(bytes, &sheet_name_for(path), hint);
            let mut notes = Vec::new();
            if report.had_decode_errors {
                notes.push(format!(
                    "Some bytes weren't valid {} and were shown as �. Saving will write those characters as �.",
                    dialect.encoding.name()
                ));
            }
            if report.mixed_line_endings {
                notes.push(format!("The file mixes line endings; saving will use {} throughout.", dialect.line_ending.label()));
            }
            Ok(Opened { workbook: Workbook::from_sheets(vec![sheet]), format: FileFormat::Csv(dialect), notes })
        }
    }
}

/// Write bytes to a temp file next to `path`, then rename over it, so a crash
/// or full disk never leaves a half-written file behind.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(".{name}.rxcel-tmp"));
    std::fs::write(&tmp, bytes).map_err(|e| format!("Couldn't write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Couldn't replace {}: {e}", path.display())
    })
}

/// Save. CSV writes `active_sheet` only (CSV has one sheet).
pub fn save(wb: &Workbook, active_sheet: usize, path: &Path, format: &FileFormat) -> Result<Saved, String> {
    match format {
        FileFormat::Xlsx => {
            let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("book.xlsx");
            let tmp = dir.join(format!(".{name}.rxcel-tmp.xlsx"));
            xlsx::write(wb, &tmp)?;
            std::fs::rename(&tmp, path).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                format!("Couldn't replace {}: {e}", path.display())
            })?;
            Ok(Saved { format: FileFormat::Xlsx, notes: Vec::new() })
        }
        FileFormat::Csv(d) => {
            let (bytes, fallback) = csv::write(wb.sheet(active_sheet), d);
            write_atomic(path, &bytes)?;
            let mut notes = Vec::new();
            if wb.sheets().iter().any(|s| s.fmt.has_formatting()) {
                notes.push("CSV files can't store formatting, tables or filters, so only the data was saved (exactly as typed). Save as .xlsx to keep the formatting.".into());
            }
            if wb.sheet_count() > 1 {
                notes.push(format!("CSV holds one sheet: saved \"{}\" only.", wb.sheet(active_sheet).name));
            }
            let format = match fallback {
                Some(nd) => {
                    notes.push(format!(
                        "Some characters can't be written in {}, so the file was saved as UTF-8 instead.",
                        d.encoding.name()
                    ));
                    FileFormat::Csv(nd)
                }
                None => format.clone(),
            };
            Ok(Saved { format, notes })
        }
    }
}
