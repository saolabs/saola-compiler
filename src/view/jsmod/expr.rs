//! Biểu thức của bộ dịch module TS. Mọi biểu thức trả về chuỗi Swift kiểu `JSVal`, KHÔNG kèm `try`/`await`:
//! nơi dùng thêm tiền tố bằng `pfx` (đếm lời gọi có thể ném / `await` đã phát trong lúc dựng).
use super::stmt::Body;
use super::*;
use oxc_syntax::operator::{AssignmentOperator as AO, BinaryOperator as BO, LogicalOperator as LO, UnaryOperator as UO, UpdateOperator as UpO};

pub fn num_key(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") }
}

fn num_lit(v: f64, kt: bool) -> String {
    if v.is_nan() {
        if kt { "Double.NaN".into() } else { "Double.nan".into() }
    } else if v.is_infinite() {
        let inf = match (kt, v > 0.0) {
            (false, true) => "Double.infinity",
            (false, false) => "(-Double.infinity)",
            (true, true) => "Double.POSITIVE_INFINITY",
            (true, false) => "Double.NEGATIVE_INFINITY",
        };
        inf.into()
    } else if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v:?}")
    }
}

impl<'s> Em<'s> {
    /// Tên một binding như biểu thức Swift.
    pub(super) fn name_ref(&mut self, name: &str) -> String {
        if self.is_local(name) {
            return Self::local(name);
        }
        match self.binds.get(name).cloned() {
            Some(Bind::Top) => format!("g_{}", swift_ident(name)),
            Some(Bind::Import(m, n)) => {
                if m == "JSMissing" {
                    self.thr += 1;
                    format!("JS2.missingImport({})", swift_str(&n))
                } else if m == "JSClient" {
                    self.thr += 1;
                    format!("JS2.global({})", swift_str(&n))
                } else {
                    format!("{m}.g_{}", swift_ident(&n))
                }
            }
            Some(Bind::Namespace(m)) => format!("{m}.namespace"),
            Some(Bind::ClientApp) => {
                self.thr += 1;
                "JS2.global(\"App\")".into()
            }
            Some(Bind::Scope) => {
                self.thr += 1;
                format!("JS2.get(v___scope, {})", swift_str(name))
            }
            Some(Bind::Local) => Self::local(name),
            None => {
                if name == "undefined" {
                    return ".undefined".into();
                }
                self.thr += 1;
                format!("JS2.global({})", swift_str(name))
            }
        }
    }

    pub(super) fn val_named(&mut self, e: &js::Expression, name: &str) -> R<String> {
        match e {
            js::Expression::ArrowFunctionExpression(a) => self.arrow(a, name),
            js::Expression::FunctionExpression(f) if f.id.is_none() => {
                if f.generator {
                    return self.no(f.span, "generator chưa hỗ trợ");
                }
                let body = f.body.as_ref().ok_or("hàm không có thân")?;
                self.function_value(name, &f.params, Body::Stmts(&body.statements), f.r#async, false, f.span)
            }
            js::Expression::ClassExpression(c) if c.id.is_none() => self.class_value(c, name),
            js::Expression::ParenthesizedExpression(p) => self.val_named(&p.expression, name),
            other => self.val(other),
        }
    }

    fn arrow(&mut self, a: &js::ArrowFunctionExpression, name: &str) -> R<String> {
        match &a.body {
            js::ArrowFunctionBody::FunctionBody(f) => self.function_value(name, &a.params, Body::Stmts(&f.statements), a.r#async, true, a.span),
            other => self.function_value(name, &a.params, Body::Expr(other.to_expression()), a.r#async, true, a.span),
        }
    }

    fn args(&mut self, args: &[js::Argument]) -> R<String> {
        let mut parts: Vec<String> = Vec::new();
        let mut plain: Vec<String> = Vec::new();
        for a in args {
            match a {
                js::Argument::SpreadElement(s) => {
                    if !plain.is_empty() {
                        parts.push(format!("[{}]", plain.join(", ")));
                        plain.clear();
                    }
                    let v = self.val(&s.argument)?;
                    self.thr += 1;
                    parts.push(format!("JS2.iterate({v})"));
                }
                other => plain.push(self.val(other.to_expression())?),
            }
        }
        if parts.is_empty() {
            return Ok(format!("[{}]", plain.join(", ")));
        }
        if !plain.is_empty() {
            parts.push(format!("[{}]", plain.join(", ")));
        }
        Ok(parts.join(" + "))
    }

    fn key_str(&mut self, k: &js::PropertyKey) -> Option<String> {
        match k {
            js::PropertyKey::StaticIdentifier(i) => Some(i.name.to_string()),
            js::PropertyKey::StaticStringLiteral(s) => Some(s.value.display().to_string()),
            js::PropertyKey::StaticNumericLiteral(n) => Some(num_key(n.value)),
            js::PropertyKey::PrivateIdentifier(p) => Some(format!("#{}", p.name)),
            _ => None,
        }
    }

    pub(super) fn val(&mut self, e: &js::Expression) -> R<String> {
        use js::Expression as X;
        Ok(match e {
            X::BooleanLiteral(l) => format!(".bool({})", l.value),
            X::NullLiteral(_) => ".null".into(),
            X::NumericLiteral(n) => format!(".num({})", num_lit(n.value, self.kt)),
            X::StringLiteral(s) => format!(".str({})", swift_str(&s.value.display().to_string())),
            X::BigIntLiteral(b) => return self.no(b.span, "BigInt chưa hỗ trợ"),
            X::RegExpLiteral(r) => {
                self.thr += 1;
                format!("JS2.regex({}, {})", swift_str(&r.regex.pattern.text.to_string()), swift_str(&r.regex.flags.to_string()))
            }
            X::TemplateLiteral(t) => {
                let mut parts: Vec<String> = Vec::new();
                for (i, q) in t.quasis.iter().enumerate() {
                    let text = q.value.cooked.map(|c| c.display().to_string()).unwrap_or_else(|| q.value.raw.to_string());
                    if !text.is_empty() {
                        parts.push(swift_str(&text));
                    }
                    if let Some(x) = t.expressions.get(i) {
                        let v = self.val(x)?;
                        self.thr += 1;
                        parts.push(format!("JS2.str({v})"));
                    }
                }
                if parts.is_empty() {
                    ".str(\"\")".into()
                } else {
                    format!(".str({})", parts.join(" + "))
                }
            }
            X::Identifier(i) => {
                let n = i.name.as_str();
                if !self.is_local(n) && !self.binds.contains_key(n) && DOM_GLOBALS.contains(&n) {
                    self.warn(i.span, &format!("dom:{n}"), &format!("DOM `{n}` không có trên native: lệnh gọi bị bỏ qua lúc chạy (log), cần phương án riêng nếu hàm này phải chạy"));
                }
                self.name_ref(n)
            }
            X::ThisExpression(_) => "this".into(),
            X::ParenthesizedExpression(p) => self.val(&p.expression)?,
            X::TSAsExpression(t) => self.val(&t.expression)?,
            X::TSSatisfiesExpression(t) => self.val(&t.expression)?,
            X::TSNonNullExpression(t) => self.val(&t.expression)?,
            X::TSTypeAssertion(t) => self.val(&t.expression)?,
            X::TSInstantiationExpression(t) => self.val(&t.expression)?,
            X::ArrayExpression(a) => {
                let mut parts: Vec<String> = Vec::new();
                let mut plain: Vec<String> = Vec::new();
                for el in &a.elements {
                    match el {
                        js::ArrayExpressionElement::SpreadElement(s) => {
                            if !plain.is_empty() {
                                parts.push(format!("[{}]", plain.join(", ")));
                                plain.clear();
                            }
                            let v = self.val(&s.argument)?;
                            self.thr += 1;
                            parts.push(format!("JS2.iterate({v})"));
                        }
                        js::ArrayExpressionElement::Elision(_) => plain.push(".undefined".into()),
                        other => plain.push(self.val(other.to_expression())?),
                    }
                }
                if parts.is_empty() {
                    format!("JS2.arr([{}])", plain.join(", "))
                } else {
                    if !plain.is_empty() {
                        parts.push(format!("[{}]", plain.join(", ")));
                    }
                    format!("JS2.arr({})", parts.join(" + "))
                }
            }
            X::ObjectExpression(o) => self.object(o)?,
            X::ArrowFunctionExpression(a) => self.arrow(a, "")?,
            X::FunctionExpression(f) => {
                if f.generator {
                    return self.no(f.span, "generator chưa hỗ trợ");
                }
                let body = f.body.as_ref().ok_or("hàm không có thân")?;
                let name = f.id.as_ref().map(|i| i.name.to_string()).unwrap_or_default();
                if let Some(id) = &f.id {
                    // tên hàm biểu thức chỉ thấy bên trong: `const g = function f() { f() }`
                    self.scopes.push(HashSet::new());
                    self.declare(id.name.as_str());
                    let inner = self.function_value(&name, &f.params, Body::Stmts(&body.statements), f.r#async, false, f.span);
                    self.scopes.pop();
                    let inner = inner?;
                    let l = Self::local(id.name.as_str());
                    if self.kt {
                        return Ok(format!("(run {{ var {l}: JSVal = .undefined; {l} = {inner}; {l} }})"));
                    }
                    return Ok(format!("{{ () -> JSVal in var {l}: JSVal = .undefined; {l} = {inner}; return {l} }}()"));
                }
                self.function_value(&name, &f.params, Body::Stmts(&body.statements), f.r#async, false, f.span)?
            }
            X::ClassExpression(c) => {
                let name = c.id.as_ref().map(|i| i.name.to_string()).unwrap_or_default();
                self.class_value(c, &name)?
            }
            X::AwaitExpression(a) => {
                if !self.fns.last().unwrap().is_async {
                    return self.no(a.span, "`await` ngoài hàm async");
                }
                let v = self.val(&a.argument)?;
                self.aw += 1;
                self.thr += 1;
                format!("JS2.await({v})")
            }
            X::UnaryExpression(u) => self.unary(u)?,
            X::UpdateExpression(u) => return self.update_expr(u, true),
            X::BinaryExpression(b) => {
                let l = self.val(&b.left)?;
                let r = self.val(&b.right)?;
                self.thr += 1;
                let f = match b.operator {
                    BO::Addition => "add",
                    BO::Subtraction => "sub",
                    BO::Multiplication => "mul",
                    BO::Division => "div",
                    BO::Remainder => "mod",
                    BO::Exponential => "pow",
                    BO::LessThan => "lt",
                    BO::LessEqualThan => "le",
                    BO::GreaterThan => "gt",
                    BO::GreaterEqualThan => "ge",
                    BO::StrictEquality => "eq",
                    BO::StrictInequality => "ne",
                    BO::Equality => "leq",
                    BO::Inequality => "lne",
                    BO::BitwiseAnd => "bitAnd",
                    BO::BitwiseOR => "bitOr",
                    BO::BitwiseXOR => "bitXor",
                    BO::ShiftLeft => "shl",
                    BO::ShiftRight => "shr",
                    BO::ShiftRightZeroFill => "ushr",
                    BO::In => "inOp",
                    BO::Instanceof => "instanceOf",
                };
                format!("JS2.{f}({l}, {r})")
            }
            X::LogicalExpression(l) => {
                let lhs = self.val(&l.left)?;
                let pre = self.snap();
                let rhs = self.val(&l.right)?;
                let f = match l.operator {
                    LO::And => "and",
                    LO::Or => "or",
                    LO::Coalesce => "nullish",
                };
                let rhs_throws = self.thr > pre.0;
                self.thr += 1;
                if self.aw > pre.1 {
                    format!("JS2.{f}A({lhs}, {{ try await {rhs} }})")
                } else {
                    let p = if rhs_throws { "try " } else { "" };
                    format!("JS2.{f}({lhs}, {{ {p}{rhs} }})")
                }
            }
            X::ConditionalExpression(c) => {
                let pre = self.snap();
                let t = self.val(&c.test)?;
                let a = self.val(&c.consequent)?;
                let b = self.val(&c.alternate)?;
                let p = self.pfx(pre);
                format!("({})", self.tern(&format!("{p}JS2.truthy({t})"), &a, &b))
            }
            X::SequenceExpression(s) => {
                let exprs: Vec<&js::Expression> = s.expressions.iter().collect();
                self.iife(|em| {
                    let n = exprs.len();
                    for (i, x) in exprs.iter().enumerate() {
                        if i + 1 == n {
                            return em.val(x);
                        }
                        em.expr_stmt(x)?;
                    }
                    Ok(".undefined".into())
                })?
            }
            X::AssignmentExpression(a) => {
                let a: &js::AssignmentExpression = a;
                return self.iife(|em| {
                    let res = em.assign_stmt(a, true)?;
                    Ok(res.unwrap_or_else(|| ".undefined".into()))
                });
            }
            X::CallExpression(c) => self.call(c)?,
            X::NewExpression(n) => {
                let f = self.val(&n.callee)?;
                let args = self.args(&n.arguments)?;
                self.thr += 1;
                format!("JS2.construct({f}, {args})")
            }
            X::ChainExpression(c) => {
                let c: &js::ChainExpression = c;
                self.iife(|em| em.chain_element(&c.expression))?
            }
            X::ImportExpression(i) => {
                let spec = match &i.source {
                    js::Expression::StringLiteral(l) => l.value.display().to_string(),
                    js::Expression::TemplateLiteral(t) if t.expressions.is_empty() && t.quasis.len() == 1 => t.quasis[0].value.raw.to_string(),
                    _ => return self.no(i.span, "`import()` với đường dẫn tính toán chưa hỗ trợ (cần literal)"),
                };
                match self.dyn_imports.get(&spec) {
                    Some(Import::Module { ident, .. }) => format!("JS2.resolvedPromise({ident}.namespace)"),
                    Some(Import::Missing(why)) => format!("JS2.rejectedPromise({})", swift_str(&format!("import('{spec}'): {why}"))),
                    Some(Import::Client) => "JS2.resolvedPromise(JS2.global(\"App\"))".to_string(),
                    _ => format!("JS2.rejectedPromise({})", swift_str(&format!("import('{spec}'): không có trên native"))),
                }
            }
            X::TaggedTemplateExpression(t) => return self.no(t.span, "template có tag chưa hỗ trợ"),
            X::YieldExpression(y) => return self.no(y.span, "`yield` chưa hỗ trợ"),
            X::ImportMeta(m) => return self.no(m.span, "`import.meta` chưa hỗ trợ"),
            X::NewTarget(m) => return self.no(m.span, "`new.target` chưa hỗ trợ"),
            X::Super(s) => return self.no(s.span, "`super` chỉ dùng ở `super(...)`, `super.m(...)`"),
            other => {
                if let Some(m) = other.as_member_expression() {
                    return self.member(m);
                }
                return self.no(other.span(), "biểu thức chưa hỗ trợ");
            }
        })
    }

    fn unary(&mut self, u: &js::UnaryExpression) -> R<String> {
        match u.operator {
            UO::Typeof => {
                if let js::Expression::Identifier(i) = &u.argument {
                    let n = i.name.as_str();
                    if !self.is_local(n) && !self.binds.contains_key(n) {
                        if DOM_GLOBALS.contains(&n) {
                            // `typeof window !== 'undefined'` là cách mã web hỏi "đang ở trình duyệt?": trên native câu trả lời là không
                            return Ok(".str(\"undefined\")".into());
                        }
                        return Ok(format!(".str(JS2.typeOfGlobal({}))", swift_str(n)));
                    }
                }
                let v = self.val(&u.argument)?;
                Ok(format!(".str(JS2.typeOf({v}))"))
            }
            UO::Void => self.iife(|em| {
                let pre = em.snap();
                let v = em.val(&u.argument)?;
                let p = em.pfx_force(pre);
                em.push(format!("_ = {p}{v}"));
                Ok(".undefined".into())
            }),
            UO::Delete => {
                let Some(m) = u.argument.as_member_expression() else { return Ok(".bool(true)".into()) };
                let (obj, key) = self.member_parts(m)?;
                self.thr += 1;
                Ok(format!("JS2.delete({obj}, {key})"))
            }
            op => {
                let v = self.val(&u.argument)?;
                let f = match op {
                    UO::LogicalNot => {
                        return Ok(format!("JS2.not({v})"));
                    }
                    UO::UnaryNegation => "neg",
                    UO::UnaryPlus => "plus",
                    UO::BitwiseNot => "bitNot",
                    _ => return self.no(u.span, "toán tử một ngôi chưa hỗ trợ"),
                };
                self.thr += 1;
                Ok(format!("JS2.{f}({v})"))
            }
        }
    }

    /// (đối tượng, khoá chuỗi Swift) của một member; khoá tính toán đi qua `propertyKey`.
    fn member_parts(&mut self, m: &js::MemberExpression) -> R<(String, String)> {
        match m {
            js::MemberExpression::StaticMemberExpression(s) => {
                let o = self.val(&s.object)?;
                Ok((o, swift_str(s.property.name.as_str())))
            }
            js::MemberExpression::PrivateFieldExpression(p) => {
                let o = self.val(&p.object)?;
                Ok((o, swift_str(&format!("#{}", p.field.name))))
            }
            js::MemberExpression::ComputedMemberExpression(c) => {
                let o = self.val(&c.object)?;
                let k = self.val(&c.expression)?;
                self.thr += 1;
                Ok((o, format!("JS2.propertyKey({k})")))
            }
        }
    }

    fn member(&mut self, m: &js::MemberExpression) -> R<String> {
        // `super.x`
        if let js::MemberExpression::StaticMemberExpression(s) = m {
            if matches!(s.object, js::Expression::Super(_)) {
                let Some(Some(p)) = self.parent.last().cloned() else { return self.no(s.span, "`super` ngoài class có `extends`") };
                self.thr += 1;
                return Ok(format!("JS2.superGet({p}, {})", swift_str(s.property.name.as_str())));
            }
        }
        // `App.X…`: dịch vụ có sẵn của client được runtime cung cấp như object thường
        let js::MemberExpression::ComputedMemberExpression(c) = m else {
            let (o, k) = self.member_parts(m)?;
            self.thr += 1;
            return Ok(format!("JS2.get({o}, {k})"));
        };
        let o = self.val(&c.object)?;
        let k = self.val(&c.expression)?;
        self.thr += 1;
        Ok(format!("JS2.getIndex({o}, {k})"))
    }

    fn call(&mut self, c: &js::CallExpression) -> R<String> {
        // super(...)
        if matches!(c.callee, js::Expression::Super(_)) {
            let Some(Some(p)) = self.parent.last().cloned() else { return self.no(c.span, "`super(...)` ngoài class có `extends`") };
            let args = self.args(&c.arguments)?;
            self.thr += 1;
            return Ok(format!("JS2.superCallV({p}, this, {args})"));
        }
        if let Some(m) = c.callee.get_inner_expression().as_member_expression() {
            // super.m(...)
            if let js::MemberExpression::StaticMemberExpression(s) = m {
                if matches!(s.object, js::Expression::Super(_)) {
                    let Some(Some(p)) = self.parent.last().cloned() else { return self.no(c.span, "`super` ngoài class có `extends`") };
                    let args = self.args(&c.arguments)?;
                    self.thr += 1;
                    return Ok(format!("JS2.superMethod({p}, {}, this, {args})", swift_str(s.property.name.as_str())));
                }
            }
            let (o, k) = self.member_parts(m)?;
            let args = self.args(&c.arguments)?;
            self.thr += 1;
            return Ok(format!("JS2.callMethodKey({o}, {k}, {args})"));
        }
        let f = self.val(&c.callee)?;
        let args = self.args(&c.arguments)?;
        self.thr += 1;
        Ok(format!("JS2.call({f}, {args})"))
    }

    /// Phần tử của chuỗi `?.`: phát các `guard` vào bộ đệm hiện tại (đang ở trong IIFE) và trả biểu thức kết quả.
    fn chain_element(&mut self, el: &js::ChainElement) -> R<String> {
        match el {
            js::ChainElement::CallExpression(c) => self.chain_call(c),
            js::ChainElement::TSNonNullExpression(n) => self.chain_expr(&n.expression),
            other => {
                let m = other.to_member_expression();
                self.chain_member(m)
            }
        }
    }

    fn guard(&mut self, v: &str, p: &str) -> String {
        let t = self.fresh("c");
        self.push(format!("let {t}: JSVal = {p}{v}"));
        let ret = if self.kt { "return@run" } else { "return" };
        self.push(format!("if {} {{ {ret} .undefined }}", self.paren(format!("JS2.isNullish({t})"))));
        t
    }

    fn chain_expr(&mut self, e: &js::Expression) -> R<String> {
        match e {
            js::Expression::CallExpression(c) => self.chain_call(c),
            js::Expression::ParenthesizedExpression(p) => self.chain_expr(&p.expression),
            js::Expression::TSNonNullExpression(n) => self.chain_expr(&n.expression),
            other => match other.as_member_expression() {
                Some(m) => self.chain_member(m),
                None => self.val(other),
            },
        }
    }

    fn chain_member(&mut self, m: &js::MemberExpression) -> R<String> {
        let (obj_e, optional, key): (&js::Expression, bool, Option<String>) = match m {
            js::MemberExpression::StaticMemberExpression(s) => (&s.object, s.optional, Some(swift_str(s.property.name.as_str()))),
            js::MemberExpression::PrivateFieldExpression(p) => (&p.object, p.optional, Some(swift_str(&format!("#{}", p.field.name)))),
            js::MemberExpression::ComputedMemberExpression(c) => (&c.object, c.optional, None),
        };
        let pre = self.snap();
        let mut o = self.chain_expr(obj_e)?;
        let p = self.pfx_force(pre);
        if optional {
            o = self.guard(&o, p);
        }
        self.thr += 1;
        Ok(match (m, key) {
            (_, Some(k)) => format!("JS2.get({o}, {k})"),
            (js::MemberExpression::ComputedMemberExpression(c), None) => {
                let k = self.val(&c.expression)?;
                format!("JS2.getIndex({o}, {k})")
            }
            _ => unreachable!(),
        })
    }

    fn chain_call(&mut self, c: &js::CallExpression) -> R<String> {
        let callee = c.callee.get_inner_expression();
        let (this_v, f) = if let Some(m) = callee.as_member_expression() {
            let (obj_e, optional, key): (&js::Expression, bool, Option<String>) = match m {
                js::MemberExpression::StaticMemberExpression(s) => (&s.object, s.optional, Some(swift_str(s.property.name.as_str()))),
                js::MemberExpression::PrivateFieldExpression(p) => (&p.object, p.optional, Some(swift_str(&format!("#{}", p.field.name)))),
                js::MemberExpression::ComputedMemberExpression(cm) => (&cm.object, cm.optional, None),
            };
            let pre = self.snap();
            let mut o = self.chain_expr(obj_e)?;
            let p = self.pfx_force(pre);
            if optional {
                o = self.guard(&o, p);
            } else {
                let t = self.fresh("o");
                self.push(format!("let {t}: JSVal = {p}{o}"));
                o = t;
            }
            self.thr += 1;
            let fv = match (m, key) {
                (_, Some(k)) => format!("JS2.get({o}, {k})"),
                (js::MemberExpression::ComputedMemberExpression(cm), None) => {
                    let k = self.val(&cm.expression)?;
                    format!("JS2.getIndex({o}, {k})")
                }
                _ => unreachable!(),
            };
            (o, fv)
        } else {
            let f = self.chain_expr(callee)?;
            ("JSVal.undefined".to_string(), f)
        };
        let mut f = f;
        if c.optional {
            f = self.guard(&f, "try ");
        }
        let args = self.args(&c.arguments)?;
        self.thr += 1;
        let label = if self.kt { "" } else { "this: " };
        Ok(format!("JS2.callWith({f}, {label}{this_v}, {args})"))
    }

    fn object(&mut self, o: &js::ObjectExpression) -> R<String> {
        let simple = o.properties.iter().all(|p| match p {
            js::ObjectPropertyKind::ObjectProperty(p) => Self::key_ok(&p.key),
            _ => false,
        });
        if simple {
            let mut items = Vec::new();
            for p in &o.properties {
                let js::ObjectPropertyKind::ObjectProperty(p) = p else { unreachable!() };
                let k = self.key_str(&p.key).unwrap();
                let v = self.val_named(&p.value, &k)?;
                items.push(if self.kt { format!("{} to {v}", swift_str(&k)) } else { format!("({}, {v})", swift_str(&k)) });
            }
            return Ok(format!("JS2.obj([{}])", items.join(", ")));
        }
        let props: Vec<&js::ObjectPropertyKind> = o.properties.iter().collect();
        self.iife(|em| {
            let t = em.fresh("o");
            em.push(format!("let {t} = JSObject()"));
            for p in props {
                match p {
                    js::ObjectPropertyKind::SpreadProperty(s) => {
                        let pre = em.snap();
                        let v = em.val(&s.argument)?;
                        let pf = em.pfx(pre);
                        em.thr += 1;
                        em.push(format!("try JS2.objectSpread({t}, {pf}{v})"));
                    }
                    js::ObjectPropertyKind::ObjectProperty(p) => {
                        let pre = em.snap();
                        let (key, hint) = em.obj_key(&p.key)?;
                        let v = em.val_named(&p.value, &hint)?;
                        let pf = em.pfx(pre);
                        em.thr += 1;
                        em.push(format!("try JS2.set(.obj({t}), {key}, {pf}{v})"));
                    }
                    js::ObjectPropertyKind::MethodProperty(p) => {
                        let pre = em.snap();
                        let (key, hint) = em.obj_key(&p.key)?;
                        let f = &p.value;
                        let Some(body) = &f.body else { continue };
                        let v = em.function_value(&hint, &f.params, Body::Stmts(&body.statements), f.r#async, false, p.span)?;
                        let pf = em.pfx(pre);
                        match p.kind {
                            js::ObjectMethodKind::Method => {
                                em.thr += 1;
                                em.push(format!("try JS2.set(.obj({t}), {key}, {pf}{v})"));
                            }
                            js::ObjectMethodKind::Get => em.push(format!("JS2.defineAccessor({t}, {key}, {v}, {})", if em.kt { "JS2.MemberKind.get" } else { "kind: .get" })),
                            js::ObjectMethodKind::Set => em.push(format!("JS2.defineAccessor({t}, {key}, {v}, {})", if em.kt { "JS2.MemberKind.set" } else { "kind: .set" })),
                        }
                    }
                }
            }
            Ok(format!(".obj({t})"))
        })
    }

    /// (mã khoá Swift kiểu String, gợi ý tên hàm)
    fn obj_key(&mut self, k: &js::PropertyKey) -> R<(String, String)> {
        match self.key_str(k) {
            Some(n) => Ok((swift_str(&n), n)),
            None => {
                if matches!(k, js::PropertyKey::StaticBigIntLiteral(_)) {
                    return self.no(k.span(), "khoá BigInt chưa hỗ trợ");
                }
                let kv = self.val(k.to_expression())?;
                self.thr += 1;
                Ok((format!("JS2.propertyKey({kv})"), String::new()))
            }
        }
    }

    fn key_ok(k: &js::PropertyKey) -> bool {
        matches!(k, js::PropertyKey::StaticIdentifier(_) | js::PropertyKey::StaticStringLiteral(_) | js::PropertyKey::StaticNumericLiteral(_))
    }

    // ───── câu lệnh biểu thức / gán ─────

    pub(super) fn expr_stmt(&mut self, e: &js::Expression) -> R<()> {
        match e {
            js::Expression::AssignmentExpression(a) => {
                self.assign_stmt(a, false)?;
                Ok(())
            }
            js::Expression::UpdateExpression(u) => {
                self.update_expr(u, false)?;
                Ok(())
            }
            js::Expression::ParenthesizedExpression(p) => self.expr_stmt(&p.expression),
            js::Expression::SequenceExpression(s) => {
                for x in &s.expressions {
                    self.expr_stmt(x)?;
                }
                Ok(())
            }
            js::Expression::TSAsExpression(t) => self.expr_stmt(&t.expression),
            js::Expression::TSNonNullExpression(t) => self.expr_stmt(&t.expression),
            other => {
                let pre = self.snap();
                let v = self.val(other)?;
                let p = self.pfx(pre);
                self.push(format!("_ = {p}{v}"));
                Ok(())
            }
        }
    }

    /// Mã đọc giá trị hiện tại của đích gán đơn giản (cho phép gán kép).
    fn read_target(&mut self, t: &js::AssignmentTarget) -> R<Option<String>> {
        Ok(match t {
            js::AssignmentTarget::AssignmentTargetIdentifier(i) => Some(self.name_ref(i.name.as_str())),
            _ => None,
        })
    }

    pub(super) fn assign_stmt(&mut self, a: &js::AssignmentExpression, want: bool) -> R<Option<String>> {
        let op = a.operator;
        // đích là mẫu (destructuring) — chỉ phép `=`
        match &a.left {
            js::AssignmentTarget::ArrayAssignmentTarget(_) | js::AssignmentTarget::ObjectAssignmentTarget(_) => {
                if !matches!(op, AO::Assign) {
                    return self.no(a.span, "phép gán kép lên mẫu chưa hỗ trợ");
                }
                let pre = self.snap();
                let v = self.val(&a.right)?;
                let p = self.pfx(pre);
                let tmp = self.fresh("rv");
                self.push(format!("let {tmp}: JSVal = {p}{v}"));
                self.assign_target(&a.left, &tmp)?;
                return Ok(want.then_some(tmp));
            }
            _ => {}
        }
        let logical = matches!(op, AO::LogicalAnd | AO::LogicalOr | AO::LogicalNullish);
        // giá trị mới
        let bin = |op: AO| -> Option<&'static str> {
            Some(match op {
                AO::Addition => "add",
                AO::Subtraction => "sub",
                AO::Multiplication => "mul",
                AO::Division => "div",
                AO::Remainder => "mod",
                AO::Exponential => "pow",
                AO::BitwiseAnd => "bitAnd",
                AO::BitwiseOR => "bitOr",
                AO::BitwiseXOR => "bitXor",
                AO::ShiftLeft => "shl",
                AO::ShiftRight => "shr",
                AO::ShiftRightZeroFill => "ushr",
                _ => return None,
            })
        };
        match &a.left {
            js::AssignmentTarget::AssignmentTargetIdentifier(i) => {
                let name = i.name.as_str().to_string();
                let local = self.is_local(&name);
                if !local && matches!(self.binds.get(&name), Some(Bind::Scope)) {
                    // tên của view: đọc/ghi qua accessor của `__scope` (@state → hàm đặt giá trị, @vars → giá trị riêng của script)
                    let t = self.fresh("sc");
                    let key = swift_str(&name);
                    self.thr += 1;
                    if logical || bin(op).is_some() {
                        self.push(format!("var {t}: JSVal = try JS2.get(v___scope, {key})"));
                    } else {
                        self.push(format!("var {t}: JSVal = .undefined"));
                    }
                    self.assign_to_ref(&t, a, logical, bin(op))?;
                    self.push(format!("try JS2.set(v___scope, {key}, {t})"));
                    return Ok(want.then_some(t));
                }
                let target = if local {
                    let l = Self::local(&name);
                    self.mutated.insert(l.clone());
                    l
                } else {
                    match self.binds.get(&name) {
                        Some(Bind::Top) => format!("g_{}", swift_ident(&name)),
                        Some(Bind::Scope) => return self.no(a.span, &format!("gán thẳng lên `{name}` của view: @state đổi qua hàm đặt giá trị (`set…`), @vars chỉ đọc")),
                        Some(_) => return self.no(a.span, "gán lên binding import"),
                        None => return self.no(a.span, &format!("gán lên biến toàn cục không khai báo `{name}`")),
                    }
                };
                self.assign_to_ref(&target, a, logical, bin(op))?;
                Ok(want.then_some(target))
            }
            js::AssignmentTarget::StaticMemberExpression(_) | js::AssignmentTarget::ComputedMemberExpression(_) | js::AssignmentTarget::PrivateFieldExpression(_) => {
                let (obj_e, key_code): (&js::Expression, Option<String>, ) = match &a.left {
                    js::AssignmentTarget::StaticMemberExpression(s) => (&s.object, Some(swift_str(s.property.name.as_str()))),
                    js::AssignmentTarget::PrivateFieldExpression(p) => (&p.object, Some(swift_str(&format!("#{}", p.field.name)))),
                    js::AssignmentTarget::ComputedMemberExpression(c) => (&c.object, None),
                    _ => unreachable!(),
                };
                let pre = self.snap();
                let o = self.val(obj_e)?;
                let op_code = format!("{}{o}", self.pfx(pre));
                let ot = self.fresh("o");
                self.push(format!("let {ot}: JSVal = {op_code}"));
                let kt = self.fresh("k");
                match (&a.left, key_code) {
                    (_, Some(k)) => self.push(format!("let {kt}: String = {k}")),
                    (js::AssignmentTarget::ComputedMemberExpression(c), None) => {
                        let pre = self.snap();
                        let k = self.val(&c.expression)?;
                        self.thr += 1;
                        let p = self.pfx(pre);
                        self.push(format!("let {kt}: String = {p}JS2.propertyKey({k})"));
                    }
                    _ => unreachable!(),
                }
                self.thr += 1;
                let cur = format!("JS2.get({ot}, {kt})");
                let new_val = if logical {
                    let pre = self.snap();
                    let rhs = self.val(&a.right)?;
                    let p = self.pfx(pre);
                    let cond = match op {
                        AO::LogicalAnd => format!("JS2.truthy({cur})"),
                        AO::LogicalOr => format!("!JS2.truthy({cur})"),
                        _ => format!("JS2.isNullish({cur})"),
                    };
                    self.push(format!("if {} {{ try JS2.set({ot}, {kt}, {p}{rhs}) }}", self.paren(format!("try {cond}"))));
                    return Ok(want.then(|| format!("JS2.getOr({ot}, {kt})")));
                } else {
                    let pre = self.snap();
                    let rhs = self.val(&a.right)?;
                    match bin(op) {
                        Some(f) => format!("{}JS2.{f}({cur}, {rhs})", self.pfx_force(pre)),
                        None => format!("{}{rhs}", self.pfx(pre)),
                    }
                };
                let vt = self.fresh("nv");
                self.push(format!("let {vt}: JSVal = {new_val}"));
                self.push(format!("try JS2.set({ot}, {kt}, {vt})"));
                Ok(want.then_some(vt))
            }
            other => self.no(other.span(), "đích gán chưa hỗ trợ"),
        }
    }

    fn assign_to_ref(&mut self, target: &str, a: &js::AssignmentExpression, logical: bool, bin: Option<&'static str>) -> R<()> {
        let pre = self.snap();
        let rhs = match &a.right {
            js::Expression::ArrowFunctionExpression(_) | js::Expression::FunctionExpression(_) => self.val(&a.right)?,
            other => self.val(other)?,
        };
        let p = self.pfx(pre);
        if logical {
            let cond = match a.operator {
                AO::LogicalAnd => format!("JS2.truthy({target})"),
                AO::LogicalOr => format!("!JS2.truthy({target})"),
                _ => format!("JS2.isNullish({target})"),
            };
            self.push(format!("if {} {{ {target} = {p}{rhs} }}", self.paren(cond)));
        } else if let Some(f) = bin {
            self.thr += 1;
            let p2 = if p.is_empty() { "try " } else { p };
            self.push(format!("{target} = {p2}JS2.{f}({target}, {rhs})"));
        } else {
            self.push(format!("{target} = {p}{rhs}"));
        }
        Ok(())
    }

    /// Gán giá trị (biến Swift) vào một đích, gồm cả mẫu mảng/object.
    pub(super) fn assign_target(&mut self, t: &js::AssignmentTarget, value: &str) -> R<()> {
        match t {
            js::AssignmentTarget::AssignmentTargetIdentifier(i) => {
                let n = i.name.as_str();
                if self.is_local(n) {
                    let l = Self::local(n);
                    self.mutated.insert(l.clone());
                    self.push(format!("{l} = {value}"));
                } else if matches!(self.binds.get(n), Some(Bind::Top)) {
                    self.push(format!("g_{} = {value}", swift_ident(n)));
                } else if matches!(self.binds.get(n), Some(Bind::Scope)) {
                    self.thr += 1;
                    self.push(format!("try JS2.set(v___scope, {}, {value})", swift_str(n)));
                } else {
                    return self.no(i.span, "gán lên biến không khai báo");
                }
                Ok(())
            }
            js::AssignmentTarget::StaticMemberExpression(s) => {
                let pre = self.snap();
                let o = self.val(&s.object)?;
                let p = self.pfx(pre);
                self.thr += 1;
                self.push(format!("try JS2.set({p}{o}, {}, {value})", swift_str(s.property.name.as_str())));
                Ok(())
            }
            js::AssignmentTarget::ComputedMemberExpression(c) => {
                let pre = self.snap();
                let o = self.val(&c.object)?;
                let k = self.val(&c.expression)?;
                let p = self.pfx(pre);
                self.thr += 1;
                self.push(format!("try JS2.setIndex({p}{o}, {p}{k}, {value})"));
                Ok(())
            }
            js::AssignmentTarget::ArrayAssignmentTarget(a) => {
                let items = self.fresh("a");
                self.thr += 1;
                self.push(format!("let {items}: [JSVal] = try JS2.iterate({value})"));
                for (i, el) in a.elements.iter().enumerate() {
                    if matches!(el, js::ArrayAssignmentTargetElement::Elision(_)) {
                        continue;
                    }
                    let tmp = self.fresh("v");
                    let size = if self.kt { "size" } else { "count" };
                    let pick = self.tern(&format!("{i} < {items}.{size}"), &format!("{items}[{i}]"), ".undefined");
                    self.push(format!("let {tmp}: JSVal = {pick}"));
                    self.assign_maybe_default(el.to_assignment_target_maybe_default(), &tmp)?;
                }
                if let Some(r) = &a.rest {
                    let tmp = self.fresh("r");
                    let rest = if self.kt { format!("{items}.drop({})", a.elements.len()) } else { format!("Array({items}.dropFirst({}))", a.elements.len()) };
                    self.push(format!("let {tmp}: JSVal = JS2.arr({rest})"));
                    self.assign_target(&r.target, &tmp)?;
                }
                Ok(())
            }
            js::AssignmentTarget::ObjectAssignmentTarget(o) => {
                for p in &o.properties {
                    match p {
                        js::AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(pi) => {
                            let tmp = self.fresh("v");
                            self.thr += 1;
                            self.push(format!("let {tmp}: JSVal = try JS2.get({value}, {})", swift_str(pi.binding.name.as_str())));
                            let n = pi.binding.name.as_str();
                            let final_v = if let Some(init) = &pi.init {
                                let pre = self.snap();
                                let d = self.val(init)?;
                                let pf = self.pfx(pre);
                                let t2 = self.fresh("v");
                                let pick = self.tern(&format!("{tmp}.isUndefined"), &format!("({pf}{d})"), &tmp);
                                self.push(format!("let {t2}: JSVal = {pick}"));
                                t2
                            } else {
                                tmp
                            };
                            if self.is_local(n) {
                                let l = Self::local(n);
                                self.mutated.insert(l.clone());
                                self.push(format!("{l} = {final_v}"));
                            } else if matches!(self.binds.get(n), Some(Bind::Top)) {
                                self.push(format!("g_{} = {final_v}", swift_ident(n)));
                            } else if matches!(self.binds.get(n), Some(Bind::Scope)) {
                                self.thr += 1;
                                self.push(format!("try JS2.set(v___scope, {}, {final_v})", swift_str(n)));
                            } else {
                                return self.no(pi.span, "gán lên biến không khai báo");
                            }
                        }
                        js::AssignmentTargetProperty::AssignmentTargetPropertyProperty(pp) => {
                            let Some(k) = self.key_str(&pp.name) else { return self.no(pp.span, "khoá tính toán chưa hỗ trợ") };
                            let tmp = self.fresh("v");
                            self.thr += 1;
                            self.push(format!("let {tmp}: JSVal = try JS2.get({value}, {})", swift_str(&k)));
                            self.assign_maybe_default(&pp.binding, &tmp)?;
                        }
                    }
                }
                Ok(())
            }
            other => self.no(other.span(), "đích gán chưa hỗ trợ"),
        }
    }

    fn assign_maybe_default(&mut self, t: &js::AssignmentTargetMaybeDefault, value: &str) -> R<()> {
        match t {
            js::AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(w) => {
                let pre = self.snap();
                let d = self.val(&w.init)?;
                let p = self.pfx(pre);
                let tmp = self.fresh("v");
                let pick = self.tern(&format!("{value}.isUndefined"), &format!("({p}{d})"), value);
                self.push(format!("let {tmp}: JSVal = {pick}"));
                self.assign_target(&w.binding, &tmp)
            }
            other => self.assign_target(other.to_assignment_target(), value),
        }
    }

    pub(super) fn update_expr(&mut self, u: &js::UpdateExpression, want: bool) -> R<String> {
        let delta = if matches!(u.operator, UpO::Increment) { "1" } else { "-1" };
        let target: String;
        match &u.argument {
            js::SimpleAssignmentTarget::AssignmentTargetIdentifier(i) => {
                let n = i.name.as_str();
                if self.is_local(n) {
                    target = Self::local(n);
                    self.mutated.insert(target.clone());
                } else if matches!(self.binds.get(n), Some(Bind::Top)) {
                    target = format!("g_{}", swift_ident(n));
                } else if matches!(self.binds.get(n), Some(Bind::Scope)) {
                    let key = swift_str(n);
                    self.thr += 1;
                    let old = self.fresh("old");
                    self.push(format!("let {old} = try JS2.num(try JS2.get(v___scope, {key}))"));
                    self.push(format!("try JS2.set(v___scope, {key}, .num({old} + {delta}))"));
                    return Ok(if !want { ".undefined".into() } else if u.prefix { format!(".num({old} + {delta})") } else { format!(".num({old})") });
                } else {
                    return self.no(u.span, "cập nhật biến không khai báo");
                }
                self.thr += 1;
                if !want {
                    self.push(format!("{target} = .num(try JS2.num({target}) + {delta})"));
                    return Ok(".undefined".into());
                }
                let t = target.clone();
                return self.iife(move |em| {
                    let old = em.fresh("old");
                    em.push(format!("let {old} = try JS2.num({t})"));
                    em.push(format!("{t} = .num({old} + {delta})"));
                    Ok(if u.prefix { t.clone() } else { format!(".num({old})") })
                });
            }
            other => {
                let m = other.as_member_expression().ok_or_else(|| format!("{}: đích ++/-- chưa hỗ trợ", self.file))?;
                let pre = self.snap();
                let (o, k) = self.member_parts(m)?;
                let p = self.pfx(pre);
                let ot = self.fresh("o");
                let kt = self.fresh("k");
                self.push(format!("let {ot}: JSVal = {p}{o}"));
                self.push(format!("let {kt}: String = {p}{k}"));
                self.thr += 1;
                let old = self.fresh("old");
                self.push(format!("let {old} = try JS2.num(try JS2.get({ot}, {kt}))"));
                self.push(format!("try JS2.set({ot}, {kt}, .num({old} + {delta}))"));
                Ok(if u.prefix { format!(".num({old} + {delta})") } else { format!(".num({old})") })
            }
        }
    }
}
