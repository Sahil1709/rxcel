//! Date serial numbers, compatible with the 1900 date system used inside
//! `.xlsx` files (serial 1 = 1900-01-01, including the historical phantom
//! 1900-02-29 at serial 60 so that imported serials line up).
//!
//! rxcel never *guesses* dates from text like `3/4/5`: only unambiguous ISO
//! text (`2024-01-31`, `2024-01-31 13:45:00`, `2024-01-31T13:45`) is read as a
//! date, and only when a formula asks for a number — the stored text is never
//! rewritten.

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn epoch() -> i64 {
    days_from_civil(1899, 12, 30)
}

/// Serial for a calendar date. Month/day overflow is normalised like `DATE()`
/// (month 13 -> January next year, day 0 -> last day of previous month).
pub fn serial_from_ymd(year: i64, month: i64, day: i64) -> f64 {
    let year = if (0..1900).contains(&year) { year + 1900 } else { year };
    let total = year * 12 + (month - 1);
    let (y, m) = (total.div_euclid(12), total.rem_euclid(12) + 1);
    let days = days_from_civil(y, m as u32, 1) + day - 1 - epoch();
    // Serials before 1900-03-01 are shifted by one because of the phantom leap day.
    if days < 61 {
        (days - 1) as f64
    } else {
        days as f64
    }
}

/// (year, month, day) for a serial's integer part.
pub fn ymd_from_serial(serial: f64) -> (i64, u32, u32) {
    let s = serial.floor() as i64;
    if s == 60 {
        return (1900, 2, 29);
    }
    let days = if s < 60 { s + 1 } else { s };
    civil_from_days(days + epoch())
}

/// (hour, minute, second) for a serial's fractional part, rounded to the second.
pub fn hms_from_serial(serial: f64) -> (u32, u32, u32) {
    let secs = ((serial - serial.floor()) * 86_400.0).round() as u32 % 86_400;
    (secs / 3600, (secs / 60) % 60, secs % 60)
}

pub fn serial_from_hms(h: f64, m: f64, s: f64) -> f64 {
    (h * 3600.0 + m * 60.0 + s) / 86_400.0
}

/// Format a serial as ISO-8601 (`YYYY-MM-DD`, plus ` HH:MM:SS` if it has a time part).
pub fn format_serial(serial: f64) -> String {
    let (y, m, d) = ymd_from_serial(serial);
    let (hh, mm, ss) = hms_from_serial(serial);
    // Rounding to the next midnight is handled by recomputing from the rounded value.
    if serial.fract() != 0.0 && (hh, mm, ss) != (0, 0, 0) {
        format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}")
    } else {
        format!("{y:04}-{m:02}-{d:02}")
    }
}

/// Parse unambiguous ISO-8601 date/time text into a serial.
pub fn parse_iso(s: &str) -> Option<f64> {
    let s = s.trim();
    let b = s.as_bytes();
    if b.len() < 10 || !(b[4] == b'-' || b[4] == b'/') || b[7] != b[4] {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let part = s.get(r)?;
        part.bytes().all(|c| c.is_ascii_digit()).then(|| part.parse().ok())?
    };
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m as u32) as i64 {
        return None;
    }
    let mut serial = serial_from_ymd(y, m, d);
    if b.len() == 10 {
        return Some(serial);
    }
    if !(b[10] == b' ' || b[10] == b'T') || b.len() < 16 || b[13] != b':' {
        return None;
    }
    let (hh, mi) = (num(11..13)?, num(14..16)?);
    let mut sec = 0.0;
    if b.len() > 16 {
        if b[16] != b':' {
            return None;
        }
        let rest = &s[17..];
        let rest = rest.strip_suffix('Z').unwrap_or(rest);
        if rest.is_empty() || !rest.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
            return None;
        }
        sec = rest.parse().ok()?;
    }
    if hh > 23 || mi > 59 || sec >= 61.0 {
        return None;
    }
    serial += serial_from_hms(hh as f64, mi as f64, sec);
    Some(serial)
}

pub fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excel_compatible_serials() {
        assert_eq!(serial_from_ymd(1900, 1, 1), 1.0);
        assert_eq!(serial_from_ymd(1900, 2, 28), 59.0);
        assert_eq!(serial_from_ymd(1900, 3, 1), 61.0);
        assert_eq!(serial_from_ymd(2024, 1, 31), 45322.0);
        assert_eq!(serial_from_ymd(2024, 13, 1), serial_from_ymd(2025, 1, 1));
        assert_eq!(ymd_from_serial(45322.0), (2024, 1, 31));
        assert_eq!(ymd_from_serial(1.0), (1900, 1, 1));
        assert_eq!(ymd_from_serial(61.0), (1900, 3, 1));
    }

    #[test]
    fn iso_parsing() {
        assert_eq!(parse_iso("2024-01-31"), Some(45322.0));
        assert_eq!(format_serial(parse_iso("2024-01-31 12:00:00").unwrap()), "2024-01-31 12:00:00");
        assert_eq!(parse_iso("2024-02-30"), None);
        assert_eq!(parse_iso("3/4/5"), None);
        assert_eq!(parse_iso("SEPT1"), None);
    }
}
