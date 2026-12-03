//! Parser biểu thức (Pratt). Nhận cú pháp nguồn `.sao`, từ chối rõ ràng những thứ ngoài tập con
//! chung (spread, gán ở chỗ không phải handler, `typeof`, nối chuỗi kiểu PHP…), mỗi loại một `ParseErrorKind`
//! để thống kê được trên corpus.

use super::ast::*;
use super::lexer::{lex, skip_braces, Tok, Token};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ParseErrorKind {
    Unterminated,
    Unexpected,
    Eof,
    Trailing,
    Spread,
    Assign,
    Update,
    Keyword,
    LooseEq,
    PhpVar,
    PhpConcat,
    Regex,
    BlockArrow,
    Comma,
    Bitwise,
    Pipe,
    Exponent,
    Destructure,
    ForeachHead,
    PhpArray,
}

impl ParseErrorKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Unterminated => "unterminated",
            Self::Unexpected => "unexpected-token",
            Self::Eof => "unexpected-end",
            Self::Trailing => "trailing-input",
            Self::Spread => "spread",
            Self::Assign => "assignment",
            Self::Update => "increment-decrement",
            Self::Keyword => "unsupported-keyword",
            Self::LooseEq => "loose-equality",
            Self::PhpVar => "php-variable",
            Self::PhpConcat => "php-concat",
            Self::Regex => "regex-literal",
            Self::BlockArrow => "block-arrow",
            Self::Comma => "comma-operator",
            Self::Bitwise => "bitwise-operator",
            Self::Pipe => "pipe-filter",
            Self::Exponent => "exponent",
            Self::Destructure => "destructuring",
            Self::ForeachHead => "foreach-head",
            Self::PhpArray => "php-array",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParseError {
    pub kind: ParseErrorKind,
    /// Offset byte trong chuỗi nguồn.
    pub pos: usize,
    pub message: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} @{}: {}", self.kind.name(), self.pos, self.message)
    }
}
impl std::error::Error for ParseError {}

type R<T> = Result<T, ParseError>;

/// Biến `$` hợp lệ trong biểu thức Saola: sự kiện và các binding của view.
const SPECIAL_VARS: &[&str] = &["$event", "$view", "$app", "$controller"];

const KEYWORDS: &[&str] = &["typeof", "new", "void", "delete", "await", "yield", "function", "class", "this", "in", "instanceof"];

struct Parser<'a> {
    src: &'a str,
    toks: Vec<Token>,
    i: usize,
    allow_assign: bool,
    jinja: bool,
}

pub fn parse_expr(src: &str) -> R<Expr> {
    let mut p = Parser::new(src, false)?;
    let e = p.ternary()?;
    p.finish()?;
    Ok(e)
}

/// Handler sự kiện: một hoặc nhiều lời gọi/gán, ngăn cách bằng `;`.
pub fn parse_handler(src: &str) -> R<Vec<Expr>> {
    let mut p = Parser::new(src, true)?;
    let mut out = Vec::new();
    loop {
        while p.eat_punct(";") {}
        if matches!(p.peek(), Tok::Eof) {
            break;
        }
        out.push(p.assignment()?);
        if !matches!(p.peek(), Tok::Eof) && !p.eat_punct(";") {
            return Err(p.err_here(ParseErrorKind::Trailing, "thừa sau lệnh"));
        }
    }
    Ok(out)
}

/// Handler của `@sự_kiện(a(), b(1))`: các MỤC ngăn cách bằng dấu phẩy ở cấp ngoài cùng. Mỗi mục là một biểu thức/gán.
/// Dấu `;` (nhiều lệnh trong một mục) KHÔNG được hỗ trợ: compiler PHP phát JS hỏng cho dạng đó.
pub fn parse_handler_items(src: &str) -> R<Vec<Expr>> {
    let mut p = Parser::new(src, true)?;
    let mut out = Vec::new();
    loop {
        if matches!(p.peek(), Tok::Eof) {
            break;
        }
        out.push(p.assignment()?);
        if matches!(p.peek(), Tok::Eof) {
            break;
        }
        if p.is_punct(";") {
            return Err(p.err_here(ParseErrorKind::Comma, "nhiều lệnh `;` trong một handler (PHP phát JS hỏng)"));
        }
        if !p.eat_punct(",") {
            return Err(p.err_here(ParseErrorKind::Trailing, "thừa sau mục handler"));
        }
    }
    Ok(out)
}

/// Đầu vòng lặp. Cú pháp MỚI (phần tử đứng trước, như Jinja/JS): `item in nguồn` hoặc `item of nguồn`.
/// Cú pháp cũ của PHP/Blade (giữ để tương thích): `nguồn as item` hoặc `nguồn as khoá => item`.
pub fn parse_foreach_head(src: &str) -> R<ForeachHead> {
    let toks = lex(src)?;
    if let [first, kw, ..] = toks.as_slice() {
        if let (Tok::Ident(item), Tok::Ident(k)) = (&first.tok, &kw.tok) {
            if (k == "in" || k == "of") && (!item.starts_with('$') || SPECIAL_VARS.contains(&item.as_str())) {
                let source = parse_expr(&src[kw.end..])?;
                return Ok(ForeachHead { source, key: None, item: item.clone() });
            }
        }
    }
    let (mut depth, mut at) = (0i32, None);
    for t in &toks {
        match &t.tok {
            Tok::Punct("(") | Tok::Punct("[") | Tok::Punct("{") => depth += 1,
            Tok::Punct(")") | Tok::Punct("]") | Tok::Punct("}") => depth -= 1,
            Tok::Ident(n) if n == "as" && depth == 0 => {
                at = Some(t);
                break;
            }
            _ => {}
        }
    }
    let at = at.ok_or(ParseError { kind: ParseErrorKind::ForeachHead, pos: 0, message: "thiếu `as`".into() })?;
    let source = parse_expr(&src[..at.pos])?;
    let rest = &src[at.end..];
    let tail = lex(rest)?;
    let ident = |t: &Token| match &t.tok {
        Tok::Ident(n) if !n.starts_with('$') || SPECIAL_VARS.contains(&n.as_str()) => Some(n.clone()),
        _ => None,
    };
    let bad = |pos| ParseError { kind: ParseErrorKind::ForeachHead, pos: at.end + pos, message: "sau `as` phải là `item` hoặc `khoá => item`".into() };
    match tail.as_slice() {
        [a, Token { tok: Tok::Eof, .. }] => Ok(ForeachHead { source, key: None, item: ident(a).ok_or_else(|| bad(a.pos))? }),
        [k, Token { tok: Tok::Punct("=>"), .. }, v, Token { tok: Tok::Eof, .. }] => Ok(ForeachHead {
            source,
            key: Some(ident(k).ok_or_else(|| bad(k.pos))?),
            item: ident(v).ok_or_else(|| bad(v.pos))?,
        }),
        [first, ..] if matches!(first.tok, Tok::Punct("[") | Tok::Punct("{")) => {
            Err(ParseError { kind: ParseErrorKind::Destructure, pos: at.end + first.pos, message: "phá cấu trúc ở đầu foreach".into() })
        }
        other => Err(bad(other.first().map_or(0, |t| t.pos))),
    }
}

impl<'a> Parser<'a> {
    fn new(src: &'a str, allow_assign: bool) -> R<Self> {
        Ok(Self { src, toks: lex(src)?, i: 0, allow_assign, jinja: super::is_jinja() })
    }

    fn peek(&self) -> &Tok {
        &self.toks[self.i].tok
    }
    fn peek_at(&self, n: usize) -> &Tok {
        &self.toks[(self.i + n).min(self.toks.len() - 1)].tok
    }
    fn tok(&self) -> &Token {
        &self.toks[self.i]
    }
    fn bump(&mut self) -> Token {
        let t = self.toks[self.i].clone();
        if self.i < self.toks.len() - 1 {
            self.i += 1;
        }
        t
    }
    fn is_punct(&self, p: &str) -> bool {
        matches!(self.peek(), Tok::Punct(q) if *q == p)
    }
    fn eat_punct(&mut self, p: &str) -> bool {
        if self.is_punct(p) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn err_here(&self, kind: ParseErrorKind, msg: &str) -> ParseError {
        ParseError { kind, pos: self.tok().pos, message: msg.to_string() }
    }
    fn expect(&mut self, p: &str) -> R<()> {
        if self.eat_punct(p) {
            Ok(())
        } else if matches!(self.peek(), Tok::Eof) {
            Err(self.err_here(ParseErrorKind::Eof, &format!("thiếu `{p}`")))
        } else {
            Err(self.err_here(ParseErrorKind::Unexpected, &format!("cần `{p}`")))
        }
    }
    fn finish(&self) -> R<()> {
        match self.peek() {
            Tok::Eof => Ok(()),
            Tok::Punct(",") => Err(self.err_here(ParseErrorKind::Comma, "toán tử phẩy")),
            Tok::Punct("=" | "+=" | "-=" | "*=" | "/=" | "%=") => Err(self.err_here(ParseErrorKind::Assign, "gán ngoài handler")),
            _ => Err(self.err_here(ParseErrorKind::Trailing, "thừa sau biểu thức")),
        }
    }

    // ── cấp thấp nhất ────────────────────────────────────────────────

    fn assignment(&mut self) -> R<Expr> {
        let left = self.ternary()?;
        let op = match self.peek() {
            Tok::Punct(p @ ("=" | "+=" | "-=" | "*=" | "/=" | "%=")) => *p,
            _ => return Ok(left),
        };
        if !self.allow_assign {
            return Err(self.err_here(ParseErrorKind::Assign, "gán ngoài handler"));
        }
        self.bump();
        let right = self.assignment()?;
        let value = match op {
            "=" => right,
            _ => {
                let bop = match op {
                    "+=" => BinaryOp::Add,
                    "-=" => BinaryOp::Sub,
                    "*=" => BinaryOp::Mul,
                    "/=" => BinaryOp::Div,
                    _ => BinaryOp::Mod,
                };
                Expr::Binary { op: bop, left: Box::new(left.clone()), right: Box::new(right) }
            }
        };
        Ok(Expr::Assign { target: Box::new(left), value: Box::new(value) })
    }

    fn ternary(&mut self) -> R<Expr> {
        let cond = self.binary(1)?;
        // Jinja: `a if c else b`
        if self.jinja && matches!(self.peek(), Tok::Ident(n) if n == "if") {
            self.bump();
            let test = self.binary(1)?;
            if !matches!(self.peek(), Tok::Ident(n) if n == "else") {
                return Err(self.err_here(ParseErrorKind::Unexpected, "`a if c` thiếu `else` (Jinja trả undefined)"));
            }
            self.bump();
            let otherwise = self.ternary()?;
            return Ok(Expr::Ternary { cond: Box::new(test), then: Box::new(cond), otherwise: Box::new(otherwise) });
        }
        if self.eat_punct("?") {
            let then = self.ternary()?;
            self.expect(":")?;
            let otherwise = self.ternary()?;
            return Ok(Expr::Ternary { cond: Box::new(cond), then: Box::new(then), otherwise: Box::new(otherwise) });
        }
        Ok(cond)
    }

    /// Độ ưu tiên: `??`1 `||`2 `&&`3 equality4 relational5 additive6 multiplicative7.
    fn binop(&self) -> Option<(u8, &'static str)> {
        match self.peek() {
            Tok::Punct(p) => {
                let prec = match *p {
                    "??" => 1,
                    "||" => 2,
                    "&&" => 3,
                    "===" | "!==" | "==" | "!=" => 4,
                    "<" | ">" | "<=" | ">=" => 5,
                    "+" | "-" => 6,
                    "~" if self.jinja => 6,
                    "*" | "/" | "%" => 7,
                    "//" if self.jinja => 7,
                    "**" | "&" | "|" | "^" => 8,
                    _ => return None,
                };
                Some((prec, p))
            }
            Tok::Ident(n) if self.jinja && n == "and" => Some((3, "&&")),
            Tok::Ident(n) if self.jinja && n == "or" => Some((2, "||")),
            Tok::Ident(n) if self.jinja && n == "in" => Some((5, "in")),
            Tok::Ident(n) if self.jinja && n == "not" && matches!(self.peek_at(1), Tok::Ident(m) if m == "in") => Some((5, "not in")),
            Tok::Ident(n) if self.jinja && n == "is" => Some((5, "is")),
            Tok::Ident(n) if n == "in" || n == "instanceof" => Some((5, if n == "in" { "in" } else { "instanceof" })),
            Tok::Ident(n) if n == "as" => Some((5, "as")),
            _ => None,
        }
    }

    fn binary(&mut self, min: u8) -> R<Expr> {
        let mut left = self.unary()?;
        while let Some((prec, op)) = self.binop() {
            if prec < min {
                break;
            }
            let at = self.tok().clone();
            let bad = |kind, msg: &str| ParseError { kind, pos: at.pos, message: msg.to_string() };
            match op {
                "is" => return Err(bad(ParseErrorKind::Keyword, "test `is` của Jinja (lát J3)")),
                "**" if !self.jinja => return Err(bad(ParseErrorKind::Exponent, "toán tử **")),
                "&" | "^" => return Err(bad(ParseErrorKind::Bitwise, "toán tử bit")),
                "|" => return Err(bad(ParseErrorKind::Pipe, "filter `|` không thuộc cú pháp Saola")),
                "in" | "not in" if self.jinja => {}
                "in" | "instanceof" => return Err(bad(ParseErrorKind::Keyword, "`in`/`instanceof`")),
                _ => {}
            }
            self.bump();
            if op == "not in" {
                self.bump(); // token `in`
            }
            if op == "as" {
                let ty = self.type_name()?;
                left = Expr::Cast { expr: Box::new(left), ty };
                continue;
            }
            // `**` kết hợp phải (2 ** 3 ** 2 = 2 ** 9); còn lại kết hợp trái
            let right = self.binary(if op == "**" { prec } else { prec + 1 })?;
            left = match op {
                "~" => Expr::Binary { op: BinaryOp::Concat, left: Box::new(left), right: Box::new(right) },
                "//" => Expr::Binary { op: BinaryOp::FloorDiv, left: Box::new(left), right: Box::new(right) },
                "**" => Expr::Binary { op: BinaryOp::Pow, left: Box::new(left), right: Box::new(right) },
                "in" => Expr::Binary { op: BinaryOp::In, left: Box::new(left), right: Box::new(right) },
                "not in" => Expr::Binary { op: BinaryOp::NotIn, left: Box::new(left), right: Box::new(right) },
                "==" if !self.jinja => Expr::Binary { op: BinaryOp::LooseEq, left: Box::new(left), right: Box::new(right) },
                "!=" if !self.jinja => Expr::Binary { op: BinaryOp::LooseNe, left: Box::new(left), right: Box::new(right) },
                "==" => Expr::Binary { op: BinaryOp::Eq, left: Box::new(left), right: Box::new(right) },
                "!=" => Expr::Binary { op: BinaryOp::Ne, left: Box::new(left), right: Box::new(right) },
                "??" => Expr::Logical { op: LogicalOp::Nullish, left: Box::new(left), right: Box::new(right) },
                "||" => Expr::Logical { op: LogicalOp::Or, left: Box::new(left), right: Box::new(right) },
                "&&" => Expr::Logical { op: LogicalOp::And, left: Box::new(left), right: Box::new(right) },
                _ => {
                    let bop = match op {
                        "===" => BinaryOp::Eq,
                        "!==" => BinaryOp::Ne,
                        "<" => BinaryOp::Lt,
                        "<=" => BinaryOp::Le,
                        ">" => BinaryOp::Gt,
                        ">=" => BinaryOp::Ge,
                        "+" => BinaryOp::Add,
                        "-" => BinaryOp::Sub,
                        "*" => BinaryOp::Mul,
                        "/" => BinaryOp::Div,
                        _ => BinaryOp::Mod,
                    };
                    Expr::Binary { op: bop, left: Box::new(left), right: Box::new(right) }
                }
            };
        }
        Ok(left)
    }

    /// Tên kiểu sau `as`: `Ident(.Ident)*` kèm `[]`. Generic và kiểu hợp (`A | B`) chưa hỗ trợ.
    fn type_name(&mut self) -> R<String> {
        let Tok::Ident(first) = self.peek().clone() else {
            return Err(self.err_here(ParseErrorKind::Unexpected, "cần tên kiểu sau `as`"));
        };
        self.bump();
        let mut ty = first;
        while self.is_punct(".") && matches!(self.peek_at(1), Tok::Ident(_)) {
            self.bump();
            if let Tok::Ident(n) = self.bump().tok {
                ty.push('.');
                ty.push_str(&n);
            }
        }
        while self.is_punct("[") && matches!(self.peek_at(1), Tok::Punct("]")) {
            self.bump();
            self.bump();
            ty.push_str("[]");
        }
        Ok(ty)
    }

    fn unary(&mut self) -> R<Expr> {
        match self.peek() {
            Tok::Punct("!") => {
                self.bump();
                Ok(Expr::Unary { op: UnaryOp::Not, expr: Box::new(self.unary()?) })
            }
            // Jinja `not x`: ràng buộc LỎNG hơn so sánh (`not a == b` là `not (a == b)`)
            Tok::Ident(n) if self.jinja && n == "not" => {
                self.bump();
                Ok(Expr::Unary { op: UnaryOp::Not, expr: Box::new(self.binary(4)?) })
            }
            Tok::Punct("-") => {
                self.bump();
                let operand = self.unary_operand()?;
                Ok(Expr::Unary { op: UnaryOp::Neg, expr: Box::new(operand) })
            }
            Tok::Punct("+") => {
                self.bump();
                Ok(Expr::Unary { op: UnaryOp::Plus, expr: Box::new(self.unary()?) })
            }
            Tok::Punct("++") | Tok::Punct("--") => Err(self.err_here(ParseErrorKind::Update, "++/--")),
            Tok::Ident(n) if KEYWORDS.contains(&n.as_str()) && n != "this" => {
                Err(self.err_here(ParseErrorKind::Keyword, &format!("từ khoá `{n}`")))
            }
            _ => self.postfix(),
        }
    }

    /// Toán hạng của `-`: trong Jinja/Python `**` ràng buộc CHẶT hơn dấu trừ đơn ngôi (`-2 ** 2` là `-(2 ** 2)` = -4).
    fn unary_operand(&mut self) -> R<Expr> {
        let operand = self.unary()?;
        if self.jinja && self.is_punct("**") {
            self.bump();
            let right = self.binary(8)?;
            return Ok(Expr::Binary { op: BinaryOp::Pow, left: Box::new(operand), right: Box::new(right) });
        }
        Ok(operand)
    }

    fn postfix(&mut self) -> R<Expr> {
        let mut e = self.primary()?;
        loop {
            match self.peek() {
                Tok::Punct(".") => {
                    let dot = self.tok().clone();
                    // `'a' . b` có khoảng trắng hai phía là nối chuỗi kiểu PHP, không phải truy cập thuộc tính.
                    if dot.space_before || self.toks[(self.i + 1).min(self.toks.len() - 1)].space_before {
                        return Err(self.err_here(ParseErrorKind::PhpConcat, "nối chuỗi kiểu PHP `.`"));
                    }
                    self.bump();
                    e = Expr::Member { obj: Box::new(e), name: self.member_name()?, optional: false };
                }
                Tok::Punct("?.") => {
                    self.bump();
                    e = match self.peek() {
                        Tok::Punct("[") => {
                            self.bump();
                            let key = self.ternary()?;
                            self.expect("]")?;
                            Expr::Index { obj: Box::new(e), key: Box::new(key), optional: true }
                        }
                        Tok::Punct("(") => {
                            let args = self.args()?;
                            Expr::Call { callee: Box::new(e), args, optional: true }
                        }
                        _ => Expr::Member { obj: Box::new(e), name: self.member_name()?, optional: true },
                    };
                }
                Tok::Punct("[") => {
                    self.bump();
                    let key = self.ternary()?;
                    self.expect("]")?;
                    e = Expr::Index { obj: Box::new(e), key: Box::new(key), optional: false };
                }
                Tok::Punct("(") => {
                    let args = self.args()?;
                    e = Expr::Call { callee: Box::new(e), args, optional: false };
                }
                Tok::Punct("++") | Tok::Punct("--") => return Err(self.err_here(ParseErrorKind::Update, "++/--")),
                _ => return Ok(e),
            }
        }
    }

    fn member_name(&mut self) -> R<String> {
        match self.peek().clone() {
            Tok::Ident(n) => {
                self.bump();
                Ok(n)
            }
            Tok::Str(_) | Tok::Num(_) => Err(self.err_here(ParseErrorKind::PhpConcat, "nối chuỗi kiểu PHP `.`")),
            _ => Err(self.err_here(ParseErrorKind::Unexpected, "cần tên thuộc tính sau `.`")),
        }
    }

    fn args(&mut self) -> R<Vec<Expr>> {
        self.expect("(")?;
        let mut out = Vec::new();
        while !self.is_punct(")") {
            if self.is_punct("...") {
                return Err(self.err_here(ParseErrorKind::Spread, "spread trong đối số"));
            }
            out.push(self.ternary()?);
            if !self.eat_punct(",") {
                break;
            }
        }
        self.expect(")")?;
        Ok(out)
    }

    fn primary(&mut self) -> R<Expr> {
        let t = self.tok().clone();
        match t.tok {
            Tok::Num(n) => {
                self.bump();
                Ok(Expr::Num(n))
            }
            Tok::Str(s) => {
                self.bump();
                Ok(Expr::Str(s))
            }
            Tok::Template(raw) => {
                self.bump();
                self.template(&raw, t.pos + 1)
            }
            Tok::Ident(name) => {
                if matches!(self.peek_at(1), Tok::Punct("=>")) {
                    return self.arrow(vec![name]);
                }
                if name.starts_with('$') && !SPECIAL_VARS.contains(&name.as_str()) {
                    return Err(self.err_here(ParseErrorKind::PhpVar, &format!("biến kiểu PHP `{name}`")));
                }
                self.bump();
                Ok(match name.as_str() {
                    "true" => Expr::Bool(true),
                    "false" => Expr::Bool(false),
                    "null" => Expr::Null,
                    "True" if self.jinja => Expr::Bool(true),
                    "False" if self.jinja => Expr::Bool(false),
                    "none" | "None" if self.jinja => Expr::Null,
                    _ => Expr::Ident(name),
                })
            }
            Tok::Punct("(") => {
                if let Some(params) = self.try_arrow_params() {
                    return self.arrow(params);
                }
                self.bump();
                let e = self.ternary()?;
                self.expect(")")?;
                Ok(Expr::Paren(Box::new(e)))
            }
            Tok::Punct("[") => {
                self.bump();
                let mut items = Vec::new();
                // mảng kiểu PHP `['khoá' => giá_trị, …]`: PHP biên dịch thành object; chỉ nhận khi MỌI mục đều là cặp khoá chuỗi/định danh
                let mut pairs: Vec<ObjectEntry> = Vec::new();
                while !self.is_punct("]") {
                    if self.is_punct("...") {
                        return Err(self.err_here(ParseErrorKind::Spread, "spread trong mảng"));
                    }
                    let item = self.ternary()?;
                    if self.is_punct("=>") {
                        let key = match item {
                            Expr::Str(k) => ObjectKey::Str(k),
                            Expr::Ident(k) => ObjectKey::Str(k),
                            _ => return Err(self.err_here(ParseErrorKind::PhpArray, "mảng kiểu PHP `key => value` với khoá không phải chuỗi")),
                        };
                        if !items.is_empty() {
                            return Err(self.err_here(ParseErrorKind::PhpArray, "mảng trộn mục có khoá và không khoá"));
                        }
                        self.bump();
                        pairs.push(ObjectEntry::Pair(key, self.ternary()?));
                    } else if !pairs.is_empty() {
                        return Err(self.err_here(ParseErrorKind::PhpArray, "mảng trộn mục có khoá và không khoá"));
                    } else {
                        items.push(item);
                    }
                    if !self.eat_punct(",") {
                        break;
                    }
                }
                self.expect("]")?;
                if !pairs.is_empty() {
                    return Ok(Expr::Object(pairs));
                }
                Ok(Expr::Array(items))
            }
            Tok::Punct("{") => self.object(),
            Tok::Punct("/") => Err(self.err_here(ParseErrorKind::Regex, "regex literal")),
            Tok::Punct("...") => Err(self.err_here(ParseErrorKind::Spread, "spread")),
            Tok::Eof => Err(self.err_here(ParseErrorKind::Eof, "biểu thức chưa đầy đủ")),
            _ => Err(self.err_here(ParseErrorKind::Unexpected, "token không mở đầu được biểu thức")),
        }
    }

    /// Nếu `(` ở vị trí hiện tại mở một danh sách tham số arrow (`(a, b) =>`), trả tên tham số.
    fn try_arrow_params(&self) -> Option<Vec<String>> {
        let mut j = self.i + 1;
        let mut params = Vec::new();
        loop {
            match &self.toks.get(j)?.tok {
                Tok::Punct(")") => {
                    return matches!(self.toks.get(j + 1)?.tok, Tok::Punct("=>")).then_some(params);
                }
                Tok::Ident(n) => {
                    params.push(n.clone());
                    j += 1;
                    match &self.toks.get(j)?.tok {
                        Tok::Punct(",") => j += 1,
                        Tok::Punct(")") => {}
                        _ => return None,
                    }
                }
                // `...rest`
                Tok::Punct("...") => {
                    let Tok::Ident(n) = &self.toks.get(j + 1)?.tok else { return None };
                    params.push(format!("...{n}"));
                    j += 2;
                    if !matches!(self.toks.get(j)?.tok, Tok::Punct(")")) {
                        return None;
                    }
                }
                // `{a, b}`
                Tok::Punct("{") => {
                    let mut names = Vec::new();
                    j += 1;
                    loop {
                        match &self.toks.get(j)?.tok {
                            Tok::Ident(n) => names.push(n.clone()),
                            _ => return None,
                        }
                        j += 1;
                        match &self.toks.get(j)?.tok {
                            Tok::Punct(",") => j += 1,
                            Tok::Punct("}") => break,
                            _ => return None,
                        }
                    }
                    j += 1;
                    params.push(format!("{{{}}}", names.join(", ")));
                    match &self.toks.get(j)?.tok {
                        Tok::Punct(",") => j += 1,
                        Tok::Punct(")") => {}
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
    }

    fn arrow(&mut self, params: Vec<String>) -> R<Expr> {
        // đang đứng ở tên tham số đơn hoặc `(`; bỏ qua đến sau `=>`
        while !self.is_punct("=>") {
            self.bump();
        }
        self.bump();
        if self.is_punct("{") {
            self.bump();
            let mut stmts = Vec::new();
            while !self.is_punct("}") {
                let at = self.err_here(ParseErrorKind::BlockArrow, "thân arrow dạng khối");
                stmts.push(self.assignment().map_err(|_| at)?);
                if !self.eat_punct(";") && !self.is_punct("}") {
                    return Err(self.err_here(ParseErrorKind::BlockArrow, "thân arrow dạng khối"));
                }
            }
            self.bump();
            if stmts.is_empty() {
                return Err(self.err_here(ParseErrorKind::BlockArrow, "thân arrow rỗng"));
            }
            return Ok(Expr::Arrow { params, body: Box::new(Expr::Block(stmts)) });
        }
        let body = self.ternary()?;
        Ok(Expr::Arrow { params, body: Box::new(body) })
    }

    fn object(&mut self) -> R<Expr> {
        self.expect("{")?;
        let mut entries = Vec::new();
        while !self.is_punct("}") {
            if self.is_punct("...") {
                return Err(self.err_here(ParseErrorKind::Spread, "spread trong object"));
            }
            let key_tok = self.tok().clone();
            let key = match (&key_tok.tok, self.peek_at(1)) {
                (Tok::Ident(n), Tok::Punct(":")) => Some(ObjectKey::Ident(n.clone())),
                (Tok::Str(s), Tok::Punct(":")) => Some(ObjectKey::Str(s.clone())),
                (Tok::Num(n), Tok::Punct(":")) => Some(ObjectKey::Num(n.clone())),
                _ => None,
            };
            if let Some(k) = key {
                self.bump();
                self.bump();
                entries.push(ObjectEntry::Pair(k, self.ternary()?));
            } else if self.is_punct("[") && self.computed_key_ahead() {
                self.bump();
                let k = self.ternary()?;
                self.expect("]")?;
                self.expect(":")?;
                entries.push(ObjectEntry::Pair(ObjectKey::Computed(k), self.ternary()?));
            } else {
                entries.push(ObjectEntry::Flag(self.ternary()?));
            }
            if !self.eat_punct(",") {
                break;
            }
        }
        self.expect("}")?;
        Ok(Expr::Object(entries))
    }

    /// `[expr]:` ở đầu một mục object là khoá tính toán, khác với mảng literal làm mục "Flag".
    fn computed_key_ahead(&self) -> bool {
        let mut depth = 0;
        for (j, t) in self.toks.iter().enumerate().skip(self.i) {
            match t.tok {
                Tok::Punct("[") => depth += 1,
                Tok::Punct("]") => {
                    depth -= 1;
                    if depth == 0 {
                        return matches!(self.toks.get(j + 1).map(|t| &t.tok), Some(Tok::Punct(":")));
                    }
                }
                Tok::Eof => return false,
                _ => {}
            }
        }
        false
    }

    /// Tách phần văn bản và `${…}` của template literal; giải mã escape.
    fn template(&self, raw: &str, base: usize) -> R<Expr> {
        let mut parts: Vec<TemplatePart> = Vec::new();
        let mut text = String::new();
        let b = raw.as_bytes();
        let mut i = 0;
        while i < raw.len() {
            match b[i] {
                b'\\' if i + 1 < raw.len() => {
                    let c = raw[i + 1..].chars().next().unwrap();
                    text.push(match c {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        other => other,
                    });
                    i += 1 + c.len_utf8();
                }
                b'$' if b.get(i + 1) == Some(&b'{') => {
                    let end = skip_braces(raw, i + 2).ok_or(ParseError {
                        kind: ParseErrorKind::Unterminated,
                        pos: base + i,
                        message: "`${` chưa đóng".into(),
                    })?;
                    if !text.is_empty() {
                        parts.push(TemplatePart::Text(std::mem::take(&mut text)));
                    }
                    let inner = &raw[i + 2..end - 1];
                    let e = parse_expr(inner).map_err(|mut e| {
                        e.pos += base + i + 2;
                        e
                    })?;
                    parts.push(TemplatePart::Expr(e));
                    i = end;
                }
                _ => {
                    let c = raw[i..].chars().next().unwrap();
                    text.push(c);
                    i += c.len_utf8();
                }
            }
        }
        if !text.is_empty() || parts.is_empty() {
            parts.push(TemplatePart::Text(text));
        }
        let _ = self.src;
        Ok(Expr::Template(parts))
    }
}
