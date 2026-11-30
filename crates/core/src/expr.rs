//! A small, safe expression language for derived values, conditional colors and
//! conditional visibility.
//!
//! Supported: numbers, metric ids (`gpu.temp`, `cpu.core3.util`), `x` / `value` (the
//! widget's own value), `+ - * / %`, comparisons, `&& || !`, `cond ? a : b`, and the
//! functions `min max abs round floor ceil clamp sqrt avg`. There are no loops,
//! assignments or side effects; source length and nesting depth are bounded. A missing
//! metric makes the whole result `None` (rendered as N/A) instead of inventing a value.

use crate::metrics::MetricSource;

const MAX_LEN: usize = 512;
const MAX_DEPTH: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num(f64),
    Var(String),
    SelfValue,
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(Func, Vec<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Func {
    Min,
    Max,
    Abs,
    Round,
    Floor,
    Ceil,
    Clamp,
    Sqrt,
    Avg,
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Op(&'static str),
    LParen,
    RParen,
    Comma,
    Question,
    Colon,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn tokenize(src: &str) -> Result<Vec<Tok>, ParseError> {
    if src.len() > MAX_LEN {
        return Err(ParseError(format!("expression longer than {MAX_LEN} characters")));
    }
    let b = src.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i] as char;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && i + 1 < b.len() && (b[i + 1] as char).is_ascii_digit()) {
            let start = i;
            while i < b.len() && ((b[i] as char).is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            let n: f64 = src[start..i].parse().map_err(|_| ParseError(format!("bad number {:?}", &src[start..i])))?;
            out.push(Tok::Num(n));
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') {
                i += 1;
            }
            out.push(Tok::Ident(src[start..i].trim_end_matches('.').to_string()));
            continue;
        }
        let two = if i + 1 < b.len() { &src[i..i + 2] } else { "" };
        let op2 = ["<=", ">=", "==", "!=", "&&", "||"].iter().find(|o| **o == two);
        if let Some(o) = op2 {
            out.push(Tok::Op(o));
            i += 2;
            continue;
        }
        let tok = match c {
            '+' => Tok::Op("+"),
            '-' => Tok::Op("-"),
            '*' => Tok::Op("*"),
            '/' => Tok::Op("/"),
            '%' => Tok::Op("%"),
            '<' => Tok::Op("<"),
            '>' => Tok::Op(">"),
            '!' => Tok::Op("!"),
            '(' => Tok::LParen,
            ')' => Tok::RParen,
            ',' => Tok::Comma,
            '?' => Tok::Question,
            ':' => Tok::Colon,
            _ => return Err(ParseError(format!("unexpected character {c:?}"))),
        };
        out.push(tok);
        i += 1;
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    depth: usize,
}

fn binop(s: &str) -> Option<(Op, u8)> {
    Some(match s {
        "||" => (Op::Or, 1),
        "&&" => (Op::And, 2),
        "==" => (Op::Eq, 3),
        "!=" => (Op::Ne, 3),
        "<" => (Op::Lt, 4),
        "<=" => (Op::Le, 4),
        ">" => (Op::Gt, 4),
        ">=" => (Op::Ge, 4),
        "+" => (Op::Add, 5),
        "-" => (Op::Sub, 5),
        "*" => (Op::Mul, 6),
        "/" => (Op::Div, 6),
        "%" => (Op::Rem, 6),
        _ => return None,
    })
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }

    fn enter(&mut self) -> Result<(), ParseError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(ParseError("expression nested too deeply".into()));
        }
        Ok(())
    }

    fn expr(&mut self) -> Result<Expr, ParseError> {
        self.enter()?;
        let cond = self.binary(0)?;
        let r = if self.peek() == Some(&Tok::Question) {
            self.pos += 1;
            let a = self.expr()?;
            if self.next() != Some(Tok::Colon) {
                return Err(ParseError("expected ':' in conditional".into()));
            }
            let b = self.expr()?;
            Expr::Cond(Box::new(cond), Box::new(a), Box::new(b))
        } else {
            cond
        };
        self.depth -= 1;
        Ok(r)
    }

    fn binary(&mut self, min_prec: u8) -> Result<Expr, ParseError> {
        let mut lhs = self.unary()?;
        while let Some(Tok::Op(s)) = self.peek() {
            let Some((op, prec)) = binop(s) else { break };
            if prec < min_prec {
                break;
            }
            self.pos += 1;
            let rhs = self.binary(prec + 1)?;
            lhs = Expr::Bin(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> Result<Expr, ParseError> {
        self.enter()?;
        let r = match self.next() {
            Some(Tok::Op("-")) => Expr::Neg(Box::new(self.unary()?)),
            Some(Tok::Op("!")) => Expr::Not(Box::new(self.unary()?)),
            Some(Tok::Op("+")) => self.unary()?,
            Some(Tok::Num(n)) => Expr::Num(n),
            Some(Tok::LParen) => {
                let e = self.expr()?;
                if self.next() != Some(Tok::RParen) {
                    return Err(ParseError("expected ')'".into()));
                }
                e
            }
            Some(Tok::Ident(name)) => {
                if self.peek() == Some(&Tok::LParen) {
                    self.pos += 1;
                    let func = match name.as_str() {
                        "min" => Func::Min,
                        "max" => Func::Max,
                        "abs" => Func::Abs,
                        "round" => Func::Round,
                        "floor" => Func::Floor,
                        "ceil" => Func::Ceil,
                        "clamp" => Func::Clamp,
                        "sqrt" => Func::Sqrt,
                        "avg" => Func::Avg,
                        other => return Err(ParseError(format!("unknown function {other:?}"))),
                    };
                    let mut args = Vec::new();
                    if self.peek() != Some(&Tok::RParen) {
                        loop {
                            args.push(self.expr()?);
                            match self.next() {
                                Some(Tok::Comma) => continue,
                                Some(Tok::RParen) => break,
                                _ => return Err(ParseError("expected ',' or ')'".into())),
                            }
                        }
                    } else {
                        self.pos += 1;
                    }
                    let ok = match func {
                        Func::Abs | Func::Round | Func::Floor | Func::Ceil | Func::Sqrt => args.len() == 1,
                        Func::Clamp => args.len() == 3,
                        Func::Min | Func::Max | Func::Avg => !args.is_empty() && args.len() <= 16,
                    };
                    if !ok {
                        return Err(ParseError(format!("wrong number of arguments for {name}")));
                    }
                    Expr::Call(func, args)
                } else if name == "x" || name == "value" {
                    Expr::SelfValue
                } else if name == "true" {
                    Expr::Num(1.0)
                } else if name == "false" {
                    Expr::Num(0.0)
                } else {
                    Expr::Var(name)
                }
            }
            Some(t) => return Err(ParseError(format!("unexpected {t:?}"))),
            None => return Err(ParseError("unexpected end of expression".into())),
        };
        self.depth -= 1;
        Ok(r)
    }
}

pub fn parse(src: &str) -> Result<Expr, ParseError> {
    let toks = tokenize(src)?;
    if toks.is_empty() {
        return Err(ParseError("empty expression".into()));
    }
    let mut p = Parser { toks, pos: 0, depth: 0 };
    let e = p.expr()?;
    if p.pos != p.toks.len() {
        return Err(ParseError(format!("unexpected {:?}", p.toks[p.pos])));
    }
    Ok(e)
}

fn truthy(v: f64) -> bool {
    v != 0.0 && !v.is_nan()
}

impl Expr {
    pub fn eval(&self, src: &dyn MetricSource, x: Option<f64>) -> Option<f64> {
        let b = |v: bool| if v { 1.0 } else { 0.0 };
        let r = match self {
            Expr::Num(n) => *n,
            Expr::Var(id) => src.value(id)?,
            Expr::SelfValue => x?,
            Expr::Neg(e) => -e.eval(src, x)?,
            Expr::Not(e) => b(!truthy(e.eval(src, x)?)),
            Expr::Bin(op, l, r) => {
                // Short-circuit logic still needs both sides to be known for `&&`/`||`
                // only when the left side does not decide the result.
                match op {
                    Op::And => {
                        let a = l.eval(src, x)?;
                        if !truthy(a) {
                            return Some(0.0);
                        }
                        return Some(b(truthy(r.eval(src, x)?)));
                    }
                    Op::Or => {
                        let a = l.eval(src, x)?;
                        if truthy(a) {
                            return Some(1.0);
                        }
                        return Some(b(truthy(r.eval(src, x)?)));
                    }
                    _ => {}
                }
                let a = l.eval(src, x)?;
                let c = r.eval(src, x)?;
                match op {
                    Op::Add => a + c,
                    Op::Sub => a - c,
                    Op::Mul => a * c,
                    Op::Div => {
                        if c == 0.0 {
                            return None;
                        }
                        a / c
                    }
                    Op::Rem => {
                        if c == 0.0 {
                            return None;
                        }
                        a % c
                    }
                    Op::Lt => b(a < c),
                    Op::Le => b(a <= c),
                    Op::Gt => b(a > c),
                    Op::Ge => b(a >= c),
                    Op::Eq => b((a - c).abs() < 1e-9),
                    Op::Ne => b((a - c).abs() >= 1e-9),
                    Op::And | Op::Or => unreachable!(),
                }
            }
            Expr::Cond(c, a, e) => {
                if truthy(c.eval(src, x)?) {
                    a.eval(src, x)?
                } else {
                    e.eval(src, x)?
                }
            }
            Expr::Call(f, args) => {
                let mut vals = [0.0f64; 16];
                for (i, a) in args.iter().enumerate() {
                    vals[i] = a.eval(src, x)?;
                }
                let v = &vals[..args.len()];
                match f {
                    Func::Min => v.iter().copied().fold(f64::INFINITY, f64::min),
                    Func::Max => v.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                    Func::Avg => v.iter().sum::<f64>() / v.len() as f64,
                    Func::Abs => v[0].abs(),
                    Func::Round => v[0].round(),
                    Func::Floor => v[0].floor(),
                    Func::Ceil => v[0].ceil(),
                    Func::Sqrt => {
                        if v[0] < 0.0 {
                            return None;
                        }
                        v[0].sqrt()
                    }
                    Func::Clamp => v[0].clamp(v[1].min(v[2]), v[2].max(v[1])),
                }
            }
        };
        r.is_finite().then_some(r)
    }

    /// Metric ids referenced by this expression.
    pub fn vars(&self, out: &mut Vec<String>) {
        match self {
            Expr::Var(v) => out.push(v.clone()),
            Expr::Neg(e) | Expr::Not(e) => e.vars(out),
            Expr::Bin(_, a, b) => {
                a.vars(out);
                b.vars(out);
            }
            Expr::Cond(a, b, c) => {
                a.vars(out);
                b.vars(out);
                c.vars(out);
            }
            Expr::Call(_, args) => args.iter().for_each(|a| a.vars(out)),
            Expr::Num(_) | Expr::SelfValue => {}
        }
    }
}

/// Parses and caches expressions by source text. Rendering evaluates the same few
/// expressions every frame, so parsing once avoids per-frame allocation.
#[derive(Default)]
pub struct ExprCache {
    map: std::collections::HashMap<String, Result<Expr, ParseError>>,
}

impl ExprCache {
    pub fn get(&mut self, src: &str) -> Result<&Expr, &ParseError> {
        if !self.map.contains_key(src) {
            if self.map.len() > 512 {
                self.map.clear();
            }
            self.map.insert(src.to_string(), parse(src));
        }
        self.map.get(src).expect("inserted").as_ref()
    }

    pub fn eval(&mut self, src: &str, metrics: &dyn MetricSource, x: Option<f64>) -> Option<f64> {
        self.get(src).ok()?.eval(metrics, x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::{Telemetry, Unit};

    fn tel() -> Telemetry {
        let mut t = Telemetry::default();
        t.set("gpu.temp", 70.0, Unit::Celsius);
        t.set("cpu.core3.util", 25.0, Unit::Percent);
        t
    }

    fn ev(s: &str, x: Option<f64>) -> Option<f64> {
        parse(s).unwrap().eval(&tel(), x)
    }

    #[test]
    fn arithmetic_and_precedence() {
        assert_eq!(ev("1 + 2 * 3", None), Some(7.0));
        assert_eq!(ev("(1 + 2) * 3", None), Some(9.0));
        assert_eq!(ev("-2 * -3", None), Some(6.0));
        assert_eq!(ev("10 % 4", None), Some(2.0));
    }

    #[test]
    fn metrics_and_self() {
        assert_eq!(ev("gpu.temp * 9 / 5 + 32", None), Some(158.0));
        assert_eq!(ev("x / 1024", Some(2048.0)), Some(2.0));
        assert_eq!(ev("cpu.core3.util > 20 && gpu.temp < 80", None), Some(1.0));
        assert_eq!(ev("gpu.temp > 80 ? 1 : 2", None), Some(2.0));
    }

    #[test]
    fn missing_metric_is_none_not_zero() {
        assert_eq!(ev("gpu.hotspot + 1", None), None);
        assert_eq!(ev("x", None), None);
        assert_eq!(ev("1 / 0", None), None);
    }

    #[test]
    fn functions() {
        assert_eq!(ev("max(1, gpu.temp, 3)", None), Some(70.0));
        assert_eq!(ev("clamp(150, 0, 100)", None), Some(100.0));
        assert_eq!(ev("round(2.6)", None), Some(3.0));
        assert_eq!(ev("avg(2, 4)", None), Some(3.0));
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse("").is_err());
        assert!(parse("1 +").is_err());
        assert!(parse("system(1)").is_err());
        assert!(parse("a = 1").is_err());
        assert!(parse(&"(".repeat(100)).is_err());
        assert!(parse(&"1+".repeat(400)).is_err());
        assert!(parse("abs(1, 2)").is_err());
    }
}
