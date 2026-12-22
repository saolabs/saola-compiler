//! Dịch một module TypeScript/JavaScript của app sang Swift (`JSRuntime.swift`) hoặc Kotlin (`JsRuntime.kt`) chạy trên runtime JS của
//! SaolaNative. Một bộ phát cho cả hai: khác biệt cấu trúc rẽ nhánh theo `Em::kt`, khác biệt từ vựng nằm ở `kotlin::lexical`.
//!
//! Khác `ts.rs` (tập con "portable" cho `<script setup>`): ở đây nhận TS thông thường — hàm, class, closure, async/await,
//! destructuring, spread, template, optional chaining, try/catch/finally, switch, for/while… Mọi giá trị là `JSVal`; phép toán đi qua
//! `JS2.*` nên nghĩa khớp JS (`+` nối chuỗi, `==` lỏng, `typeof`…). Thứ KHÔNG có nghĩa trên native (DOM, generator, decorator…) không
//! bị bỏ qua im lặng: DOM thành lời cảnh báo kèm vị trí (lúc chạy là thao tác rỗng có log), còn lại là lỗi có tên theo từng
//! binding cấp ngoài — view dùng binding hỏng thì build báo lỗi, binding không ai dùng chỉ là cảnh báo.
use oxc_allocator::Allocator;
use oxc_ast::ast as js;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use std::collections::{BTreeMap, HashMap, HashSet};

pub mod bridge;
mod expr;
mod kotlin;
pub mod project;
mod stmt;
pub use expr::num_key;

pub type R<T> = Result<T, String>;

/// Kết quả phân giải một `import … from 'spec'`.
#[derive(Clone, Debug)]
pub enum Import {
    /// Module app đã/ sẽ được dịch: tên enum Swift và danh sách export (để `export *`).
    Module { ident: String, exports: Vec<String> },
    /// `@saolabs/client`: `App` và hạ tầng có sẵn của client (runtime cung cấp).
    Client,
    /// Chỉ kiểu hoặc không có mặt ở runtime.
    Ignore,
    /// Không phân giải được: lý do cho thông báo lỗi.
    Missing(String),
}

#[derive(Debug, Default)]
pub struct ModuleOut {
    pub code: String,
    pub exports: Vec<String>,
    /// Binding cấp ngoài không dịch được → lý do. View dùng chúng phải báo lỗi build.
    pub unsupported: BTreeMap<String, String>,
    /// Export là hàm `async` (view phải `await` kết quả).
    pub async_exports: std::collections::BTreeSet<String>,
    pub warnings: Vec<String>,
}

#[derive(Clone)]
enum Bind {
    /// Biến cục bộ của hàm: Swift `v_<tên>`.
    Local,
    /// Binding cấp ngoài của chính module: `g_<tên>`.
    Top,
    /// `import { a as b }`: tên enum + tên export.
    Import(String, String),
    /// `import * as ns`.
    Namespace(String),
    /// `import { App } from '@saolabs/client'` (hoặc `App` mặc định).
    ClientApp,
    /// Tên của view (`@vars/@state/@computed`, hàm đặt giá trị): đọc qua tham số `__scope` của hàm `__setup`.
    Scope,
}

struct FnCtx {
    is_async: bool,
    is_arrow: bool,
    /// (nhãn Swift, là vòng lặp)
    targets: Vec<(String, bool)>,
    /// Đang ở trong thân `finally` (không `return`/`break`/`await` được).
    in_finally: usize,
    /// Tên biến Swift chứa danh sách đối số của hàm (cho `arguments`).
    args: String,
}

pub(super) struct Em<'s> {
    src: &'s str,
    /// Đích là Kotlin (mặc định Swift).
    pub(super) kt: bool,
    file: String,
    ident: String,
    out: Vec<String>,
    ind: usize,
    scopes: Vec<HashSet<String>>,
    binds: HashMap<String, Bind>,
    thr: usize,
    aw: usize,
    tmp: usize,
    fns: Vec<FnCtx>,
    mutated: HashSet<String>,
    /// (độ sâu scope, tên) đã khai báo sẵn ở đầu khối vì có hàm khai báo (hoist) tham chiếu tới trước khi `let/const` chạy tới.
    predecl: HashSet<(usize, String)>,
    /// `import('…')` động: đích đã phân giải của từng đường dẫn literal.
    dyn_imports: HashMap<String, Import>,
    warnings: Vec<String>,
    warned: HashSet<String>,
    /// Tên biến Swift giữ lớp cha khi đang ở trong thân class có `extends`.
    parent: Vec<Option<String>>,
    exports: Vec<String>,
    pub(super) async_names: HashSet<String>,
    /// export có biểu thức riêng (`export { importedName }`, đổi tên).
    pub(super) export_exprs: HashMap<String, String>,
    /// Phần cuối của `load()` (alias export…).
    tail: Vec<String>,
}

const DOM_GLOBALS: &[&str] = &["document", "window", "navigator", "location", "history", "screen", "visualViewport", "HTMLElement", "Element", "Node", "Event", "CustomEvent", "MutationObserver", "ResizeObserver", "IntersectionObserver", "XMLHttpRequest", "WebSocket", "Worker", "EventSource", "FileReader", "Image", "Audio"];

pub fn swift_ident(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() || c == '_' { c } else if c == '$' { 'S' } else { '_' }).collect()
}

pub fn swift_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            '\0' => o.push_str("\\0"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => o.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Dịch `src` thành tệp Swift định nghĩa `enum <ident>`.
pub fn translate(src: &str, file: &str, ident: &str, resolve: &dyn Fn(&str) -> Import) -> R<ModuleOut> {
    translate_scoped(src, file, ident, resolve, &[])
}

/// Như `translate`, nhưng các tên trong `scope` (tên của view) được đọc từ tham số `__scope` thay vì biến toàn cục.
pub fn translate_scoped(src: &str, file: &str, ident: &str, resolve: &dyn Fn(&str) -> Import, scope: &[String]) -> R<ModuleOut> {
    translate_to(src, file, ident, resolve, scope, None)
}

/// Dịch `src` thành tệp Kotlin định nghĩa `object <ident>` trong gói `package`.
pub fn translate_kotlin(src: &str, file: &str, ident: &str, resolve: &dyn Fn(&str) -> Import, package: &str) -> R<ModuleOut> {
    translate_to(src, file, ident, resolve, &[], Some(package))
}

fn translate_to(src: &str, file: &str, ident: &str, resolve: &dyn Fn(&str) -> Import, scope: &[String], package: Option<&str>) -> R<ModuleOut> {
    let allocator = Allocator::default();
    let st = if file.ends_with(".tsx") { SourceType::tsx() } else { SourceType::ts() };
    let ret = Parser::new(&allocator, src, st).parse();
    if let Some(e) = ret.diagnostics.first() {
        return Err(format!("{file}: không phân tích được: {e}"));
    }
    let mut em = Em {
        src,
        kt: package.is_some(),
        file: file.to_string(),
        ident: ident.to_string(),
        out: Vec::new(),
        ind: 2,
        scopes: vec![HashSet::new()],
        binds: HashMap::new(),
        thr: 0,
        aw: 0,
        tmp: 0,
        fns: vec![FnCtx { is_async: false, is_arrow: false, targets: vec![], in_finally: 0, args: "[]".into() }],
        mutated: HashSet::new(),
        predecl: HashSet::new(),
        dyn_imports: HashMap::new(),
        warnings: Vec::new(),
        warned: HashSet::new(),
        parent: vec![],
        exports: Vec::new(),
        async_names: HashSet::new(),
        export_exprs: HashMap::new(),
        tail: Vec::new(),
    };
    for n in scope {
        em.binds.insert(n.clone(), Bind::Scope);
    }
    let mut out = ModuleOut::default();
    let mut deps: Vec<String> = Vec::new();
    for spec in dynamic_specs(src) {
        let imp = resolve(&spec);
        if let Import::Module { ident, .. } = &imp {
            if !deps.contains(ident) {
                deps.push(ident.clone());
            }
        }
        em.dyn_imports.insert(spec, imp);
    }

    // 1) imports + tên cấp ngoài (để hàm tham chiếu nhau theo bất kỳ thứ tự nào)
    for st in &ret.program.body {
        match st {
            js::Statement::ImportDeclaration(i) => {
                if i.import_kind.is_type() {
                    continue;
                }
                let spec = i.source.value.display().to_string();
                let imp = resolve(&spec);
                let specs: &[js::ImportDeclarationSpecifier] = match &i.specifiers {
                    Some(v) => v.as_slice(),
                    None => &[],
                };
                match &imp {
                    Import::Ignore => {}
                    Import::Missing(why) => {
                        // chỉ lỗi khi thật sự dùng: ghi vào unsupported theo tên local
                        for sp in specs {
                            let local = match sp {
                                js::ImportDeclarationSpecifier::ImportSpecifier(s) => s.local.name.to_string(),
                                js::ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => s.local.name.to_string(),
                                js::ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => s.local.name.to_string(),
                            };
                            out.unsupported.insert(format!("import:{local}"), format!("import `{spec}`: {why}"));
                            em.binds.insert(local, Bind::Import("JSMissing".into(), spec.clone()));
                        }
                    }
                    Import::Client => {
                        for sp in specs {
                            match sp {
                                js::ImportDeclarationSpecifier::ImportSpecifier(s) if s.import_kind.is_type() => {}
                                js::ImportDeclarationSpecifier::ImportSpecifier(s) => {
                                    let imported = s.imported.name().to_string();
                                    if imported == "App" {
                                        em.binds.insert(s.local.name.to_string(), Bind::ClientApp);
                                    } else {
                                        em.binds.insert(s.local.name.to_string(), Bind::Import("JSClient".into(), imported));
                                    }
                                }
                                other => {
                                    let n = match other {
                                        js::ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => s.local.name.to_string(),
                                        js::ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => s.local.name.to_string(),
                                        _ => continue,
                                    };
                                    em.binds.insert(n, Bind::ClientApp);
                                }
                            }
                        }
                    }
                    Import::Module { ident: mid, .. } => {
                        if !deps.contains(mid) {
                            deps.push(mid.clone());
                        }
                        for sp in specs {
                            match sp {
                                js::ImportDeclarationSpecifier::ImportSpecifier(s) if s.import_kind.is_type() => {}
                                js::ImportDeclarationSpecifier::ImportSpecifier(s) => {
                                    em.binds.insert(s.local.name.to_string(), Bind::Import(mid.clone(), s.imported.name().to_string()));
                                }
                                js::ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                                    em.binds.insert(s.local.name.to_string(), Bind::Import(mid.clone(), "default".into()));
                                }
                                js::ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                                    em.binds.insert(s.local.name.to_string(), Bind::Namespace(mid.clone()));
                                }
                            }
                        }
                    }
                }
            }
            js::Statement::ExportDeclaration(e) => {
                for n in decl_names(&e.declaration) {
                    em.binds.insert(n, Bind::Top);
                }
            }
            js::Statement::ExportDefaultDeclaration(e) => {
                if let js::ExportDefaultDeclarationKind::FunctionDeclaration(f) = &e.declaration {
                    if let Some(id) = &f.id {
                        em.binds.insert(id.name.to_string(), Bind::Top);
                    }
                } else if let js::ExportDefaultDeclarationKind::ClassDeclaration(c) = &e.declaration {
                    if let Some(id) = &c.id {
                        em.binds.insert(id.name.to_string(), Bind::Top);
                    }
                }
            }
            other => {
                if let Some(d) = other.as_declaration() {
                    for n in decl_names(d) {
                        em.binds.insert(n, Bind::Top);
                    }
                }
            }
        }
    }

    // 2) thân `load()`
    let mut header = String::new();
    header.push_str(&format!("// Sinh bởi rust-saoc (dịch TS → Swift) từ {file}. Đừng sửa: sửa tệp TS nguồn.\nimport Foundation\nimport SaolaNative\n\n"));
    let order: Vec<&js::Statement> = ret.program.body.iter().filter(|s| Em::is_hoisted(s)).chain(ret.program.body.iter().filter(|s| !Em::is_hoisted(s))).collect();
    for st in order {
        match st {
            js::Statement::ImportDeclaration(_) => {}
            js::Statement::ExportAllDeclaration(e) => {
                let spec = e.source.value.display().to_string();
                match resolve(&spec) {
                    Import::Module { ident: mid, exports } => {
                        if !deps.contains(&mid) {
                            deps.push(mid.clone());
                        }
                        if let Some(alias) = &e.exported {
                            let name = alias.name().to_string();
                            em.binds.insert(name.clone(), Bind::Top);
                            em.exports.push(name.clone());
                            em.tail.push(format!("g_{} = {mid}.namespace", swift_ident(&name)));
                        } else {
                            for n in exports {
                                if n == "default" {
                                    continue;
                                }
                                em.binds.insert(n.clone(), Bind::Top);
                                em.exports.push(n.clone());
                                em.tail.push(format!("g_{} = {mid}.g_{}", swift_ident(&n), swift_ident(&n)));
                            }
                        }
                    }
                    Import::Missing(why) => {
                        out.unsupported.insert(format!("export *:{spec}"), why);
                    }
                    _ => {}
                }
            }
            js::Statement::ExportDeclaration(e) => em.export_decl(e, &mut out),
            js::Statement::ExportNamedDeclaration(e) => em.export_named(e),
            js::Statement::ExportFromDeclaration(e) => em.export_from(e, resolve, &mut deps, &mut out),
            js::Statement::ExportDefaultDeclaration(e) => em.export_default(e, &mut out),
            other => em.top_stmt(other, &mut out),
        }
    }

    // 3) ghép
    let mut statics: Vec<String> = Vec::new();
    let mut names: Vec<(String, Bind)> = em.binds.iter().filter(|(n, b)| matches!(b, Bind::Top) && !em.export_exprs.contains_key(*n)).map(|(n, b)| (n.clone(), b.clone())).collect();
    names.sort_by(|a, b| a.0.cmp(&b.0));
    if let Some(package) = package {
        let names: Vec<String> = names.iter().map(|n| swift_ident(&n.0)).collect();
        let pairs: Vec<(String, String)> = em.exports.iter().map(|n| (swift_str(n), em.export_exprs.get(n).cloned().unwrap_or_else(|| format!("g_{}", swift_ident(n))))).collect();
        out.code = kotlin::module(package, file, &em.ident, &names, &pairs, &deps, &em.out, &em.tail, &em.mutated);
        out.exports = em.exports.clone();
        out.async_exports = em.exports.iter().filter(|n| em.async_names.contains(*n)).cloned().collect();
        out.warnings = std::mem::take(&mut em.warnings);
        return Ok(out);
    }
    let mut code = header;
    for (n, _) in &names {
        statics.push(format!("    nonisolated(unsafe) static var g_{}: JSVal = .undefined", swift_ident(n)));
    }
    let export_pairs: Vec<String> = em.exports.iter().map(|n| format!("({}, {})", swift_str(n), em.export_exprs.get(n).cloned().unwrap_or_else(|| format!("g_{}", swift_ident(n))))).collect();
    code.push_str(&format!("enum {} {{\n", em.ident));
    code.push_str(&statics.join("\n"));
    code.push_str("\n    nonisolated(unsafe) static var __state = 0\n");
    code.push_str(&format!("    /// Export của module dưới dạng object (cho `import * as ns` và `export *`).\n    static var namespace: JSVal {{ JS2.obj([{}]) }}\n\n", export_pairs.join(", ")));
    code.push_str("    /// Export `n` (nạp module ở lần đầu; lỗi nạp được ghi log một lần, trả `undefined`).\n    static func ex(_ n: String) -> JSVal {\n        if __state == 0 { do { try load() } catch { SaolaApp.logger.error([.string(\"native: nạp module lỗi: \\(error)\")]) } }\n        return JS2.getOr(namespace, n)\n    }\n\n");
    code.push_str("    static func load() throws {\n        if __state != 0 { return }\n        __state = 1\n        defer { __state = 2 }\n        let this: JSVal = .undefined\n");
    for d in &deps {
        code.push_str(&format!("        try {d}.load()\n"));
    }
    code.push_str(&em.out.join("\n"));
    if !em.out.is_empty() {
        code.push('\n');
    }
    for t in &em.tail {
        code.push_str(&format!("        {t}\n"));
    }
    code.push_str("    }\n}\n");
    // let/var: chỉ `var` khi tên bị gán ở đâu đó trong module
    let mut fin = String::with_capacity(code.len());
    for line in code.lines() {
        let mut cur = line.to_string();
        while let Some(pos) = cur.find("@@DECL@@") {
            let rest = cur[pos + 8..].to_string();
            let end = rest.find("@@").unwrap_or(rest.len());
            let kw = if em.mutated.contains(&rest[..end]) { "var" } else { "let" };
            cur = format!("{}{kw}{}", &cur[..pos], &rest[(end + 2).min(rest.len())..]);
        }
        fin.push_str(&cur);
        fin.push('\n');
    }
    out.code = fin;
    out.exports = em.exports.clone();
    out.async_exports = em.exports.iter().filter(|n| em.async_names.contains(*n)).cloned().collect();
    out.warnings = std::mem::take(&mut em.warnings);
    Ok(out)
}

fn decl_names(d: &js::Declaration) -> Vec<String> {
    match d {
        js::Declaration::VariableDeclaration(v) => {
            let mut out = Vec::new();
            for dd in &v.declarations {
                pattern_names(&dd.id, &mut out);
            }
            out
        }
        js::Declaration::FunctionDeclaration(f) => f.id.iter().map(|i| i.name.to_string()).collect(),
        js::Declaration::ClassDeclaration(c) => c.id.iter().map(|i| i.name.to_string()).collect(),
        js::Declaration::TSEnumDeclaration(e) => vec![e.id.name.to_string()],
        _ => vec![],
    }
}

pub(super) fn pattern_names(p: &js::BindingPattern, out: &mut Vec<String>) {
    match p {
        js::BindingPattern::BindingIdentifier(b) => out.push(b.name.to_string()),
        js::BindingPattern::ObjectPattern(o) => {
            for pr in &o.properties {
                pattern_names(&pr.value, out);
            }
            if let Some(r) = &o.rest {
                pattern_names(&r.argument, out);
            }
        }
        js::BindingPattern::ArrayPattern(a) => {
            for el in a.elements.iter() {
                if !matches!(el, js::ArrayPatternElement::Elision(_)) {
                    pattern_names(el.to_binding_pattern(), out);
                }
            }
            if let Some(r) = &a.rest {
                pattern_names(&r.argument, out);
            }
        }
        js::BindingPattern::AssignmentPattern(a) => pattern_names(&a.left, out),
    }
}

impl<'s> Em<'s> {
    pub(super) fn line_of(&self, span: Span) -> usize {
        self.src[..(span.start as usize).min(self.src.len())].bytes().filter(|b| *b == b'\n').count() + 1
    }

    pub(super) fn text(&self, span: Span) -> String {
        let t = &self.src[span.start as usize..span.end as usize];
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        if t.chars().count() > 70 { format!("{}…", t.chars().take(70).collect::<String>()) } else { t }
    }

    pub(super) fn no<T>(&self, span: Span, why: &str) -> R<T> {
        Err(format!("{}:{}: {why}: `{}`", self.file, self.line_of(span), self.text(span)))
    }

    pub(super) fn warn(&mut self, span: Span, key: &str, msg: &str) {
        if self.warned.insert(key.to_string()) {
            let w = format!("{}:{}: {msg}", self.file, self.line_of(span));
            self.warnings.push(w);
        }
    }

    pub(super) fn push(&mut self, s: impl AsRef<str>) {
        let pad = "    ".repeat(self.ind);
        self.out.push(format!("{pad}{}", s.as_ref()));
    }

    pub(super) fn fresh(&mut self, p: &str) -> String {
        self.tmp += 1;
        format!("__{p}{}", self.tmp)
    }

    pub(super) fn th(&mut self, code: String) -> String {
        self.thr += 1;
        code
    }

    pub(super) fn is_local(&self, n: &str) -> bool {
        self.scopes.iter().rev().any(|s| s.contains(n))
    }

    pub(super) fn declare(&mut self, n: &str) {
        self.scopes.last_mut().unwrap().insert(n.to_string());
    }

    pub(super) fn local(n: &str) -> String {
        format!("v_{}", swift_ident(n))
    }

    pub(super) fn fcx(&mut self) -> &mut FnCtx {
        self.fns.last_mut().unwrap()
    }

    /// Tiền tố `try`/`await` cho một biểu thức ghép từ các phần đã đếm kể từ `pre`.
    pub(super) fn pfx(&self, pre: (usize, usize)) -> &'static str {
        match (self.aw > pre.1, self.thr > pre.0 || self.aw > pre.1) {
            (true, _) => "try await ",
            (false, true) => "try ",
            _ => "",
        }
    }

    /// Dòng cuối đã phát (cùng mức thụt) là `return`/`throw`: không cần `return .undefined` cuối hàm.
    pub(super) fn ends_flow(&self) -> bool {
        let pad = "    ".repeat(self.ind);
        self.out.last().is_some_and(|l| l.starts_with(&pad) && !l[pad.len()..].starts_with(' ') && (l[pad.len()..].starts_with("return ") || l[pad.len()..].starts_with("return@") || l[pad.len()..].starts_with("throw ")))
    }

    /// Điều kiện của `if`/`while`: Kotlin bắt buộc có ngoặc.
    pub(super) fn paren(&self, c: impl std::fmt::Display) -> String {
        if self.kt { format!("({c})") } else { c.to_string() }
    }

    /// `c ? a : b`.
    pub(super) fn tern(&self, c: &str, a: &str, b: &str) -> String {
        if self.kt { format!("if ({c}) {a} else {b}") } else { format!("{c} ? {a} : {b}") }
    }

    /// `return` của hàm đang phát; trong Kotlin, thân hàm `async` là một lambda nên phải ghi nhãn.
    pub(super) fn ret(&self) -> &'static str {
        if self.kt && self.fns.last().is_some_and(|f| f.is_async) { "return@async" } else { "return" }
    }

    /// Nhãn đặt trước vòng lặp.
    pub(super) fn labeled(&self, label: &str) -> String {
        if self.kt { format!("{label}@") } else { format!("{label}:") }
    }

    /// Mở/đóng một khối có nhãn để `break` ra được (Kotlin không có khối nhãn: dùng vòng chạy đúng một lần).
    pub(super) fn open_block(&mut self, label: &str) {
        let head = self.labeled(label);
        self.push(format!("{head} do {{"));
    }

    pub(super) fn close_block(&mut self) {
        self.push(if self.kt { "} while (false)" } else { "}" });
    }

    /// Khối trần `{ … }` (tạo phạm vi biến).
    pub(super) fn open_scope(&mut self) {
        self.push(if self.kt { "if (true) {" } else { "do {" });
    }

    /// Tiền tố suy từ chính mã đã dựng (dùng khi mã được ghép từ nhiều phần không đếm riêng).
    pub(super) fn tr(code: &str) -> &'static str {
        if code.contains("JS2.await(") {
            "try await "
        } else if code.contains("JS2.") || code.contains("}()") {
            "try "
        } else {
            ""
        }
    }

    pub(super) fn snap(&self) -> (usize, usize) {
        (self.thr, self.aw)
    }

    /// Dựng biểu thức IIFE: `f` phát các dòng vào bộ đệm riêng và trả biểu thức kết quả.
    pub(super) fn iife(&mut self, f: impl FnOnce(&mut Self) -> R<String>) -> R<String> {
        let saved = std::mem::take(&mut self.out);
        let pre = self.snap();
        self.ind += 1;
        let res = f(self);
        self.ind -= 1;
        let lines = std::mem::replace(&mut self.out, saved);
        let result = res?;
        let is_async = self.aw > pre.1;
        self.thr += 1;
        let pad = "    ".repeat(self.ind);
        let body = lines.join("\n");
        let inner_pad = "    ".repeat(self.ind + 1);
        if self.kt {
            // `run` là inline: `await` bên trong vẫn chạy trong hàm async
            return Ok(format!("(run {{\n{body}\n{inner_pad}{result}\n{pad}}})"));
        }
        let pre_ret = {
            let p = if is_async { "try await " } else { "try " };
            if result.contains("JS2.") || result.contains("}()") { p } else { "" }
        };
        let sig = if is_async { "{ @MainActor () async throws -> JSVal in" } else { "{ () throws -> JSVal in" };
        Ok(format!("({}{sig}\n{body}\n{inner_pad}return {pre_ret}{result}\n{pad}}}())", if is_async { "try await " } else { "try " }))
    }
}

#[cfg(test)]
mod tests;


/// Hình dạng của một `<script setup>`: tên khai báo cấp ngoài (kèm cờ `async`) và các câu `import` nằm trong thân (đã đổi thành khoảng trắng
/// trong `body` để giữ nguyên số dòng; nguyên văn chúng ở `imports`).
pub struct ScriptShape {
    pub names: Vec<(String, bool)>,
    pub imports: Vec<String>,
    pub body: String,
}

pub fn script_shape(text: &str) -> R<ScriptShape> {
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, text, SourceType::ts()).parse();
    if let Some(e) = ret.diagnostics.first() {
        return Err(format!("không phân tích được: {e}"));
    }
    let mut names: Vec<(String, bool)> = Vec::new();
    let mut push = |n: String, a: bool| {
        if !names.iter().any(|(x, _)| *x == n) {
            names.push((n, a));
        }
    };
    let mut body = text.to_string();
    let mut imports = Vec::new();
    for st in &ret.program.body {
        match st {
            js::Statement::ImportDeclaration(i) => {
                let (a, b) = (i.span.start as usize, i.span.end as usize);
                imports.push(text[a..b].to_string());
                let blank: String = text[a..b].chars().map(|c| if c == '\n' { '\n' } else { ' ' }).collect();
                body.replace_range(a..b, &blank);
            }
            js::Statement::FunctionDeclaration(f) => {
                if let Some(id) = &f.id {
                    push(id.name.to_string(), f.r#async);
                }
            }
            js::Statement::ClassDeclaration(c) => {
                if let Some(id) = &c.id {
                    push(id.name.to_string(), false);
                }
            }
            js::Statement::VariableDeclaration(v) => {
                for d in &v.declarations {
                    let is_async = matches!(&d.init, Some(js::Expression::ArrowFunctionExpression(a)) if a.r#async)
                        || matches!(&d.init, Some(js::Expression::FunctionExpression(f)) if f.r#async);
                    let mut ns = Vec::new();
                    pattern_names(&d.id, &mut ns);
                    for n in ns {
                        push(n, is_async);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(ScriptShape { names, imports, body })
}


/// Đường dẫn literal của mọi `import('…')` trong mã (quét chữ, đủ cho đồ thị phụ thuộc; dịch thật ở `ImportExpression`).
pub fn dynamic_specs(src: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let b = src.as_bytes();
    let mut i = 0;
    while let Some(p) = src[i..].find("import(") {
        let mut j = i + p + 7;
        while j < b.len() && (b[j] == b' ' || b[j] == b'\n' || b[j] == b'\t') {
            j += 1;
        }
        if j < b.len() && matches!(b[j], b'\'' | b'"' | b'`') {
            let q = b[j];
            if let Some(end) = src[j + 1..].find(q as char) {
                let spec = &src[j + 1..j + 1 + end];
                if !spec.contains("${") && !out.iter().any(|x| x == spec) {
                    out.push(spec.to_string());
                }
            }
        }
        i += p + 7;
    }
    out
}
