//! Đọc `<script setup lang="ts">` thành IR nhỏ cho đích native (N2 của `docs/NATIVE_CODEGEN_PLAN_2026-12-09.md`).
//!
//! Dùng `oxc_parser` để đọc TypeScript, rồi CHỈ nhận tập con "portable": hàm cấp ngoài cùng, khai báo `const/let`, gán, `if/else`,
//! `return`, `try/catch`, `for…of`, `await`. Mọi thứ khác (DOM, `new`, `class`, `switch`, `while`, `throw`, `finally`, spread, destructuring…)
//! là lỗi có tên và vị trí, không bị bỏ qua. Biểu thức đi vào cùng `crate::expr::Expr` với template để một bộ dịch dùng cho cả hai;
//! `await x` được mã hoá thành `Call(Ident(AWAIT), [x])`. `declare function f(…): Promise<void>;` khai báo hàm do `*.native.swift` cài tay.
use crate::expr::{BinaryOp, Expr, LogicalOp, ObjectEntry, ObjectKey, TemplatePart, UnaryOp};
use oxc_allocator::Allocator;
use oxc_ast::ast as js;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};

pub const AWAIT: &str = "__await__";

type R<T> = Result<T, String>;

/// Kiểu tĩnh mà native cần biết: lấy từ chú thích TS, thiếu hay lạ thì `Val` (giá trị động như JS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Str,
    Bool,
    Num,
    Val,
    Void,
    /// `App.API.getHttpService()`: chỉ sinh ra lúc dịch, không có từ chú thích TS.
    Http,
    /// Bộ đếm (xem `int_counters`): chỉ là kiểu của biến cục bộ khi dịch, đọc ra luôn đổi về `Num`.
    Int,
}

fn int_literal(e: &Expr) -> bool {
    matches!(e, Expr::Num(n) if !n.is_empty() && n.len() <= 15 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// `value` của phép gán vào `name` có phải một bước nguyên (`i++`, `i--`, `i += 2`) không.
pub fn int_step<'a>(name: &str, value: &'a Expr) -> Option<(&'static str, &'a str)> {
    let Expr::Binary { op, left, right } = value else { return None };
    let sym = match op {
        BinaryOp::Add => "+=",
        BinaryOp::Sub => "-=",
        _ => return None,
    };
    match (&**left, &**right) {
        (Expr::Ident(n), Expr::Num(step)) if n == name && int_literal(right) => Some((sym, step)),
        _ => None,
    }
}

/// Biến đếm của một thân hàm: khởi tạo bằng số nguyên và mọi lần ghi đều là bước nguyên. Những biến này thành
/// số nguyên trên native; mọi số khác là `Double` như JavaScript. Trùng tên ở hai nơi thì cả hai phải đạt.
pub fn int_counters(body: &[Stmt]) -> std::collections::HashSet<String> {
    let mut declared = std::collections::HashSet::new();
    let mut stepped = std::collections::HashSet::new();
    let mut refused = std::collections::HashSet::new();
    let mut refused_write = std::collections::HashSet::new();
    each_stmt(body, &mut |s| {
        if let Stmt::Let { name, ty, init, mutable } = s {
            let ok = *mutable && matches!(ty, None | Some(Ty::Num)) && init.as_ref().is_some_and(int_literal);
            if ok { declared.insert(name.clone()) } else { refused.insert(name.clone()) };
        }
    }, &mut |e| {
        if let Expr::Assign { target, value } = e {
            if let Expr::Ident(n) = &**target {
                if int_step(n, value).is_some() { stepped.insert(n.clone()) } else { refused_write.insert(n.clone()) };
            }
        }
    });
    declared.into_iter().filter(|n| stepped.contains(n) && !refused.contains(n) && !refused_write.contains(n)).collect()
}

fn each_stmt(list: &[Stmt], on_stmt: &mut dyn FnMut(&Stmt), on_expr: &mut dyn FnMut(&Expr)) {
    for s in list {
        on_stmt(s);
        match s {
            Stmt::Let { init: Some(e), .. } | Stmt::Expr(e) | Stmt::Return(Some(e)) => each_expr(e, on_stmt, on_expr),
            Stmt::Let { .. } | Stmt::Return(None) | Stmt::Break | Stmt::Continue => {}
            Stmt::If { cond, then, otherwise } => {
                each_expr(cond, on_stmt, on_expr);
                each_stmt(then, on_stmt, on_expr);
                each_stmt(otherwise, on_stmt, on_expr);
            }
            Stmt::Try { body, handler, .. } => {
                each_stmt(body, on_stmt, on_expr);
                each_stmt(handler, on_stmt, on_expr);
            }
            Stmt::ForOf { iter: cond, body, .. } | Stmt::While { cond, body } => {
                each_expr(cond, on_stmt, on_expr);
                each_stmt(body, on_stmt, on_expr);
            }
        }
    }
}

fn each_expr(e: &Expr, on_stmt: &mut dyn FnMut(&Stmt), on_expr: &mut dyn FnMut(&Expr)) {
    on_expr(e);
    let mut go = |x: &Expr| each_expr(x, on_stmt, on_expr);
    match e {
        Expr::Call { callee, args, .. } => {
            go(callee);
            args.iter().for_each(go);
        }
        Expr::Member { obj: x, .. } | Expr::Paren(x) | Expr::Cast { expr: x, .. } | Expr::Unary { expr: x, .. } => go(x),
        Expr::Index { obj: a, key: b, .. } | Expr::Binary { left: a, right: b, .. } | Expr::Logical { left: a, right: b, .. } | Expr::Assign { target: a, value: b } => {
            go(a);
            go(b);
        }
        Expr::Ternary { cond, then, otherwise } => {
            go(cond);
            go(then);
            go(otherwise);
        }
        Expr::Array(v) | Expr::Block(v) => v.iter().for_each(go),
        Expr::Object(entries) => entries.iter().for_each(|x| match x {
            ObjectEntry::Pair(_, v) | ObjectEntry::Flag(v) => go(v),
        }),
        Expr::Template(parts) => parts.iter().for_each(|p| {
            if let TemplatePart::Expr(x) = p {
                go(x)
            }
        }),
        Expr::Arrow { body, .. } => go(body),
        _ => {}
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    pub ty: Ty,
    /// Có `?` hoặc giá trị mặc định: native cho mặc định (`.null` nếu không nêu).
    pub default: Option<Expr>,
    pub optional: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Func {
    pub name: String,
    pub is_async: bool,
    pub params: Vec<Param>,
    pub ret: Ty,
    /// `None` = `declare function`: cài tay trong `*.native.swift`.
    pub body: Option<Vec<Stmt>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Let { name: String, ty: Option<Ty>, init: Option<Expr>, mutable: bool },
    Expr(Expr),
    If { cond: Expr, then: Vec<Stmt>, otherwise: Vec<Stmt> },
    Return(Option<Expr>),
    Try { body: Vec<Stmt>, catch_name: Option<String>, handler: Vec<Stmt> },
    ForOf { name: String, iter: Expr, body: Vec<Stmt> },
    /// `while`, và `for (;;)` đã tách thành khởi tạo + `while` (xem `for_loop`).
    While { cond: Expr, body: Vec<Stmt> },
    Break,
    Continue,
}

/// `continue` của chính vòng lặp này (không tính vòng lồng bên trong).
fn has_continue(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|s| match s {
        Stmt::Continue => true,
        Stmt::If { then, otherwise, .. } => has_continue(then) || has_continue(otherwise),
        Stmt::Try { body, handler, .. } => has_continue(body) || has_continue(handler),
        _ => false,
    })
}

pub fn parse_script(src: &str) -> R<Vec<Func>> {
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, src, SourceType::ts()).parse();
    if let Some(e) = ret.diagnostics.first() {
        return Err(format!("script không phân tích được: {e}"));
    }
    let lx = Lx { src };
    let mut out = Vec::new();
    for st in &ret.program.body {
        match st {
            js::Statement::FunctionDeclaration(f) => out.push(lx.func(f)?),
            // kiểu thuần không có mặt ở runtime
            js::Statement::ImportDeclaration(i) if i.import_kind.is_type() => {}
            js::Statement::TSTypeAliasDeclaration(_) | js::Statement::TSInterfaceDeclaration(_) | js::Statement::EmptyStatement(_) => {}
            other => return Err(format!("ở cấp ngoài của script chỉ nhận `function` (gặp `{}`)", lx.text(other.span()))),
        }
    }
    Ok(out)
}

struct Lx<'s> {
    src: &'s str,
}

impl Lx<'_> {
    fn text(&self, span: oxc_span::Span) -> String {
        let t = &self.src[span.start as usize..span.end as usize];
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        if t.chars().count() > 60 { format!("{}…", t.chars().take(60).collect::<String>()) } else { t }
    }

    fn no<T>(&self, span: oxc_span::Span, why: &str) -> R<T> {
        Err(format!("{why}: `{}`", self.text(span)))
    }

    fn ty(&self, t: &js::TSType) -> Ty {
        match t {
            js::TSType::TSStringKeyword(_) => Ty::Str,
            js::TSType::TSBooleanKeyword(_) => Ty::Bool,
            js::TSType::TSNumberKeyword(_) => Ty::Num,
            js::TSType::TSVoidKeyword(_) | js::TSType::TSUndefinedKeyword(_) => Ty::Void,
            _ => Ty::Val,
        }
    }

    /// `Promise<T>` → `T`.
    fn ret_ty(&self, t: &js::TSType) -> (Ty, bool) {
        if let js::TSType::TSTypeReference(r) = t {
            if let js::TSTypeName::IdentifierReference(id) = &r.type_name {
                if id.name == "Promise" {
                    let inner = r.type_arguments.as_ref().and_then(|a| a.params.first()).map(|p| self.ty(p)).unwrap_or(Ty::Void);
                    return (inner, true);
                }
            }
        }
        (self.ty(t), false)
    }

    fn name(&self, p: &js::BindingPattern) -> R<String> {
        match p {
            js::BindingPattern::BindingIdentifier(b) => Ok(b.name.to_string()),
            other => self.no(other.span(), "mẫu gán (destructuring) chưa nhận"),
        }
    }

    fn func(&self, f: &js::Function) -> R<Func> {
        let name = f.id.as_ref().map(|i| i.name.to_string()).ok_or("hàm không có tên")?;
        let wrap = |e: String| format!("hàm `{name}`: {e}");
        if f.generator {
            return Err(wrap("generator không nhận".into()));
        }
        if f.params.rest.is_some() {
            return Err(wrap("tham số rest không nhận".into()));
        }
        let mut params = Vec::new();
        for p in &f.params.items {
            let ty = p.type_annotation.as_ref().map(|a| self.ty(&a.type_annotation)).unwrap_or(Ty::Val);
            let default = p.initializer.as_ref().map(|e| self.expr(e)).transpose().map_err(wrap)?;
            params.push(Param { name: self.name(&p.pattern).map_err(wrap)?, ty, default, optional: p.optional });
        }
        let (mut ret, promise) = match &f.return_type {
            Some(r) => self.ret_ty(&r.type_annotation),
            None => (Ty::Void, false),
        };
        let is_async = f.r#async || (f.body.is_none() && promise);
        let body = match &f.body {
            Some(b) => {
                let stmts = self.stmts(&b.statements).map_err(wrap)?;
                if f.return_type.is_none() && returns_value(&stmts) {
                    ret = Ty::Val;
                }
                Some(stmts)
            }
            None => None,
        };
        Ok(Func { name, is_async, params, ret, body })
    }

    fn stmts(&self, list: &[js::Statement]) -> R<Vec<Stmt>> {
        let mut out = Vec::new();
        for s in list {
            self.stmt(s, &mut out)?;
        }
        Ok(out)
    }

    fn block_or_one(&self, s: &js::Statement) -> R<Vec<Stmt>> {
        match s {
            js::Statement::BlockStatement(b) => self.stmts(&b.body),
            other => {
                let mut v = Vec::new();
                self.stmt(other, &mut v)?;
                Ok(v)
            }
        }
    }

    fn stmt(&self, s: &js::Statement, out: &mut Vec<Stmt>) -> R<()> {
        match s {
            js::Statement::EmptyStatement(_) => {}
            js::Statement::VariableDeclaration(d) => self.decl(d, out)?,
            js::Statement::ExpressionStatement(e) => out.push(Stmt::Expr(self.expr(&e.expression)?)),
            js::Statement::ReturnStatement(r) => out.push(Stmt::Return(r.argument.as_ref().map(|a| self.expr(a)).transpose()?)),
            js::Statement::IfStatement(i) => out.push(Stmt::If {
                cond: self.expr(&i.test)?,
                then: self.block_or_one(&i.consequent)?,
                otherwise: i.alternate.as_ref().map(|a| self.block_or_one(a)).transpose()?.unwrap_or_default(),
            }),
            js::Statement::BlockStatement(b) => out.extend(self.stmts(&b.body)?),
            js::Statement::TryStatement(t) => {
                if t.finalizer.is_some() {
                    return self.no(t.span, "`finally` chưa nhận");
                }
                let Some(h) = &t.handler else { return self.no(t.span, "`try` không có `catch`") };
                let catch_name = h.param.as_ref().map(|p| self.name(&p.pattern)).transpose()?;
                out.push(Stmt::Try { body: self.stmts(&t.block.body)?, catch_name, handler: self.stmts(&h.body.body)? });
            }
            js::Statement::ForOfStatement(f) => {
                if f.r#await {
                    return self.no(f.span, "`for await` không nhận");
                }
                let js::ForStatementLeft::VariableDeclaration(d) = &f.left else { return self.no(f.span, "vế trái của `for…of` phải là khai báo") };
                let [one] = &d.declarations[..] else { return self.no(f.span, "`for…of` một biến") };
                out.push(Stmt::ForOf { name: self.name(&one.id)?, iter: self.expr(&f.right)?, body: self.block_or_one(&f.body)? });
            }
            js::Statement::WhileStatement(w) => out.push(Stmt::While { cond: self.expr(&w.test)?, body: self.block_or_one(&w.body)? }),
            js::Statement::ForStatement(f) => out.push(self.for_loop(f)?),
            js::Statement::BreakStatement(j) if j.label.is_none() => out.push(Stmt::Break),
            js::Statement::ContinueStatement(j) if j.label.is_none() => out.push(Stmt::Continue),
            js::Statement::TSTypeAliasDeclaration(_) | js::Statement::TSInterfaceDeclaration(_) => {}
            other => return self.no(other.span(), "câu lệnh chưa nhận ở native (nhận if, return, try/catch, for, for…of, while, break, continue, const/let, gọi và gán)"),
        }
        Ok(())
    }

    /// `for (khởi tạo; điều kiện; bước) thân` → khối `{ khởi tạo; while (điều kiện) { thân; bước } }`.
    /// Khối là `if (true)` để hai vòng cùng dùng `i` không khai báo trùng.
    fn for_loop(&self, f: &js::ForStatement) -> R<Stmt> {
        let mut block = Vec::new();
        match &f.init {
            Some(js::ForStatementInit::VariableDeclaration(d)) => self.decl(d, &mut block)?,
            Some(other) => block.push(Stmt::Expr(self.expr(other.to_expression())?)),
            None => {}
        }
        let cond = f.test.as_ref().map(|t| self.expr(t)).transpose()?.unwrap_or(Expr::Bool(true));
        let mut body = self.block_or_one(&f.body)?;
        if let Some(update) = &f.update {
            if has_continue(&body) {
                return self.no(f.span, "`continue` trong `for` chưa nhận (bước lặp sẽ bị bỏ qua); dùng `while` hoặc `if`");
            }
            body.push(Stmt::Expr(self.expr(update)?));
        }
        block.push(Stmt::While { cond, body });
        Ok(Stmt::If { cond: Expr::Bool(true), then: block, otherwise: Vec::new() })
    }

    fn decl(&self, d: &js::VariableDeclaration, out: &mut Vec<Stmt>) -> R<()> {
        let mutable = !matches!(d.kind, js::VariableDeclarationKind::Const);
        for v in &d.declarations {
            out.push(Stmt::Let {
                name: self.name(&v.id)?,
                ty: v.type_annotation.as_ref().map(|a| self.ty(&a.type_annotation)),
                init: v.init.as_ref().map(|e| self.expr(e)).transpose()?,
                mutable,
            });
        }
        Ok(())
    }

    fn member_name(&self, m: &js::MemberExpression) -> R<Expr> {
        Ok(match m {
            js::MemberExpression::StaticMemberExpression(s) => Expr::Member { obj: Box::new(self.expr(&s.object)?), name: s.property.name.to_string(), optional: s.optional },
            js::MemberExpression::ComputedMemberExpression(c) => {
                Expr::Index { obj: Box::new(self.expr(&c.object)?), key: Box::new(self.expr(&c.expression)?), optional: c.optional }
            }
            js::MemberExpression::PrivateFieldExpression(p) => return self.no(p.span, "trường private không nhận"),
        })
    }

    fn simple_target(&self, t: &js::SimpleAssignmentTarget) -> R<Expr> {
        match t {
            js::SimpleAssignmentTarget::AssignmentTargetIdentifier(i) => Ok(Expr::Ident(i.name.to_string())),
            js::SimpleAssignmentTarget::StaticMemberExpression(s) => Ok(Expr::Member { obj: Box::new(self.expr(&s.object)?), name: s.property.name.to_string(), optional: false }),
            other => self.no(other.span(), "đích của `++`/`--` chưa nhận"),
        }
    }

    fn target(&self, t: &js::AssignmentTarget) -> R<Expr> {
        match t {
            js::AssignmentTarget::AssignmentTargetIdentifier(i) => Ok(Expr::Ident(i.name.to_string())),
            js::AssignmentTarget::StaticMemberExpression(s) => Ok(Expr::Member { obj: Box::new(self.expr(&s.object)?), name: s.property.name.to_string(), optional: false }),
            js::AssignmentTarget::ComputedMemberExpression(c) => Ok(Expr::Index { obj: Box::new(self.expr(&c.object)?), key: Box::new(self.expr(&c.expression)?), optional: false }),
            other => self.no(other.span(), "đích gán chưa nhận"),
        }
    }

    fn expr(&self, e: &js::Expression) -> R<Expr> {
        use js::Expression as X;
        let b = |x: Expr| Box::new(x);
        Ok(match e {
            X::BooleanLiteral(l) => Expr::Bool(l.value),
            X::NullLiteral(_) => Expr::Null,
            X::NumericLiteral(n) => Expr::Num(n.raw.as_ref().map(|r| r.to_string()).unwrap_or_else(|| n.value.to_string())),
            X::StringLiteral(s) => Expr::Str(s.value.display().to_string()),
            X::TemplateLiteral(t) => {
                let mut parts = Vec::new();
                for (i, q) in t.quasis.iter().enumerate() {
                    let text = q.value.cooked.map(|c| c.display().to_string()).unwrap_or_else(|| q.value.raw.to_string());
                    if !text.is_empty() {
                        parts.push(TemplatePart::Text(text));
                    }
                    if let Some(x) = t.expressions.get(i) {
                        parts.push(TemplatePart::Expr(self.expr(x)?));
                    }
                }
                Expr::Template(parts)
            }
            X::Identifier(i) if i.name == "undefined" => Expr::Null,
            X::Identifier(i) => Expr::Ident(i.name.to_string()),
            X::ParenthesizedExpression(p) => Expr::Paren(b(self.expr(&p.expression)?)),
            X::ArrayExpression(a) => {
                // `[...a, x, ...b]` = `a.concat([x], b)` (đầu là phần tử thường thì bắt đầu từ mảng của chúng)
                let mut parts: Vec<Expr> = Vec::new();
                let mut items = Vec::new();
                for el in &a.elements {
                    match el {
                        js::ArrayExpressionElement::SpreadElement(s) => {
                            if !items.is_empty() {
                                parts.push(Expr::Array(std::mem::take(&mut items)));
                            }
                            parts.push(self.expr(&s.argument)?);
                        }
                        js::ArrayExpressionElement::Elision(s) => return self.no(s.span, "phần tử trống chưa nhận"),
                        other => items.push(self.expr(other.to_expression())?),
                    }
                }
                if parts.is_empty() {
                    Expr::Array(items)
                } else {
                    if !items.is_empty() {
                        parts.push(Expr::Array(items));
                    }
                    let mut it = parts.into_iter();
                    let first = it.next().unwrap();
                    let rest: Vec<Expr> = it.collect();
                    if rest.is_empty() {
                        // `[...a]`: bản sao, cùng nghĩa với `a.concat()`
                        Expr::Call { callee: b(Expr::Member { obj: b(first), name: "concat".into(), optional: false }), args: vec![], optional: false }
                    } else {
                        Expr::Call { callee: b(Expr::Member { obj: b(first), name: "concat".into(), optional: false }), args: rest, optional: false }
                    }
                }
            }
            X::ObjectExpression(o) => {
                let mut entries = Vec::new();
                for p in &o.properties {
                    let js::ObjectPropertyKind::ObjectProperty(p) = p else { return self.no(o.span, "object chỉ nhận cặp khoá: giá trị") };
                    let key = match &p.key {
                        js::PropertyKey::StaticIdentifier(i) => ObjectKey::Ident(i.name.to_string()),
                        js::PropertyKey::StaticStringLiteral(s) => ObjectKey::Str(s.value.display().to_string()),
                        js::PropertyKey::StaticNumericLiteral(n) => ObjectKey::Num(n.value.to_string()),
                        _ => return self.no(p.span, "khoá object tính toán chưa nhận"),
                    };
                    entries.push(ObjectEntry::Pair(key, self.expr(&p.value)?));
                }
                Expr::Object(entries)
            }
            X::ArrowFunctionExpression(a) => {
                if a.r#async {
                    return self.no(a.span, "arrow async chưa nhận");
                }
                let params = a.params.items.iter().map(|p| self.name(&p.pattern)).collect::<R<Vec<_>>>()?;
                let body = match &a.body {
                    js::ArrowFunctionBody::FunctionBody(f) => match &f.statements[..] {
                        [js::Statement::ReturnStatement(r)] if r.argument.is_some() => self.expr(r.argument.as_ref().unwrap())?,
                        [js::Statement::ExpressionStatement(s)] => self.expr(&s.expression)?,
                        _ => return self.no(a.span, "thân arrow chỉ nhận một biểu thức hoặc `{ return … }`"),
                    },
                    other => self.expr(other.to_expression())?,
                };
                Expr::Arrow { params, body: b(body) }
            }
            X::AwaitExpression(a) => Expr::Call { callee: b(Expr::Ident(AWAIT.into())), args: vec![self.expr(&a.argument)?], optional: false },
            X::BinaryExpression(x) => {
                use oxc_syntax::operator::BinaryOperator as O;
                let op = match x.operator {
                    O::Addition => BinaryOp::Add,
                    O::Subtraction => BinaryOp::Sub,
                    O::Multiplication => BinaryOp::Mul,
                    O::Division => BinaryOp::Div,
                    O::Remainder => BinaryOp::Mod,
                    O::LessThan => BinaryOp::Lt,
                    O::LessEqualThan => BinaryOp::Le,
                    O::GreaterThan => BinaryOp::Gt,
                    O::GreaterEqualThan => BinaryOp::Ge,
                    O::StrictEquality => BinaryOp::Eq,
                    O::StrictInequality => BinaryOp::Ne,
                    O::Equality => BinaryOp::LooseEq,
                    O::Inequality => BinaryOp::LooseNe,
                    _ => return self.no(x.span, "toán tử chưa nhận"),
                };
                Expr::Binary { op, left: b(self.expr(&x.left)?), right: b(self.expr(&x.right)?) }
            }
            X::LogicalExpression(x) => {
                use oxc_syntax::operator::LogicalOperator as O;
                let op = match x.operator {
                    O::And => LogicalOp::And,
                    O::Or => LogicalOp::Or,
                    O::Coalesce => LogicalOp::Nullish,
                };
                Expr::Logical { op, left: b(self.expr(&x.left)?), right: b(self.expr(&x.right)?) }
            }
            X::UnaryExpression(x) => {
                use oxc_syntax::operator::UnaryOperator as O;
                let op = match x.operator {
                    O::LogicalNot => UnaryOp::Not,
                    O::UnaryNegation => UnaryOp::Neg,
                    O::UnaryPlus => UnaryOp::Plus,
                    _ => return self.no(x.span, "toán tử một ngôi chưa nhận"),
                };
                Expr::Unary { op, expr: b(self.expr(&x.argument)?) }
            }
            X::ConditionalExpression(c) => Expr::Ternary { cond: b(self.expr(&c.test)?), then: b(self.expr(&c.consequent)?), otherwise: b(self.expr(&c.alternate)?) },
            X::CallExpression(c) => {
                let mut args = Vec::new();
                for a in &c.arguments {
                    match a {
                        js::Argument::SpreadElement(s) => return self.no(s.span, "spread chưa nhận"),
                        other => args.push(self.expr(other.to_expression())?),
                    }
                }
                Expr::Call { callee: b(self.expr(&c.callee)?), args, optional: c.optional }
            }
            X::ChainExpression(c) => match &c.expression {
                js::ChainElement::CallExpression(call) => {
                    let mut args = Vec::new();
                    for a in &call.arguments {
                        args.push(self.expr(a.to_expression())?);
                    }
                    Expr::Call { callee: b(self.expr(&call.callee)?), args, optional: call.optional }
                }
                js::ChainElement::TSNonNullExpression(n) => self.expr(&n.expression)?,
                other => self.member_name(other.to_member_expression())?,
            },
            X::AssignmentExpression(a) => {
                use oxc_syntax::operator::AssignmentOperator as O;
                let target = self.target(&a.left)?;
                let value = self.expr(&a.right)?;
                let op = match a.operator {
                    O::Assign => None,
                    O::Addition => Some(BinaryOp::Add),
                    O::Subtraction => Some(BinaryOp::Sub),
                    O::Multiplication => Some(BinaryOp::Mul),
                    O::Division => Some(BinaryOp::Div),
                    _ => return self.no(a.span, "phép gán kép chưa nhận"),
                };
                let value = match op {
                    None => value,
                    Some(op) => Expr::Binary { op, left: b(target.clone()), right: b(value) },
                };
                Expr::Assign { target: b(target), value: b(value) }
            }
            X::UpdateExpression(u) => {
                use oxc_syntax::operator::UpdateOperator;
                // giá trị của `i++`/`++i` khác nhau; chỉ nhận như một câu lệnh (bộ phát từ chối gán ở vị trí giá trị)
                let target = self.simple_target(&u.argument)?;
                let op = if u.operator == UpdateOperator::Increment { BinaryOp::Add } else { BinaryOp::Sub };
                let value = Expr::Binary { op, left: b(target.clone()), right: b(Expr::Num("1".into())) };
                Expr::Assign { target: b(target), value: b(value) }
            }
            X::TSAsExpression(t) => Expr::Cast { expr: b(self.expr(&t.expression)?), ty: "any".into() },
            X::TSNonNullExpression(t) => self.expr(&t.expression)?,
            X::TSSatisfiesExpression(t) => self.expr(&t.expression)?,
            other => {
                if let Some(m) = other.as_member_expression() {
                    return self.member_name(m);
                }
                return self.no(other.span(), "biểu thức chưa nhận ở native (DOM, new, class, toán tử lạ…)");
            }
        })
    }
}

fn returns_value(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|s| match s {
        Stmt::Return(v) => v.is_some(),
        Stmt::If { then, otherwise, .. } => returns_value(then) || returns_value(otherwise),
        Stmt::Try { body, handler, .. } => returns_value(body) || returns_value(handler),
        Stmt::ForOf { body, .. } => returns_value(body),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_signature_and_statements() {
        let fs = parse_script(
            "async function change(method: string, n?: number): Promise<boolean> {\n  if (busy) return false;\n  try { await x(); } catch { setE(1); }\n  return true;\n}",
        )
        .unwrap();
        let f = &fs[0];
        assert_eq!((f.name.as_str(), f.is_async, f.ret), ("change", true, Ty::Bool));
        assert_eq!(f.params[0].ty, Ty::Str);
        assert!(f.params[1].optional);
        assert!(matches!(f.body.as_ref().unwrap()[1], Stmt::Try { catch_name: None, .. }));
    }

    #[test]
    fn declare_function_is_a_bridge() {
        let f = &parse_script("declare function add(): Promise<void>;").unwrap()[0];
        assert!(f.body.is_none() && f.is_async && f.ret == Ty::Void);
    }

    #[test]
    fn dom_and_other_constructs_are_named_errors() {
        for (src, needle) in [
            ("function a() { const f = new FormData(x); }", "new FormData"),
            ("function a() { switch (x) {} }", "switch"),
            ("function a() { try { x(); } catch {} finally { y(); } }", "finally"),
            ("const x = 1;", "cấp ngoài"),
            ("function a() { const {b} = c; }", "destructuring"),
        ] {
            let e = parse_script(src).and_then(|_| Ok(())).unwrap_err();
            assert!(e.contains(needle), "{src} → {e}");
        }
    }

    #[test]
    fn await_is_encoded_as_a_call() {
        let f = &parse_script("async function a() { await b(); }").unwrap()[0];
        let Stmt::Expr(Expr::Call { callee, .. }) = &f.body.as_ref().unwrap()[0] else { panic!() };
        assert_eq!(**callee, Expr::Ident(AWAIT.into()));
    }
}
