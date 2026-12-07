//! Formula evaluation.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use super::ast::{BinOp, Expr, Reference};
use crate::address::CellPos;
use crate::date;
use crate::sheet::{is_formula, Sheet};
use crate::value::{compare, compare_text, interpret_literal, parse_number, ErrorKind, Value};

/// Sentinel for "to the end" in whole-row / whole-column references.
const WHOLE: u32 = u32::MAX;
const MAX_DEPTH: usize = 200_000;

/// A rectangular reference resolved to a sheet index (inclusive bounds).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub sheet: usize,
    pub r1: u32,
    pub c1: u32,
    pub r2: u32,
    pub c2: u32,
}

impl Area {
    fn height(&self) -> u64 {
        (self.r2 - self.r1) as u64 + 1
    }
    fn width(&self) -> u64 {
        (self.c2 - self.c1) as u64 + 1
    }
}

enum Ev {
    V(Value),
    A(Area),
}

type R<T> = Result<T, ErrorKind>;

pub struct Evaluator<'a> {
    sheets: &'a [Sheet],
    cache: &'a mut HashMap<(usize, CellPos), Value>,
    visiting: HashSet<(usize, CellPos)>,
    now_serial: f64,
}

impl<'a> Evaluator<'a> {
    pub fn new(sheets: &'a [Sheet], cache: &'a mut HashMap<(usize, CellPos), Value>, now_serial: f64) -> Self {
        Self { sheets, cache, visiting: HashSet::new(), now_serial }
    }

    /// Value of any cell (literal or formula), computing and caching formulas.
    pub fn cell_value(&mut self, sheet: usize, pos: CellPos) -> Value {
        let sheets = self.sheets;
        let Some(sh) = sheets.get(sheet) else { return Value::Error(ErrorKind::Ref) };
        let Some(f) = sh.formula(pos) else {
            return interpret_literal(sh.raw(pos));
        };
        if let Some(v) = self.cache.get(&(sheet, pos)) {
            return v.clone();
        }
        if self.visiting.len() > MAX_DEPTH {
            return Value::Error(ErrorKind::Calc);
        }
        if !self.visiting.insert((sheet, pos)) {
            return Value::Error(ErrorKind::Circ);
        }
        let v = match self.eval(&f.expr, sheet, pos) {
            Ev::V(v) => v,
            Ev::A(a) => self.scalarize(a, pos),
        };
        let v = match v {
            Value::Number(n) | Value::Date(n) if !n.is_finite() => Value::Error(ErrorKind::Num),
            other => other,
        };
        self.visiting.remove(&(sheet, pos));
        self.cache.insert((sheet, pos), v.clone());
        v
    }

    /// Evaluate an expression that isn't stored in a cell.
    pub fn eval_standalone(&mut self, e: &Expr, sheet: usize, pos: CellPos) -> Value {
        self.scalar(e, sheet, pos)
    }

    fn resolve_sheet(&self, name: Option<&str>, own: usize) -> R<usize> {
        match name {
            None => Ok(own),
            Some(n) => self.sheets.iter().position(|s| s.name.eq_ignore_ascii_case(n)).ok_or(ErrorKind::Ref),
        }
    }

    fn reference_area(&self, r: &Reference, own: usize) -> R<Area> {
        let sheet = self.resolve_sheet(r.sheet.as_deref(), own)?;
        let end = r.end.unwrap_or(r.start);
        let (ra, rb) = match (r.start.row, end.row) {
            (Some(a), Some(b)) => (a.min(b), a.max(b)),
            _ => (0, WHOLE),
        };
        let (ca, cb) = match (r.start.col, end.col) {
            (Some(a), Some(b)) => (a.min(b), a.max(b)),
            _ => (0, WHOLE),
        };
        Ok(Area { sheet, r1: ra, c1: ca, r2: rb, c2: cb })
    }

    /// Clip whole-row/column references to the data actually present.
    fn clip(&self, a: Area) -> Option<Area> {
        let sh = &self.sheets[a.sheet];
        let mut a = a;
        if a.r2 == WHOLE {
            let n = sh.row_count() as u32;
            if n == 0 {
                return None;
            }
            a.r2 = n - 1;
        }
        if a.c2 == WHOLE {
            let n =
                sh.rows()[a.r1 as usize..=(a.r2 as usize).min(sh.row_count().saturating_sub(1))].iter().map(|r| r.len()).max().unwrap_or(0)
                    as u32;
            if n == 0 {
                return None;
            }
            a.c2 = n - 1;
        }
        (a.r1 <= a.r2 && a.c1 <= a.c2).then_some(a)
    }

    /// Implicit intersection: a multi-cell reference used where one value is expected.
    fn scalarize(&mut self, a: Area, at: CellPos) -> Value {
        if a.r1 == a.r2 && a.c1 == a.c2 {
            return self.cell_value(a.sheet, CellPos::new(a.r1, a.c1));
        }
        if a.c1 == a.c2 && (a.r1..=a.r2).contains(&at.row) {
            return self.cell_value(a.sheet, CellPos::new(at.row, a.c1));
        }
        if a.r1 == a.r2 && (a.c1..=a.c2).contains(&at.col) {
            return self.cell_value(a.sheet, CellPos::new(a.r1, at.col));
        }
        Value::Error(ErrorKind::Value)
    }

    /// Visit every non-empty cell of an area (fast path for aggregates).
    fn for_each_nonempty(&mut self, a: Area, f: &mut dyn FnMut(Value) -> R<()>) -> R<()> {
        let sheets = self.sheets;
        let sh = &sheets[a.sheet];
        let rows = sh.rows();
        if rows.is_empty() || a.r1 as usize >= rows.len() {
            return Ok(());
        }
        let rmax = (a.r2 as usize).min(rows.len() - 1);
        for (r, row) in rows.iter().enumerate().take(rmax + 1).skip(a.r1 as usize) {
            for (c, (raw, _)) in row.iter().enumerate().skip(a.c1 as usize) {
                if c as u64 > a.c2 as u64 {
                    break;
                }
                if raw.is_empty() {
                    continue;
                }
                let v = if is_formula(raw) { self.cell_value(a.sheet, CellPos::new(r as u32, c as u32)) } else { interpret_literal(raw) };
                f(v)?;
            }
        }
        Ok(())
    }

    fn eval(&mut self, e: &Expr, sheet: usize, pos: CellPos) -> Ev {
        match e {
            Expr::Number(n) => Ev::V(Value::Number(*n)),
            Expr::Text(s) => Ev::V(Value::Text(s.clone())),
            Expr::Bool(b) => Ev::V(Value::Bool(*b)),
            Expr::Error(err) => Ev::V(Value::Error(*err)),
            Expr::Missing => Ev::V(Value::Empty),
            Expr::Name(_) => Ev::V(Value::Error(ErrorKind::Name)),
            Expr::Ref(r) => match self.reference_area(r, sheet) {
                Ok(a) => Ev::A(a),
                Err(e) => Ev::V(Value::Error(e)),
            },
            Expr::Neg(inner) => Ev::V(match self.scalar(inner, sheet, pos).to_number() {
                Ok(n) => Value::Number(-n),
                Err(e) => Value::Error(e),
            }),
            Expr::Percent(inner) => Ev::V(match self.scalar(inner, sheet, pos).to_number() {
                Ok(n) => Value::Number(n / 100.0),
                Err(e) => Value::Error(e),
            }),
            Expr::Binary(op, a, b) => {
                let va = self.scalar(a, sheet, pos);
                let vb = self.scalar(b, sheet, pos);
                Ev::V(binary(*op, va, vb))
            }
            Expr::Func(name, args) => match self.call(name, args, sheet, pos) {
                Ok(ev) => ev,
                Err(e) => Ev::V(Value::Error(e)),
            },
        }
    }

    fn scalar(&mut self, e: &Expr, sheet: usize, pos: CellPos) -> Value {
        match self.eval(e, sheet, pos) {
            Ev::V(v) => v,
            Ev::A(a) => self.scalarize(a, pos),
        }
    }

    fn area(&mut self, e: &Expr, sheet: usize, pos: CellPos) -> R<Area> {
        match self.eval(e, sheet, pos) {
            Ev::A(a) => Ok(a),
            Ev::V(Value::Error(e)) => Err(e),
            Ev::V(_) => Err(ErrorKind::Value),
        }
    }

    fn num(&mut self, e: &Expr, sheet: usize, pos: CellPos) -> R<f64> {
        self.scalar(e, sheet, pos).to_number()
    }

    fn text(&mut self, e: &Expr, sheet: usize, pos: CellPos) -> R<String> {
        self.scalar(e, sheet, pos).to_text()
    }

    fn boolean(&mut self, e: &Expr, sheet: usize, pos: CellPos) -> R<bool> {
        self.scalar(e, sheet, pos).to_bool()
    }

    /// Fold all numbers from the arguments the way SUM/AVERAGE/MIN/MAX do:
    /// references contribute only numeric cells; direct arguments are coerced.
    fn numbers(&mut self, args: &[Expr], sheet: usize, pos: CellPos, f: &mut dyn FnMut(f64)) -> R<()> {
        for arg in args {
            match self.eval(arg, sheet, pos) {
                Ev::A(a) => self.for_each_nonempty(a, &mut |v| match v {
                    Value::Number(n) | Value::Date(n) => {
                        f(n);
                        Ok(())
                    }
                    Value::Error(e) => Err(e),
                    _ => Ok(()),
                })?,
                Ev::V(Value::Empty) => {}
                Ev::V(v) => f(v.to_number()?),
            }
        }
        Ok(())
    }

    fn opt_num(&mut self, args: &[Expr], i: usize, default: f64, sheet: usize, pos: CellPos) -> R<f64> {
        match args.get(i) {
            None | Some(Expr::Missing) => Ok(default),
            Some(e) => self.num(e, sheet, pos),
        }
    }

    fn call(&mut self, name: &str, args: &[Expr], sheet: usize, pos: CellPos) -> R<Ev> {
        let n = args.len();
        let arity = |min: usize, max: usize| if n < min || n > max { Err(ErrorKind::Value) } else { Ok(()) };
        macro_rules! num {
            ($i:expr) => {
                self.num(&args[$i], sheet, pos)?
            };
        }
        macro_rules! text {
            ($i:expr) => {
                self.text(&args[$i], sheet, pos)?
            };
        }
        let v: Value = match name {
            // ---------- math & aggregates ----------
            "SUM" => {
                let mut s = 0.0;
                self.numbers(args, sheet, pos, &mut |x| s += x)?;
                Value::Number(s)
            }
            "PRODUCT" => {
                let mut p = 1.0;
                let mut any = false;
                self.numbers(args, sheet, pos, &mut |x| {
                    p *= x;
                    any = true
                })?;
                Value::Number(if any { p } else { 0.0 })
            }
            "AVERAGE" => {
                let (mut s, mut c) = (0.0, 0u64);
                self.numbers(args, sheet, pos, &mut |x| {
                    s += x;
                    c += 1
                })?;
                if c == 0 {
                    return Err(ErrorKind::Div0);
                }
                Value::Number(s / c as f64)
            }
            "MIN" | "MAX" => {
                let is_min = name == "MIN";
                let mut best: Option<f64> = None;
                self.numbers(args, sheet, pos, &mut |x| {
                    best = Some(match best {
                        None => x,
                        Some(b) if is_min => b.min(x),
                        Some(b) => b.max(x),
                    })
                })?;
                Value::Number(best.unwrap_or(0.0))
            }
            "MEDIAN" => {
                let mut v = Vec::new();
                self.numbers(args, sheet, pos, &mut |x| v.push(x))?;
                if v.is_empty() {
                    return Err(ErrorKind::Num);
                }
                v.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let m = v.len() / 2;
                Value::Number(if v.len() % 2 == 1 { v[m] } else { (v[m - 1] + v[m]) / 2.0 })
            }
            "COUNT" => {
                let mut c = 0u64;
                for arg in args {
                    match self.eval(arg, sheet, pos) {
                        Ev::A(a) => self.for_each_nonempty(a, &mut |v| {
                            if matches!(v, Value::Number(_) | Value::Date(_)) {
                                c += 1;
                            }
                            Ok(())
                        })?,
                        Ev::V(v) => {
                            if v.to_number().is_ok() && !matches!(v, Value::Empty) {
                                c += 1;
                            }
                        }
                    }
                }
                Value::Number(c as f64)
            }
            "COUNTA" => {
                let mut c = 0u64;
                for arg in args {
                    match self.eval(arg, sheet, pos) {
                        Ev::A(a) => self.for_each_nonempty(a, &mut |_| {
                            c += 1;
                            Ok(())
                        })?,
                        Ev::V(Value::Empty) => {}
                        Ev::V(_) => c += 1,
                    }
                }
                Value::Number(c as f64)
            }
            "COUNTBLANK" => {
                arity(1, 1)?;
                let a = self.area(&args[0], sheet, pos)?;
                let total = if a.r2 != WHOLE && a.c2 != WHOLE {
                    a.height() * a.width()
                } else {
                    self.clip(a).map_or(0, |c| c.height() * c.width())
                };
                let mut filled = 0u64;
                self.for_each_nonempty(a, &mut |v| {
                    if !matches!(&v, Value::Text(s) if s.is_empty()) {
                        filled += 1;
                    }
                    Ok(())
                })?;
                Value::Number(total.saturating_sub(filled) as f64)
            }
            "SUBTOTAL" => {
                if n < 2 {
                    return Err(ErrorKind::Value);
                }
                let code = num!(0) as i64;
                let skip_manual = code > 100;
                let func = code % 100;
                if !(1..=11).contains(&func) {
                    return Err(ErrorKind::Value);
                }
                let mut nums: Vec<f64> = Vec::new();
                let mut nonempty = 0u64;
                for arg in &args[1..] {
                    let a = self.area(arg, sheet, pos)?;
                    let Some(a) = self.clip(a) else { continue };
                    let sheets = self.sheets;
                    let fmt = &sheets[a.sheet].fmt;
                    for r in a.r1..=a.r2 {
                        if fmt.filtered.get(r) || (skip_manual && fmt.hidden_rows.contains(&r)) {
                            continue;
                        }
                        for c in a.c1..=a.c2 {
                            match self.cell_value(a.sheet, CellPos::new(r, c)) {
                                Value::Number(x) | Value::Date(x) => {
                                    nums.push(x);
                                    nonempty += 1;
                                }
                                Value::Error(e) => return Err(e),
                                Value::Empty => {}
                                _ => nonempty += 1,
                            }
                        }
                    }
                }
                let cnt = nums.len() as f64;
                let sum: f64 = nums.iter().sum();
                let var = |pop: bool| -> R<f64> {
                    let d = if pop { cnt } else { cnt - 1.0 };
                    if d <= 0.0 {
                        return Err(ErrorKind::Div0);
                    }
                    let mean = sum / cnt;
                    Ok(nums.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / d)
                };
                Value::Number(match func {
                    1 => {
                        if nums.is_empty() {
                            return Err(ErrorKind::Div0);
                        }
                        sum / cnt
                    }
                    2 => cnt,
                    3 => nonempty as f64,
                    4 => nums.iter().copied().fold(f64::MIN, f64::max).max(if nums.is_empty() { 0.0 } else { f64::MIN }),
                    5 => {
                        if nums.is_empty() {
                            0.0
                        } else {
                            nums.iter().copied().fold(f64::MAX, f64::min)
                        }
                    }
                    6 => nums.iter().product(),
                    7 => var(false)?.sqrt(),
                    8 => var(true)?.sqrt(),
                    9 => sum,
                    10 => var(false)?,
                    _ => var(true)?,
                })
            }
            "ABS" => {
                arity(1, 1)?;
                Value::Number(num!(0).abs())
            }
            "SIGN" => {
                arity(1, 1)?;
                let x = num!(0);
                Value::Number(if x > 0.0 {
                    1.0
                } else if x < 0.0 {
                    -1.0
                } else {
                    0.0
                })
            }
            "INT" => {
                arity(1, 1)?;
                Value::Number(num!(0).floor())
            }
            "TRUNC" => {
                arity(1, 2)?;
                let x = num!(0);
                let d = self.opt_num(args, 1, 0.0, sheet, pos)?;
                let f = 10f64.powi(d as i32);
                Value::Number((x * f).trunc() / f)
            }
            "ROUND" | "ROUNDUP" | "ROUNDDOWN" => {
                arity(1, 2)?;
                let x = num!(0);
                let d = self.opt_num(args, 1, 0.0, sheet, pos)?.trunc() as i32;
                Value::Number(round_mode(x, d, name))
            }
            "SQRT" => {
                arity(1, 1)?;
                let x = num!(0);
                if x < 0.0 {
                    return Err(ErrorKind::Num);
                }
                Value::Number(x.sqrt())
            }
            "POWER" => {
                arity(2, 2)?;
                Value::Number(pow(num!(0), num!(1))?)
            }
            "EXP" => {
                arity(1, 1)?;
                Value::Number(num!(0).exp())
            }
            "LN" | "LOG10" => {
                arity(1, 1)?;
                let x = num!(0);
                if x <= 0.0 {
                    return Err(ErrorKind::Num);
                }
                Value::Number(if name == "LN" { x.ln() } else { x.log10() })
            }
            "LOG" => {
                arity(1, 2)?;
                let x = num!(0);
                let b = self.opt_num(args, 1, 10.0, sheet, pos)?;
                if x <= 0.0 || b <= 0.0 || b == 1.0 {
                    return Err(ErrorKind::Num);
                }
                Value::Number(x.log(b))
            }
            "MOD" => {
                arity(2, 2)?;
                let (a, b) = (num!(0), num!(1));
                if b == 0.0 {
                    return Err(ErrorKind::Div0);
                }
                Value::Number(a - b * (a / b).floor())
            }
            "PI" => {
                arity(0, 0)?;
                Value::Number(std::f64::consts::PI)
            }
            "CEILING" | "FLOOR" => {
                arity(1, 2)?;
                let x = num!(0);
                let sig = self.opt_num(args, 1, 1.0, sheet, pos)?;
                if sig == 0.0 {
                    return Ok(Ev::V(Value::Number(0.0)));
                }
                let q = x / sig;
                Value::Number(if name == "CEILING" { q.ceil() } else { q.floor() } * sig)
            }

            // ---------- logic ----------
            "IF" => {
                arity(2, 3)?;
                let cond = self.boolean(&args[0], sheet, pos)?;
                return Ok(if cond {
                    self.eval(&args[1], sheet, pos)
                } else if n == 3 {
                    self.eval(&args[2], sheet, pos)
                } else {
                    Ev::V(Value::Bool(false))
                });
            }
            "IFS" => {
                if n == 0 || !n.is_multiple_of(2) {
                    return Err(ErrorKind::Value);
                }
                for pair in args.chunks(2) {
                    if self.boolean(&pair[0], sheet, pos)? {
                        return Ok(self.eval(&pair[1], sheet, pos));
                    }
                }
                return Err(ErrorKind::NA);
            }
            "IFERROR" | "IFNA" => {
                arity(2, 2)?;
                let v = self.scalar(&args[0], sheet, pos);
                let catch = match &v {
                    Value::Error(ErrorKind::NA) => true,
                    Value::Error(_) => name == "IFERROR",
                    _ => false,
                };
                if catch {
                    self.scalar(&args[1], sheet, pos)
                } else {
                    v
                }
            }
            "AND" | "OR" | "XOR" => {
                if n == 0 {
                    return Err(ErrorKind::Value);
                }
                let mut vals = Vec::new();
                for arg in args {
                    match self.eval(arg, sheet, pos) {
                        Ev::A(a) => self.for_each_nonempty(a, &mut |v| {
                            match v {
                                Value::Error(e) => return Err(e),
                                Value::Text(_) => {}
                                v => vals.push(v.to_bool()?),
                            }
                            Ok(())
                        })?,
                        Ev::V(v) => vals.push(v.to_bool()?),
                    }
                }
                if vals.is_empty() {
                    return Err(ErrorKind::Value);
                }
                Value::Bool(match name {
                    "AND" => vals.iter().all(|b| *b),
                    "OR" => vals.iter().any(|b| *b),
                    _ => vals.iter().filter(|b| **b).count() % 2 == 1,
                })
            }
            "NOT" => {
                arity(1, 1)?;
                Value::Bool(!self.boolean(&args[0], sheet, pos)?)
            }
            "TRUE" => Value::Bool(true),
            "FALSE" => Value::Bool(false),
            "NA" => return Err(ErrorKind::NA),
            "ISBLANK" | "ISNUMBER" | "ISTEXT" | "ISLOGICAL" | "ISERROR" | "ISERR" | "ISNA" | "ISNONTEXT" => {
                arity(1, 1)?;
                let v = self.scalar(&args[0], sheet, pos);
                Value::Bool(match name {
                    "ISBLANK" => matches!(v, Value::Empty),
                    "ISNUMBER" => matches!(v, Value::Number(_) | Value::Date(_)),
                    "ISTEXT" => matches!(v, Value::Text(_)),
                    "ISNONTEXT" => !matches!(v, Value::Text(_)),
                    "ISLOGICAL" => matches!(v, Value::Bool(_)),
                    "ISERROR" => v.is_error(),
                    "ISERR" => v.is_error() && v != Value::Error(ErrorKind::NA),
                    _ => v == Value::Error(ErrorKind::NA),
                })
            }

            // ---------- text ----------
            "CONCATENATE" | "CONCAT" => {
                let mut s = String::new();
                for arg in args {
                    match self.eval(arg, sheet, pos) {
                        Ev::A(a) if name == "CONCAT" => self.for_each_nonempty(a, &mut |v| {
                            s.push_str(&v.to_text()?);
                            Ok(())
                        })?,
                        Ev::A(a) => s.push_str(&self.scalarize(a, pos).to_text()?),
                        Ev::V(v) => s.push_str(&v.to_text()?),
                    }
                }
                Value::Text(s)
            }
            "TEXTJOIN" => {
                if n < 3 {
                    return Err(ErrorKind::Value);
                }
                let delim = text!(0);
                let skip_empty = self.boolean(&args[1], sheet, pos)?;
                let mut parts: Vec<String> = Vec::new();
                for arg in &args[2..] {
                    match self.eval(arg, sheet, pos) {
                        Ev::A(a) => self.for_each_nonempty(a, &mut |v| {
                            parts.push(v.to_text()?);
                            Ok(())
                        })?,
                        Ev::V(v) => parts.push(v.to_text()?),
                    }
                }
                if skip_empty {
                    parts.retain(|p| !p.is_empty());
                }
                Value::Text(parts.join(&delim))
            }
            "LEN" => {
                arity(1, 1)?;
                Value::Number(text!(0).chars().count() as f64)
            }
            "UPPER" => {
                arity(1, 1)?;
                Value::Text(text!(0).to_uppercase())
            }
            "LOWER" => {
                arity(1, 1)?;
                Value::Text(text!(0).to_lowercase())
            }
            "PROPER" => {
                arity(1, 1)?;
                let mut out = String::new();
                let mut prev_alpha = false;
                for c in text!(0).chars() {
                    if prev_alpha {
                        out.extend(c.to_lowercase());
                    } else {
                        out.extend(c.to_uppercase());
                    }
                    prev_alpha = c.is_alphabetic();
                }
                Value::Text(out)
            }
            "TRIM" => {
                arity(1, 1)?;
                Value::Text(text!(0).split(' ').filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" "))
            }
            "LEFT" | "RIGHT" => {
                arity(1, 2)?;
                let s = text!(0);
                let k = self.opt_num(args, 1, 1.0, sheet, pos)?;
                if k < 0.0 {
                    return Err(ErrorKind::Value);
                }
                let chars: Vec<char> = s.chars().collect();
                let k = (k as usize).min(chars.len());
                Value::Text(if name == "LEFT" { chars[..k].iter().collect() } else { chars[chars.len() - k..].iter().collect() })
            }
            "MID" => {
                arity(3, 3)?;
                let s: Vec<char> = text!(0).chars().collect();
                let (start, len) = (num!(1), num!(2));
                if start < 1.0 || len < 0.0 {
                    return Err(ErrorKind::Value);
                }
                let st = (start as usize - 1).min(s.len());
                let en = (st + len as usize).min(s.len());
                Value::Text(s[st..en].iter().collect())
            }
            "FIND" | "SEARCH" => {
                arity(2, 3)?;
                let needle = text!(0);
                let hay = text!(1);
                let start = self.opt_num(args, 2, 1.0, sheet, pos)?;
                if start < 1.0 {
                    return Err(ErrorKind::Value);
                }
                let (needle, hay) = if name == "SEARCH" { (needle.to_lowercase(), hay.to_lowercase()) } else { (needle, hay) };
                let hay_chars: Vec<char> = hay.chars().collect();
                let skip = start as usize - 1;
                if skip > hay_chars.len() {
                    return Err(ErrorKind::Value);
                }
                let tail: String = hay_chars[skip..].iter().collect();
                match tail.find(&needle) {
                    Some(byte_idx) => Value::Number((skip + tail[..byte_idx].chars().count() + 1) as f64),
                    None => return Err(ErrorKind::Value),
                }
            }
            "SUBSTITUTE" => {
                arity(3, 4)?;
                let (s, old, new) = (text!(0), text!(1), text!(2));
                if old.is_empty() {
                    Value::Text(s)
                } else if n == 4 {
                    let which = num!(3) as usize;
                    if which < 1 {
                        return Err(ErrorKind::Value);
                    }
                    match s.match_indices(&old).nth(which - 1) {
                        Some((i, _)) => Value::Text(format!("{}{}{}", &s[..i], new, &s[i + old.len()..])),
                        None => Value::Text(s),
                    }
                } else {
                    Value::Text(s.replace(&old, &new))
                }
            }
            "REPLACE" => {
                arity(4, 4)?;
                let s: Vec<char> = text!(0).chars().collect();
                let (start, len) = (num!(1), num!(2));
                let new = text!(3);
                if start < 1.0 || len < 0.0 {
                    return Err(ErrorKind::Value);
                }
                let st = (start as usize - 1).min(s.len());
                let en = (st + len as usize).min(s.len());
                Value::Text(s[..st].iter().collect::<String>() + &new + &s[en..].iter().collect::<String>())
            }
            "REPT" => {
                arity(2, 2)?;
                let s = text!(0);
                let k = num!(1);
                if k < 0.0 || s.len() as f64 * k > 32_767.0 {
                    return Err(ErrorKind::Value);
                }
                Value::Text(s.repeat(k as usize))
            }
            "EXACT" => {
                arity(2, 2)?;
                Value::Bool(text!(0) == text!(1))
            }
            "VALUE" => {
                arity(1, 1)?;
                match self.scalar(&args[0], sheet, pos) {
                    Value::Text(s) => Value::Number(parse_number(&s).or_else(|| date::parse_iso(&s)).ok_or(ErrorKind::Value)?),
                    v => Value::Number(v.to_number()?),
                }
            }
            "T" => {
                arity(1, 1)?;
                match self.scalar(&args[0], sheet, pos) {
                    Value::Text(s) => Value::Text(s),
                    Value::Error(e) => return Err(e),
                    _ => Value::Text(String::new()),
                }
            }
            "N" => {
                arity(1, 1)?;
                match self.scalar(&args[0], sheet, pos) {
                    Value::Number(x) | Value::Date(x) => Value::Number(x),
                    Value::Bool(b) => Value::Number(b as u8 as f64),
                    Value::Error(e) => return Err(e),
                    _ => Value::Number(0.0),
                }
            }
            "CHAR" | "UNICHAR" => {
                arity(1, 1)?;
                let x = num!(0);
                let c = char::from_u32(x as u32).filter(|_| x >= 1.0).ok_or(ErrorKind::Value)?;
                Value::Text(c.to_string())
            }
            "CODE" | "UNICODE" => {
                arity(1, 1)?;
                let c = text!(0).chars().next().ok_or(ErrorKind::Value)?;
                Value::Number(c as u32 as f64)
            }
            "TEXT" => {
                arity(2, 2)?;
                let v = self.scalar(&args[0], sheet, pos);
                let fmt = text!(1);
                let nf = crate::numfmt::NumFormat::parse(&fmt);
                match v.to_number() {
                    Ok(x) => Value::Text(nf.format_number(x).0),
                    Err(_) => Value::Text(nf.format(&Value::Text(v.to_text()?)).map(|(t, _)| t).unwrap_or(v.to_text()?)),
                }
            }

            // ---------- date & time ----------
            "TODAY" => {
                arity(0, 0)?;
                Value::Date(self.now_serial.floor())
            }
            "NOW" => {
                arity(0, 0)?;
                Value::Date(self.now_serial)
            }
            "DATE" => {
                arity(3, 3)?;
                let s = date::serial_from_ymd(num!(0).trunc() as i64, num!(1).trunc() as i64, num!(2).trunc() as i64);
                if s < 0.0 {
                    return Err(ErrorKind::Num);
                }
                Value::Date(s)
            }
            "TIME" => {
                arity(3, 3)?;
                Value::Number(date::serial_from_hms(num!(0), num!(1), num!(2)).rem_euclid(1.0))
            }
            "YEAR" | "MONTH" | "DAY" => {
                arity(1, 1)?;
                let s = num!(0);
                if s < 0.0 {
                    return Err(ErrorKind::Num);
                }
                let (y, m, d) = date::ymd_from_serial(s);
                Value::Number(match name {
                    "YEAR" => y as f64,
                    "MONTH" => m as f64,
                    _ => d as f64,
                })
            }
            "HOUR" | "MINUTE" | "SECOND" => {
                arity(1, 1)?;
                let (h, m, s) = date::hms_from_serial(num!(0));
                Value::Number(match name {
                    "HOUR" => h,
                    "MINUTE" => m,
                    _ => s,
                } as f64)
            }
            "WEEKDAY" => {
                arity(1, 2)?;
                let s = num!(0).floor();
                let typ = self.opt_num(args, 1, 1.0, sheet, pos)? as i64;
                // Serial 1 (1900-01-01) was a Sunday in this date system.
                let sun0 = ((s as i64 - 1).rem_euclid(7)) as f64; // 0 = Sunday
                Value::Number(match typ {
                    1 => sun0 + 1.0,
                    2 => (sun0 + 6.0) % 7.0 + 1.0,
                    3 => (sun0 + 6.0) % 7.0,
                    _ => return Err(ErrorKind::Num),
                })
            }
            "EDATE" | "EOMONTH" => {
                arity(2, 2)?;
                let (y, m, d) = date::ymd_from_serial(num!(0));
                let months = num!(1).trunc() as i64;
                let total = y * 12 + (m as i64 - 1) + months;
                let (ny, nm) = (total.div_euclid(12), (total.rem_euclid(12) + 1) as u32);
                let dim = date::days_in_month(ny, nm);
                let nd = if name == "EOMONTH" { dim } else { d.min(dim) };
                Value::Date(date::serial_from_ymd(ny, nm as i64, nd as i64))
            }
            "DATEVALUE" => {
                arity(1, 1)?;
                Value::Date(date::parse_iso(&text!(0)).ok_or(ErrorKind::Value)?.floor())
            }
            "DAYS" => {
                arity(2, 2)?;
                Value::Number(num!(0).floor() - num!(1).floor())
            }

            // ---------- lookup & reference ----------
            "ROW" | "COLUMN" => {
                arity(0, 1)?;
                if n == 0 {
                    Value::Number(if name == "ROW" { pos.row } else { pos.col } as f64 + 1.0)
                } else {
                    let a = self.area(&args[0], sheet, pos)?;
                    Value::Number(if name == "ROW" { a.r1 } else { a.c1 } as f64 + 1.0)
                }
            }
            "ROWS" | "COLUMNS" => {
                arity(1, 1)?;
                let a = self.area(&args[0], sheet, pos)?;
                Value::Number(if name == "ROWS" { a.height() } else { a.width() } as f64)
            }
            "INDEX" => {
                arity(2, 3)?;
                let a = self.area(&args[0], sheet, pos)?;
                let r = num!(1) as i64;
                let c = self.opt_num(args, 2, 1.0, sheet, pos)? as i64;
                let (r, c) = if a.r1 == a.r2 && n == 2 { (1, r) } else { (r, c) };
                if r < 1 || c < 1 || r as u64 > a.height() || c as u64 > a.width() {
                    return Err(ErrorKind::Ref);
                }
                self.cell_value(a.sheet, CellPos::new(a.r1 + r as u32 - 1, a.c1 + c as u32 - 1))
            }
            "VLOOKUP" | "HLOOKUP" => {
                arity(3, 4)?;
                let key = self.scalar(&args[0], sheet, pos);
                if let Value::Error(e) = key {
                    return Err(e);
                }
                let a = self.area(&args[1], sheet, pos)?;
                let idx = num!(2) as i64;
                let approx = match args.get(3) {
                    None | Some(Expr::Missing) => true,
                    Some(e) => self.boolean(e, sheet, pos)?,
                };
                let vertical = name == "VLOOKUP";
                if idx < 1 {
                    return Err(ErrorKind::Value);
                }
                if idx as u64 > if vertical { a.width() } else { a.height() } {
                    return Err(ErrorKind::Ref);
                }
                let Some(clipped) = self.clip(a) else { return Err(ErrorKind::NA) };
                let line = if vertical { Area { c2: a.c1, ..clipped } } else { Area { r2: a.r1, ..clipped } };
                let k = self.find_in_line(line, &key, if approx { 1 } else { 0 })?;
                let p = if vertical {
                    CellPos::new(a.r1 + k as u32, a.c1 + idx as u32 - 1)
                } else {
                    CellPos::new(a.r1 + idx as u32 - 1, a.c1 + k as u32)
                };
                self.cell_value(a.sheet, p)
            }
            "MATCH" => {
                arity(2, 3)?;
                let key = self.scalar(&args[0], sheet, pos);
                if let Value::Error(e) = key {
                    return Err(e);
                }
                let a = self.area(&args[1], sheet, pos)?;
                let mode = self.opt_num(args, 2, 1.0, sheet, pos)? as i32;
                let Some(line) = self.clip(a) else { return Err(ErrorKind::NA) };
                if line.r1 != line.r2 && line.c1 != line.c2 {
                    return Err(ErrorKind::NA);
                }
                Value::Number(self.find_in_line(line, &key, mode.signum())? as f64 + 1.0)
            }
            "XLOOKUP" => {
                arity(3, 5)?;
                let key = self.scalar(&args[0], sheet, pos);
                if let Value::Error(e) = key {
                    return Err(e);
                }
                let look = self.area(&args[1], sheet, pos)?;
                let ret = self.area(&args[2], sheet, pos)?;
                let mode = self.opt_num(args, 4, 0.0, sheet, pos)? as i32;
                let found = match self.clip(look) {
                    Some(line) if line.r1 == line.r2 || line.c1 == line.c2 => match mode {
                        0 | 2 => self.find_in_line(line, &key, 0).ok(),
                        -1 => self.find_nearest(line, &key, Ordering::Less),
                        1 => self.find_nearest(line, &key, Ordering::Greater),
                        _ => return Err(ErrorKind::Value),
                    },
                    _ => None,
                };
                match found {
                    Some(k) => {
                        let vertical = look.c1 == look.c2;
                        let p = if vertical { CellPos::new(ret.r1 + k as u32, ret.c1) } else { CellPos::new(ret.r1, ret.c1 + k as u32) };
                        self.cell_value(ret.sheet, p)
                    }
                    None => match args.get(3) {
                        Some(e) if !matches!(e, Expr::Missing) => self.scalar(e, sheet, pos),
                        _ => return Err(ErrorKind::NA),
                    },
                }
            }

            // ---------- conditional aggregates ----------
            "COUNTIF" => {
                arity(2, 2)?;
                let a = self.area(&args[0], sheet, pos)?;
                let crit = Criterion::new(self.scalar(&args[1], sheet, pos));
                Value::Number(self.cond_fold(&[(a, crit)], None)?.1 as f64)
            }
            "COUNTIFS" => {
                let pairs = self.criteria_pairs(args, sheet, pos)?;
                Value::Number(self.cond_fold(&pairs, None)?.1 as f64)
            }
            "SUMIF" | "AVERAGEIF" => {
                arity(2, 3)?;
                let a = self.area(&args[0], sheet, pos)?;
                let crit = Criterion::new(self.scalar(&args[1], sheet, pos));
                let target = if n == 3 { self.area(&args[2], sheet, pos)? } else { a };
                let (sum, cnt) = self.cond_fold(&[(a, crit)], Some(target))?;
                if name == "SUMIF" {
                    Value::Number(sum)
                } else if cnt == 0 {
                    return Err(ErrorKind::Div0);
                } else {
                    Value::Number(sum / cnt as f64)
                }
            }
            "SUMIFS" | "AVERAGEIFS" => {
                if n < 3 || n.is_multiple_of(2) {
                    return Err(ErrorKind::Value);
                }
                let target = self.area(&args[0], sheet, pos)?;
                let pairs = self.criteria_pairs(&args[1..], sheet, pos)?;
                let (sum, cnt) = self.cond_fold(&pairs, Some(target))?;
                if name == "SUMIFS" {
                    Value::Number(sum)
                } else if cnt == 0 {
                    return Err(ErrorKind::Div0);
                } else {
                    Value::Number(sum / cnt as f64)
                }
            }
            _ => return Err(ErrorKind::Name),
        };
        Ok(Ev::V(v))
    }

    fn criteria_pairs(&mut self, args: &[Expr], sheet: usize, pos: CellPos) -> R<Vec<(Area, Criterion)>> {
        if args.is_empty() || !args.len().is_multiple_of(2) {
            return Err(ErrorKind::Value);
        }
        let mut out = Vec::new();
        for pair in args.chunks(2) {
            let a = self.area(&pair[0], sheet, pos)?;
            let c = Criterion::new(self.scalar(&pair[1], sheet, pos));
            out.push((a, c));
        }
        let (h, w) = (out[0].0.height(), out[0].0.width());
        if out.iter().any(|(a, _)| a.height() != h || a.width() != w) {
            return Err(ErrorKind::Value);
        }
        Ok(out)
    }

    /// Walk the first criteria range; for every offset where all criteria match,
    /// count it and add the numeric value at the same offset in `target`.
    fn cond_fold(&mut self, pairs: &[(Area, Criterion)], target: Option<Area>) -> R<(f64, u64)> {
        let first = pairs[0].0;
        let Some(clipped) = self.clip(first) else {
            return Ok((0.0, 0));
        };
        let (mut sum, mut cnt) = (0.0, 0u64);
        for dr in 0..=(clipped.r2 - clipped.r1) {
            for dc in 0..=(clipped.c2 - clipped.c1) {
                let mut all = true;
                for (a, crit) in pairs {
                    let v = self.cell_value(a.sheet, CellPos::new(a.r1 + dr, a.c1 + dc));
                    if !crit.matches(&v) {
                        all = false;
                        break;
                    }
                }
                if !all {
                    continue;
                }
                match target {
                    Some(t) => match self.cell_value(t.sheet, CellPos::new(t.r1 + dr, t.c1 + dc)) {
                        Value::Number(x) | Value::Date(x) => {
                            sum += x;
                            cnt += 1;
                        }
                        Value::Error(e) => return Err(e),
                        _ => {}
                    },
                    None => cnt += 1,
                }
            }
        }
        Ok((sum, cnt))
    }

    fn line_value(&mut self, line: Area, k: u64) -> Value {
        if line.c1 == line.c2 {
            self.cell_value(line.sheet, CellPos::new(line.r1 + k as u32, line.c1))
        } else {
            self.cell_value(line.sheet, CellPos::new(line.r1, line.c1 + k as u32))
        }
    }

    fn line_len(line: &Area) -> u64 {
        if line.c1 == line.c2 {
            line.height()
        } else {
            line.width()
        }
    }

    /// mode 0: exact (wildcards for text); 1: largest <= key (ascending);
    /// -1: smallest >= key (descending).
    fn find_in_line(&mut self, line: Area, key: &Value, mode: i32) -> R<u64> {
        let len = Self::line_len(&line);
        if mode == 0 {
            let crit = Criterion::exact(key.clone());
            for k in 0..len {
                if crit.matches(&self.line_value(line, k)) {
                    return Ok(k);
                }
            }
            return Err(ErrorKind::NA);
        }
        let mut best = None;
        for k in 0..len {
            let v = self.line_value(line, k);
            if matches!(v, Value::Empty) {
                continue;
            }
            let ord = compare(&v, key);
            let ok = if mode > 0 { ord != Ordering::Greater } else { ord != Ordering::Less };
            if ok {
                best = Some(k);
                if ord == Ordering::Equal {
                    break;
                }
            } else {
                break;
            }
        }
        best.ok_or(ErrorKind::NA)
    }

    fn find_nearest(&mut self, line: Area, key: &Value, side: Ordering) -> Option<u64> {
        let mut best: Option<(u64, Value)> = None;
        for k in 0..Self::line_len(&line) {
            let v = self.line_value(line, k);
            if matches!(v, Value::Empty) {
                continue;
            }
            let ord = compare(&v, key);
            if ord == Ordering::Equal {
                return Some(k);
            }
            if ord == side && best.as_ref().is_none_or(|(_, b)| compare(&v, b) == side.reverse()) {
                best = Some((k, v));
            }
        }
        best.map(|(k, _)| k)
    }
}

fn pow(a: f64, b: f64) -> R<f64> {
    if a == 0.0 && b < 0.0 {
        return Err(ErrorKind::Div0);
    }
    let r = a.powf(b);
    if r.is_nan() {
        Err(ErrorKind::Num)
    } else {
        Ok(r)
    }
}

fn round_mode(x: f64, digits: i32, mode: &str) -> f64 {
    let f = 10f64.powi(digits);
    // Scale via string-free correction to avoid 2.675 -> 2.67 style float artefacts.
    let scaled = x * f;
    let scaled = if (scaled - scaled.round()).abs() < 1e-9 * scaled.abs().max(1.0) { scaled.round() } else { scaled };
    let r = match mode {
        "ROUNDUP" => scaled.abs().ceil() * scaled.signum(),
        "ROUNDDOWN" => scaled.trunc(),
        _ => {
            let nudged = scaled + scaled.signum() * scaled.abs() * f64::EPSILON * 4.0;
            nudged.abs().round() * scaled.signum()
        }
    };
    r / f
}

fn binary(op: BinOp, a: Value, b: Value) -> Value {
    use BinOp::*;
    match op {
        Eq | Ne | Lt | Gt | Le | Ge => {
            if let Value::Error(e) = a {
                return Value::Error(e);
            }
            if let Value::Error(e) = b {
                return Value::Error(e);
            }
            let ord = compare(&a, &b);
            Value::Bool(match op {
                Eq => ord == Ordering::Equal,
                Ne => ord != Ordering::Equal,
                Lt => ord == Ordering::Less,
                Gt => ord == Ordering::Greater,
                Le => ord != Ordering::Greater,
                _ => ord != Ordering::Less,
            })
        }
        Concat => match (a.to_text(), b.to_text()) {
            (Ok(x), Ok(y)) => Value::Text(x + &y),
            (Err(e), _) | (_, Err(e)) => Value::Error(e),
        },
        _ => {
            let date_a = matches!(a, Value::Date(_));
            let date_b = matches!(b, Value::Date(_));
            let (x, y) = match (a.to_number(), b.to_number()) {
                (Ok(x), Ok(y)) => (x, y),
                (Err(e), _) | (_, Err(e)) => return Value::Error(e),
            };
            let r = match op {
                Add => x + y,
                Sub => x - y,
                Mul => x * y,
                Div => {
                    if y == 0.0 {
                        return Value::Error(ErrorKind::Div0);
                    }
                    x / y
                }
                Pow => match pow(x, y) {
                    Ok(r) => r,
                    Err(e) => return Value::Error(e),
                },
                _ => unreachable!(),
            };
            // date ± days stays a date; date - date is a plain number of days.
            let is_date = matches!(op, Add | Sub) && (date_a ^ date_b) && (date_a || op == Add);
            if is_date {
                Value::Date(r)
            } else {
                Value::Number(r)
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CritOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// A COUNTIF-style criterion such as `">=10"`, `"<>"`, `"ap*e"`, `5`.
#[derive(Debug)]
struct Criterion {
    op: CritOp,
    value: Value,
}

impl Criterion {
    fn exact(value: Value) -> Self {
        Self { op: CritOp::Eq, value }
    }

    fn new(v: Value) -> Self {
        let Value::Text(s) = v else { return Self::exact(v) };
        let (op, rest) =
            [("<=", CritOp::Le), (">=", CritOp::Ge), ("<>", CritOp::Ne), ("<", CritOp::Lt), (">", CritOp::Gt), ("=", CritOp::Eq)]
                .into_iter()
                .find_map(|(p, op)| s.strip_prefix(p).map(|r| (op, r)))
                .unwrap_or((CritOp::Eq, s.as_str()));
        let value = if rest.is_empty() {
            Value::Empty
        } else if let Some(n) = parse_number(rest) {
            Value::Number(n)
        } else if let Some(d) = date::parse_iso(rest) {
            Value::Number(d)
        } else if rest.eq_ignore_ascii_case("true") {
            Value::Bool(true)
        } else if rest.eq_ignore_ascii_case("false") {
            Value::Bool(false)
        } else {
            Value::Text(rest.to_string())
        };
        Self { op, value }
    }

    fn eq_match(&self, cell: &Value) -> bool {
        match (&self.value, cell) {
            (Value::Empty, c) => matches!(c, Value::Empty) || matches!(c, Value::Text(s) if s.is_empty()),
            (Value::Number(x), Value::Number(y) | Value::Date(y)) => x == y,
            (Value::Number(x), Value::Text(t)) => parse_number(t) == Some(*x),
            (Value::Text(p), Value::Text(t)) => wildcard_match(p, t),
            (Value::Text(p), Value::Number(_) | Value::Date(_)) => wildcard_match(p, &cell.display()),
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Error(a), Value::Error(b)) => a == b,
            _ => false,
        }
    }

    fn matches(&self, cell: &Value) -> bool {
        match self.op {
            CritOp::Eq => self.eq_match(cell),
            CritOp::Ne => !self.eq_match(cell),
            op => {
                let ord = match (&self.value, cell) {
                    (Value::Number(x), Value::Number(y) | Value::Date(y)) => y.partial_cmp(x),
                    (Value::Text(x), Value::Text(y)) => Some(compare_text(y, x)),
                    _ => None,
                };
                matches!(
                    (op, ord),
                    (CritOp::Lt, Some(Ordering::Less))
                        | (CritOp::Gt, Some(Ordering::Greater))
                        | (CritOp::Le, Some(Ordering::Less | Ordering::Equal))
                        | (CritOp::Ge, Some(Ordering::Greater | Ordering::Equal))
                )
            }
        }
    }
}

/// Case-insensitive match with `*`, `?` and `~` escapes.
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let t: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    if !p.iter().any(|c| matches!(c, '*' | '?' | '~')) {
        return p == t;
    }
    // Tokenise into (char, is_literal)
    let mut toks = Vec::new();
    let mut i = 0;
    while i < p.len() {
        if p[i] == '~' && i + 1 < p.len() {
            toks.push((p[i + 1], true));
            i += 2;
        } else {
            toks.push((p[i], false));
            i += 1;
        }
    }
    let (mut ti, mut pi) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < toks.len() && (toks[pi] == ('?', false) || (toks[pi].0 == t[ti] && (toks[pi] != ('*', false)))) {
            ti += 1;
            pi += 1;
        } else if pi < toks.len() && toks[pi] == ('*', false) {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < toks.len() && toks[pi] == ('*', false) {
        pi += 1;
    }
    pi == toks.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards() {
        assert!(wildcard_match("ap*e", "Apple"));
        assert!(wildcard_match("a?c", "abc"));
        assert!(!wildcard_match("a?c", "abbc"));
        assert!(wildcard_match("*", ""));
        assert!(wildcard_match("100~*", "100*"));
        assert!(!wildcard_match("100~*", "1000"));
    }

    #[test]
    fn rounding() {
        assert_eq!(round_mode(2.675, 2, "ROUND"), 2.68);
        assert_eq!(round_mode(-2.5, 0, "ROUND"), -3.0);
        assert_eq!(round_mode(1234.0, -2, "ROUND"), 1200.0);
        assert_eq!(round_mode(3.21, 1, "ROUNDUP"), 3.3);
        assert_eq!(round_mode(-3.29, 1, "ROUNDDOWN"), -3.2);
    }
}
