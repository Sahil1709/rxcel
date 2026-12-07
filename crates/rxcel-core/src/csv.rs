//! Lossless CSV.
//!
//! Opening and saving an untouched file reproduces it byte-for-byte:
//! same encoding (and BOM), delimiter, line endings, quoting, ragged rows and
//! trailing newline. Edited cells are written back exactly as typed. Nothing
//! is ever converted: `true` stays `true`, `007` stays `007`, `1/2` stays
//! `1/2`, `Año` stays `Año`.

use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8};

use crate::sheet::{PackedRow, Sheet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnding {
    Lf,
    CrLf,
    Cr,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
            LineEnding::Cr => "\r",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LineEnding::Lf => "LF",
            LineEnding::CrLf => "CRLF",
            LineEnding::Cr => "CR",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CsvDialect {
    pub delimiter: u8,
    pub line_ending: LineEnding,
    pub encoding: &'static Encoding,
    pub bom: bool,
    pub trailing_newline: bool,
    /// Every field in the source was quoted, so new fields are quoted too.
    pub quote_all: bool,
}

impl Default for CsvDialect {
    /// Dialect for brand-new files: UTF-8, comma, LF, minimal quoting.
    fn default() -> Self {
        Self { delimiter: b',', line_ending: LineEnding::Lf, encoding: UTF_8, bom: false, trailing_newline: true, quote_all: false }
    }
}

impl CsvDialect {
    pub fn tsv() -> Self {
        Self { delimiter: b'\t', ..Self::default() }
    }

    pub fn describe(&self) -> String {
        let delim = match self.delimiter {
            b',' => "comma".to_string(),
            b';' => "semicolon".to_string(),
            b'\t' => "tab".to_string(),
            b'|' => "pipe".to_string(),
            d => format!("'{}'", d as char),
        };
        format!("{}{} · {} · {}", self.encoding.name(), if self.bom { " BOM" } else { "" }, delim, self.line_ending.label())
    }
}

#[derive(Debug, Default)]
pub struct ReadReport {
    /// Bytes that were not valid in the detected encoding (replaced with U+FFFD).
    pub had_decode_errors: bool,
    /// The file mixed line endings; saving will normalise to the first one seen.
    pub mixed_line_endings: bool,
}

// ------------------------------------------------------------------ decoding

/// Decode bytes, honouring a BOM, else UTF-8 if valid, else a detected legacy
/// encoding (e.g. Windows-1252 / ISO-8859-1 for older Spanish files).
pub fn decode(bytes: &[u8]) -> (String, &'static Encoding, bool, bool) {
    if let Some((enc, bom_len)) = Encoding::for_bom(bytes) {
        let (text, had_errors) = enc.decode_without_bom_handling(&bytes[bom_len..]);
        return (text.into_owned(), enc, true, had_errors);
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return (s.to_string(), UTF_8, false, false);
    }
    let mut det = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    det.feed(bytes, true);
    let enc = det.guess(None, chardetng::Utf8Detection::Deny);
    let (text, had_errors) = enc.decode_without_bom_handling(bytes);
    (text.into_owned(), enc, false, had_errors)
}

/// Like [`decode`] but takes ownership, so valid UTF-8 (the common case) is
/// used in place without copying the whole file.
pub fn decode_owned(mut bytes: Vec<u8>) -> (String, &'static Encoding, bool, bool) {
    let has_utf8_bom = bytes.starts_with(b"\xEF\xBB\xBF");
    if Encoding::for_bom(&bytes).is_none() || has_utf8_bom {
        if has_utf8_bom {
            bytes.drain(..3);
        }
        return match String::from_utf8(bytes) {
            Ok(s) => (s, UTF_8, has_utf8_bom, false),
            Err(e) => {
                let mut b = e.into_bytes();
                if has_utf8_bom {
                    // Invalid UTF-8 after a UTF-8 BOM: decode lossily as UTF-8.
                    let s = String::from_utf8_lossy(&b).into_owned();
                    return (s, UTF_8, true, true);
                }
                let r = decode(&b);
                b.clear();
                r
            }
        };
    }
    decode(&bytes)
}

/// Encode text in the dialect's encoding. Returns `None` if some characters
/// can't be represented (e.g. emoji in a Windows-1252 file).
pub fn encode(text: &str, enc: &'static Encoding, bom: bool) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() + 3);
    if enc == UTF_8 {
        if bom {
            out.extend_from_slice(b"\xEF\xBB\xBF");
        }
        out.extend_from_slice(text.as_bytes());
    } else if enc == UTF_16LE || enc == UTF_16BE {
        let le = enc == UTF_16LE;
        if bom {
            out.extend_from_slice(if le { b"\xFF\xFE" } else { b"\xFE\xFF" });
        }
        for u in text.encode_utf16() {
            out.extend_from_slice(&if le { u.to_le_bytes() } else { u.to_be_bytes() });
        }
    } else {
        let (bytes, _, had_errors) = enc.encode(text);
        if had_errors {
            return None;
        }
        out.extend_from_slice(&bytes);
    }
    Some(out)
}

// ------------------------------------------------------------------ dialect

fn detect_delimiter(text: &str, hint: Option<u8>) -> u8 {
    if let Some(h) = hint {
        return h;
    }
    let candidates = [b',', b';', b'\t', b'|'];
    let sample_lines: Vec<&str> = text.lines().take(50).filter(|l| !l.is_empty()).collect();
    if sample_lines.is_empty() {
        return b',';
    }
    let mut best = (b',', 0usize, 0usize); // (delim, consistent lines, total count)
    for &d in &candidates {
        let counts: Vec<usize> = sample_lines.iter().map(|l| count_outside_quotes(l, d)).collect();
        let first = counts[0];
        if first == 0 {
            continue;
        }
        let consistent = counts.iter().filter(|&&c| c == first).count();
        let total: usize = counts.iter().sum();
        if (consistent, total) > (best.1, best.2) {
            best = (d, consistent, total);
        }
    }
    best.0
}

fn count_outside_quotes(line: &str, d: u8) -> usize {
    let mut in_q = false;
    let mut n = 0;
    for b in line.bytes() {
        if b == b'"' {
            in_q = !in_q;
        } else if b == d && !in_q {
            n += 1;
        }
    }
    n
}

fn detect_line_ending(text: &str) -> (LineEnding, bool) {
    let b = text.as_bytes();
    let mut first = None;
    let mut mixed = false;
    let mut i = 0;
    while i < b.len() {
        let le = match b[i] {
            b'\r' if b.get(i + 1) == Some(&b'\n') => {
                i += 1;
                Some(LineEnding::CrLf)
            }
            b'\r' => Some(LineEnding::Cr),
            b'\n' => Some(LineEnding::Lf),
            _ => None,
        };
        if let Some(le) = le {
            match first {
                None => first = Some(le),
                Some(f) if f != le => {
                    mixed = true;
                    break;
                }
                _ => {}
            }
        }
        i += 1;
    }
    (first.unwrap_or(if cfg!(windows) { LineEnding::CrLf } else { LineEnding::Lf }), mixed)
}

// ------------------------------------------------------------------ parsing

/// Parse already-decoded text. Returns packed rows, whether every field was quoted,
/// and whether the text ended with a line break.
///
/// Fields are encoded straight into a reusable row buffer, so the only
/// allocation per row is the final packed row itself.
pub fn parse_text(text: &str, delimiter: u8) -> (Vec<PackedRow>, bool, bool) {
    let b = text.as_bytes();
    let mut rows: Vec<PackedRow> = Vec::with_capacity(b.iter().filter(|&&c| c == b'\n').count() + 1);
    let mut row_buf: Vec<u8> = Vec::with_capacity(256);
    let mut tmp = String::new();
    let mut i = 0;
    let mut any_field = false;
    let mut all_quoted = true;
    let mut in_row = false;

    while i < b.len() {
        if b[i] == b'"' {
            // Quoted field: unescape "" into tmp.
            i += 1;
            tmp.clear();
            let mut seg_start = i;
            loop {
                if i >= b.len() {
                    tmp.push_str(&text[seg_start..i]);
                    break;
                }
                if b[i] == b'"' {
                    tmp.push_str(&text[seg_start..i]);
                    if b.get(i + 1) == Some(&b'"') {
                        tmp.push('"');
                        i += 2;
                        seg_start = i;
                        continue;
                    }
                    i += 1;
                    // Tolerate junk after a closing quote (`"a"b`): keep it verbatim.
                    let junk_start = i;
                    while i < b.len() && b[i] != delimiter && b[i] != b'\n' && b[i] != b'\r' {
                        i += 1;
                    }
                    tmp.push_str(&text[junk_start..i]);
                    break;
                }
                i += 1;
            }
            PackedRow::push_field(&mut row_buf, &tmp, true);
        } else {
            let start = i;
            while i < b.len() {
                let c = b[i];
                if c == delimiter || c == b'\n' || c == b'\r' {
                    break;
                }
                i += 1;
            }
            PackedRow::push_field(&mut row_buf, &text[start..i], false);
            all_quoted = false;
        }
        any_field = true;
        in_row = true;

        if i >= b.len() {
            break;
        }
        if b[i] == delimiter {
            i += 1;
            if i >= b.len() || b[i] == b'\n' || b[i] == b'\r' {
                // Trailing delimiter: an empty last field.
                PackedRow::push_field(&mut row_buf, "", false);
                all_quoted = false;
            } else {
                continue;
            }
        }
        if i < b.len() && (b[i] == b'\r' || b[i] == b'\n') {
            if b[i] == b'\r' && b.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            i += 1;
            rows.push(PackedRow::from_encoded(&row_buf));
            row_buf.clear();
            in_row = false;
            // Blank lines become empty rows.
            while i < b.len() && (b[i] == b'\r' || b[i] == b'\n') {
                if b[i] == b'\r' && b.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
                i += 1;
                rows.push(PackedRow::default());
            }
        }
    }
    if in_row {
        rows.push(PackedRow::from_encoded(&row_buf));
    }
    let trailing_newline = text.ends_with('\n') || text.ends_with('\r');
    rows.shrink_to_fit();
    (rows, any_field && all_quoted, trailing_newline)
}

/// Read CSV/TSV bytes into a sheet. `delimiter_hint` overrides detection
/// (pass `Some(b'\t')` for `.tsv`).
pub fn read(bytes: &[u8], sheet_name: &str, delimiter_hint: Option<u8>) -> (Sheet, CsvDialect, ReadReport) {
    read_decoded(decode(bytes), sheet_name, delimiter_hint)
}

/// Same as [`read`], taking ownership of the bytes to avoid copying big files.
pub fn read_owned(bytes: Vec<u8>, sheet_name: &str, delimiter_hint: Option<u8>) -> (Sheet, CsvDialect, ReadReport) {
    read_decoded(decode_owned(bytes), sheet_name, delimiter_hint)
}

fn read_decoded(
    (text, encoding, bom, had_decode_errors): (String, &'static Encoding, bool, bool),
    sheet_name: &str,
    delimiter_hint: Option<u8>,
) -> (Sheet, CsvDialect, ReadReport) {
    let delimiter = detect_delimiter(&text, delimiter_hint);
    let (line_ending, mixed) = detect_line_ending(&text);
    let (rows, quote_all, trailing_newline) = parse_text(&text, delimiter);
    let dialect = CsvDialect { delimiter, line_ending, encoding, bom, trailing_newline, quote_all };
    (Sheet::from_rows(sheet_name, rows), dialect, ReadReport { had_decode_errors, mixed_line_endings: mixed })
}

// ------------------------------------------------------------------ writing

fn needs_quotes(s: &str, delimiter: u8) -> bool {
    s.bytes().any(|b| b == delimiter || b == b'"' || b == b'\n' || b == b'\r')
}

/// Serialise rows to text (not yet encoded).
pub fn write_text(rows: &[PackedRow], d: &CsvDialect) -> String {
    let mut out = String::with_capacity(rows.iter().map(|r| r.heap_bytes() + 2).sum());
    let eol = d.line_ending.as_str();
    let delim = d.delimiter as char;
    for (ri, row) in rows.iter().enumerate() {
        if ri > 0 {
            out.push_str(eol);
        }
        for (fi, (s, quoted)) in row.iter().enumerate() {
            if fi > 0 {
                out.push(delim);
            }
            if quoted || d.quote_all || needs_quotes(s, d.delimiter) {
                out.push('"');
                out.push_str(&s.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(s);
            }
        }
    }
    if d.trailing_newline && !rows.is_empty() {
        out.push_str(eol);
    }
    out
}

/// Serialise and encode. If the original encoding can't represent the new
/// content, falls back to UTF-8 with a BOM and says so (never silently mangles).
pub fn write(sheet: &Sheet, d: &CsvDialect) -> (Vec<u8>, Option<CsvDialect>) {
    let text = write_text(sheet.rows(), d);
    match encode(&text, d.encoding, d.bom) {
        Some(bytes) => (bytes, None),
        None => {
            let nd = CsvDialect { encoding: UTF_8, bom: true, ..d.clone() };
            (encode(&text, UTF_8, true).expect("utf-8 always encodes"), Some(nd))
        }
    }
}

/// Parse clipboard text (tab-separated, as other spreadsheets put it there).
pub fn parse_clipboard(text: &str) -> Vec<Vec<String>> {
    let delimiter = b'\t';
    let trimmed = text.strip_suffix("\r\n").or_else(|| text.strip_suffix('\n')).unwrap_or(text);
    let (rows, _, _) = parse_text(trimmed, delimiter);
    rows.iter().map(|r| r.iter().map(|(s, _)| s.to_string()).collect()).collect()
}

/// Build clipboard text (TSV, quoting fields with tabs/newlines/quotes).
pub fn to_clipboard(block: &[Vec<String>]) -> String {
    let mut out = String::new();
    for row in block {
        let line: Vec<String> =
            row.iter().map(|s| if needs_quotes(s, b'\t') { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.clone() }).collect();
        out.push_str(&line.join("\t"));
        out.push_str(if cfg!(windows) { "\r\n" } else { "\n" });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::CellPos;

    fn roundtrip(bytes: &[u8]) {
        let (sheet, d, _) = read(bytes, "t", None);
        let (out, fallback) = write(&sheet, &d);
        assert!(fallback.is_none());
        assert_eq!(String::from_utf8_lossy(&out), String::from_utf8_lossy(bytes));
        assert_eq!(out, bytes, "byte-identical roundtrip");
    }

    #[test]
    fn untouched_files_roundtrip_byte_for_byte() {
        roundtrip(b"id,name,active\n1,Jos\xC3\xA9,true\n2,Ana,false\n");
        roundtrip(b"id;nombre;fecha\r\n007;Pe\xC3\xB1a;3/4/5\r\n");
        roundtrip(b"a,b\n1,2");
        roundtrip(b"\"quoted\",plain,\"with \"\"quote\"\"\"\n\"multi\nline\",x,\n");
        roundtrip(b"a,b,c\n1\n\n4,5,6,7\n");
        roundtrip(b"\"a\",\"b\"\n\"1\",\"2\"\n");
        roundtrip(b"\xEF\xBB\xBFname,city\nMar\xC3\xADa,M\xC3\xA1laga\n");
        roundtrip(b"x\ty\n1\t2\n");
        roundtrip(b"SEPT1,MARCH1,1E5,0012,4111111111111111,=1+1\n");
    }

    #[test]
    fn latin1_spanish_file_is_read_and_saved_back_in_latin1() {
        // "Año,Señor\nPeña,Ñandú\n" in Windows-1252
        let bytes = b"A\xF1o,Se\xF1or\nPe\xF1a,\xD1and\xFA\n";
        let (sheet, d, rep) = read(bytes, "t", None);
        assert!(!rep.had_decode_errors);
        assert_eq!(sheet.raw(CellPos::new(0, 0)), "Año");
        assert_eq!(sheet.raw(CellPos::new(1, 1)), "Ñandú");
        let (out, fallback) = write(&sheet, &d);
        assert!(fallback.is_none());
        assert_eq!(out, bytes);
    }

    #[test]
    fn utf16_with_bom() {
        let text = "a,ñ\r\n1,2\r\n";
        let mut bytes = vec![0xFF, 0xFE];
        for u in text.encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        roundtrip(&bytes);
    }

    #[test]
    fn unrepresentable_chars_fall_back_to_utf8() {
        let (mut sheet, d, _) = read(b"A\xF1o\n", "t", None);
        sheet.set_raw(CellPos::new(0, 0), "emoji 😀");
        let (out, fallback) = write(&sheet, &d);
        assert!(fallback.is_some());
        assert!(String::from_utf8(out[3..].to_vec()).unwrap().contains('😀'));
    }

    #[test]
    fn edits_change_only_the_edited_cell() {
        let src = b"id,flag,date\n1,true,2024-01-05\n2,false,05/01/2024\n";
        let (mut sheet, d, _) = read(src, "t", None);
        sheet.set_raw(CellPos::new(1, 0), "10");
        let (out, _) = write(&sheet, &d);
        assert_eq!(out, b"id,flag,date\n10,true,2024-01-05\n2,false,05/01/2024\n");
    }

    #[test]
    fn delimiter_detection() {
        let (_, d, _) = read(b"a;b;c\n1;2,5;3\n", "t", None);
        assert_eq!(d.delimiter, b';');
        let (_, d, _) = read(b"a\tb\n1\t2\n", "t", None);
        assert_eq!(d.delimiter, b'\t');
    }

    #[test]
    fn clipboard() {
        let block = parse_clipboard("a\tb\r\n1\t\"x\ty\"\r\n");
        assert_eq!(block, vec![vec!["a".to_string(), "b".into()], vec!["1".into(), "x\ty".into()]]);
        assert_eq!(parse_clipboard(&to_clipboard(&block)), block);
    }
}
