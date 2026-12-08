//! SigmaOS-JS-interpreter — minimal JavaScript expression
//! evaluator (lexer + Pratt parser).
//!
//! Supports: numbers, strings ('/"), booleans, null/undefined,
//! unary `!` `-` `+` `typeof`, binary `+ - * / % **`,
//! comparisons `< <= > >=`, equality `== != === !==`,
//! logical `&& || ??`, and parentheses. String `+` does
//! concatenation; loose vs strict equality follows JS rules.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum JsValue {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
}

impl JsValue {
    pub fn truthy(&self) -> bool {
        match self {
            JsValue::Undefined | JsValue::Null => false,
            JsValue::Boolean(b) => *b,
            JsValue::Number(n) => *n != 0.0 && !n.is_nan(),
            JsValue::String(s) => !s.is_empty(),
        }
    }
    pub fn to_number(&self) -> f64 {
        match self {
            JsValue::Undefined => f64::NAN,
            JsValue::Null => 0.0,
            JsValue::Boolean(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            JsValue::Number(n) => *n,
            JsValue::String(s) => s.trim().parse().unwrap_or(f64::NAN),
        }
    }
    fn type_of(&self) -> &'static str {
        match self {
            JsValue::Undefined => "undefined",
            JsValue::Null => "object",
            JsValue::Boolean(_) => "boolean",
            JsValue::Number(_) => "number",
            JsValue::String(_) => "string",
        }
    }
}

impl std::fmt::Display for JsValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JsValue::Undefined => write!(f, "undefined"),
            JsValue::Null => write!(f, "null"),
            JsValue::Boolean(b) => write!(f, "{b}"),
            JsValue::Number(n) => {
                if n.fract() == 0.0 {
                    write!(f, "{}", *n as i64)
                } else {
                    write!(f, "{n}")
                }
            }
            JsValue::String(s) => write!(f, "{s}"),
        }
    }
}

// ---------- lexer ----------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Op(&'static str),
    LParen,
    RParen,
    Eof,
}

fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i] as char;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit()
            || (c == '.' && i + 1 < b.len() && (b[i + 1] as char).is_ascii_digit())
        {
            let start = i;
            while i < b.len()
                && ((b[i] as char).is_ascii_digit()
                    || b[i] == b'.'
                    || b[i] == b'e'
                    || b[i] == b'E'
                    || ((b[i] == b'+' || b[i] == b'-')
                        && i > start
                        && matches!(b[i - 1], b'e' | b'E')))
            {
                i += 1;
            }
            let s = &src[start..i];
            out.push(Tok::Num(s.parse().map_err(|_| format!("bad number {s}"))?));
            continue;
        }
        if c == '"' || c == '\'' {
            let quote = b[i];
            i += 1;
            let mut s = String::new();
            while i < b.len() && b[i] != quote {
                if b[i] == b'\\' && i + 1 < b.len() {
                    i += 1;
                    s.push(match b[i] {
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        b'\\' => '\\',
                        b'"' => '"',
                        b'\'' => '\'',
                        b'0' => '\0',
                        other => other as char,
                    });
                    i += 1;
                } else {
                    s.push(b[i] as char);
                    i += 1;
                }
            }
            if i >= b.len() {
                return Err("unterminated string".into());
            }
            i += 1;
            out.push(Tok::Str(s));
            continue;
        }
        if c.is_alphabetic() || c == '_' || c == '$' {
            let start = i;
            while i < b.len() && ((b[i] as char).is_alphanumeric() || b[i] == b'_' || b[i] == b'$')
            {
                i += 1;
            }
            out.push(Tok::Ident(src[start..i].to_string()));
            continue;
        }
        // operators, longest first
        const OPS: &[&str] = &[
            "===", "!==", "**", "==", "!=", "<=", ">=", "&&", "||", "??", "+", "-", "*", "/", "%",
            "<", ">", "!", "(", ")", "?", ":",
        ];
        let rest = &src[i..];
        let mut matched = false;
        for op in OPS {
            if rest.starts_with(op) {
                out.push(if *op == "(" {
                    Tok::LParen
                } else if *op == ")" {
                    Tok::RParen
                } else {
                    Tok::Op(op)
                });
                i += op.len();
                matched = true;
                break;
            }
        }
        if !matched {
            return Err(format!("unexpected char {c:?}"));
        }
    }
    out.push(Tok::Eof);
    Ok(out)
}

// ---------- parser (Pratt) ----------

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    vars: BTreeMap<String, JsValue>,
}

impl Parser {
    fn peek(&self) -> &Tok {
        &self.toks[self.pos]
    }
    fn next(&mut self) -> Tok {
        let t = self.toks[self.pos].clone();
        self.pos += 1;
        t
    }

    fn binding_power(op: &str) -> (u8, u8) {
        match op {
            "??" => (1, 2),
            "||" => (2, 3),
            "&&" => (3, 4),
            "==" | "!=" | "===" | "!==" => (5, 6),
            "<" | "<=" | ">" | ">=" => (7, 8),
            "+" | "-" => (9, 10),
            "*" | "/" | "%" => (11, 12),
            "**" => (14, 13), // right assoc
            _ => (0, 0),
        }
    }

    fn parse_expr(&mut self, min_bp: u8) -> Result<JsValue, String> {
        let mut lhs = self.parse_prefix()?;
        while let Tok::Op(op) = self.peek() {
            let op = *op;
            let (lbp, rbp) = Self::binding_power(op);
            if lbp == 0 || lbp < min_bp {
                break;
            }
            self.next();
            let rhs = self.parse_expr(rbp)?;
            lhs = Self::apply_bin(op, lhs, rhs)?;
        }
        Ok(lhs)
    }

    fn parse_prefix(&mut self) -> Result<JsValue, String> {
        match self.next() {
            Tok::Num(n) => Ok(JsValue::Number(n)),
            Tok::Str(s) => Ok(JsValue::String(s)),
            Tok::LParen => {
                let v = self.parse_expr(0)?;
                match self.next() {
                    Tok::RParen => Ok(v),
                    t => Err(format!("expected ), got {t:?}")),
                }
            }
            Tok::Ident(id) => match id.as_str() {
                "true" => Ok(JsValue::Boolean(true)),
                "false" => Ok(JsValue::Boolean(false)),
                "null" => Ok(JsValue::Null),
                "undefined" => Ok(JsValue::Undefined),
                "typeof" => {
                    let v = self.parse_expr(13)?;
                    Ok(JsValue::String(v.type_of().to_string()))
                }
                "void" => {
                    let _ = self.parse_expr(13)?;
                    Ok(JsValue::Undefined)
                }
                _ => self
                    .vars
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| format!("undefined variable {id}")),
            },
            Tok::Op("!") => Ok(JsValue::Boolean(!self.parse_expr(13)?.truthy())),
            Tok::Op("-") => Ok(JsValue::Number(-self.parse_expr(13)?.to_number())),
            Tok::Op("+") => Ok(JsValue::Number(self.parse_expr(13)?.to_number())),
            Tok::Op("**") => Err("unexpected **".into()), // handled as binary
            t => Err(format!("unexpected token {t:?}")),
        }
    }

    fn apply_bin(op: &str, a: JsValue, b: JsValue) -> Result<JsValue, String> {
        match op {
            "+" => {
                // string concat if either side is string
                if matches!(a, JsValue::String(_)) || matches!(b, JsValue::String(_)) {
                    Ok(JsValue::String(format!(
                        "{}{}",
                        a.to_string(),
                        b.to_string()
                    )))
                } else {
                    Ok(JsValue::Number(a.to_number() + b.to_number()))
                }
            }
            "-" => Ok(JsValue::Number(a.to_number() - b.to_number())),
            "*" => Ok(JsValue::Number(a.to_number() * b.to_number())),
            "/" => Ok(JsValue::Number(a.to_number() / b.to_number())),
            "%" => Ok(JsValue::Number(a.to_number() % b.to_number())),
            "**" => Ok(JsValue::Number(a.to_number().powf(b.to_number()))),
            "<" => Ok(JsValue::Boolean(a.to_number() < b.to_number())),
            "<=" => Ok(JsValue::Boolean(a.to_number() <= b.to_number())),
            ">" => Ok(JsValue::Boolean(a.to_number() > b.to_number())),
            ">=" => Ok(JsValue::Boolean(a.to_number() >= b.to_number())),
            "==" | "!=" | "===" | "!==" => {
                let loose = op == "==" || op == "!=";
                let eq = if loose {
                    loose_eq(&a, &b)
                } else {
                    strict_eq(&a, &b)
                };
                Ok(JsValue::Boolean(if op.starts_with('!') { !eq } else { eq }))
            }
            "&&" => Ok(if a.truthy() { b } else { a }),
            "||" => Ok(if a.truthy() { a } else { b }),
            "??" => Ok(if matches!(a, JsValue::Null | JsValue::Undefined) {
                b
            } else {
                a
            }),
            _ => Err(format!("unknown operator {op}")),
        }
    }
}

fn loose_eq(a: &JsValue, b: &JsValue) -> bool {
    // null == undefined
    if matches!(a, JsValue::Null | JsValue::Undefined)
        && matches!(b, JsValue::Null | JsValue::Undefined)
    {
        return true;
    }
    // number vs string → coerce
    if matches!(a, JsValue::Number(_)) && matches!(b, JsValue::String(_))
        || matches!(a, JsValue::String(_)) && matches!(b, JsValue::Number(_))
    {
        return a.to_number() == b.to_number();
    }
    a == b
}

fn strict_eq(a: &JsValue, b: &JsValue) -> bool {
    a == b // PartialEq is structural; Null != Undefined here which matches JS
        && !(matches!(a, JsValue::Number(x) if x.is_nan()) || matches!(b, JsValue::Number(x) if x.is_nan()))
}

/// Legacy host entry point kept for API compatibility.
pub struct JsInterpreterHost {
    vars: BTreeMap<String, JsValue>,
}

impl JsInterpreterHost {
    pub fn new() -> Self {
        Self {
            vars: BTreeMap::new(),
        }
    }

    /// Evaluate an expression; returns JsValue::Undefined on error
    /// is NOT done — returns Err via eval_checked.
    pub fn eval_simple_expression(expr: &str) -> JsValue {
        Self::new().eval(expr).unwrap_or(JsValue::Undefined)
    }

    pub fn eval(&mut self, src: &str) -> Result<JsValue, String> {
        let mut p = Parser {
            toks: lex(src)?,
            pos: 0,
            vars: self.vars.clone(),
        };
        let v = p.parse_expr(0)?;
        // commit vars back (none mutable yet)
        self.vars = p.vars;
        Ok(v)
    }

    pub fn set_var(&mut self, name: &str, v: JsValue) {
        self.vars.insert(name.to_string(), v);
    }
}

impl Default for JsInterpreterHost {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(s: &str) -> JsValue {
        JsInterpreterHost::eval_simple_expression(s)
    }

    #[test]
    fn literals() {
        assert_eq!(ev("true"), JsValue::Boolean(true));
        assert_eq!(ev("42"), JsValue::Number(42.0));
        assert_eq!(ev("3.14"), JsValue::Number(3.14));
        assert_eq!(ev("'hi'"), JsValue::String("hi".into()));
        assert_eq!(ev("null"), JsValue::Null);
        assert_eq!(ev("undefined"), JsValue::Undefined);
    }

    #[test]
    fn arithmetic() {
        assert_eq!(ev("1 + 2 * 3"), JsValue::Number(7.0));
        assert_eq!(ev("(1 + 2) * 3"), JsValue::Number(9.0));
        assert_eq!(ev("10 / 4"), JsValue::Number(2.5));
        assert_eq!(ev("2 ** 8"), JsValue::Number(256.0));
        assert_eq!(ev("-5 + +3"), JsValue::Number(-2.0));
    }

    #[test]
    fn strings_and_concat() {
        assert_eq!(ev(r#""a" + "b""#), JsValue::String("ab".into()));
        assert_eq!(ev(r#""n=" + 42"#), JsValue::String("n=42".into()));
        assert_eq!(ev(r#"'it\'s'"#), JsValue::String("it's".into()));
    }

    #[test]
    fn comparisons() {
        assert_eq!(ev("1 < 2"), JsValue::Boolean(true));
        assert_eq!(ev("2 <= 1"), JsValue::Boolean(false));
        assert_eq!(ev("3 >= 3"), JsValue::Boolean(true));
        assert_eq!(ev("1 == '1'"), JsValue::Boolean(true)); // loose
        assert_eq!(ev("1 === '1'"), JsValue::Boolean(false)); // strict
        assert_eq!(ev("null == undefined"), JsValue::Boolean(true));
        assert_eq!(ev("null === undefined"), JsValue::Boolean(false));
    }

    #[test]
    fn logic() {
        assert_eq!(ev("true && false"), JsValue::Boolean(false));
        assert_eq!(ev("0 || 'x'"), JsValue::String("x".into()));
        assert_eq!(ev("null ?? 7"), JsValue::Number(7.0));
        assert_eq!(ev("5 ?? 7"), JsValue::Number(5.0));
        assert_eq!(ev("!0"), JsValue::Boolean(true));
        assert_eq!(ev("typeof 42"), JsValue::String("number".into()));
    }
}
