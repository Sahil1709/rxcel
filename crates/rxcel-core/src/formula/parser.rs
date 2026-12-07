//! Tokenizer + Pratt parser for spreadsheet formulas.

use super::ast::{BinOp, Expr, RefPart, Reference, PREC_PERCENT, PREC_UNARY};
use crate::address::{parse_a1_ref, parse_col, parse_row};
use crate::value::ErrorKind;

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64, String),
    Str(String),
    Ident(String),
    QuotedSheet(String),
    Err(ErrorKind),
    Op(BinOp),
    Plus,
    Minus,
    Percent,
    LParen,
    RParen,
    Comma,
    Colon,
    Bang,
}

fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' | '\t' | '\r' | '\n' => i += 1,
            '"' => {
                let mut s = String::new();
                i += 1;
                loop {
                    match chars.get(i) {
                        None => return Err("unterminated string".into()),
                        Some('"') if chars.get(i + 1) == Some(&'"') => {
                            s.push('"');
                            i += 2;
                        }
                        Some('"') => {
                            i += 1;
                            break;
                        }
                        Some(&ch) => {
                            s.push(ch);
                            i += 1;
                        }
                    }
                }
                out.push(Tok::Str(s));
            }
            '\'' => {
                let mut s = String::new();
                i += 1;
                loop {
                    match chars.get(i) {
                        None => return Err("unterminated sheet name".into()),
                        Some('\'') if chars.get(i + 1) == Some(&'\'') => {
                            s.push('\'');
                            i += 2;
                        }
                        Some('\'') => {
                            i += 1;
                            break;
                        }
                        Some(&ch) => {
                            s.push(ch);
                            i += 1;
                        }
                    }
                }
                out.push(Tok::QuotedSheet(s));
            }
            '#' => {
                let rest: String = chars[i..].iter().take(8).collect();
                let err = ErrorKind::ALL
                    .into_iter()
                    .filter(|e| rest.to_ascii_uppercase().starts_with(e.as_str()))
                    .max_by_key(|e| e.as_str().len())
                    .ok_or_else(|| format!("unknown error literal near {rest}"))?;
                i += err.as_str().chars().count();
                out.push(Tok::Err(err));
            }
            '0'..='9' | '.' if c != '.' || chars.get(i + 1).is_some_and(|d| d.is_ascii_digit()) => {
                let start = i;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                // A digit run immediately followed by letters/$ is part of an identifier only
                // in odd cases like sheet names; numbers here are plain numbers.
                if i < chars.len() && chars[i] == '.' {
                    i += 1;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                    let save = i;
                    i += 1;
                    if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
                        i += 1;
                    }
                    if i < chars.len() && chars[i].is_ascii_digit() {
                        while i < chars.len() && chars[i].is_ascii_digit() {
                            i += 1;
                        }
                    } else {
                        i = save;
                    }
                }
                let text: String = chars[start..i].iter().collect();
                let n: f64 = text.parse().map_err(|_| format!("bad number {text}"))?;
                out.push(Tok::Num(n, text));
            }
            '+' => {
                out.push(Tok::Plus);
                i += 1;
            }
            '-' => {
                out.push(Tok::Minus);
                i += 1;
            }
            '*' => {
                out.push(Tok::Op(BinOp::Mul));
                i += 1;
            }
            '/' => {
                out.push(Tok::Op(BinOp::Div));
                i += 1;
            }
            '^' => {
                out.push(Tok::Op(BinOp::Pow));
                i += 1;
            }
            '&' => {
                out.push(Tok::Op(BinOp::Concat));
                i += 1;
            }
            '%' => {
                out.push(Tok::Percent);
                i += 1;
            }
            '(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            ',' | ';' => {
                out.push(Tok::Comma);
                i += 1;
            }
            ':' => {
                out.push(Tok::Colon);
                i += 1;
            }
            '!' => {
                out.push(Tok::Bang);
                i += 1;
            }
            '=' => {
                out.push(Tok::Op(BinOp::Eq));
                i += 1;
            }
            '<' => match chars.get(i + 1) {
                Some('=') => {
                    out.push(Tok::Op(BinOp::Le));
                    i += 2;
                }
                Some('>') => {
                    out.push(Tok::Op(BinOp::Ne));
                    i += 2;
                }
                _ => {
                    out.push(Tok::Op(BinOp::Lt));
                    i += 1;
                }
            },
            '>' => {
                if chars.get(i + 1) == Some(&'=') {
                    out.push(Tok::Op(BinOp::Ge));
                    i += 2;
                } else {
                    out.push(Tok::Op(BinOp::Gt));
                    i += 1;
                }
            }
            c if c.is_alphabetic() || c == '_' || c == '$' || c == '\\' => {
                let start = i;
                while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '$' | '.' | '\\')) {
                    i += 1;
                }
                out.push(Tok::Ident(chars[start..i].iter().collect()));
            }
            other => return Err(format!("unexpected character '{other}'")),
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn peek_at(&self, k: usize) -> Option<&Tok> {
        self.toks.get(self.pos + k)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }

    fn expect(&mut self, t: Tok) -> Result<(), String> {
        match self.next() {
            Some(ref got) if *got == t => Ok(()),
            got => Err(format!("expected {t:?}, found {got:?}")),
        }
    }

    fn expr(&mut self, min_prec: u8) -> Result<Expr, String> {
        let mut lhs = self.prefix()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Percent) => {
                    if PREC_PERCENT < min_prec {
                        break;
                    }
                    self.pos += 1;
                    lhs = Expr::Percent(Box::new(lhs));
                    continue;
                }
                Some(Tok::Op(op)) => *op,
                Some(Tok::Plus) => BinOp::Add,
                Some(Tok::Minus) => BinOp::Sub,
                _ => break,
            };
            let p = op.precedence();
            if p < min_prec {
                break;
            }
            self.pos += 1;
            let rhs = self.expr(p + 1)?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn prefix(&mut self) -> Result<Expr, String> {
        match self.next() {
            Some(Tok::Minus) => Ok(Expr::Neg(Box::new(self.expr(PREC_UNARY)?))),
            Some(Tok::Plus) => self.expr(PREC_UNARY),
            Some(Tok::Str(s)) => Ok(Expr::Text(s)),
            Some(Tok::Err(e)) => Ok(Expr::Error(e)),
            Some(Tok::LParen) => {
                let e = self.expr(0)?;
                self.expect(Tok::RParen)?;
                Ok(e)
            }
            Some(Tok::Num(n, text)) => {
                // Row range like 1:3
                if self.peek() == Some(&Tok::Colon) {
                    if let Some(Tok::Num(_, t2)) = self.peek_at(1).cloned() {
                        if let (Some(a), Some(b)) = (parse_row(&text), parse_row(&t2)) {
                            self.pos += 2;
                            return Ok(Expr::Ref(Reference { sheet: None, start: row_part(a, false), end: Some(row_part(b, false)) }));
                        }
                    }
                }
                Ok(Expr::Number(n))
            }
            Some(Tok::QuotedSheet(name)) => {
                self.expect(Tok::Bang)?;
                self.reference(Some(name))
            }
            Some(Tok::Ident(id)) => {
                if self.peek() == Some(&Tok::Bang) {
                    self.pos += 1;
                    return self.reference(Some(id));
                }
                if self.peek() == Some(&Tok::LParen) {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if self.peek() != Some(&Tok::RParen) {
                        loop {
                            // Empty argument, e.g. IF(A1,,1)
                            if matches!(self.peek(), Some(Tok::Comma) | Some(Tok::RParen)) {
                                args.push(Expr::Missing);
                            } else {
                                args.push(self.expr(0)?);
                            }
                            if self.peek() == Some(&Tok::Comma) {
                                self.pos += 1;
                            } else {
                                break;
                            }
                        }
                    }
                    self.expect(Tok::RParen)?;
                    let mut name = id.to_ascii_uppercase();
                    if let Some(stripped) = name.strip_prefix("_XLFN.") {
                        name = stripped.to_string();
                    }
                    return Ok(Expr::Func(name, args));
                }
                let up = id.to_ascii_uppercase();
                if up == "TRUE" {
                    return Ok(Expr::Bool(true));
                }
                if up == "FALSE" {
                    return Ok(Expr::Bool(false));
                }
                self.pos -= 1;
                self.reference(None)
            }
            other => Err(format!("unexpected token {other:?}")),
        }
    }

    /// Parse a cell/range/column/row reference (after an optional `Sheet!`).
    fn reference(&mut self, sheet: Option<String>) -> Result<Expr, String> {
        let first = self.next().ok_or("expected reference")?;
        let start = match &first {
            Tok::Ident(id) => {
                if let Some(r) = parse_a1_ref(id) {
                    RefPart { row: Some(r.pos.row), col: Some(r.pos.col), row_abs: r.row_abs, col_abs: r.col_abs }
                } else if let Some(p) = col_only(id).filter(|_| self.peek() == Some(&Tok::Colon)) {
                    p
                } else if let Some(p) = row_only(id).filter(|_| self.peek() == Some(&Tok::Colon)) {
                    p
                } else if sheet.is_none() {
                    return Ok(Expr::Name(id.clone()));
                } else {
                    return Err(format!("bad reference {id}"));
                }
            }
            Tok::Num(_, t) => match parse_row(t) {
                Some(r) if self.peek() == Some(&Tok::Colon) => row_part(r, false),
                _ => return Err("bad reference".into()),
            },
            other => return Err(format!("expected reference, found {other:?}")),
        };
        let mut end = None;
        if self.peek() == Some(&Tok::Colon) {
            self.pos += 1;
            let second = self.next().ok_or("expected range end")?;
            let p = match &second {
                Tok::Ident(id) => parse_a1_ref(id)
                    .map(|r| RefPart { row: Some(r.pos.row), col: Some(r.pos.col), row_abs: r.row_abs, col_abs: r.col_abs })
                    .or_else(|| col_only(id))
                    .or_else(|| row_only(id))
                    .ok_or_else(|| format!("bad range end {id}"))?,
                Tok::Num(_, t) => row_part(parse_row(t).ok_or("bad row")?, false),
                other => return Err(format!("bad range end {other:?}")),
            };
            // Shapes must agree: A1:B2, A:B, 1:2.
            if p.row.is_some() != start.row.is_some() || p.col.is_some() != start.col.is_some() {
                return Err("mismatched range".into());
            }
            end = Some(p);
        } else if start.row.is_none() || start.col.is_none() {
            return Err("incomplete reference".into());
        }
        Ok(Expr::Ref(Reference { sheet, start, end }))
    }
}

fn row_part(row: u32, abs: bool) -> RefPart {
    RefPart { row: Some(row), col: None, row_abs: abs, col_abs: false }
}

fn col_only(id: &str) -> Option<RefPart> {
    let (abs, rest) = match id.strip_prefix('$') {
        Some(r) => (true, r),
        None => (false, id),
    };
    parse_col(rest).map(|c| RefPart { row: None, col: Some(c), row_abs: false, col_abs: abs })
}

fn row_only(id: &str) -> Option<RefPart> {
    let rest = id.strip_prefix('$')?;
    parse_row(rest).map(|r| row_part(r, true))
}

/// Parse formula text (with or without the leading `=`).
pub fn parse_expr(src: &str) -> Result<Expr, String> {
    let body = src.strip_prefix('=').unwrap_or(src);
    let toks = lex(body)?;
    if toks.is_empty() {
        return Err("empty formula".into());
    }
    let mut p = Parser { toks, pos: 0 };
    let e = p.expr(0)?;
    if p.pos < p.toks.len() {
        return Err(format!("unexpected {:?}", p.toks[p.pos]));
    }
    Ok(e)
}

/// Parse, turning syntax errors into an `#ERROR!` value so the cell still
/// keeps its text and shows a clear error.
pub fn parse(src: &str) -> Expr {
    parse_expr(src).unwrap_or(Expr::Error(ErrorKind::Parse))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(s: &str) -> String {
        parse_expr(s).unwrap_or_else(|e| panic!("{s}: {e}")).to_formula()
    }

    #[test]
    fn roundtrips() {
        for f in [
            "=1+2*3",
            "=(1+2)*3",
            "=SUM(A1:B10)",
            "=$A$1+B$2+$C3",
            "=IF(A1>=10,\"big\",\"small\")",
            "=Sheet2!A1",
            "='My Sheet'!A1:B2",
            "=SUM(A:A)",
            "=SUM(1:3)",
            "=-A1^2",
            "=50%",
            "=\"a\"\"b\"&C1",
            "=#N/A",
            "=1-2-3",
            "=1-(2-3)",
            "=2^3^2",
            "=A1<>B1",
            "=COUNTIF(A1:A9,\">5\")",
        ] {
            assert_eq!(rt(f), f, "roundtrip {f}");
        }
    }

    #[test]
    fn normalises() {
        assert_eq!(rt("= sum( a1 : b2 ) "), "=SUM(A1:B2)");
        assert_eq!(rt("=_xlfn.CONCAT(A1,B1)"), "=CONCAT(A1,B1)");
        assert_eq!(rt("=sheet2!$a$1"), "=sheet2!$A$1");
    }

    #[test]
    fn errors() {
        assert!(parse_expr("=1+").is_err());
        assert!(parse_expr("=SUM(1,2").is_err());
        assert!(parse_expr("=\"abc").is_err());
        assert_eq!(parse_expr("=foo").unwrap(), Expr::Name("foo".into()));
    }
}
