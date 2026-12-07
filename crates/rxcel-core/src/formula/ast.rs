//! Formula syntax tree, printer and reference rewriting (for row/column
//! insertion, deletion, copy-paste and sheet renames).

use crate::address::col_name;
use crate::value::ErrorKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Pow => "^",
            BinOp::Concat => "&",
            BinOp::Eq => "=",
            BinOp::Ne => "<>",
            BinOp::Lt => "<",
            BinOp::Gt => ">",
            BinOp::Le => "<=",
            BinOp::Ge => ">=",
        }
    }

    /// Binding power; higher binds tighter. All binary operators are left-associative.
    pub fn precedence(self) -> u8 {
        match self {
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => 1,
            BinOp::Concat => 2,
            BinOp::Add | BinOp::Sub => 3,
            BinOp::Mul | BinOp::Div => 4,
            BinOp::Pow => 5,
        }
    }
}

pub const PREC_PERCENT: u8 = 6;
pub const PREC_UNARY: u8 = 7;

/// One corner of a reference. `None` row means "whole column" (`A:A`),
/// `None` col means "whole row" (`1:1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefPart {
    pub row: Option<u32>,
    pub col: Option<u32>,
    pub row_abs: bool,
    pub col_abs: bool,
}

impl RefPart {
    pub fn cell(row: u32, col: u32) -> Self {
        Self { row: Some(row), col: Some(col), row_abs: false, col_abs: false }
    }

    fn write(&self, out: &mut String) {
        if let Some(c) = self.col {
            if self.col_abs {
                out.push('$');
            }
            out.push_str(&col_name(c));
        }
        if let Some(r) = self.row {
            if self.row_abs {
                out.push('$');
            }
            out.push_str(&(r as u64 + 1).to_string());
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reference {
    pub sheet: Option<String>,
    pub start: RefPart,
    /// `Some` for ranges (`A1:B2`, `A:A`, `1:3`).
    pub end: Option<RefPart>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Number(f64),
    Text(String),
    Bool(bool),
    Error(ErrorKind),
    Ref(Reference),
    /// Unknown identifier (named ranges are not supported yet) -> `#NAME?`.
    Name(String),
    Neg(Box<Expr>),
    Percent(Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Func(String, Vec<Expr>),
    /// An omitted function argument, as in `IF(A1,,1)`.
    Missing,
}

pub fn needs_sheet_quotes(name: &str) -> bool {
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_alphabetic() || c == '_');
    !(first_ok && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.'))
}

pub fn quote_sheet(name: &str) -> String {
    if needs_sheet_quotes(name) {
        format!("'{}'", name.replace('\'', "''"))
    } else {
        name.to_string()
    }
}

impl Expr {
    fn precedence(&self) -> u8 {
        match self {
            Expr::Binary(op, ..) => op.precedence(),
            Expr::Percent(_) => PREC_PERCENT,
            Expr::Neg(_) => PREC_UNARY,
            _ => u8::MAX,
        }
    }

    /// Canonical formula text, including the leading `=`.
    pub fn to_formula(&self) -> String {
        let mut s = String::from("=");
        self.write(&mut s);
        s
    }

    fn write_child(&self, out: &mut String, parent_prec: u8, right: bool) {
        let p = self.precedence();
        let paren = p < parent_prec || (right && p == parent_prec);
        if paren {
            out.push('(');
        }
        self.write(out);
        if paren {
            out.push(')');
        }
    }

    pub fn write(&self, out: &mut String) {
        match self {
            Expr::Number(n) => out.push_str(&format!("{}", n)),
            Expr::Text(t) => {
                out.push('"');
                out.push_str(&t.replace('"', "\"\""));
                out.push('"');
            }
            Expr::Bool(b) => out.push_str(if *b { "TRUE" } else { "FALSE" }),
            Expr::Error(e) => out.push_str(e.as_str()),
            Expr::Name(n) => out.push_str(n),
            Expr::Missing => {}
            Expr::Ref(r) => {
                if let Some(s) = &r.sheet {
                    out.push_str(&quote_sheet(s));
                    out.push('!');
                }
                r.start.write(out);
                if let Some(e) = &r.end {
                    out.push(':');
                    e.write(out);
                }
            }
            Expr::Neg(e) => {
                out.push('-');
                e.write_child(out, PREC_UNARY, false);
            }
            Expr::Percent(e) => {
                e.write_child(out, PREC_PERCENT, false);
                out.push('%');
            }
            Expr::Binary(op, a, b) => {
                a.write_child(out, op.precedence(), false);
                out.push_str(op.symbol());
                b.write_child(out, op.precedence(), true);
            }
            Expr::Func(name, args) => {
                out.push_str(name);
                out.push('(');
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    a.write(out);
                }
                out.push(')');
            }
        }
    }

    /// Visit every node mutably, children first. The callback may replace the node.
    pub fn walk_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        match self {
            Expr::Neg(e) | Expr::Percent(e) => e.walk_mut(f),
            Expr::Binary(_, a, b) => {
                a.walk_mut(f);
                b.walk_mut(f);
            }
            Expr::Func(_, args) => args.iter_mut().for_each(|a| a.walk_mut(f)),
            _ => {}
        }
        f(self);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Row,
    Col,
}

fn part_index(p: &RefPart, axis: Axis) -> Option<u32> {
    match axis {
        Axis::Row => p.row,
        Axis::Col => p.col,
    }
}

fn set_part_index(p: &mut RefPart, axis: Axis, v: u32) {
    match axis {
        Axis::Row => p.row = Some(v),
        Axis::Col => p.col = Some(v),
    }
}

/// Adjust references after inserting (`delta > 0`) or deleting (`delta < 0`)
/// `|delta|` rows/columns at `at` in `target_sheet`. `own_sheet` is the sheet
/// the formula lives in (for unqualified refs). Returns true if anything changed.
pub fn adjust_for_structure(expr: &mut Expr, own_sheet: &str, target_sheet: &str, axis: Axis, at: u32, delta: i64) -> bool {
    let mut changed = false;
    expr.walk_mut(&mut |node| {
        let Expr::Ref(r) = node else { return };
        let sheet = r.sheet.as_deref().unwrap_or(own_sheet);
        if !sheet.eq_ignore_ascii_case(target_sheet) {
            return;
        }
        let at64 = at as i64;
        if delta > 0 {
            let mut bump = |p: &mut RefPart| {
                if let Some(i) = part_index(p, axis) {
                    if i as i64 >= at64 {
                        set_part_index(p, axis, (i as i64 + delta).min(crate::address::MAX_INDEX as i64) as u32);
                        changed = true;
                    }
                }
            };
            bump(&mut r.start);
            if let Some(e) = &mut r.end {
                bump(e);
            }
            return;
        }
        let n = -delta;
        let del_end = at64 + n; // exclusive
        let start_i = part_index(&r.start, axis);
        match &mut r.end {
            None => {
                if let Some(i) = start_i {
                    let i = i as i64;
                    if i >= at64 && i < del_end {
                        *node = Expr::Error(ErrorKind::Ref);
                        changed = true;
                    } else if i >= del_end {
                        set_part_index(&mut r.start, axis, (i - n) as u32);
                        changed = true;
                    }
                }
            }
            Some(end) => {
                let (Some(a), Some(b)) = (start_i, part_index(end, axis)) else { return };
                let (a, b) = (a as i64, b as i64);
                let (lo, hi) = (a.min(b), a.max(b));
                if lo >= at64 && hi < del_end {
                    *node = Expr::Error(ErrorKind::Ref);
                    changed = true;
                    return;
                }
                let map_lo = if lo < at64 {
                    lo
                } else if lo < del_end {
                    at64
                } else {
                    lo - n
                };
                let map_hi = if hi < at64 {
                    hi
                } else if hi < del_end {
                    at64 - 1
                } else {
                    hi - n
                };
                if (map_lo, map_hi) != (lo, hi) {
                    let (na, nb) = if a <= b { (map_lo, map_hi) } else { (map_hi, map_lo) };
                    set_part_index(&mut r.start, axis, na as u32);
                    set_part_index(end, axis, nb as u32);
                    changed = true;
                }
            }
        }
    });
    changed
}

/// Shift relative references by an offset (copy/paste, fill). References that
/// would fall off the grid become `#REF!`.
pub fn shift_relative(expr: &mut Expr, drow: i64, dcol: i64) {
    expr.walk_mut(&mut |node| {
        let Expr::Ref(r) = node else { return };
        let mut ok = true;
        let mut shift = |p: &mut RefPart| {
            if let (Some(row), false) = (p.row, p.row_abs) {
                let v = row as i64 + drow;
                if v < 0 {
                    ok = false;
                } else {
                    p.row = Some(v as u32);
                }
            }
            if let (Some(col), false) = (p.col, p.col_abs) {
                let v = col as i64 + dcol;
                if v < 0 {
                    ok = false;
                } else {
                    p.col = Some(v as u32);
                }
            }
        };
        shift(&mut r.start);
        if let Some(e) = &mut r.end {
            shift(e);
        }
        if !ok {
            *node = Expr::Error(ErrorKind::Ref);
        }
    });
}

/// Rename sheet references. Returns true if anything changed.
pub fn rename_sheet(expr: &mut Expr, old: &str, new: &str) -> bool {
    let mut changed = false;
    expr.walk_mut(&mut |node| {
        if let Expr::Ref(Reference { sheet: Some(s), .. }) = node {
            if s.eq_ignore_ascii_case(old) {
                *s = new.to_string();
                changed = true;
            }
        }
    });
    changed
}
