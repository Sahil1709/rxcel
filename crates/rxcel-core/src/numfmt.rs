//! Number format codes (`#,##0.00`, `0%`, `$#,##0;[Red]-$#,##0`,
//! `yyyy-mm-dd`, `dddd, mmmm d, yyyy`, `h:mm AM/PM`, `@`…).
//!
//! Formats only change how a value is *shown*; the cell's text is never
//! rewritten.

use crate::date;
use crate::style::Rgb;
use crate::value::{format_number, Value};

#[derive(Clone, Debug, PartialEq)]
enum DTok {
    Lit(String),
    Year(usize),
    Month(usize),
    Minute(usize),
    Day(usize),
    Hour(usize),
    Second(usize),
    SubSecond(usize),
    AmPm { short: bool, lower: bool },
    ElapsedHours,
    ElapsedMinutes,
}

#[derive(Clone, Debug, PartialEq)]
struct NumberPart {
    prefix: String,
    suffix: String,
    int_zeros: usize,
    grouping: bool,
    min_dec: usize,
    max_dec: usize,
    has_point: bool,
    percent: u32,
    scale: u32,
    exponent: Option<(bool, usize)>,
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    General {
        prefix: String,
        suffix: String,
    },
    Number(NumberPart),
    Date(Vec<DTok>),
    /// Text section: literal pieces with `None` standing for `@`.
    Text(Vec<Option<String>>),
    Literal(String),
}

#[derive(Clone, Debug, PartialEq)]
struct Section {
    kind: Kind,
    color: Option<Rgb>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NumFormat {
    code: String,
    sections: Vec<Section>,
}

#[derive(Clone, Debug, PartialEq)]
enum Raw {
    Lit(String),
    Color(Rgb),
    General,
    Digit(char),
    Point,
    Comma,
    Percent,
    Exp(bool),
    Date(char, usize),
    AmPm { short: bool, lower: bool },
    At,
    Elapsed(char),
}

fn split_sections(code: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = code.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.last_mut().unwrap().push(c);
                for d in chars.by_ref() {
                    out.last_mut().unwrap().push(d);
                    if d == '"' {
                        break;
                    }
                }
            }
            '\\' => {
                out.last_mut().unwrap().push(c);
                if let Some(d) = chars.next() {
                    out.last_mut().unwrap().push(d);
                }
            }
            '[' => {
                out.last_mut().unwrap().push(c);
                for d in chars.by_ref() {
                    out.last_mut().unwrap().push(d);
                    if d == ']' {
                        break;
                    }
                }
            }
            ';' => out.push(String::new()),
            _ => out.last_mut().unwrap().push(c),
        }
    }
    out
}

fn color_named(name: &str) -> Option<Rgb> {
    Some(match name.to_ascii_lowercase().as_str() {
        "black" => Rgb(0, 0, 0),
        "blue" => Rgb(0, 0, 255),
        "cyan" => Rgb(0, 255, 255),
        "green" => Rgb(0, 128, 0),
        "magenta" => Rgb(255, 0, 255),
        "red" => Rgb(255, 0, 0),
        "white" => Rgb(255, 255, 255),
        "yellow" => Rgb(255, 255, 0),
        _ => return None,
    })
}

fn lex(section: &str) -> Vec<Raw> {
    let chars: Vec<char> = section.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let lit = |out: &mut Vec<Raw>, s: &str| out.push(Raw::Lit(s.to_string()));
    while i < chars.len() {
        let c = chars[i];
        let rest: String = chars[i..].iter().collect();
        let upper = rest.to_ascii_uppercase();
        match c {
            '"' => {
                let mut s = String::new();
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    s.push(chars[i]);
                    i += 1;
                }
                i += 1;
                out.push(Raw::Lit(s));
                continue;
            }
            '\\' => {
                if let Some(d) = chars.get(i + 1) {
                    out.push(Raw::Lit(d.to_string()));
                }
                i += 2;
                continue;
            }
            '_' => {
                lit(&mut out, " ");
                i += 2;
                continue;
            }
            '*' => {
                i += 2;
                continue;
            }
            '[' => {
                let end = chars[i..].iter().position(|&d| d == ']').map_or(chars.len(), |p| i + p);
                let inner: String = chars[i + 1..end.min(chars.len())].iter().collect();
                if let Some(col) = color_named(&inner) {
                    out.push(Raw::Color(col));
                } else if let Some(cur) = inner.strip_prefix('$') {
                    out.push(Raw::Lit(cur.split('-').next().unwrap_or("").to_string()));
                } else if inner.eq_ignore_ascii_case("h") || inner.eq_ignore_ascii_case("hh") {
                    out.push(Raw::Elapsed('h'));
                } else if inner.eq_ignore_ascii_case("m") || inner.eq_ignore_ascii_case("mm") {
                    out.push(Raw::Elapsed('m'));
                }
                // Conditions like [>100] and locale tags are ignored.
                i = end + 1;
                continue;
            }
            _ => {}
        }
        if upper.starts_with("GENERAL") {
            out.push(Raw::General);
            i += 7;
            continue;
        }
        if upper.starts_with("AM/PM") {
            out.push(Raw::AmPm { short: false, lower: rest.starts_with("am") });
            i += 5;
            continue;
        }
        if upper.starts_with("A/P") {
            out.push(Raw::AmPm { short: true, lower: rest.starts_with('a') });
            i += 3;
            continue;
        }
        match c {
            '0' | '#' | '?' => out.push(Raw::Digit(c)),
            '.' => out.push(Raw::Point),
            ',' => out.push(Raw::Comma),
            '%' => out.push(Raw::Percent),
            '@' => out.push(Raw::At),
            'E' | 'e' if matches!(chars.get(i + 1), Some('+') | Some('-')) => {
                out.push(Raw::Exp(chars[i + 1] == '+'));
                i += 2;
                continue;
            }
            'y' | 'Y' | 'm' | 'M' | 'd' | 'D' | 'h' | 'H' | 's' | 'S' => {
                let lc = c.to_ascii_lowercase();
                let mut n = 1;
                while i + n < chars.len() && chars[i + n].to_ascii_lowercase() == lc {
                    n += 1;
                }
                out.push(Raw::Date(lc, n));
                i += n;
                continue;
            }
            _ => out.push(Raw::Lit(c.to_string())),
        }
        i += 1;
    }
    out
}

fn build(raw: Vec<Raw>) -> Section {
    let mut color = None;
    let mut toks = Vec::new();
    for r in raw {
        match r {
            Raw::Color(c) => color = Some(c),
            other => toks.push(other),
        }
    }
    let has = |f: &dyn Fn(&Raw) -> bool| toks.iter().any(f);
    let is_date = has(&|t| matches!(t, Raw::Date(..) | Raw::AmPm { .. } | Raw::Elapsed(_)));
    let kind = if is_date {
        let mut d = Vec::new();
        let mut it = toks.iter().peekable();
        while let Some(t) = it.next() {
            let tok = match t {
                Raw::Date('y', n) => DTok::Year(*n),
                Raw::Date('m', n) => DTok::Month(*n),
                Raw::Date('d', n) => DTok::Day(*n),
                Raw::Date('h', n) => DTok::Hour(*n),
                Raw::Date('s', n) => {
                    // ".00" right after seconds = fractional seconds
                    if matches!(it.peek(), Some(Raw::Point)) {
                        it.next();
                        let mut k = 0;
                        while matches!(it.peek(), Some(Raw::Digit('0'))) {
                            it.next();
                            k += 1;
                        }
                        d.push(DTok::Second(*n));
                        d.push(DTok::SubSecond(k));
                        continue;
                    } else {
                        DTok::Second(*n)
                    }
                }
                Raw::AmPm { short, lower } => DTok::AmPm { short: *short, lower: *lower },
                Raw::Elapsed('h') => DTok::ElapsedHours,
                Raw::Elapsed(_) => DTok::ElapsedMinutes,
                Raw::Lit(s) => DTok::Lit(s.clone()),
                Raw::Point => DTok::Lit(".".into()),
                Raw::Comma => DTok::Lit(",".into()),
                Raw::Digit(c) => DTok::Lit(c.to_string()),
                Raw::Percent => DTok::Lit("%".into()),
                _ => DTok::Lit(String::new()),
            };
            d.push(tok);
        }
        // "m" means minutes right after hours or right before seconds.
        let idx: Vec<usize> = (0..d.len()).filter(|&k| !matches!(d[k], DTok::Lit(_))).collect();
        for (p, &k) in idx.iter().enumerate() {
            if let DTok::Month(n) = d[k] {
                let prev_hour = p > 0 && matches!(d[idx[p - 1]], DTok::Hour(_) | DTok::ElapsedHours);
                let next_sec = idx.get(p + 1).is_some_and(|&q| matches!(d[q], DTok::Second(_)));
                if n <= 2 && (prev_hour || next_sec) {
                    d[k] = DTok::Minute(n);
                }
            }
        }
        Kind::Date(d)
    } else if has(&|t| matches!(t, Raw::Digit(_))) {
        let first = toks.iter().position(|t| matches!(t, Raw::Digit(_) | Raw::Point)).unwrap_or(0);
        let last = toks.iter().rposition(|t| matches!(t, Raw::Digit(_) | Raw::Exp(_))).unwrap_or(0);
        let mut np = NumberPart {
            prefix: String::new(),
            suffix: String::new(),
            int_zeros: 0,
            grouping: false,
            min_dec: 0,
            max_dec: 0,
            has_point: false,
            percent: 0,
            scale: 0,
            exponent: None,
        };
        let lit_text = |t: &Raw| match t {
            Raw::Lit(s) => s.clone(),
            Raw::Percent => "%".into(),
            Raw::Comma => ",".into(),
            Raw::At => String::new(),
            _ => String::new(),
        };
        for t in &toks[..first] {
            np.prefix.push_str(&lit_text(t));
        }
        let mut after_point = false;
        let mut in_exp = false;
        let mut exp_digits = 0;
        for (k, t) in toks.iter().enumerate().take(last + 1).skip(first) {
            match t {
                Raw::Digit(c) if in_exp => {
                    let _ = c;
                    exp_digits += 1;
                }
                Raw::Digit(c) if after_point => {
                    np.max_dec += 1;
                    if *c == '0' {
                        np.min_dec = np.max_dec;
                    }
                }
                Raw::Digit('0') => np.int_zeros += 1,
                Raw::Digit(_) => {}
                Raw::Point => {
                    after_point = true;
                    np.has_point = true;
                }
                Raw::Comma
                    // A comma between digit placeholders turns on grouping.
                    if toks[k + 1..=last].iter().any(|t| matches!(t, Raw::Digit(_))) && !after_point => {
                        np.grouping = true;
                    }
                Raw::Exp(plus) => {
                    in_exp = true;
                    np.exponent = Some((*plus, 0));
                }
                Raw::Percent => np.percent += 1,
                _ => {}
            }
        }
        if let Some((plus, _)) = np.exponent {
            np.exponent = Some((plus, exp_digits.max(1)));
        }
        for t in &toks[last + 1..] {
            match t {
                // Trailing commas scale by 1000.
                Raw::Comma if np.suffix.is_empty() => np.scale += 1,
                Raw::Percent => {
                    np.percent += 1;
                    np.suffix.push('%');
                }
                other => np.suffix.push_str(&lit_text(other)),
            }
        }
        if np.percent > 0 && !np.suffix.contains('%') && !np.prefix.contains('%') {
            np.suffix.push('%');
        }
        Kind::Number(np)
    } else if has(&|t| matches!(t, Raw::At)) {
        Kind::Text(
            toks.iter()
                .map(|t| match t {
                    Raw::At => None,
                    other => Some(match other {
                        Raw::Lit(s) => s.clone(),
                        _ => String::new(),
                    }),
                })
                .collect(),
        )
    } else if has(&|t| matches!(t, Raw::General)) {
        let pos = toks.iter().position(|t| matches!(t, Raw::General)).unwrap();
        let text = |ts: &[Raw]| {
            ts.iter()
                .map(|t| match t {
                    Raw::Lit(s) => s.clone(),
                    _ => String::new(),
                })
                .collect::<String>()
        };
        Kind::General { prefix: text(&toks[..pos]), suffix: text(&toks[pos + 1..]) }
    } else {
        Kind::Literal(
            toks.iter()
                .map(|t| match t {
                    Raw::Lit(s) => s.clone(),
                    _ => String::new(),
                })
                .collect(),
        )
    };
    Section { kind, color }
}

/// Round to 15 significant digits first so `2.675` formats as `2.68`, the
/// way spreadsheet users expect, instead of exposing binary float error.
fn round_decimal(x: f64, decimals: usize) -> String {
    let fifteen: f64 = format!("{:.14e}", x).parse().unwrap_or(x);
    let scaled = format!("{:.*}", decimals + 2, fifteen);
    // Half-up rounding on the decimal string.
    let neg = scaled.starts_with('-');
    let digits: String = scaled.trim_start_matches('-').to_string();
    let (int, frac) = digits.split_once('.').unwrap_or((&digits, ""));
    let mut all: Vec<u8> = int.bytes().chain(frac.bytes()).map(|b| b - b'0').collect();
    let keep = int.len() + decimals;
    let round_up = all.get(keep).is_some_and(|&d| d >= 5);
    all.truncate(keep);
    if round_up {
        let mut k = all.len();
        loop {
            if k == 0 {
                all.insert(0, 1);
                break;
            }
            k -= 1;
            if all[k] == 9 {
                all[k] = 0;
            } else {
                all[k] += 1;
                break;
            }
        }
    }
    let int_len = all.len() - decimals;
    let mut s: String = all[..int_len].iter().map(|d| (d + b'0') as char).collect();
    if s.is_empty() {
        s.push('0');
    }
    if decimals > 0 {
        s.push('.');
        s.extend(all[int_len..].iter().map(|d| (d + b'0') as char));
    }
    if neg && s.bytes().any(|b| b.is_ascii_digit() && b != b'0') {
        format!("-{s}")
    } else {
        s
    }
}

fn group(int: &str) -> String {
    let mut out = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

impl NumFormat {
    pub fn parse(code: &str) -> Self {
        let sections = split_sections(code).into_iter().map(|s| build(lex(&s))).collect();
        NumFormat { code: code.to_string(), sections }
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    /// Only `@`-style text sections (numbers stay as typed).
    pub fn is_text_only(&self) -> bool {
        !self.sections.is_empty() && self.sections.iter().all(|s| matches!(s.kind, Kind::Text(_)))
    }

    /// Is this a date/time format (applies to ISO date text too)?
    pub fn is_date(&self) -> bool {
        matches!(self.sections.first().map(|s| &s.kind), Some(Kind::Date(_)))
    }

    /// Format a value. `None` means "show it unformatted" (e.g. text with a
    /// number-only format).
    pub fn format(&self, v: &Value) -> Option<(String, Option<Rgb>)> {
        match v {
            Value::Number(n) | Value::Date(n) => Some(self.format_number(*n)),
            Value::Text(t) => {
                let sec = if self.sections.len() >= 4 {
                    &self.sections[3]
                } else {
                    self.sections.iter().find(|s| matches!(s.kind, Kind::Text(_)))?
                };
                match &sec.kind {
                    Kind::Text(parts) => Some((parts.iter().map(|p| p.as_deref().unwrap_or(t)).collect(), sec.color)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    pub fn format_number(&self, n: f64) -> (String, Option<Rgb>) {
        let numeric: Vec<&Section> = self.sections.iter().filter(|s| !matches!(s.kind, Kind::Text(_))).collect();
        if numeric.is_empty() {
            return (format_number(n), None);
        }
        let (sec, x, minus) = match numeric.len() {
            1 => (numeric[0], n, n < 0.0),
            2 => {
                if n < 0.0 {
                    (numeric[1], -n, false)
                } else {
                    (numeric[0], n, false)
                }
            }
            _ => {
                if n > 0.0 {
                    (numeric[0], n, false)
                } else if n < 0.0 {
                    (numeric[1], -n, false)
                } else {
                    (numeric[2], n, false)
                }
            }
        };
        let text = match &sec.kind {
            Kind::General { prefix, suffix } => format!("{prefix}{}{suffix}", format_number(x)),
            Kind::Literal(s) => s.clone(),
            Kind::Text(_) => format_number(x),
            Kind::Number(np) => format_with_part(np, if minus { x.abs() } else { x }, minus),
            Kind::Date(toks) => {
                if x < 0.0 {
                    return ("#".repeat(8), None);
                }
                format_date(toks, x)
            }
        };
        (text, sec.color)
    }

    /// Number of decimals the first numeric section shows (for the Increase/Decrease Decimal buttons).
    pub fn decimals(&self) -> Option<usize> {
        self.sections.iter().find_map(|s| match &s.kind {
            Kind::Number(np) => Some(np.max_dec),
            _ => None,
        })
    }
}

fn format_with_part(np: &NumberPart, x: f64, minus: bool) -> String {
    let mut x = x * 100f64.powi(np.percent as i32) / 1000f64.powi(np.scale as i32);
    let sign = if minus { "-" } else { "" };
    if let Some((plus, exp_digits)) = np.exponent {
        let mut e = if x == 0.0 { 0 } else { x.abs().log10().floor() as i32 - (np.int_zeros.max(1) as i32 - 1) };
        let mut mant = x / 10f64.powi(e);
        let mut m = round_decimal(mant, np.max_dec);
        if m.trim_start_matches('-').starts_with("10") && np.int_zeros <= 1 {
            e += 1;
            mant = x / 10f64.powi(e);
            m = round_decimal(mant, np.max_dec);
        }
        let es = if e < 0 {
            "-"
        } else if plus {
            "+"
        } else {
            ""
        };
        return format!("{}{sign}{m}E{es}{:0width$}{}", np.prefix, e.abs(), np.suffix, width = exp_digits);
    }
    if x.abs() >= 1e16 {
        x = x.round();
    }
    let s = round_decimal(x, np.max_dec);
    let (int, frac) = s.split_once('.').map_or((s.clone(), String::new()), |(a, b)| (a.to_string(), b.to_string()));
    let mut frac = frac;
    while frac.len() > np.min_dec && frac.ends_with('0') {
        frac.pop();
    }
    let mut int = int.trim_start_matches('-').to_string();
    if int == "0" && np.int_zeros == 0 {
        int.clear();
    }
    while int.len() < np.int_zeros {
        int.insert(0, '0');
    }
    if np.grouping {
        int = group(&int);
    }
    let point = if np.has_point && (!frac.is_empty() || np.max_dec == 0) { "." } else { "" };
    let point = if np.has_point && np.max_dec > 0 && frac.is_empty() { "." } else { point };
    let all_zero = !int.bytes().chain(frac.bytes()).any(|b| b.is_ascii_digit() && b != b'0');
    let sign = if all_zero { "" } else { sign };
    // A one-section format puts the minus sign first: -$42.75, not $-42.75.
    format!("{sign}{}{int}{point}{frac}{}", np.prefix, np.suffix)
}

fn format_date(toks: &[DTok], serial: f64) -> String {
    let has_ampm = toks.iter().any(|t| matches!(t, DTok::AmPm { .. }));
    let subsec = toks.iter().find_map(|t| if let DTok::SubSecond(k) = t { Some(*k) } else { None });
    // Round to the displayed precision so 23:59:59.6 doesn't show :60.
    let unit = 86_400.0 * 10f64.powi(subsec.unwrap_or(0) as i32);
    let serial = (serial * unit).round() / unit;
    let (y, mo, d) = date::ymd_from_serial(serial);
    let secs_total = (serial.fract() * 86_400.0 * 1000.0).round() / 1000.0;
    let h = (secs_total / 3600.0).floor() as u32;
    let mi = ((secs_total / 60.0).floor() as u32) % 60;
    let s = (secs_total.floor() as u32) % 60;
    let frac_s = secs_total - secs_total.floor();
    let weekday = ((serial.floor() as i64 - 1).rem_euclid(7)) as usize;
    let mut out = String::new();
    for t in toks {
        match t {
            DTok::Lit(l) => out.push_str(l),
            DTok::Year(n) => out.push_str(&if *n <= 2 { format!("{:02}", y.rem_euclid(100)) } else { format!("{y:04}") }),
            DTok::Month(n) => out.push_str(&match n {
                1 => mo.to_string(),
                2 => format!("{mo:02}"),
                3 => MONTHS[mo as usize - 1][..3].to_string(),
                4 => MONTHS[mo as usize - 1].to_string(),
                _ => MONTHS[mo as usize - 1][..1].to_string(),
            }),
            DTok::Minute(n) => out.push_str(&if *n >= 2 { format!("{mi:02}") } else { mi.to_string() }),
            DTok::Day(n) => out.push_str(&match n {
                1 => d.to_string(),
                2 => format!("{d:02}"),
                3 => DAYS[weekday][..3].to_string(),
                _ => DAYS[weekday].to_string(),
            }),
            DTok::Hour(n) => {
                let hh = if has_ampm {
                    match h % 12 {
                        0 => 12,
                        v => v,
                    }
                } else {
                    h
                };
                out.push_str(&if *n >= 2 { format!("{hh:02}") } else { hh.to_string() });
            }
            DTok::Second(n) => out.push_str(&if *n >= 2 { format!("{s:02}") } else { s.to_string() }),
            DTok::SubSecond(k) => {
                if *k > 0 {
                    let f = format!("{:.*}", k, frac_s);
                    out.push_str(f.trim_start_matches('0'));
                }
            }
            DTok::AmPm { short, lower } => {
                let pm = h >= 12;
                let t = match (short, pm) {
                    (true, false) => "A",
                    (true, true) => "P",
                    (false, false) => "AM",
                    (false, true) => "PM",
                };
                out.push_str(&if *lower { t.to_lowercase() } else { t.to_string() });
            }
            DTok::ElapsedHours => out.push_str(&((serial * 24.0).floor() as i64).to_string()),
            DTok::ElapsedMinutes => out.push_str(&((serial * 1440.0).floor() as i64).to_string()),
        }
    }
    out
}

/// Add or remove decimal places in a format code (Increase/Decrease Decimal).
pub fn adjust_decimals(code: &str, delta: i32) -> String {
    split_sections(code)
        .iter()
        .map(|sec| {
            // Work on the part outside quotes/brackets: find the last digit placeholder.
            let chars: Vec<char> = sec.chars().collect();
            let mut in_q = false;
            let mut in_b = false;
            let mut last_digit = None;
            let mut point = None;
            for (i, &c) in chars.iter().enumerate() {
                match c {
                    '"' => in_q = !in_q,
                    '[' if !in_q => in_b = true,
                    ']' if !in_q => in_b = false,
                    '0' | '#' | '?' if !in_q && !in_b => last_digit = Some(i),
                    '.' if !in_q && !in_b && last_digit.is_some() => point = Some(i),
                    _ => {}
                }
            }
            let Some(ld) = last_digit else { return sec.clone() };
            let mut s: Vec<char> = chars.clone();
            if delta > 0 {
                let ins: Vec<char> = if point.is_some() {
                    vec!['0'; delta as usize]
                } else {
                    std::iter::once('.').chain(std::iter::repeat_n('0', delta as usize)).collect()
                };
                s.splice(ld + 1..ld + 1, ins);
            } else if let Some(p) = point {
                let decimals = ld.saturating_sub(p);
                let remove = (-delta as usize).min(decimals);
                let start = ld + 1 - remove;
                s.drain(start..=ld);
                if remove == decimals {
                    s.remove(p);
                }
            }
            s.into_iter().collect()
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// Formats offered in the Number Format box, with their display names.
pub const COMMON_FORMATS: &[(&str, &str)] = &[
    ("General", "General"),
    ("Number", "0.00"),
    ("Currency", "$#,##0.00"),
    ("Accounting", "_($* #,##0.00_);_($* (#,##0.00);_($* \"-\"??_);_(@_)"),
    ("Short Date", "yyyy-mm-dd"),
    ("Long Date", "dddd, mmmm d, yyyy"),
    ("Time", "h:mm:ss AM/PM"),
    ("Percentage", "0.00%"),
    ("Scientific", "0.00E+00"),
    ("Text", "@"),
];

/// Built-in number format ids used in xlsx files.
pub fn builtin(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        14 => "m/d/yyyy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yyyy h:mm",
        37 => "#,##0 ;(#,##0)",
        38 => "#,##0 ;[Red](#,##0)",
        39 => "#,##0.00;(#,##0.00)",
        40 => "#,##0.00;[Red](#,##0.00)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mmss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(code: &str, n: f64) -> String {
        NumFormat::parse(code).format_number(n).0
    }

    #[test]
    fn numbers() {
        assert_eq!(f("0.00", 2.675), "2.68");
        assert_eq!(f("#,##0.00", 1234567.891), "1,234,567.89");
        assert_eq!(f("#,##0", -1234.5), "-1,235");
        assert_eq!(f("0%", 0.256), "26%");
        assert_eq!(f("0.0%", 0.256), "25.6%");
        assert_eq!(f("$#,##0.00", 1250.5), "$1,250.50");
        assert_eq!(f("$#,##0.00", -42.75), "-$42.75");
        assert_eq!(f("0.00E+00", 12345.0), "1.23E+04");
        assert_eq!(f("000", 7.0), "007");
        assert_eq!(f("#,##0;[Red](#,##0)", -5.0), "(5)");
        assert_eq!(NumFormat::parse("#,##0;[Red](#,##0)").format_number(-5.0).1, Some(Rgb(255, 0, 0)));
        assert_eq!(f("0.00;-0.00;\"zero\"", 0.0), "zero");
        assert_eq!(f("#,##0,\"K\"", 12345.0), "12K");
        assert_eq!(f("General", 0.1 + 0.2), "0.3");
        assert_eq!(f("[$€-407] #,##0.00", 3.5), "€ 3.50");
        assert_eq!(f("_($* #,##0.00_);_($* (#,##0.00);_($* \"-\"??_);_(@_)", 1234.5).trim(), "$1,234.50");
        assert_eq!(f("0.00", -0.001), "0.00", "no negative zero");
    }

    #[test]
    fn dates() {
        let s = 45322.5; // 2024-01-31 12:00
        assert_eq!(f("yyyy-mm-dd", s), "2024-01-31");
        assert_eq!(f("dddd, mmmm d, yyyy", s), "Wednesday, January 31, 2024");
        assert_eq!(f("d-mmm-yy", s), "31-Jan-24");
        assert_eq!(f("h:mm AM/PM", s), "12:00 PM");
        assert_eq!(f("hh:mm:ss", 0.75), "18:00:00");
        assert_eq!(f("m/d/yyyy h:mm", s), "1/31/2024 12:00");
        assert_eq!(f("[h]:mm", 1.5), "36:00");
        assert!(NumFormat::parse("mmm d").is_date());
    }

    #[test]
    fn text_sections() {
        let nf = NumFormat::parse("0.00;-0.00;0;\"[\"@\"]\"");
        assert_eq!(nf.format(&Value::text("abc")).unwrap().0, "[abc]");
        assert_eq!(NumFormat::parse("0.00").format(&Value::text("abc")), None);
    }

    #[test]
    fn decimals_adjust() {
        assert_eq!(adjust_decimals("0", 1), "0.0");
        assert_eq!(adjust_decimals("#,##0.00", 1), "#,##0.000");
        assert_eq!(adjust_decimals("0.0", -1), "0");
        assert_eq!(adjust_decimals("0.00%", -1), "0.0%");
        assert_eq!(adjust_decimals("$#,##0.00;[Red]-$#,##0.00", -2), "$#,##0;[Red]-$#,##0");
    }
}
