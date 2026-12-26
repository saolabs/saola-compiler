//! Câu lệnh, hàm, class và mẫu gán (destructuring) của bộ dịch module TS.
use super::*;

pub(super) fn is_word(hay: &str, word: &str) -> bool {
    let b = hay.as_bytes();
    let mut i = 0;
    while let Some(p) = hay[i..].find(word) {
        let s = i + p;
        let e = s + word.len();
        let before = s == 0 || !(b[s - 1].is_ascii_alphanumeric() || b[s - 1] == b'_');
        let after = e >= b.len() || !(b[e].is_ascii_alphanumeric() || b[e] == b'_');
        if before && after {
            return true;
        }
        i = e;
    }
    false
}

pub(super) enum Body<'a, 'b> {
    Stmts(&'b [js::Statement<'a>]),
    Expr(&'b js::Expression<'a>),
}

impl<'s> Em<'s> {
    // ───── cấp ngoài ─────

    pub(super) fn is_hoisted(st: &js::Statement) -> bool {
        match st {
            js::Statement::FunctionDeclaration(_) => true,
            js::Statement::ExportDeclaration(e) => matches!(e.declaration, js::Declaration::FunctionDeclaration(_)),
            _ => false,
        }
    }

    /// Một câu lệnh cấp ngoài; lỗi được gói vào `unsupported` theo tên binding thay vì làm hỏng cả module.
    pub(super) fn top_stmt(&mut self, st: &js::Statement, out: &mut ModuleOut) {
        let names = st.as_declaration().map(super::decl_names).unwrap_or_default();
        let mark = self.out.len();
        let (thr, aw) = (self.thr, self.aw);
        if let Err(e) = self.stmt_top(st) {
            self.out.truncate(mark);
            self.thr = thr;
            self.aw = aw;
            self.fail(&names, e, out, st.span());
        }
    }

    fn fail(&mut self, names: &[String], e: String, out: &mut ModuleOut, span: Span) {
        let key = if names.is_empty() { format!("dòng {}", self.line_of(span)) } else { String::new() };
        let ind = self.ind;
        if names.is_empty() {
            out.unsupported.insert(key, e.clone());
        }
        for n in names {
            out.unsupported.insert(n.clone(), e.clone());
            let msg = swift_str(&e);
            let (pad, id, name) = ("    ".repeat(ind), swift_ident(n), swift_str(n));
            let line = if self.kt {
                format!("{pad}g_{id} = JS2.fn({name}, fun(_t: JSVal, _a: List<JSVal>): JSVal {{ throw JS2.unsupported({msg}) }})")
            } else {
                format!("{pad}g_{id} = JS2.fn({name}) {{ _, _ in throw JS2.unsupported({msg}) }}")
            };
            self.out.push(line);
        }
        self.warnings.push(format!("không dịch được: {e}"));
    }

    fn stmt_top(&mut self, st: &js::Statement) -> R<()> {
        if let Some(d) = st.as_declaration() {
            return self.decl_top(d);
        }
        self.stmt(st)
    }

    fn decl_top(&mut self, d: &js::Declaration) -> R<()> {
        match d {
            js::Declaration::FunctionDeclaration(f) if f.r#async => {
                if let Some(id) = &f.id {
                    self.async_names.insert(id.name.to_string());
                }
                self.decl_top_inner(d)
            }
            js::Declaration::VariableDeclaration(v) => {
                for dd in &v.declarations {
                    if let (js::BindingPattern::BindingIdentifier(b), Some(init)) = (&dd.id, &dd.init) {
                        let is_async = match init {
                            js::Expression::ArrowFunctionExpression(a) => a.r#async,
                            js::Expression::FunctionExpression(f) => f.r#async,
                            _ => false,
                        };
                        if is_async {
                            self.async_names.insert(b.name.to_string());
                        }
                    }
                }
                self.decl_top_inner(d)
            }
            _ => self.decl_top_inner(d),
        }
    }

    fn decl_top_inner(&mut self, d: &js::Declaration) -> R<()> {
        match d {
            js::Declaration::FunctionDeclaration(f) => {
                let name = f.id.as_ref().map(|i| i.name.to_string()).ok_or("hàm cấp ngoài không có tên")?;
                let v = self.func_decl_value(f, &name)?;
                self.push(format!("g_{} = {v}", swift_ident(&name)));
                Ok(())
            }
            js::Declaration::VariableDeclaration(d) => self.var_decl(d, true),
            js::Declaration::ClassDeclaration(c) => {
                let name = c.id.as_ref().map(|i| i.name.to_string()).ok_or("class cấp ngoài không có tên")?;
                let v = self.class_value(c, &name)?;
                self.push(format!("g_{} = {v}", swift_ident(&name)));
                Ok(())
            }
            js::Declaration::TSEnumDeclaration(e) => {
                let v = self.enum_value(e)?;
                self.push(format!("g_{} = {v}", swift_ident(e.id.name.as_str())));
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(super) fn export_decl(&mut self, e: &js::ExportDeclaration, out: &mut ModuleOut) {
        let names = super::decl_names(&e.declaration);
        for n in &names {
            self.exports.push(n.clone());
        }
        let mark = self.out.len();
        let (thr, aw) = (self.thr, self.aw);
        if let Err(err) = self.decl_top(&e.declaration) {
            self.out.truncate(mark);
            self.thr = thr;
            self.aw = aw;
            self.fail(&names, err, out, e.span);
        }
    }

    /// `export { a, b as c }` (không có `from`).
    pub(super) fn export_named(&mut self, e: &js::ExportNamedDeclaration, out: &mut ModuleOut) {
        if e.export_kind.is_type() {
            return;
        }
        for sp in &e.specifiers {
            if sp.export_kind.is_type() {
                continue;
            }
            let local = sp.local.name().to_string();
            let exported = sp.exported.name().to_string();
            // `export { x }` của binding import (hoặc đổi tên): `g_<tên export>` là thuộc tính tính toán trỏ tới binding gốc.
            // Module khác đọc thẳng `JSM_x.g_<tên>`, nên thiếu nó thì mã sinh ra không biên dịch được.
            if exported != local || !matches!(self.binds.get(&local), Some(Bind::Top)) {
                if exported != local && matches!(self.binds.get(&exported), Some(Bind::Top)) {
                    out.unsupported.insert(exported.clone(), format!("`export {{ {local} as {exported} }}` trùng tên với một khai báo khác trong tệp: đổi tên khai báo đó"));
                } else {
                    let before = self.thr;
                    let mut target = self.name_ref(&local);
                    if self.thr != before && !self.kt {
                        target = format!("(try? {target}) ?? .undefined");
                    }
                    self.thr = before;
                    self.aliases.push((swift_ident(&exported), target));
                }
            }
            self.exports.push(exported);
        }
    }

    /// `export { a, b as c } from '…'`.
    pub(super) fn export_from(&mut self, e: &js::ExportFromDeclaration, resolve: &dyn Fn(&str) -> Import, deps: &mut Vec<String>, out: &mut ModuleOut) {
        if e.export_kind.is_type() {
            return;
        }
        let spec = e.source.value.display().to_string();
        match resolve(&spec) {
            super::Import::Module { ident, .. } => {
                if !deps.contains(&ident) {
                    deps.push(ident.clone());
                }
                for sp in &e.specifiers {
                    if sp.export_kind.is_type() {
                        continue;
                    }
                    let local = sp.local.name().to_string();
                    let exported = sp.exported.name().to_string();
                    self.binds.insert(exported.clone(), Bind::Top);
                    self.exports.push(exported.clone());
                    self.tail.push(format!("g_{} = {ident}.g_{}", swift_ident(&exported), swift_ident(&local)));
                }
            }
            super::Import::Missing(why) => {
                out.unsupported.insert(format!("export from {spec}"), why);
            }
            _ => {}
        }
    }

    pub(super) fn export_default(&mut self, e: &js::ExportDefaultDeclaration, out: &mut ModuleOut) {
        self.binds.insert("default".into(), Bind::Top);
        self.exports.push("default".into());
        let mark = self.out.len();
        let res: R<()> = (|| {
            let v = match &e.declaration {
                js::ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
                    let name = f.id.as_ref().map(|i| i.name.to_string()).unwrap_or_else(|| "default".into());
                    let v = self.func_decl_value(f, &name)?;
                    if let Some(id) = &f.id {
                        self.binds.insert(id.name.to_string(), Bind::Top);
                        self.binds.entry(id.name.to_string()).or_insert(Bind::Top);
                        self.push(format!("g_{} = {v}", swift_ident(id.name.as_str())));
                        self.push(format!("g_default = g_{}", swift_ident(id.name.as_str())));
                        return Ok(());
                    }
                    v
                }
                js::ExportDefaultDeclarationKind::ClassDeclaration(c) => {
                    let name = c.id.as_ref().map(|i| i.name.to_string()).unwrap_or_else(|| "default".into());
                    self.class_value(c, &name)?
                }
                other => {
                    let ex = other.to_expression();
                    let pre = self.snap();
                    let v = self.val(ex)?;
                    format!("{}{v}", self.pfx(pre))
                }
            };
            self.push(format!("g_default = {v}"));
            Ok(())
        })();
        if let Err(err) = res {
            self.out.truncate(mark);
            self.fail(&["default".to_string()], err, out, e.span);
        }
    }

    // ───── câu lệnh ─────

    pub(super) fn block(&mut self, list: &[js::Statement]) -> R<()> {
        // hàm khai báo được hoist lên đầu khối
        let funcs: Vec<&js::Function> = list.iter().filter_map(|s| if let js::Statement::FunctionDeclaration(f) = s { Some(&**f) } else { None }).collect();
        // chỉ sống trong khối này: khối khác cùng độ sâu có thể khai báo lại cùng tên
        let mut predeclared: Vec<(usize, String)> = Vec::new();
        if !funcs.is_empty() {
            // hàm hoist có thể gọi/ghi biến `let/const/class` khai báo sau nó: Swift cần thấy biến trước, nên khai báo sẵn (TDZ không mô phỏng)
            let mut later: Vec<String> = Vec::new();
            for s in list {
                match s {
                    js::Statement::VariableDeclaration(d) => d.declarations.iter().for_each(|v| pattern_names(&v.id, &mut later)),
                    js::Statement::ClassDeclaration(c) => later.extend(c.id.iter().map(|i| i.name.to_string())),
                    _ => {}
                }
            }
            for n in later {
                if !self.scopes.last().is_some_and(|sc| sc.contains(&n)) {
                    self.declare(&n);
                    self.push(format!("var {}: JSVal = .undefined", Self::local(&n)));
                    predeclared.push((self.scopes.len(), n.clone()));
                    self.predecl.insert((self.scopes.len(), n));
                }
            }
        }
        for f in &funcs {
            if let Some(id) = &f.id {
                self.declare(id.name.as_str());
                self.push(format!("var {}: JSVal = .undefined", Self::local(id.name.as_str())));
            }
        }
        for f in &funcs {
            if let Some(id) = &f.id {
                let v = self.func_decl_value(f, id.name.as_str())?;
                self.push(format!("{} = {v}", Self::local(id.name.as_str())));
            }
        }
        for s in list {
            if matches!(s, js::Statement::FunctionDeclaration(_)) {
                continue;
            }
            self.stmt(s)?;
        }
        for key in predeclared {
            self.predecl.remove(&key);
        }
        Ok(())
    }

    fn scoped(&mut self, f: impl FnOnce(&mut Self) -> R<()>) -> R<()> {
        self.scopes.push(HashSet::new());
        self.ind += 1;
        let r = f(self);
        self.ind -= 1;
        self.scopes.pop();
        r
    }

    fn body_of(&mut self, s: &js::Statement) -> R<()> {
        self.scoped(|em| match s {
            js::Statement::BlockStatement(b) => em.block(&b.body),
            other => em.block(std::slice::from_ref(other)),
        })
    }

    /// Biểu thức điều kiện thành `Bool` của Swift.
    pub(super) fn cond(&mut self, e: &js::Expression) -> R<String> {
        let pre = self.snap();
        let v = self.val(e)?;
        Ok(format!("{}JS2.truthy({v})", self.pfx(pre)))
    }

    pub(super) fn stmt(&mut self, s: &js::Statement) -> R<()> {
        match s {
            js::Statement::EmptyStatement(_) | js::Statement::DebuggerStatement(_) => Ok(()),
            js::Statement::TSTypeAliasDeclaration(_) | js::Statement::TSInterfaceDeclaration(_) | js::Statement::TSImportEqualsDeclaration(_) | js::Statement::TSExternalModuleDeclaration(_) | js::Statement::TSNamespaceDeclaration(_) | js::Statement::TSGlobalDeclaration(_) => Ok(()),
            js::Statement::ImportDeclaration(_) => Ok(()),
            js::Statement::VariableDeclaration(d) => self.var_decl(d, false),
            js::Statement::ExpressionStatement(e) => self.expr_stmt(&e.expression),
            js::Statement::ReturnStatement(r) => {
                if self.fns.last().unwrap().in_finally > 0 {
                    return self.no(r.span, "`return` trong `finally` chưa hỗ trợ");
                }
                match &r.argument {
                    None => self.push(format!("{} .undefined", self.ret())),
                    Some(a) => {
                        let pre = self.snap();
                        let v = self.val(a)?;
                        let p = self.pfx(pre);
                        self.push(format!("{} {p}{v}", self.ret()));
                    }
                }
                Ok(())
            }
            js::Statement::IfStatement(i) => {
                let c = self.cond(&i.test)?;
                self.push(format!("if {} {{", self.paren(c)));
                self.body_of(&i.consequent)?;
                match &i.alternate {
                    None => self.push("}"),
                    Some(a) => {
                        self.push("} else {");
                        self.body_of(a)?;
                        self.push("}");
                    }
                }
                Ok(())
            }
            js::Statement::BlockStatement(b) => {
                self.open_scope();
                self.scoped(|em| em.block(&b.body))?;
                self.push("}");
                Ok(())
            }
            js::Statement::ThrowStatement(t) => {
                let pre = self.snap();
                let v = self.val(&t.argument)?;
                let p = self.pfx(pre);
                self.push(format!("throw JSThrow({p}{v})"));
                Ok(())
            }
            js::Statement::TryStatement(t) => self.try_stmt(t),
            js::Statement::WhileStatement(w) => {
                let label = self.loop_label(None);
                let c = self.cond(&w.test)?;
                self.push(format!("{} while {} {{", self.labeled(&label), self.paren(c)));
                self.fcx().targets.push((label, true));
                self.body_of(&w.body)?;
                self.fcx().targets.pop();
                self.push("}");
                Ok(())
            }
            js::Statement::DoWhileStatement(w) => {
                let label = self.loop_label(None);
                if self.kt {
                    self.push(format!("{label}@ do {{"));
                } else {
                    self.push(format!("{label}: repeat {{"));
                }
                self.fcx().targets.push((label, true));
                self.body_of(&w.body)?;
                self.fcx().targets.pop();
                let c = self.cond(&w.test)?;
                self.push(format!("}} while {}", self.paren(c)));
                Ok(())
            }
            js::Statement::ForStatement(f) => self.for_stmt(f, None),
            js::Statement::ForOfStatement(f) => self.for_of(f, None),
            js::Statement::ForInStatement(f) => self.for_in(f, None),
            js::Statement::LabeledStatement(l) => {
                let name = l.label.name.to_string();
                match &l.body {
                    js::Statement::ForStatement(f) => self.for_stmt(f, Some(&name)),
                    js::Statement::ForOfStatement(f) => self.for_of(f, Some(&name)),
                    js::Statement::ForInStatement(f) => self.for_in(f, Some(&name)),
                    other => {
                        let label = format!("L_{}", swift_ident(&name));
                        self.open_block(&label);
                        self.fcx().targets.push((label, false));
                        self.scoped(|em| em.stmt(other))?;
                        self.fcx().targets.pop();
                        self.close_block();
                        Ok(())
                    }
                }
            }
            js::Statement::BreakStatement(b) => {
                let t = match &b.label {
                    Some(l) => format!("L_{}", swift_ident(l.name.as_str())),
                    None => self.fns.last().unwrap().targets.last().map(|t| t.0.clone()).ok_or_else(|| self.no::<()>(b.span, "`break` ngoài vòng lặp").unwrap_err())?,
                };
                self.push(if self.kt { format!("break@{t}") } else { format!("break {t}") });
                Ok(())
            }
            js::Statement::ContinueStatement(c) => {
                let t = match &c.label {
                    Some(l) => format!("L_{}", swift_ident(l.name.as_str())),
                    None => self.fns.last().unwrap().targets.iter().rev().find(|t| t.1).map(|t| t.0.clone()).ok_or_else(|| self.no::<()>(c.span, "`continue` ngoài vòng lặp").unwrap_err())?,
                };
                self.push(if self.kt { format!("continue@{t}") } else { format!("continue {t}") });
                Ok(())
            }
            js::Statement::SwitchStatement(sw) => self.switch(sw),
            js::Statement::FunctionDeclaration(f) => {
                // khai báo lẻ ngoài `block` (vd. dưới nhãn): xử lý như biến cục bộ
                if let Some(id) = &f.id {
                    self.declare(id.name.as_str());
                    let v = self.func_decl_value(f, id.name.as_str())?;
                    self.push(format!("var {}: JSVal = {v}", Self::local(id.name.as_str())));
                }
                Ok(())
            }
            js::Statement::ClassDeclaration(c) => {
                let name = c.id.as_ref().map(|i| i.name.to_string()).ok_or_else(|| "class không tên".to_string())?;
                if !self.predecl.contains(&(self.scopes.len(), name.clone())) {
                    self.declare(&name);
                    self.push(format!("var {}: JSVal = .undefined", Self::local(&name)));
                }
                let v = self.class_value(c, &name)?;
                self.push(format!("{} = {v}", Self::local(&name)));
                Ok(())
            }
            js::Statement::TSEnumDeclaration(e) => {
                let name = e.id.name.to_string();
                self.declare(&name);
                let v = self.enum_value(e)?;
                self.push(format!("let {} = {v}", Self::local(&name)));
                Ok(())
            }
            js::Statement::ExportNamedDeclaration(_) | js::Statement::ExportDeclaration(_) | js::Statement::ExportFromDeclaration(_) | js::Statement::ExportDefaultDeclaration(_) | js::Statement::ExportAllDeclaration(_) => self.no(s.span(), "export không ở cấp ngoài"),
            other => self.no(other.span(), "câu lệnh chưa hỗ trợ"),
        }
    }

    fn loop_label(&mut self, name: Option<&str>) -> String {
        match name {
            Some(n) => format!("L_{}", swift_ident(n)),
            None => {
                self.tmp += 1;
                format!("loop{}", self.tmp)
            }
        }
    }

    fn var_decl(&mut self, d: &js::VariableDeclaration, top: bool) -> R<()> {
        let is_var = matches!(d.kind, js::VariableDeclarationKind::Var);
        for v in &d.declarations {
            match &v.id {
                js::BindingPattern::BindingIdentifier(b) => {
                    let name = b.name.to_string();
                    let lname = Self::local(&name);
                    let redeclared = !top && ((is_var && self.scopes.last().is_some_and(|s| s.contains(&name))) || self.predecl.contains(&(self.scopes.len(), name.clone())));
                    // khai báo trước khi dịch phần khởi tạo: `const id = setInterval(() => clearInterval(id))` tự tham chiếu
                    if !top {
                        self.declare(&name);
                    }
                    let pre = self.snap();
                    let init = match &v.init {
                        Some(i) => Some(self.val_named(i, &name)?),
                        None => None,
                    };
                    let code = init.map(|c| format!("{}{c}", self.pfx(pre)));
                    if top {
                        self.push(format!("g_{} = {}", swift_ident(&name), code.unwrap_or_else(|| ".undefined".into())));
                        continue;
                    }
                    if redeclared {
                        if let Some(c) = code {
                            self.mutated.insert(lname.clone());
                            self.push(format!("{lname} = {c}"));
                        }
                        continue;
                    }
                    match code {
                        None => self.push(format!("var {lname}: JSVal = .undefined")),
                        Some(c) if is_word(&c, &lname) => {
                            self.push(format!("var {lname}: JSVal = .undefined"));
                            self.push(format!("{lname} = {c}"));
                        }
                        Some(c) => self.push(format!("@@DECL@@{lname}@@ {lname}: JSVal = {c}")),
                    }
                }
                pat => {
                    let Some(init) = &v.init else { return self.no(v.span, "destructuring không có giá trị khởi tạo") };
                    let pre = self.snap();
                    let val = self.val(init)?;
                    let code = format!("{}{val}", self.pfx(pre));
                    let tmp = self.fresh("d");
                    self.push(format!("let {tmp}: JSVal = {code}"));
                    self.bind_pattern(pat, &tmp, top)?;
                }
            }
        }
        Ok(())
    }

    /// Gán `value` (biến Swift) vào mẫu, khai báo biến mới (hoặc binding cấp ngoài nếu `top`).
    pub(super) fn bind_pattern(&mut self, pat: &js::BindingPattern, value: &str, top: bool) -> R<()> {
        match pat {
            js::BindingPattern::BindingIdentifier(b) => {
                let name = b.name.to_string();
                if top {
                    self.push(format!("g_{} = {value}", swift_ident(&name)));
                } else if self.predecl.contains(&(self.scopes.len(), name.clone())) {
                    let l = Self::local(&name);
                    self.mutated.insert(l.clone());
                    self.push(format!("{l} = {value}"));
                } else {
                    self.declare(&name);
                    let l = Self::local(&name);
                    self.push(format!("@@DECL@@{l}@@ {l}: JSVal = {value}"));
                }
            }
            js::BindingPattern::AssignmentPattern(a) => {
                let tmp = self.fresh("v");
                let pre = self.snap();
                let dv = self.val(&a.right)?;
                let dflt = format!("{}{dv}", self.pfx(pre));
                let pick = self.tern(&format!("{value}.isUndefined"), &format!("({dflt})"), value);
                self.push(format!("let {tmp}: JSVal = {pick}"));
                self.bind_pattern(&a.left, &tmp, top)?;
            }
            js::BindingPattern::ObjectPattern(o) => {
                let mut used: Vec<String> = Vec::new();
                for p in &o.properties {
                    let key = match &p.key {
                        js::PropertyKey::StaticIdentifier(i) => swift_str(i.name.as_str()),
                        js::PropertyKey::StaticStringLiteral(s) => swift_str(&s.value.display().to_string()),
                        js::PropertyKey::StaticNumericLiteral(n) => swift_str(&crate::view::jsmod::num_key(n.value)),
                        _ => return self.no(p.span, "khoá tính toán trong destructuring chưa hỗ trợ"),
                    };
                    used.push(key.clone());
                    let tmp = self.fresh("v");
                    self.thr += 1;
                    self.push(format!("let {tmp}: JSVal = try JS2.get({value}, {key})"));
                    self.bind_pattern(&p.value, &tmp, top)?;
                }
                if let Some(r) = &o.rest {
                    let tmp = self.fresh("r");
                    self.push(format!("let {tmp}: JSVal = JS2.objectRest({value}, [{}])", used.join(", ")));
                    self.bind_pattern(&r.argument, &tmp, top)?;
                }
            }
            js::BindingPattern::ArrayPattern(a) => {
                let items = self.fresh("a");
                self.push(format!("let {items}: [JSVal] = try JS2.iterate({value})"));
                self.thr += 1;
                for (i, el) in a.elements.iter().enumerate() {
                    if matches!(el, js::ArrayPatternElement::Elision(_)) {
                        continue;
                    }
                    let tmp = self.fresh("v");
                    let size = if self.kt { "size" } else { "count" };
                    let pick = self.tern(&format!("{i} < {items}.{size}"), &format!("{items}[{i}]"), ".undefined");
                    self.push(format!("let {tmp}: JSVal = {pick}"));
                    self.bind_pattern(el.to_binding_pattern(), &tmp, top)?;
                }
                if let Some(r) = &a.rest {
                    let tmp = self.fresh("r");
                    let rest = if self.kt { format!("{items}.drop({})", a.elements.len()) } else { format!("Array({items}.dropFirst({}))", a.elements.len()) };
                    self.push(format!("let {tmp}: JSVal = JS2.arr({rest})"));
                    self.bind_pattern(&r.argument, &tmp, top)?;
                }
            }
        }
        Ok(())
    }

    /// Kotlin có `finally` thật (được `await`, `return`) nên dịch thẳng.
    fn try_kotlin(&mut self, t: &js::TryStatement) -> R<()> {
        self.push("try {");
        self.scoped(|em| em.block(&t.block.body))?;
        if let Some(h) = &t.handler {
            self.push("} catch (error: Throwable) {");
            self.scopes.push(HashSet::new());
            self.ind += 1;
            if let Some(p) = &h.param {
                let tmp = self.fresh("e");
                self.push(format!("let {tmp}: JSVal = JS2.caught(error)"));
                self.bind_pattern(&p.pattern, &tmp, false)?;
            }
            self.block(&h.body.body)?;
            self.ind -= 1;
            self.scopes.pop();
        }
        if let Some(f) = &t.finalizer {
            self.push("} finally {");
            self.scoped(|em| em.block(&f.body))?;
        }
        self.push("}");
        Ok(())
    }

    fn try_stmt(&mut self, t: &js::TryStatement) -> R<()> {
        if self.kt {
            return self.try_kotlin(t);
        }
        let has_fin = t.finalizer.is_some();
        let mark = self.out.len();
        let aw0 = self.aw;
        if has_fin {
            self.push("do {");
            self.ind += 1;
            // `defer` của Swift không ném lỗi, không `await`, không `return`: lỗi trong `finally` bị nuốt (khác JS, hiếm gặp), `return/break` bị từ chối
            self.push("defer { do {");
            self.fcx().in_finally += 1;
            let r = self.scoped(|em| em.block(&t.finalizer.as_ref().unwrap().body));
            self.fcx().in_finally -= 1;
            r?;
            if self.aw != aw0 {
                // `finally` có `await`: dạng tường minh (chạy phần try/catch, giữ lỗi, chạy finally, ném lại lỗi)
                self.out.truncate(mark);
                self.ind -= 1;
                self.aw = aw0;
                return self.try_with_async_finally(t);
            }
            self.push("} catch {} }");
        }
        self.try_catch(t)?;
        if has_fin {
            self.ind -= 1;
            self.push("}");
        }
        Ok(())
    }

    fn try_catch(&mut self, t: &js::TryStatement) -> R<()> {
        match &t.handler {
            Some(h) => {
                self.push("do {");
                self.scoped(|em| em.block(&t.block.body))?;
                self.push("} catch {");
                self.scopes.push(HashSet::new());
                self.ind += 1;
                if let Some(p) = &h.param {
                    let tmp = self.fresh("e");
                    self.push(format!("let {tmp}: JSVal = JS2.caught(error)"));
                    self.bind_pattern(&p.pattern, &tmp, false)?;
                }
                self.block(&h.body.body)?;
                self.ind -= 1;
                self.scopes.pop();
                self.push("}");
            }
            None => {
                self.push("do {");
                self.scoped(|em| em.block(&t.block.body))?;
                self.push("}");
            }
        }
        Ok(())
    }

    /// `try { … } catch { … } finally { …await… }`: `finally` chạy sau cùng như câu lệnh thường (được `await`). Không dùng được khi phần
    /// try/catch thoát sớm bằng `return/break/continue` (finally sẽ bị bỏ qua) nên trường hợp đó bị từ chối.
    fn try_with_async_finally(&mut self, t: &js::TryStatement) -> R<()> {
        let fe = self.fresh("fe");
        self.push(format!("var {fe}: Error? = nil"));
        self.push("do {");
        let mark = self.out.len();
        self.ind += 1;
        self.try_catch(t)?;
        self.ind -= 1;
        let early = self.out[mark..].iter().any(|l| {
            let l = l.trim_start();
            l == "return" || l.starts_with("return ") || l.starts_with("break") || l.starts_with("continue")
        });
        if early {
            return self.no(t.span, "`finally` có `await` mà try/catch thoát sớm bằng return/break/continue chưa hỗ trợ");
        }
        self.push(format!("}} catch {{ {fe} = error }}"));
        self.push("do {");
        self.scoped(|em| em.block(&t.finalizer.as_ref().unwrap().body))?;
        self.push("}");
        self.thr += 1;
        self.push(format!("if let {fe} {{ throw {fe} }}"));
        Ok(())
    }

    fn switch(&mut self, sw: &js::SwitchStatement) -> R<()> {
        let label = self.loop_label(None).replace("loop", "sw");
        let pre = self.snap();
        let d = self.val(&sw.discriminant)?;
        let dcode = format!("{}{d}", self.pfx(pre));
        self.open_block(&label);
        self.ind += 1;
        let dv = self.fresh("sw");
        let idx = self.fresh("i");
        self.push(format!("let {dv}: JSVal = {dcode}"));
        self.push(format!("var {idx} = -1"));
        let mut default_idx: Option<usize> = None;
        let mut first = true;
        for (i, c) in sw.cases.iter().enumerate() {
            match &c.test {
                None => default_idx = Some(i),
                Some(t) => {
                    let pre = self.snap();
                    let tv = self.val(t)?;
                    let tc = format!("{}JS2.strictEq({dv}, {tv})", self.pfx_force(pre).replace("try await ", "try await ").to_string());
                    self.push(format!("if {} {{ if {} {{ {idx} = {i} }} }}", self.paren(format!("{idx} < 0")), self.paren(tc)));
                    first = false;
                }
            }
        }
        let _ = first;
        if let Some(d) = default_idx {
            self.push(format!("if {} {{ {idx} = {d} }}", self.paren(format!("{idx} < 0"))));
        }
        self.fcx().targets.push((label.clone(), false));
        for (i, c) in sw.cases.iter().enumerate() {
            self.push(format!("if {} {{", self.paren(format!("{idx} >= 0 && {idx} <= {i}"))));
            self.scoped(|em| em.block(&c.consequent))?;
            self.push("}");
        }
        self.fcx().targets.pop();
        self.ind -= 1;
        self.close_block();
        Ok(())
    }

    fn for_stmt(&mut self, f: &js::ForStatement, name: Option<&str>) -> R<()> {
        let label = self.loop_label(name);
        self.open_scope();
        self.scopes.push(HashSet::new());
        self.ind += 1;
        if let Some(init) = &f.init {
            match init {
                js::ForStatementInit::VariableDeclaration(d) => self.var_decl(d, false)?,
                other => {
                    let e = other.to_expression();
                    self.expr_stmt(e)?;
                }
            }
        }
        let first = self.fresh("first");
        self.push(format!("var {first} = true"));
        self.push(format!("{} while {} {{", self.labeled(&label), self.paren("true")));
        self.ind += 1;
        self.push(format!("if {} {{", self.paren(format!("!{first}"))));
        if let Some(u) = &f.update {
            self.ind += 1;
            self.expr_stmt(u)?;
            self.ind -= 1;
        }
        self.push("}");
        self.push(format!("{first} = false"));
        if let Some(t) = &f.test {
            let c = self.cond(t)?;
            self.push(format!("if {} {{ break }}", self.paren(format!("!({c})"))));
        }
        self.ind -= 1;
        self.fcx().targets.push((label, true));
        self.body_of(&f.body)?;
        self.fcx().targets.pop();
        self.push("}");
        self.ind -= 1;
        self.scopes.pop();
        self.push("}");
        Ok(())
    }

    fn for_left(&mut self, left: &js::ForStatementLeft, var: &str) -> R<()> {
        match left {
            js::ForStatementLeft::VariableDeclaration(d) => {
                let [one] = &d.declarations[..] else { return self.no(d.span, "một biến cho `for…of/in`") };
                self.bind_pattern(&one.id, var, false)
            }
            other => {
                let t = other.to_assignment_target();
                self.assign_target(t, var)
            }
        }
    }

    fn for_of(&mut self, f: &js::ForOfStatement, name: Option<&str>) -> R<()> {
        if f.r#await {
            return self.no(f.span, "`for await` chưa hỗ trợ");
        }
        let label = self.loop_label(name);
        let pre = self.snap();
        let it = self.val(&f.right)?;
        let itc = format!("{}JS2.iterate({it})", self.pfx_force(pre));
        let var = self.fresh("it");
        let head = if self.kt { format!("for ({var} in {itc})") } else { format!("for {var} in {itc}") };
        self.push(format!("{} {head} {{", self.labeled(&label)));
        self.fcx().targets.push((label, true));
        self.scoped(|em| {
            em.for_left(&f.left, &var)?;
            match &f.body {
                js::Statement::BlockStatement(b) => em.block(&b.body),
                other => em.block(std::slice::from_ref(other)),
            }
        })?;
        self.fcx().targets.pop();
        self.push("}");
        Ok(())
    }

    fn for_in(&mut self, f: &js::ForInStatement, name: Option<&str>) -> R<()> {
        let label = self.loop_label(name);
        let pre = self.snap();
        let it = self.val(&f.right)?;
        let itc = format!("{}JS2.forInKeys({it})", self.pfx(pre));
        let key = self.fresh("k");
        let head = if self.kt { format!("for ({key} in {itc})") } else { format!("for {key} in {itc}") };
        self.push(format!("{} {head} {{", self.labeled(&label)));
        self.fcx().targets.push((label, true));
        self.scoped(|em| {
            let kv = em.fresh("kv");
            em.push(format!("let {kv}: JSVal = .str({key})"));
            em.for_left(&f.left, &kv)?;
            match &f.body {
                js::Statement::BlockStatement(b) => em.block(&b.body),
                other => em.block(std::slice::from_ref(other)),
            }
        })?;
        self.fcx().targets.pop();
        self.push("}");
        Ok(())
    }

    /// Như `pfx` nhưng luôn có `try` (hàm gọi là hàm throws).
    pub(super) fn pfx_force(&mut self, pre: (usize, usize)) -> &'static str {
        if self.aw > pre.1 { "try await " } else { "try " }
    }

    // ───── hàm ─────

    pub(super) fn func_decl_value(&mut self, f: &js::Function, name: &str) -> R<String> {
        if f.generator {
            return self.no(f.span, "generator (`function*`) chưa hỗ trợ");
        }
        let body = f.body.as_ref().ok_or_else(|| format!("{}: hàm `{name}` không có thân (overload/declare)", self.file))?;
        self.function_value(name, &f.params, Body::Stmts(&body.statements), f.r#async, false, f.span)
    }

    pub(super) fn function_value(&mut self, name: &str, params: &js::FormalParameters, body: Body, is_async: bool, is_arrow: bool, span: Span) -> R<String> {
        let saved_out = std::mem::take(&mut self.out);
        let (thr0, aw0) = (self.thr, self.aw);
        let saved_ind = self.ind;
        self.ind += 1;
        let aname = self.fresh("a");
        let this_name = if is_arrow { "_" } else { "this" };
        self.fns.push(FnCtx { is_async, is_arrow, targets: vec![], in_finally: 0, args: aname.clone() });
        self.scopes.push(HashSet::new());
        let res = self.function_body(params, body, is_async, &aname, span);
        self.scopes.pop();
        self.fns.pop();
        let lines = std::mem::replace(&mut self.out, saved_out);
        self.thr = thr0;
        self.aw = aw0;
        self.ind = saved_ind;
        res?;
        let pad = "    ".repeat(self.ind);
        if self.kt {
            // hàm vô danh để `return` thoát đúng hàm này; arrow giữ `this` của bên ngoài nên tham số mang tên riêng
            let this_name = if is_arrow { format!("_t{}", self.fresh("")) } else { "this".to_string() };
            return Ok(format!("JS2.fn({}, fun({this_name}: JSVal, {aname}: List<JSVal>): JSVal {{\n{}\n{pad}}})", swift_str(name), lines.join("\n")));
        }
        Ok(format!("JS2.fn({}) {{ {this_name}, {aname} in\n{}\n{pad}}}", swift_str(name), lines.join("\n")))
    }

    fn function_body(&mut self, params: &js::FormalParameters, body: Body, is_async: bool, aname: &str, span: Span) -> R<()> {
        for (i, p) in params.items.iter().enumerate() {
            let src = format!("JS2.arg({aname}, {i})");
            match &p.pattern {
                js::BindingPattern::BindingIdentifier(b) => {
                    let n = b.name.to_string();
                    self.declare(&n);
                    let l = Self::local(&n);
                    if let Some(init) = &p.initializer {
                        let pre = self.snap();
                        let d = self.val(init)?;
                        let dflt = format!("{}{d}", self.pfx(pre));
                        self.push(format!("var {l}: JSVal = {src}"));
                        self.push(format!("if {} {{ {l} = {dflt} }}", self.paren(format!("{l}.isUndefined"))));
                    } else {
                        self.push(format!("@@DECL@@{l}@@ {l}: JSVal = {src}"));
                    }
                }
                pat => {
                    let tmp = self.fresh("p");
                    if let Some(init) = &p.initializer {
                        let pre = self.snap();
                        let d = self.val(init)?;
                        let dflt = format!("{}{d}", self.pfx(pre));
                        self.push(format!("var {tmp}: JSVal = {src}"));
                        self.push(format!("if {} {{ {tmp} = {dflt} }}", self.paren(format!("{tmp}.isUndefined"))));
                    } else {
                        self.push(format!("let {tmp}: JSVal = {src}"));
                    }
                    self.bind_pattern(pat, &tmp, false)?;
                }
            }
        }
        if let Some(r) = &params.rest {
            let n = params.items.len();
            let tmp = self.fresh("rest");
            let rest = if self.kt { format!("{aname}.drop({n})") } else { format!("Array({aname}.dropFirst({n}))") };
            self.push(format!("let {tmp}: JSVal = JS2.arr({rest})"));
            self.bind_pattern(&r.rest.argument, &tmp, false)?;
        }
        let _ = span;
        if is_async {
            self.push(if self.kt { "return JS2.async async@{" } else { "return JS2.async {" });
            self.ind += 1;
        }
        // thân hàm async chạy trong closure @MainActor: `await` được phép
        let before = self.aw;
        match body {
            Body::Stmts(list) => {
                self.block(list)?;
                if !self.ends_flow() {
                    self.push(format!("{} .undefined", self.ret()));
                }
            }
            Body::Expr(e) => {
                let pre = self.snap();
                let v = self.val(e)?;
                let p = self.pfx(pre);
                self.push(format!("{} {p}{v}", self.ret()));
            }
        }
        if !is_async && self.aw != before {
            return Err(format!("{}: `await` trong hàm không async", self.file));
        }
        if is_async {
            self.ind -= 1;
            self.push("}");
        }
        Ok(())
    }

    // ───── class ─────

    pub(super) fn class_value(&mut self, c: &js::Class, name: &str) -> R<String> {
        if !c.decorators.is_empty() {
            return self.no(c.span, "decorator chưa hỗ trợ");
        }
        // biểu thức tạo class chạy như IIFE để có biến phụ
        let parent_expr = match &c.heritage {
            Some(sc) => {
                let pre = self.snap();
                let v = self.val(&sc.expression)?;
                Some(format!("{}{v}", self.pfx(pre)))
            }
            None => None,
        };
        let cls = self.fresh("cls");
        let par = parent_expr.as_ref().map(|_| self.fresh("par"));
        let saved_out = std::mem::take(&mut self.out);
        let ind0 = self.ind;
        self.ind += 1;
        let res = self.class_body(c, name, &cls, par.clone(), parent_expr);
        self.ind = ind0;
        let lines = std::mem::replace(&mut self.out, saved_out);
        res?;
        self.thr += 1;
        let pad = "    ".repeat(self.ind);
        if self.kt {
            return Ok(format!("(run {{\n{}\n{pad}    .obj({cls})\n{pad}}})", lines.join("\n")));
        }
        Ok(format!("(try {{ () throws -> JSVal in\n{}\n{pad}    return .obj({cls})\n{pad}}}())", lines.join("\n")))
    }

    fn class_body(&mut self, c: &js::Class, name: &str, cls: &str, par: Option<String>, parent_expr: Option<String>) -> R<()> {
        if let (Some(p), Some(pe)) = (&par, &parent_expr) {
            self.push(format!("let {p}: JSVal = {pe}"));
        }
        self.parent.push(par.clone());
        let r = self.class_members(c, name, cls, par);
        self.parent.pop();
        r
    }

    fn class_members(&mut self, c: &js::Class, name: &str, cls: &str, par: Option<String>) -> R<()> {
        let mut ctor: Option<&js::MethodDefinition> = None;
        let mut fields: Vec<&js::PropertyDefinition> = Vec::new();
        let mut methods: Vec<&js::MethodDefinition> = Vec::new();
        let mut statics: Vec<&js::StaticBlock> = Vec::new();
        for el in &c.body.body {
            match el {
                js::ClassElement::MethodDefinition(m) => {
                    if matches!(m.kind, js::MethodDefinitionKind::Constructor) {
                        ctor = Some(m);
                    } else {
                        methods.push(m);
                    }
                }
                js::ClassElement::PropertyDefinition(p) => fields.push(p),
                js::ClassElement::StaticBlock(b) => statics.push(b),
                js::ClassElement::TSIndexSignature(_) => {}
                js::ClassElement::AccessorProperty(a) => return self.no(a.span, "`accessor` chưa hỗ trợ"),
            }
        }
        let parent_arg = par.clone().map(|p| format!(", parent: {p}")).unwrap_or_else(|| ", parent: nil".to_string());
        // constructor
        let aname = self.fresh("a");
        if self.kt {
            let parent = par.clone().unwrap_or_else(|| "null".to_string());
            self.push(format!("let {cls} = JS2.makeClass({}, {parent}, fun(this: JSVal, {aname}: List<JSVal>): JSVal {{", swift_str(name)));
        } else {
            self.push(format!("let {cls} = try JS2.makeClass({}{}) {{ this, {aname} in", swift_str(name), parent_arg));
        }
        self.ind += 1;
        self.fns.push(FnCtx { is_async: false, is_arrow: false, targets: vec![], in_finally: 0, args: aname.clone() });
        self.scopes.push(HashSet::new());
        let saved = (self.thr, self.aw);
        let r = (|| -> R<()> {
            let inst_fields: Vec<&&js::PropertyDefinition> = fields.iter().filter(|f| !f.r#static).collect();
            let emit_fields = |em: &mut Self| -> R<()> {
                for f in &inst_fields {
                    em.field_init(f, "this")?;
                }
                Ok(())
            };
            match ctor {
                None => {
                    if let Some(p) = &par {
                        self.thr += 1;
                        let label = if self.kt { "" } else { "this: " };
                        self.push(format!("try JS2.superCall({p}, {label}this, {aname})"));
                    }
                    emit_fields(self)?;
                }
                Some(m) => {
                    let f = &m.value;
                    let body = f.body.as_ref().ok_or("constructor không có thân")?;
                    // tham số
                    let mut prop_params: Vec<String> = Vec::new();
                    for (i, p) in f.params.items.iter().enumerate() {
                        let src = format!("JS2.arg({aname}, {i})");
                        match &p.pattern {
                            js::BindingPattern::BindingIdentifier(b) => {
                                let n = b.name.to_string();
                                self.declare(&n);
                                let l = Self::local(&n);
                                if let Some(init) = &p.initializer {
                                    let pre = self.snap();
                                    let d = self.val(init)?;
                                    let dflt = format!("{}{d}", self.pfx(pre));
                                    self.push(format!("var {l}: JSVal = {src}"));
                                    self.push(format!("if {} {{ {l} = {dflt} }}", self.paren(format!("{l}.isUndefined"))));
                                } else {
                                    self.push(format!("@@DECL@@{l}@@ {l}: JSVal = {src}"));
                                }
                                if p.accessibility.is_some() || p.readonly {
                                    prop_params.push(n);
                                }
                            }
                            pat => {
                                let tmp = self.fresh("p");
                                self.push(format!("let {tmp}: JSVal = {src}"));
                                self.bind_pattern(pat, &tmp, false)?;
                            }
                        }
                    }
                    let props_code = |em: &mut Self| {
                        for n in &prop_params {
                            em.thr += 1;
                            em.push(format!("try JS2.set(this, {}, {})", swift_str(n), Self::local(n)));
                        }
                    };
                    if par.is_some() {
                        // chạy tới câu `super(...)` rồi mới khởi tạo field
                        let mut done = false;
                        for st in &body.statements {
                            if !done {
                                if let js::Statement::ExpressionStatement(es) = st {
                                    if let js::Expression::CallExpression(call) = &es.expression {
                                        if matches!(call.callee, js::Expression::Super(_)) {
                                            self.stmt(st)?;
                                            props_code(self);
                                            emit_fields(self)?;
                                            done = true;
                                            continue;
                                        }
                                    }
                                }
                            }
                            self.stmt(st)?;
                        }
                        if !done {
                            return self.no(m.span, "constructor của class con phải gọi `super(...)` ở cấp đầu");
                        }
                    } else {
                        props_code(self);
                        emit_fields(self)?;
                        self.block(&body.statements)?;
                    }
                }
            }
            if !self.ends_flow() {
                self.push("return .undefined");
            }
            Ok(())
        })();
        self.thr = saved.0;
        self.aw = saved.1;
        self.scopes.pop();
        self.fns.pop();
        self.ind -= 1;
        r?;
        self.push(if self.kt { "})" } else { "}" });
        // method / accessor
        for m in methods {
            let key = match &m.key {
                js::PropertyKey::StaticIdentifier(i) => i.name.to_string(),
                js::PropertyKey::StaticStringLiteral(s) => s.value.display().to_string(),
                js::PropertyKey::PrivateIdentifier(p) => format!("#{}", p.name),
                js::PropertyKey::StaticNumericLiteral(n) => num_key(n.value),
                _ => return self.no(m.span, "tên method tính toán chưa hỗ trợ"),
            };
            let f = &m.value;
            let Some(body) = &f.body else { continue };
            if f.generator {
                return self.no(m.span, "generator chưa hỗ trợ");
            }
            let v = self.function_value(&key, &f.params, Body::Stmts(&body.statements), f.r#async, false, m.span)?;
            let kind = match m.kind {
                js::MethodDefinitionKind::Get => "get",
                js::MethodDefinitionKind::Set => "set",
                _ => "method",
            };
            let args = if self.kt { format!("JS2.MemberKind.{kind}, {}", m.r#static) } else { format!("kind: .{kind}, isStatic: {}", m.r#static) };
            self.push(format!("JS2.defineMember({cls}, {}, {v}, {args})", swift_str(&key)));
        }
        // field tĩnh và static block
        for f in fields.iter().filter(|f| f.r#static) {
            self.field_init(f, &format!(".obj({cls})"))?;
        }
        for sb in statics {
            self.no::<()>(sb.span, "static block chưa hỗ trợ")?;
        }
        Ok(())
    }

    fn field_init(&mut self, f: &js::PropertyDefinition, target: &str) -> R<()> {
        let key = match &f.key {
            js::PropertyKey::StaticIdentifier(i) => i.name.to_string(),
            js::PropertyKey::StaticStringLiteral(s) => s.value.display().to_string(),
            js::PropertyKey::PrivateIdentifier(p) => format!("#{}", p.name),
            _ => return self.no(f.span, "tên field tính toán chưa hỗ trợ"),
        };
        if f.declare {
            return Ok(());
        }
        let pre = self.snap();
        let v = match &f.value {
            Some(e) => self.val(e)?,
            None => ".undefined".into(),
        };
        let p = self.pfx(pre);
        self.thr += 1;
        self.push(format!("try JS2.defineField({target}, {}, {p}{v})", swift_str(&key)));
        Ok(())
    }

    fn enum_value(&mut self, e: &js::TSEnumDeclaration) -> R<String> {
        let mut lines = Vec::new();
        let mut next = 0.0f64;
        for m in &e.body.members {
            let key = match &m.id {
                js::TSEnumMemberName::Identifier(i) => i.name.to_string(),
                js::TSEnumMemberName::String(s) => s.value.display().to_string(),
                _ => return self.no(m.span, "tên member enum chưa hỗ trợ"),
            };
            match &m.initializer {
                None => {
                    lines.push(format!("(e.props[{}] = .num({next}))", swift_str(&key)));
                    lines.push(format!("(e.props[\"{next}\"] = .str({}))", swift_str(&key)));
                    next += 1.0;
                }
                Some(js::Expression::NumericLiteral(n)) => {
                    lines.push(format!("(e.props[{}] = .num({}))", swift_str(&key), n.value));
                    lines.push(format!("(e.props[\"{}\"] = .str({}))", num_key(n.value), swift_str(&key)));
                    next = n.value + 1.0;
                }
                Some(js::Expression::StringLiteral(s)) => lines.push(format!("(e.props[{}] = .str({}))", swift_str(&key), swift_str(&s.value.display().to_string()))),
                Some(other) => return self.no(other.span(), "giá trị enum chưa hỗ trợ (chỉ số/chuỗi hằng)"),
            }
        }
        if self.kt {
            // bỏ đúng một cặp ngoặc bọc phép gán (Kotlin không nhận `(a = b)` làm câu lệnh)
            let lines: Vec<&str> = lines.iter().map(|l| l.strip_prefix('(').and_then(|x| x.strip_suffix(')')).unwrap_or(l)).collect();
            return Ok(format!("(run {{ let e = JSObject(); {}; .obj(e) }})", lines.join("; ")));
        }
        Ok(format!("{{ () -> JSVal in let e = JSObject(); {}; return .obj(e) }}()", lines.join("; ")))
    }
}
