//! Computed values and the *read-only* interpretation of cell text.
//!
//! The golden rule of rxcel: interpretation never writes back. `"true"` is
//! treated as a boolean by formulas but stays `true` on disk; `"007"` is the
//! number 7 to `SUM` but stays `007` in the cell.

use std::cmp::Ordering;
use std::fmt;

use crate::date;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    Null,
    Div0,
    Value,
    Ref,
    Name,
    Num,
    NA,
    /// Circular reference (Excel silently shows 0; we say what happened).
    Circ,
    /// The formula text could not be parsed.
    Parse,
    /// Dependency chain too deep to evaluate.
    Calc,
}

impl ErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::Null => "#NULL!",
            ErrorKind::Div0 => "#DIV/0!",
            ErrorKind::Value => "#VALUE!",
            ErrorKind::Ref => "#REF!",
            ErrorKind::Name => "#NAME?",
            ErrorKind::Num => "#NUM!",
            ErrorKind::NA => "#N/A",
            ErrorKind::Circ => "#CIRC!",
            ErrorKind::Parse => "#ERROR!",
            ErrorKind::Calc => "#CALC!",
        }
    }

    pub const ALL: [ErrorKind; 10] = [
        ErrorKind::Null,
        ErrorKind::Div0,
        ErrorKind::Value,
        ErrorKind::Ref,
        ErrorKind::Name,
        ErrorKind::Num,
        ErrorKind::NA,
        ErrorKind::Circ,
        ErrorKind::Parse,
        ErrorKind::Calc,
    ];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.as_str().eq_ignore_ascii_case(s))
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Value {
    #[default]
    Empty,
    Number(f64),
    /// A number that came from a date function; behaves like a number in
    /// arithmetic but displays as ISO-8601.
    Date(f64),
    Text(String),
    Bool(bool),
    Error(ErrorKind),
}

impl Value {
    pub fn text(s: impl Into<String>) -> Self {
        Value::Text(s.into())
    }

    pub fn is_error(&self) -> bool {
        matches!(self, Value::Error(_))
    }

    /// Text shown in a cell for a computed value.
    pub fn display(&self) -> String {
        match self {
            Value::Empty => String::new(),
            Value::Number(n) => format_number(*n),
            Value::Date(n) => date::format_serial(*n),
            Value::Text(s) => s.clone(),
            Value::Bool(true) => "TRUE".into(),
            Value::Bool(false) => "FALSE".into(),
            Value::Error(e) => e.as_str().into(),
        }
    }

    /// Coerce for arithmetic. Text is accepted if it is a number or ISO date.
    pub fn to_number(&self) -> Result<f64, ErrorKind> {
        match self {
            Value::Empty => Ok(0.0),
            Value::Number(n) | Value::Date(n) => Ok(*n),
            Value::Bool(b) => Ok(*b as u8 as f64),
            Value::Text(s) => parse_number(s).or_else(|| date::parse_iso(s)).ok_or(ErrorKind::Value),
            Value::Error(e) => Err(*e),
        }
    }

    pub fn to_text(&self) -> Result<String, ErrorKind> {
        match self {
            Value::Error(e) => Err(*e),
            v => Ok(v.display()),
        }
    }

    pub fn to_bool(&self) -> Result<bool, ErrorKind> {
        match self {
            Value::Empty => Ok(false),
            Value::Number(n) | Value::Date(n) => Ok(*n != 0.0),
            Value::Bool(b) => Ok(*b),
            Value::Text(s) => match s.to_ascii_uppercase().as_str() {
                "TRUE" => Ok(true),
                "FALSE" => Ok(false),
                _ => Err(ErrorKind::Value),
            },
            Value::Error(e) => Err(*e),
        }
    }

    /// Sort/compare rank across types, matching spreadsheet conventions:
    /// numbers < text < booleans < errors < blanks.
    fn type_rank(&self) -> u8 {
        match self {
            Value::Number(_) | Value::Date(_) => 0,
            Value::Text(_) => 1,
            Value::Bool(_) => 2,
            Value::Error(_) => 3,
            Value::Empty => 4,
        }
    }
}

/// Total order used by `=`, `<`, sorting and lookups. Text compares
/// case-insensitively, as spreadsheet users expect.
pub fn compare(a: &Value, b: &Value) -> Ordering {
    // Blank compares as 0 against numbers and "" against text.
    match (a, b) {
        (Value::Empty, Value::Number(_) | Value::Date(_)) => return compare(&Value::Number(0.0), b),
        (Value::Number(_) | Value::Date(_), Value::Empty) => return compare(a, &Value::Number(0.0)),
        (Value::Empty, Value::Text(_)) => return compare(&Value::Text(String::new()), b),
        (Value::Text(_), Value::Empty) => return compare(a, &Value::Text(String::new())),
        (Value::Empty, Value::Bool(_)) => return compare(&Value::Bool(false), b),
        (Value::Bool(_), Value::Empty) => return compare(a, &Value::Bool(false)),
        _ => {}
    }
    match (a, b) {
        (Value::Number(x) | Value::Date(x), Value::Number(y) | Value::Date(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (Value::Text(x), Value::Text(y)) => compare_text(x, y),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        _ => a.type_rank().cmp(&b.type_rank()),
    }
}

pub fn compare_text(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().flat_map(char::to_lowercase);
    let mut bi = b.chars().flat_map(char::to_lowercase);
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x != y => return x.cmp(&y),
            _ => {}
        }
    }
}

/// Strict number recognition: `12`, `-3.5`, `1e6`, `.5`, `50%`, `1,234.5`.
/// Rejects `inf`, `NaN`, hex, dates, and anything ambiguous.
pub fn parse_number(s: &str) -> Option<f64> {
    let t = s.trim_matches(|c| c == ' ' || c == '\t');
    if t.is_empty() {
        return None;
    }
    let (t, pct) = match t.strip_suffix('%') {
        Some(rest) => (rest.trim_end(), true),
        None => (t, false),
    };
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    if body.is_empty() {
        return None;
    }
    let bytes = body.as_bytes();
    let mut i = 0;
    let mut int_digits = 0;
    let mut grouped = false;
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b',') {
        if bytes[i] == b',' {
            grouped = true;
        } else {
            int_digits += 1;
        }
        i += 1;
    }
    if grouped && !valid_grouping(&body[..i]) {
        return None;
    }
    let mut frac_digits = 0;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            frac_digits += 1;
            i += 1;
        }
    }
    if int_digits + frac_digits == 0 {
        return None;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let exp_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_start {
            return None;
        }
    }
    if i != bytes.len() {
        return None;
    }
    let cleaned: String = t.chars().filter(|&c| c != ',').collect();
    let n: f64 = cleaned.parse().ok()?;
    if !n.is_finite() {
        return None;
    }
    Some(if pct { n / 100.0 } else { n })
}

fn valid_grouping(int_part: &str) -> bool {
    let groups: Vec<&str> = int_part.split(',').collect();
    !groups[0].is_empty() && groups[0].len() <= 3 && groups[1..].iter().all(|g| g.len() == 3)
}

/// How a *literal* (non-formula) cell is seen by formulas.
pub fn interpret_literal(raw: &str) -> Value {
    if raw.is_empty() {
        return Value::Empty;
    }
    if let Some(n) = parse_number(raw) {
        return Value::Number(n);
    }
    if raw.eq_ignore_ascii_case("true") {
        return Value::Bool(true);
    }
    if raw.eq_ignore_ascii_case("false") {
        return Value::Bool(false);
    }
    Value::Text(raw.to_string())
}

/// Spreadsheet "General" number format: up to 15 significant digits, no
/// float noise (`0.1+0.2` shows `0.3`), scientific for very large/small.
pub fn format_number(n: f64) -> String {
    if n == 0.0 {
        return "0".into();
    }
    if !n.is_finite() {
        return ErrorKind::Num.as_str().into();
    }
    let abs = n.abs();
    if !(1e-9..1e15).contains(&abs) {
        let s = format!("{:.14E}", n);
        let (mant, exp) = s.split_once('E').unwrap();
        let mant = trim_zeros(mant);
        let exp: i32 = exp.parse().unwrap();
        return format!("{mant}E{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    let magnitude = abs.log10().floor() as i32;
    let decimals = (14 - magnitude).clamp(0, 20) as usize;
    let s = format!("{:.*}", decimals, n);
    let s = trim_zeros(&s);
    if s == "-0" {
        "0".into()
    } else {
        s
    }
}

fn trim_zeros(s: &str) -> String {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s.to_string()
    }
}

/// Is `raw` a number written in canonical form (so it can be stored as a
/// numeric value in xlsx without changing how it looks)? `007`, `1.50`,
/// `1,000` and 16+ digit IDs are *not* canonical and stay text.
pub fn is_canonical_number(raw: &str) -> Option<f64> {
    let n = parse_number(raw)?;
    if raw.contains(['%', ',', '+', 'e', 'E', ' ']) {
        return None;
    }
    let digits = raw.bytes().filter(u8::is_ascii_digit).count();
    if digits > 15 {
        return None;
    }
    (format_number(n) == raw).then_some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_parsing_is_strict() {
        assert_eq!(parse_number("12"), Some(12.0));
        assert_eq!(parse_number("-3.5"), Some(-3.5));
        assert_eq!(parse_number(".5"), Some(0.5));
        assert_eq!(parse_number("1e3"), Some(1000.0));
        assert_eq!(parse_number("50%"), Some(0.5));
        assert_eq!(parse_number("1,234.5"), Some(1234.5));
        assert_eq!(parse_number("1,23"), None);
        for bad in ["inf", "NaN", "infinity", "0x10", "1/2", "SEPT1", "1-2", "", "-", "e5", "1e", "1.2.3"] {
            assert_eq!(parse_number(bad), None, "{bad}");
        }
    }

    #[test]
    fn literal_interpretation() {
        assert_eq!(interpret_literal("true"), Value::Bool(true));
        assert_eq!(interpret_literal("007"), Value::Number(7.0));
        assert_eq!(interpret_literal("1/2"), Value::text("1/2"));
        assert_eq!(interpret_literal("Año"), Value::text("Año"));
    }

    #[test]
    fn general_format() {
        assert_eq!(format_number(0.1 + 0.2), "0.3");
        assert_eq!(format_number(1.0 / 3.0), "0.333333333333333");
        assert_eq!(format_number(42.0), "42");
        assert_eq!(format_number(-2.5), "-2.5");
        assert_eq!(format_number(1e20), "1E+20");
        assert_eq!(format_number(123456789012.0), "123456789012");
    }

    #[test]
    fn canonical_numbers() {
        assert_eq!(is_canonical_number("42"), Some(42.0));
        assert_eq!(is_canonical_number("3.25"), Some(3.25));
        assert_eq!(is_canonical_number("007"), None);
        assert_eq!(is_canonical_number("1.50"), None);
        assert_eq!(is_canonical_number("4111111111111111"), None);
    }

    #[test]
    fn ordering() {
        assert_eq!(compare(&Value::text("apple"), &Value::text("Banana")), Ordering::Less);
        assert_eq!(compare(&Value::Number(5.0), &Value::text("a")), Ordering::Less);
        assert_eq!(compare(&Value::text("ABC"), &Value::text("abc")), Ordering::Equal);
    }
}
