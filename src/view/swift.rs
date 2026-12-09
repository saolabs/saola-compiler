//! Emitter SwiftUI (N1 của `docs/NATIVE_CODEGEN_PLAN_2026-12-09.md`): một view `.sao` thành một `struct …: View`.
//!
//! Phạm vi N1: phần tử HTML thông dụng (bảng thẻ ở `element`), `{{ }}`, `#if/#else`, `#foreach` (+ `#key`), `@click`, `@submit`,
//! `@bind`, `@disabled`, khai báo `@vars/@state`. Hàm trong `<script setup>` KHÔNG được dịch: template gọi chúng như method của
//! view, bản cài đặt là `extension` viết tay (`*.native.swift`). Mọi thứ ngoài phạm vi là `ViewError::Unsupported` có tên cụ thể,
//! không bao giờ dịch sai trong im lặng. Runtime phía Swift là `SaolaKit` (`native/swift/`).
use super::emit_js::decode_entities;
use super::layout;
use super::shell::{self, Decl};
use super::ts::{self, Func, Param, Stmt, Ty, AWAIT};
use super::{check_scope, parse_scripts, parse_view, strip_await, strip_cache, Element, Foreach, IfBlock, Node, View, ViewError};
use crate::expr::{parse_expr, BinaryOp, Expr, LogicalOp, ObjectEntry, ObjectKey, TemplatePart, UnaryOp};
use crate::source::SourceParts;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

type R<T> = Result<T, ViewError>;

fn unsupported<T>(what: impl Into<String>) -> R<T> {
    Err(ViewError::Unsupported(what.into()))
}

/// Kết quả: mã Swift và các điều đáng báo (layout web bị thay bằng layout hệ thống…).
#[derive(Debug, PartialEq, Eq)]
pub struct SwiftOutput {
    pub code: String,
    pub warnings: Vec<String>,
}

/// `name`: tên struct; `source`: tên tệp ghi trong chú thích; `load`: nạp layout (`layouts.x` → view đã parse) hoặc `None` để dùng layout
/// hệ thống `NativeShell` (ưu tiên 4 ở §2.2: layout web không có nghĩa trên native, nội dung các `@block` của trang đi vào khung hệ thống).
pub fn compile_swiftui(parts: &SourceParts, name: &str, source: &str, load: Option<&dyn Fn(&str) -> Option<View>>) -> R<SwiftOutput> {
    check_scope(parts)?;
    let script = parse_scripts(&parts.cleaned_content)?;
    let funcs = ts::parse_script(&script.setup_content.join("\n\n")).map_err(|e| ViewError::Unsupported(format!("<script setup>: {e}")))?;
    let (blade, _cache) = strip_cache(&parts.blade)?;
    let (blade, _await) = strip_await(&blade);
    let view = parse_view(&blade)?;
    let mut warnings = Vec::new();
    let (nodes, title) = page(view, name, load, &mut warnings)?;

    // lượt 1: lấy tên đã khai báo; lượt 2: dịch giá trị khởi tạo với đủ tên
    let names_only = shell::parse_decls(&parts.declarations, &|s: &str| Ok(s.to_string()))?;
    let mut cx = Cx::new();
    for d in &names_only {
        cx.declare(d);
    }
    for f in &funcs {
        cx.fns.insert(f.name.clone(), FnSig { params: f.params.clone(), ret: f.ret, is_async: f.is_async });
    }
    let mut out = String::new();
    out.push_str(&format!("// Sinh bởi rust-saoc view-swiftui từ {source}. Đừng sửa: sửa view .sao.\nimport SwiftUI\nimport SaolaKit\n\n"));
    out.push_str(&format!("struct {name}: View {{\n"));
    let mut params = Vec::new();
    let mut inits = Vec::new();
    for d in &names_only {
        match d {
            Decl::Data(vars) => {
                for v in vars {
                    let ty = ty_of(v.ty.as_deref());
                    out.push_str(&format!("    let {}: {}\n", ident(&v.name), swift_name(ty)));
                    let default = match &v.default {
                        Some(src) => cx.value(src, ty)?,
                        None => default_of(ty).to_string(),
                    };
                    params.push(format!("{}: {} = {default}", ident(&v.name), swift_name(ty)));
                    inits.push(format!("self.{0} = {0}", ident(&v.name)));
                }
            }
            Decl::State(states) => {
                for s in states {
                    let ty = ty_of(s.ty.as_deref());
                    out.push_str(&format!("    @State var {}: {}\n", ident(&s.name), swift_name(ty)));
                    inits.push(format!("_{} = State(initialValue: {})", ident(&s.name), cx.value(&s.initial, ty)?));
                }
            }
            Decl::Computed(_) => return unsupported("@computed (chưa dịch sang Swift)"),
            Decl::Plain { keyword, name, .. } => return unsupported(format!("@{keyword}({name}) (chưa dịch sang Swift)")),
        }
    }
    out.push_str(&format!("\n    init({}) {{\n", params.join(", ")));
    for line in &inits {
        out.push_str(&format!("        {line}\n"));
    }
    out.push_str("    }\n\n    var body: some View {\n");
    let title_arg = match &title {
        Some(t) => format!("title: {}", cx.expr(t)?),
        None => "title: \"\"".to_string(),
    };
    out.push_str(&format!("        NativeShell({title_arg}) {{\n"));
    let mut em = Emit { cx: &mut cx, form_submit: None };
    for line in em.nodes(&nodes, 3)? {
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str("        }\n    }\n}\n");

    // hàm của <script setup> thành method trong `extension`; `declare function` do `*.native.swift` cài tay
    let mut methods = Vec::new();
    for f in &funcs {
        if f.body.is_some() {
            if !methods.is_empty() {
                methods.push(String::new());
            }
            methods.extend(cx.method(f).map_err(|e| match e {
                ViewError::Unsupported(m) => ViewError::Unsupported(format!("hàm `{}`: {m}", f.name)),
                other => other,
            })?);
        }
    }
    if !methods.is_empty() {
        out.push_str(&format!("\nextension {name} {{\n{}\n}}\n", methods.join("\n")));
    }
    Ok(SwiftOutput { code: out, warnings })
}

/// Nội dung màn hình và tiêu đề: nếu trang `@extends`, gộp qua `layout::resolve` khi có `load`, không thì lấy nội dung các `@block`.
fn page(view: View, name: &str, load: Option<&dyn Fn(&str) -> Option<View>>, warnings: &mut Vec<String>) -> R<(Vec<Node>, Option<Expr>)> {
    let title_of = |nodes: &[&Node]| {
        nodes.iter().find_map(|n| if let Node::Section { name, value, .. } = n { (name == "title").then(|| value.clone()) } else { None })
    };
    if view.extends.is_none() {
        return Ok((view.children, None));
    }
    if let Some(load) = load {
        let consts = HashMap::from([("__layout__".to_string(), String::new()), ("__base__".to_string(), String::new())]);
        let chain = layout::resolve(view, name, load, &consts).map_err(|e| ViewError::Structure(e.to_string()))?;
        warnings.extend(chain.warnings.iter().cloned());
        let title = title_of(&chain.sections());
        return Ok((chain.flatten().children, title));
    }
    let extends = view.extends.clone();
    let title = title_of(&view.children.iter().collect::<Vec<_>>());
    let mut body = Vec::new();
    for node in view.children {
        if let Node::Block { children, .. } = node {
            body.extend(children);
        }
    }
    if let Some(e) = extends {
        warnings.push(format!("{name}: layout web `{}` thay bằng layout hệ thống NativeShell (chưa có layout native)", layout_label(&e.layout)));
    }
    Ok((body, title))
}

fn layout_label(l: &super::Layout) -> String {
    match l {
        super::Layout::Literal(s) => s.clone(),
        super::Layout::Concat(p) => p.join(" + "),
    }
}

/// Kiểu của chú thích TS (`@vars/@state`): thiếu hay lạ thì giá trị động.
fn ty_of(ty: Option<&str>) -> Ty {
    match ty.map(str::trim) {
        Some("string") => Ty::Str,
        Some("boolean") => Ty::Bool,
        Some("number") => Ty::Num,
        _ => Ty::Val,
    }
}

fn swift_name(ty: Ty) -> &'static str {
    match ty {
        Ty::Str => "String",
        Ty::Bool => "Bool",
        Ty::Num => "Double",
        Ty::Val => "SaolaValue",
        Ty::Http => "SaolaHttpService",
        Ty::Void => "Void",
    }
}

fn default_of(ty: Ty) -> &'static str {
    match ty {
        Ty::Str => "\"\"",
        Ty::Bool => "false",
        Ty::Num => "0",
        _ => "SaolaValue.null",
    }
}

const KEYWORDS: &[&str] = &[
    "default", "class", "in", "is", "as", "func", "let", "var", "if", "else", "for", "while", "switch", "case", "return", "self", "super", "init", "deinit", "protocol",
    "struct", "enum", "extension", "import", "operator", "subscript", "static", "public", "private", "internal", "where", "true", "false", "nil", "repeat", "break",
    "continue", "guard", "defer", "do", "try", "catch", "throw", "throws", "Type", "Self", "associatedtype", "typealias",
];

fn ident(name: &str) -> String {
    if KEYWORDS.contains(&name) { format!("`{name}`") } else { name.to_string() }
}

fn swift_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Var,
    State,
}

struct FnSig {
    params: Vec<Param>,
    ret: Ty,
    is_async: bool,
}

/// Tên mà biểu thức được phép nhắc tới, kèm kiểu tĩnh để chọn phép chuyển đổi Swift đúng (Swift không tự ép kiểu như JS).
struct Cx {
    names: HashMap<String, (Kind, Ty)>,
    /// tên setter → state (`setCount` → `count`, hoặc tên người dùng đặt)
    setters: HashMap<String, String>,
    fns: HashMap<String, FnSig>,
    locals: RefCell<Vec<(String, Ty)>>,
    /// đang dịch thân một hàm của script: state viết `self.x`, được dùng `await`
    in_method: Cell<bool>,
    in_async: Cell<bool>,
    /// dòng cần chạy TRƯỚC câu lệnh đang dịch (kết quả `await` đưa vào biến tạm: Swift cấm `await` bên phải toán tử)
    pre: RefCell<Vec<String>>,
    tmp: Cell<u32>,
}

fn coerce(code: &str, from: Ty, to: Ty) -> R<String> {
    use Ty::*;
    if from == to {
        return Ok(code.to_string());
    }
    Ok(match (from, to) {
        (Void, _) | (_, Void) => return unsupported("giá trị rỗng (Void) dùng như một giá trị"),
        (Http, _) | (_, Http) => return unsupported("đối tượng HTTP chỉ để gọi request/get/post/put/patch/delete"),
        (_, Val) => format!("SaolaValue({code})"),
        (Val | Num | Str, Bool) => format!("saolaTruthy({code})"),
        (Val | Num | Bool, Str) => format!("saolaText({code})"),
        (Val, Num) => format!("saolaNumber({code})"),
        (Str, Num) => format!("saolaNumber(SaolaValue({code}))"),
        (Bool, Num) => format!("({code} ? 1.0 : 0.0)"),
        _ => unreachable!(),
    })
}

fn truthy(code: &str, ty: Ty) -> R<String> {
    coerce(code, ty, Ty::Bool)
}

fn text(code: &str, ty: Ty) -> R<String> {
    if ty == Ty::Str { Ok(code.to_string()) } else { coerce(code, ty, Ty::Str) }
}

fn contains_await(e: &Expr) -> bool {
    let any = |v: &[Expr]| v.iter().any(contains_await);
    match e {
        Expr::Call { callee, args, .. } => matches!(&**callee, Expr::Ident(n) if n == AWAIT) || contains_await(callee) || any(args),
        Expr::Member { obj, .. } => contains_await(obj),
        Expr::Index { obj, key, .. } => contains_await(obj) || contains_await(key),
        Expr::Paren(x) | Expr::Cast { expr: x, .. } | Expr::Unary { expr: x, .. } => contains_await(x),
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => contains_await(left) || contains_await(right),
        Expr::Ternary { cond, then, otherwise } => contains_await(cond) || contains_await(then) || contains_await(otherwise),
        Expr::Array(v) | Expr::Block(v) => any(v),
        Expr::Object(entries) => entries.iter().any(|e| match e {
            ObjectEntry::Pair(_, v) | ObjectEntry::Flag(v) => contains_await(v),
        }),
        Expr::Template(parts) => parts.iter().any(|p| matches!(p, TemplatePart::Expr(x) if contains_await(x))),
        Expr::Arrow { body, .. } => contains_await(body),
        Expr::Assign { target, value } => contains_await(target) || contains_await(value),
        _ => false,
    }
}

impl Cx {
    fn new() -> Self {
        Cx {
            names: HashMap::new(),
            setters: HashMap::new(),
            fns: HashMap::new(),
            locals: RefCell::new(vec![]),
            in_method: Cell::new(false),
            in_async: Cell::new(false),
            pre: RefCell::new(vec![]),
            tmp: Cell::new(0),
        }
    }

    fn declare(&mut self, d: &Decl) {
        match d {
            Decl::Data(vars) => vars.iter().for_each(|v| {
                self.names.insert(v.name.clone(), (Kind::Var, ty_of(v.ty.as_deref())));
            }),
            Decl::State(states) => {
                for s in states {
                    self.names.insert(s.name.clone(), (Kind::State, ty_of(s.ty.as_deref())));
                    let setter = s.setter.clone().unwrap_or_else(|| {
                        let mut c = s.name.chars();
                        format!("set{}{}", c.next().map(|f| f.to_ascii_uppercase()).unwrap_or('_'), c.as_str())
                    });
                    self.setters.insert(setter, s.name.clone());
                }
            }
            _ => {}
        }
    }

    fn push_local(&self, name: &str, ty: Ty) {
        self.locals.borrow_mut().push((name.to_string(), ty));
    }

    fn pop_local(&self) {
        self.locals.borrow_mut().pop();
    }

    /// (mã Swift, kiểu) của một tên.
    fn lookup(&self, name: &str) -> Option<(String, Ty)> {
        if let Some((_, t)) = self.locals.borrow().iter().rev().find(|(n, _)| n == name) {
            return Some((ident(name), *t));
        }
        self.names.get(name).map(|(_, t)| (if self.in_method.get() { format!("self.{}", ident(name)) } else { ident(name) }, *t))
    }

    /// Kiểu của state `name` (`None` nếu không phải `@state`).
    fn state_ty(&self, name: &str) -> Option<Ty> {
        self.names.get(name).filter(|(k, _)| *k == Kind::State).map(|(_, t)| *t)
    }

    fn fresh(&self) -> String {
        self.tmp.set(self.tmp.get() + 1);
        format!("__t{}", self.tmp.get())
    }

    /// Giá trị khởi tạo/mặc định (nguồn của tác giả) ép về kiểu đã khai báo.
    fn value(&self, src: &str, ty: Ty) -> R<String> {
        let e = parse_expr(src.trim()).map_err(|error| ViewError::Expr { source: src.to_string(), error })?;
        let (c, t) = self.tx(&e)?;
        coerce(&c, t, ty)
    }

    fn expr(&self, e: &Expr) -> R<String> {
        Ok(self.tx(e)?.0)
    }

    fn tx(&self, e: &Expr) -> R<(String, Ty)> {
        use Ty::*;
        Ok(match e {
            Expr::Null => ("SaolaValue.null".into(), Val),
            Expr::Bool(b) => (b.to_string(), Bool),
            Expr::Num(n) => (n.clone(), Num),
            Expr::Str(s) => (swift_str(s), Str),
            Expr::Template(parts) => (template(parts, |x| self.expr(x))?, Str),
            Expr::Ident(name) => match self.lookup(name) {
                Some(found) => found,
                None => {
                    let hint = if matches!(name.as_str(), "document" | "window" | "event" | "FormData" | "localStorage" | "console") { " — DOM/trình duyệt không có trên native" } else { "" };
                    return unsupported(format!("tên `{name}` (chỉ nhận @vars/@state, biến cục bộ, tham số và hàm của script){hint}"));
                }
            },
            Expr::Paren(inner) => {
                let (c, t) = self.tx(inner)?;
                (format!("({c})"), t)
            }
            Expr::Cast { expr, .. } => self.tx(expr)?,
            Expr::Member { obj, name, .. } => {
                let (o, t) = self.tx(obj)?;
                match (t, name.as_str()) {
                    (Val | Str, "length") => (format!("saolaLength({o})"), Num),
                    (Val, _) => (format!("{o}.{}", ident(name)), Val),
                    _ => return unsupported(format!("thuộc tính `.{name}` trên giá trị không phải object")),
                }
            }
            Expr::Index { obj, key, .. } => {
                let (o, t) = self.tx(obj)?;
                if t != Val {
                    return unsupported("chỉ số `[…]` trên giá trị không phải mảng/object");
                }
                let (k, kt) = self.tx(key)?;
                (format!("{o}[{}]", if kt == Str { k } else { coerce(&k, kt, Val)? }), Val)
            }
            Expr::Unary { op, expr } => {
                let (x, t) = self.tx(expr)?;
                match op {
                    UnaryOp::Not => (format!("!{}", truthy(&x, t)?), Bool),
                    UnaryOp::Neg => (format!("(-{})", coerce(&x, t, Num)?), Num),
                    UnaryOp::Plus => (coerce(&x, t, Num)?, Num),
                }
            }
            Expr::Binary { op, left, right } => {
                let (l, lt) = self.tx(left)?;
                let (r, rt) = self.tx(right)?;
                let nums = || -> R<(String, String)> { Ok((coerce(&l, lt, Num)?, coerce(&r, rt, Num)?)) };
                match op {
                    BinaryOp::Add if lt == Str || rt == Str => (format!("({} + {})", text(&l, lt)?, text(&r, rt)?), Str),
                    BinaryOp::Concat => (format!("({} + {})", text(&l, lt)?, text(&r, rt)?), Str),
                    BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => {
                        let (a, b) = nums()?;
                        let sym = match op {
                            BinaryOp::Add => "+",
                            BinaryOp::Sub => "-",
                            BinaryOp::Mul => "*",
                            _ => "/",
                        };
                        (format!("({a} {sym} {b})"), Num)
                    }
                    BinaryOp::Mod => {
                        let (a, b) = nums()?;
                        (format!("{a}.truncatingRemainder(dividingBy: {b})"), Num)
                    }
                    BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                        let (a, b) = nums()?;
                        let sym = match op {
                            BinaryOp::Lt => "<",
                            BinaryOp::Le => "<=",
                            BinaryOp::Gt => ">",
                            _ => ">=",
                        };
                        (format!("({a} {sym} {b})"), Bool)
                    }
                    BinaryOp::Eq | BinaryOp::LooseEq | BinaryOp::Ne | BinaryOp::LooseNe => {
                        let sym = if matches!(op, BinaryOp::Eq | BinaryOp::LooseEq) { "==" } else { "!=" };
                        let (a, b) = if lt == rt { (l.clone(), r.clone()) } else { (coerce(&l, lt, Val)?, coerce(&r, rt, Val)?) };
                        (format!("({a} {sym} {b})"), Bool)
                    }
                    other => return unsupported(format!("toán tử {other:?}")),
                }
            }
            Expr::Logical { op: LogicalOp::Nullish, left, right } => {
                if contains_await(right) {
                    return unsupported("`await` bên phải `??` (tách thành câu lệnh riêng)");
                }
                let (l, lt) = self.tx(left)?;
                let (r, rt) = self.tx(right)?;
                (format!("saolaOr({}, {})", coerce(&l, lt, Val)?, coerce(&r, rt, Val)?), Val)
            }
            Expr::Logical { op, left, right } => {
                let and = *op == LogicalOp::And;
                let (l, lt) = self.tx(left)?;
                let lc = truthy(&l, lt)?;
                if self.in_method.get() && contains_await(right) {
                    // giữ đoản mạch: `a && await b` chỉ chạy b khi a đúng
                    let t = self.fresh();
                    self.pre.borrow_mut().push(format!("var {t} = {lc}"));
                    self.pre.borrow_mut().push(format!("if {}{t} {{", if and { "" } else { "!" }));
                    let mark = self.pre.borrow().len();
                    let (r, rt) = self.tx(right)?;
                    let rc = truthy(&r, rt)?;
                    let mut pre = self.pre.borrow_mut();
                    for line in pre[mark..].iter_mut() {
                        *line = format!("    {line}");
                    }
                    pre.push(format!("    {t} = {rc}"));
                    pre.push("}".into());
                    (t, Bool)
                } else {
                    let (r, rt) = self.tx(right)?;
                    (format!("({lc} {} {})", if and { "&&" } else { "||" }, truthy(&r, rt)?), Bool)
                }
            }
            Expr::Ternary { cond, then, otherwise } => {
                if contains_await(then) || contains_await(otherwise) {
                    return unsupported("`await` trong nhánh của `?:` (tách thành if)");
                }
                let (c, ct) = self.tx(cond)?;
                let (a, at) = self.tx(then)?;
                let (b, bt) = self.tx(otherwise)?;
                let (a, b, t) = if at == bt { (a, b, at) } else { (coerce(&a, at, Val)?, coerce(&b, bt, Val)?, Val) };
                (format!("({} ? {a} : {b})", truthy(&c, ct)?), t)
            }
            Expr::Array(items) => {
                let items = items.iter().map(|i| self.tx(i).and_then(|(c, t)| coerce(&c, t, Val))).collect::<R<Vec<_>>>()?;
                (format!("SaolaValue.array([{}])", items.join(", ")), Val)
            }
            Expr::Object(entries) => {
                let mut out = Vec::new();
                for entry in entries {
                    match entry {
                        ObjectEntry::Pair(key, value) => {
                            let key = match key {
                                ObjectKey::Ident(k) | ObjectKey::Str(k) | ObjectKey::Num(k) => swift_str(k),
                                ObjectKey::Computed(_) => return unsupported("khoá object tính toán"),
                            };
                            let (c, t) = self.tx(value)?;
                            out.push(format!("{key}: {}", coerce(&c, t, Val)?));
                        }
                        ObjectEntry::Flag(_) => return unsupported("mục object không có giá trị"),
                    }
                }
                (if out.is_empty() { "SaolaValue.object([:])".into() } else { format!("SaolaValue.object([{}])", out.join(", ")) }, Val)
            }
            Expr::Call { callee, args, .. } => {
                if matches!(&**callee, Expr::Ident(n) if n == AWAIT) {
                    return self.await_expr(&args[0]);
                }
                let (code, ty, is_async) = self.call(callee, args)?;
                if is_async {
                    return unsupported("gọi hàm async mà không `await`");
                }
                (code, ty)
            }
            Expr::Arrow { .. } | Expr::Block(_) => return unsupported("hàm mũi tên ngoài callback của filter/map/find/some/every"),
            Expr::Assign { .. } => return unsupported("phép gán ngoài dạng câu lệnh"),
        })
    }

    /// `await f(…)` → (mã của lời gọi, kiểu); kiểm tra ngữ cảnh.
    fn await_code(&self, inner: &Expr) -> R<(String, Ty)> {
        if !self.in_method.get() {
            return unsupported("`await` chỉ dùng trong hàm của <script setup>");
        }
        if !self.in_async.get() {
            return unsupported("`await` trong hàm không khai báo `async`");
        }
        let mut inner = inner;
        while let Expr::Paren(x) = inner {
            inner = x;
        }
        let Expr::Call { callee, args, .. } = inner else { return unsupported("`await` chỉ nhận lời gọi hàm") };
        let (code, ty, is_async) = self.call(callee, args)?;
        if !is_async {
            return unsupported("`await` trên hàm không async");
        }
        Ok((code, ty))
    }

    /// `await f(…)` trong biểu thức: kết quả đưa vào biến tạm ở dòng trước câu lệnh.
    fn await_expr(&self, inner: &Expr) -> R<(String, Ty)> {
        let (code, ty) = self.await_code(inner)?;
        if ty == Ty::Void {
            self.pre.borrow_mut().push(format!("try await {code}"));
            return Ok(("()".into(), Ty::Void));
        }
        let t = self.fresh();
        self.pre.borrow_mut().push(format!("let {t} = try await {code}"));
        Ok((t, ty))
    }

    fn args(&self, args: &[Expr], want: &[Ty]) -> R<Vec<String>> {
        if args.len() > want.len() {
            return unsupported(format!("nhiều đối số hơn khai báo ({} > {})", args.len(), want.len()));
        }
        args.iter().zip(want).map(|(a, w)| self.tx(a).and_then(|(c, t)| coerce(&c, t, *w))).collect()
    }

    /// (mã, kiểu, có phải async).
    fn call(&self, callee: &Expr, args: &[Expr]) -> R<(String, Ty, bool)> {
        use Ty::*;
        let route = |this: &Self| -> R<(String, Ty, bool)> { Ok((format!("SaolaRoutes.href({})", this.args(args, &[Str, Val])?.join(", ")), Str, false)) };
        match callee {
            Expr::Ident(name) if name == "href" => route(self),
            Expr::Ident(name) if name == "String" => Ok((text_arg(self, args)?, Str, false)),
            Expr::Ident(name) if name == "Number" => Ok((format!("saolaNumber({})", self.args(args, &[Val])?[0]), Num, false)),
            Expr::Ident(name) if self.lookup(name).is_none() && self.fns.contains_key(name) => {
                let sig = &self.fns[name];
                let want: Vec<Ty> = sig.params.iter().map(|p| p.ty).collect();
                Ok((format!("{}({})", ident(name), self.args(args, &want)?.join(", ")), sig.ret, sig.is_async))
            }
            Expr::Ident(name) => unsupported(format!("lời gọi `{name}(…)` (chỉ nhận href, hàm của script, String, Number)")),
            Expr::Member { obj, name, .. } => {
                // App.Router.href / App.API.getHttpService
                if let Expr::Member { obj: root, name: sub, .. } = &**obj {
                    if matches!(&**root, Expr::Ident(a) if a == "App") {
                        return match (sub.as_str(), name.as_str()) {
                            ("Router", "href") => route(self),
                            ("API", "getHttpService") => Ok(("SaolaApp.http".into(), Http, false)),
                            _ => unsupported(format!("App.{sub}.{name}(…) chưa có trên native")),
                        };
                    }
                }
                let (o, t) = self.tx(obj)?;
                match (t, name.as_str()) {
                    (Http, "request") => Ok((format!("{o}.request({})", self.args(args, &[Str, Str, Val])?.join(", ")), Val, true)),
                    (Http, "get" | "delete") => Ok((format!("{o}.{name}({})", self.args(args, &[Str])?.join(", ")), Val, true)),
                    (Http, "post" | "put" | "patch") => Ok((format!("{o}.{name}({})", self.args(args, &[Str, Val])?.join(", ")), Val, true)),
                    (Val, "filter" | "find") => Ok((format!("saola{}({o}, {})", if name == "filter" { "Filter" } else { "Find" }, self.arrow(args, Bool)?), Val, false)),
                    (Val, "map") => Ok((format!("saolaMap({o}, {})", self.arrow(args, Val)?), Val, false)),
                    (Val, "some" | "every") => Ok((format!("saola{}({o}, {})", if name == "some" { "Some" } else { "Every" }, self.arrow(args, Bool)?), Bool, false)),
                    (Val, "includes") => Ok((format!("saolaIncludes({o}, {})", self.args(args, &[Val])?[0]), Bool, false)),
                    (Str, "includes") => Ok((format!("saolaIncludes({o}, {})", self.args(args, &[Str])?[0]), Bool, false)),
                    (Str, "trim") => Ok((format!("saolaTrim({o})"), Str, false)),
                    (Str, "toLowerCase") => Ok((format!("{o}.lowercased()"), Str, false)),
                    (Str, "toUpperCase") => Ok((format!("{o}.uppercased()"), Str, false)),
                    _ => unsupported(format!("phương thức `.{name}(…)` (nhận filter/map/find/some/every/includes, trim/toLowerCase/toUpperCase, HTTP)")),
                }
            }
            _ => unsupported("lời gọi hàm không có tên"),
        }
    }

    /// Callback `(x) => biểu_thức` của `filter/map/find/some/every` thành closure Swift trả `want`.
    fn arrow(&self, args: &[Expr], want: Ty) -> R<String> {
        let [arg] = args else { return unsupported("callback cần đúng một đối số") };
        let mut a = arg;
        while let Expr::Paren(x) = a {
            a = x;
        }
        let Expr::Arrow { params, body } = a else { return unsupported("đối số của filter/map/find/some/every phải là hàm mũi tên") };
        let [p] = &params[..] else { return unsupported("callback chỉ nhận một tham số (chưa có chỉ số)") };
        if contains_await(body) {
            return unsupported("`await` trong callback");
        }
        self.push_local(p, Ty::Val);
        let r = self.tx(body).and_then(|(c, t)| coerce(&c, t, want));
        self.pop_local();
        Ok(format!("{{ ({}: SaolaValue) -> {} in {} }}", ident(p), swift_name(want), r?))
    }

    // ───── câu lệnh ─────

    fn assign(&self, name: &str, code: &str, ty: Ty) -> R<String> {
        if let Some((target, t)) = self.locals.borrow().iter().rev().find(|(n, _)| n == name).map(|(n, t)| (ident(n), *t)) {
            return Ok(format!("{target} = {}", coerce(code, ty, t)?));
        }
        match self.names.get(name) {
            Some((Kind::State, t)) => Ok(format!("{} = {}", self.lookup(name).unwrap().0, coerce(code, ty, *t)?)),
            Some((Kind::Var, _)) => unsupported(format!("`{name}` là @vars/@props (chỉ đọc); dùng @state để gán")),
            None => unsupported(format!("gán vào `{name}` chưa khai báo")),
        }
    }

    /// Một lệnh trong handler của template (`@click`, `@submit`). Gọi hàm async chạy trong `Task`, lỗi bị nuốt như promise không bắt.
    fn handler_stmt(&self, e: &Expr) -> R<String> {
        match e {
            Expr::Assign { target, value } => {
                let Expr::Ident(n) = &**target else { return unsupported("gán vào thứ không phải @state") };
                let (c, t) = self.tx(value)?;
                self.assign(n, &c, t)
            }
            Expr::Call { callee, args, .. } if matches!(&**callee, Expr::Ident(n) if self.setters.contains_key(n)) => {
                let Expr::Ident(n) = &**callee else { unreachable!() };
                let [arg] = &args[..] else { return unsupported(format!("{n} cần đúng một đối số")) };
                let (c, t) = self.tx(arg)?;
                self.assign(&self.setters[n], &c, t)
            }
            Expr::Call { callee, args, .. } => {
                let (code, _, is_async) = self.call(callee, args)?;
                Ok(if is_async { format!("_ = try? await {code}") } else { format!("_ = {code}") })
            }
            other => Ok(format!("_ = {}", self.expr(other)?)),
        }
    }

    fn flush(&self, p: &str, out: &mut Vec<String>) {
        for line in self.pre.borrow_mut().drain(..) {
            out.push(format!("{p}{line}"));
        }
    }

    fn block(&self, stmts: &[Stmt], ind: usize, ret: Ty) -> R<Vec<String>> {
        let mark = self.locals.borrow().len();
        let mut out = Vec::new();
        for s in stmts {
            self.stmt(s, ind, ret, &mut out)?;
        }
        self.locals.borrow_mut().truncate(mark);
        Ok(out)
    }

    fn stmt(&self, s: &Stmt, ind: usize, ret: Ty, out: &mut Vec<String>) -> R<()> {
        let p = pad(ind);
        match s {
            Stmt::Let { name, ty, init, mutable } => {
                let kw = if *mutable { "var" } else { "let" };
                match init {
                    Some(e) => {
                        let (c, t) = self.tx(e)?;
                        self.flush(&p, out);
                        match ty {
                            Some(want) => {
                                out.push(format!("{p}{kw} {}: {} = {}", ident(name), swift_name(*want), coerce(&c, t, *want)?));
                                self.push_local(name, *want);
                            }
                            None => {
                                if t == Ty::Void {
                                    return unsupported(format!("`{name}` nhận giá trị rỗng"));
                                }
                                out.push(format!("{p}{kw} {} = {c}", ident(name)));
                                self.push_local(name, t);
                            }
                        }
                    }
                    None => {
                        let want = ty.unwrap_or(Ty::Val);
                        out.push(format!("{p}var {}: {} = {}", ident(name), swift_name(want), default_of(want)));
                        self.push_local(name, want);
                    }
                }
            }
            Stmt::Expr(e) => self.expr_stmt(e, &p, out)?,
            Stmt::If { cond, then, otherwise } => {
                let (c, t) = self.tx(cond)?;
                self.flush(&p, out);
                out.push(format!("{p}if {} {{", truthy(&c, t)?));
                out.extend(self.block(then, ind + 1, ret)?);
                if !otherwise.is_empty() {
                    out.push(format!("{p}}} else {{"));
                    out.extend(self.block(otherwise, ind + 1, ret)?);
                }
                out.push(format!("{p}}}"));
            }
            Stmt::Return(None) => out.push(format!("{p}return")),
            Stmt::Return(Some(e)) => {
                if ret == Ty::Void {
                    return unsupported("`return <giá trị>` trong hàm không có kiểu trả về (khai báo `: Promise<T>` hoặc `: T`)");
                }
                let (c, t) = self.tx(e)?;
                self.flush(&p, out);
                out.push(format!("{p}return {}", coerce(&c, t, ret)?));
            }
            Stmt::Try { body, catch_name, handler } => {
                out.push(format!("{p}do {{"));
                out.extend(self.block(body, ind + 1, ret)?);
                out.push(format!("{p}}} catch {{"));
                if let Some(n) = catch_name {
                    out.push(format!("{p}    let {} = SaolaValue(String(describing: error))", ident(n)));
                    self.push_local(n, Ty::Val);
                }
                out.extend(self.block(handler, ind + 1, ret)?);
                if catch_name.is_some() {
                    self.pop_local();
                }
                out.push(format!("{p}}}"));
            }
            Stmt::ForOf { name, iter, body } => {
                let (c, t) = self.tx(iter)?;
                self.flush(&p, out);
                out.push(format!("{p}for {} in saolaItems({}) {{", ident(name), coerce(&c, t, Ty::Val)?));
                self.push_local(name, Ty::Val);
                out.extend(self.block(body, ind + 1, ret)?);
                self.pop_local();
                out.push(format!("{p}}}"));
            }
        }
        Ok(())
    }

    fn expr_stmt(&self, e: &Expr, p: &str, out: &mut Vec<String>) -> R<()> {
        match e {
            Expr::Assign { target, value } => {
                let Expr::Ident(n) = &**target else {
                    // nêu tên gốc nếu là DOM (`document.title = …`) thay vì thông báo chung
                    if let Expr::Member { obj, .. } | Expr::Index { obj, .. } = &**target {
                        self.tx(obj)?;
                    }
                    return unsupported("gán vào thuộc tính/phần tử (chỉ gán biến và @state)");
                };
                let (c, t) = self.tx(value)?;
                self.flush(p, out);
                out.push(format!("{p}{}", self.assign(n, &c, t)?));
            }
            Expr::Call { callee, args, .. } if matches!(&**callee, Expr::Ident(n) if self.setters.contains_key(n)) => {
                let Expr::Ident(n) = &**callee else { unreachable!() };
                let [arg] = &args[..] else { return unsupported(format!("{n} cần đúng một đối số")) };
                let (c, t) = self.tx(arg)?;
                self.flush(p, out);
                out.push(format!("{p}{}", self.assign(&self.setters[n], &c, t)?));
            }
            Expr::Call { callee, args, .. } if matches!(&**callee, Expr::Ident(n) if n == AWAIT) => {
                // `await f()` đứng một mình: không cần biến tạm
                let (code, _) = self.await_code(&args[0])?;
                self.flush(p, out);
                out.push(format!("{p}_ = try await {code}"));
            }
            other => {
                let (c, _) = self.tx(other)?;
                self.flush(p, out);
                out.push(format!("{p}_ = {c}"));
            }
        }
        Ok(())
    }

    /// Một hàm của script thành method Swift (trong `extension`).
    fn method(&self, f: &Func) -> R<Vec<String>> {
        self.in_method.set(true);
        self.in_async.set(f.is_async);
        self.locals.borrow_mut().clear();
        let result = (|| {
            let mut ps = Vec::new();
            for param in &f.params {
                if param.optional && param.ty != Ty::Val {
                    return unsupported(format!("tham số `{}?` cần kiểu any/object (native không có undefined cho {})", param.name, swift_name(param.ty)));
                }
                let dflt = match (&param.default, param.optional) {
                    (Some(e), _) => {
                        let (c, t) = self.tx(e)?;
                        format!(" = {}", coerce(&c, t, param.ty)?)
                    }
                    (None, true) => " = SaolaValue.null".to_string(),
                    _ => String::new(),
                };
                ps.push(format!("_ {}: {}{dflt}", ident(&param.name), swift_name(param.ty)));
                self.push_local(&param.name, param.ty);
            }
            let ret = if f.ret != Ty::Void { format!(" -> {}", swift_name(f.ret)) } else { String::new() };
            let mut out = vec![format!("    func {}({}){}{ret} {{", ident(&f.name), ps.join(", "), if f.is_async { " async throws" } else { "" })];
            out.extend(self.block(f.body.as_deref().unwrap_or(&[]), 2, f.ret)?);
            out.push("    }".into());
            Ok(out)
        })();
        self.in_method.set(false);
        self.in_async.set(false);
        self.locals.borrow_mut().clear();
        result
    }
}

fn text_arg(cx: &Cx, args: &[Expr]) -> R<String> {
    let [a] = args else { return unsupported("String(x) cần đúng một đối số") };
    let (c, t) = cx.tx(a)?;
    text(&c, t)
}

fn template(parts: &[TemplatePart], lower: impl Fn(&Expr) -> R<String>) -> R<String> {
    let mut out = String::from("\"");
    for part in parts {
        match part {
            TemplatePart::Text(t) => out.push_str(&swift_str(t)[1..swift_str(t).len() - 1]),
            TemplatePart::Expr(e) => out.push_str(&format!("\\(saolaText({}))", lower(e)?)),
        }
    }
    out.push('"');
    Ok(out)
}

struct Emit<'a> {
    cx: &'a mut Cx,
    /// Lệnh của `@submit` trên `<form>` đang mở: nút `type="submit"` và Enter trong ô nhập dùng nó.
    form_submit: Option<String>,
}

fn pad(n: usize) -> String {
    "    ".repeat(n)
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Emit<'_> {
    fn nodes(&mut self, nodes: &[Node], ind: usize) -> R<Vec<String>> {
        let mut out = Vec::new();
        for node in nodes {
            out.extend(self.node(node, ind)?);
        }
        Ok(out)
    }

    fn node(&mut self, node: &Node, ind: usize) -> R<Vec<String>> {
        let p = pad(ind);
        match node {
            Node::Text(t) => {
                let text = collapse(&decode_entities(t)?);
                Ok(if text.is_empty() { vec![] } else { vec![format!("{p}Text({})", swift_str(&text))] })
            }
            Node::Echo { expr, .. } => Ok(vec![format!("{p}Text(saolaText({}))", self.cx.expr(expr)?)]),
            Node::If(block) => self.if_block(block, ind),
            Node::Foreach(f) => self.foreach(f, ind),
            Node::Element(e) => self.element(e, ind),
            Node::Section { .. } | Node::LongSection { .. } => Ok(vec![]),
            Node::Include(_) => unsupported("@include / thẻ component (N5)"),
            Node::BlockOutlet(n) => unsupported(format!("@useBlock('{n}') chưa được điền (layout chưa giải)")),
            Node::Children => unsupported("@children (N5)"),
            Node::Block { name, .. } => unsupported(format!("@block('{name}') còn sót")),
            Node::CaseMark(_) => unsupported("@case ngoài @switch"),
        }
    }

    fn if_block(&mut self, block: &IfBlock, ind: usize) -> R<Vec<String>> {
        if block.switch.is_some() {
            return unsupported("@switch (N5)");
        }
        let p = pad(ind);
        let mut out = Vec::new();
        for (i, (cond, body)) in block.branches.iter().enumerate() {
            let head = match (i, cond) {
                (0, Some(c)) => format!("{p}if saolaTruthy({}) {{", self.cx.expr(c)?),
                (_, Some(c)) => format!("{p}}} else if saolaTruthy({}) {{", self.cx.expr(c)?),
                (_, None) => format!("{p}}} else {{"),
            };
            out.push(head);
            out.extend(self.nodes(body, ind + 1)?);
        }
        out.push(format!("{p}}}"));
        Ok(out)
    }

    fn foreach(&mut self, f: &Foreach, ind: usize) -> R<Vec<String>> {
        if f.count.is_some() {
            return unsupported("@for(i = a; i < b; i++) (N5)");
        }
        let p = pad(ind);
        let source = self.cx.expr(&f.source)?;
        let item = ident(&f.item);
        self.cx.push_local(&f.item, Ty::Val);
        let key = match &f.key {
            Some(k) => format!(", key: {{ {item} in saolaKey({}) }}", self.cx.expr(k)?),
            None => String::new(),
        };
        let mut out = vec![format!("{p}ForEach(saolaRows({source}{key})) {{ row in"), format!("{p}    let {item} = row.value")];
        out.extend(self.nodes(&f.children, ind + 1)?);
        self.cx.pop_local();
        out.push(format!("{p}}}"));
        Ok(out)
    }

    /// `Text(…)` nếu mọi con là chữ hoặc `{{ }}`; `None` nếu có phần tử con.
    fn text_of(&self, children: &[Node]) -> R<Option<String>> {
        let mut parts = Vec::new();
        for c in children {
            match c {
                Node::Text(t) => parts.push(TemplatePart::Text(decode_entities(t)?)),
                Node::Echo { expr, .. } => parts.push(TemplatePart::Expr(expr.clone())),
                _ => return Ok(None),
            }
        }
        // gộp khoảng trắng của các mảnh chữ, bỏ khoảng trắng đầu và cuối
        let last = parts.len().saturating_sub(1);
        for (i, part) in parts.iter_mut().enumerate() {
            if let TemplatePart::Text(t) = part {
                let lead = t.starts_with(char::is_whitespace) && i > 0;
                let trail = t.ends_with(char::is_whitespace) && i < last;
                let core = collapse(t);
                *t = format!("{}{core}{}", if lead { " " } else { "" }, if trail { " " } else { "" });
            }
        }
        let all_empty = parts.iter().all(|p| matches!(p, TemplatePart::Text(t) if t.is_empty()));
        if all_empty {
            return Ok(Some("\"\"".into()));
        }
        Ok(Some(template(&parts, |e| self.cx.expr(e))?))
    }

    fn attr(&self, e: &Element, name: &str) -> R<Option<String>> {
        use super::AttrValue;
        for a in &e.attrs {
            if a.name == name {
                return Ok(Some(match &a.value {
                    AttrValue::True => "\"\"".into(),
                    AttrValue::Static(s) => swift_str(&decode_entities(s)?),
                    AttrValue::Binding(t) => template(&t.parts, |x| self.cx.expr(x))?,
                }));
            }
        }
        Ok(None)
    }

    fn handler(&self, e: &Element, event: &str) -> R<Option<String>> {
        let Some(ev) = e.events.iter().find(|x| x.name == event) else { return Ok(None) };
        if let Some(m) = ev.modifiers.iter().find(|m| *m != "prevent") {
            return unsupported(format!("@{event}.{m} (chỉ nhận .prevent)"));
        }
        let stmts = ev.handler.iter().map(|s| self.cx.handler_stmt(s)).collect::<R<Vec<_>>>()?;
        let async_call = stmts.iter().any(|s| s.contains("await "));
        Ok(Some(if async_call { format!("Task {{ {} }}", stmts.join("; ")) } else { stmts.join("; ") }))
    }

    fn element(&mut self, e: &Element, ind: usize) -> R<Vec<String>> {
        let p = pad(ind);
        if let Some(ev) = e.events.iter().find(|x| !matches!(x.name.as_str(), "click" | "submit")) {
            return unsupported(format!("@{}(…) trên <{}> (nhận click, submit)", ev.name, e.tag));
        }
        if e.transition.is_some() {
            return unsupported("@transition");
        }
        let mut mods: Vec<String> = Vec::new();
        if let Some(label) = self.attr(e, "aria-label")? {
            mods.push(format!(".accessibilityLabel(Text({label}))"));
        }
        for prop in &e.props {
            match prop.name.as_str() {
                "disabled" => mods.push(format!(".disabled(saolaTruthy({}))", self.cx.expr(&prop.expr)?)),
                other => return unsupported(format!("@{other}(…) trên <{}>", e.tag)),
            }
        }
        let tag = e.tag.as_str();
        let mut lines = match tag {
            "button" => {
                let action = match self.handler(e, "click")? {
                    Some(a) => a,
                    None if self.attr(e, "type")?.as_deref() == Some("\"submit\"") => self.form_submit.clone().unwrap_or_default(),
                    None => String::new(),
                };
                let label = match self.text_of(&e.children)? {
                    Some(t) => vec![format!("{p}    Text({t})")],
                    None => self.nodes(&e.children, ind + 1)?,
                };
                let mut v = vec![format!("{p}Button(action: {{ {action} }}) {{")];
                v.extend(label);
                v.push(format!("{p}}}"));
                v
            }
            "input" => {
                let Some(bound) = &e.bind else { return unsupported("<input> không có @bind") };
                if self.cx.state_ty(bound).is_none() {
                    return unsupported(format!("@bind({bound}): không phải @state"));
                }
                let kind = self.attr(e, "type")?.unwrap_or_else(|| "\"text\"".into());
                let b = ident(bound);
                let mut v = if kind == "\"checkbox\"" {
                    if self.cx.state_ty(bound) != Some(Ty::Bool) {
                        return unsupported(format!("@bind({bound}) với checkbox cần @state kiểu boolean"));
                    }
                    vec![format!("{p}Toggle(\"\", isOn: ${b})")]
                } else {
                    if self.cx.state_ty(bound) != Some(Ty::Str) {
                        return unsupported(format!("@bind({bound}) cần @state kiểu string"));
                    }
                    let placeholder = self.attr(e, "placeholder")?.unwrap_or_else(|| "\"\"".into());
                    let field = if kind == "\"password\"" { "SecureField" } else { "TextField" };
                    vec![format!("{p}{field}({placeholder}, text: ${b})"), format!("{p}    .textFieldStyle(.roundedBorder)")]
                };
                if let Some(submit) = &self.form_submit {
                    v.push(format!("{p}    .onSubmit {{ {submit} }}"));
                }
                v
            }
            "form" => {
                let saved = self.form_submit.clone();
                self.form_submit = self.handler(e, "submit")?;
                let inner = self.nodes(&e.children, ind + 1)?;
                self.form_submit = saved;
                let mut v = vec![format!("{p}VStack(alignment: .leading, spacing: 12) {{")];
                v.extend(inner);
                v.push(format!("{p}}}"));
                v
            }
            "main" | "div" | "section" | "header" | "footer" | "nav" | "article" | "aside" | "ul" | "ol" | "fieldset" | "li" => {
                if e.events.iter().any(|x| x.name == "click") {
                    return unsupported(format!("@click trên <{tag}> (dùng <button>)"));
                }
                let row = tag == "li" || e.classes.iter().any(|c| c == "row");
                let head = if row { "HStack(spacing: 12)" } else { "VStack(alignment: .leading, spacing: 12)" };
                let inner = self.nodes(&e.children, ind + 1)?;
                let mut v = vec![format!("{p}{head} {{")];
                v.extend(inner);
                v.push(format!("{p}}}"));
                v
            }
            "p" | "span" | "label" | "legend" | "small" | "strong" | "b" | "em" | "i" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let Some(text) = self.text_of(&e.children)? else {
                    return unsupported(format!("<{tag}> chứa phần tử con (chữ trộn thẻ inline, N5)"));
                };
                match tag {
                    "h1" => mods.insert(0, ".font(.largeTitle.bold())".into()),
                    "h2" => mods.insert(0, ".font(.title.bold())".into()),
                    "h3" => mods.insert(0, ".font(.title2.bold())".into()),
                    "h4" | "h5" | "h6" | "legend" => mods.insert(0, ".font(.headline)".into()),
                    "small" => mods.insert(0, ".font(.caption)".into()),
                    "label" => mods.insert(0, ".font(.subheadline.weight(.semibold))".into()),
                    "strong" | "b" => mods.insert(0, ".bold()".into()),
                    "em" | "i" => mods.insert(0, ".italic()".into()),
                    _ => {}
                }
                if tag.starts_with('h') && tag.len() == 2 {
                    mods.push(".accessibilityAddTraits(.isHeader)".into());
                }
                if e.attrs.iter().any(|a| a.name == "role") && self.attr(e, "role")?.as_deref() == Some("\"alert\"") {
                    mods.push(".foregroundStyle(.red)".into());
                }
                vec![format!("{p}Text({text})")]
            }
            other => return unsupported(format!("thẻ <{other}> chưa có ánh xạ SwiftUI")),
        };
        for m in mods {
            lines.push(format!("{p}    {m}"));
        }
        Ok(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SourceSplitter;

    fn swift(src: &str) -> R<SwiftOutput> {
        compile_swiftui(&SourceSplitter::default().split(src).unwrap(), "DemoScreen", "demo.sao", None)
    }

    fn err(src: &str) -> String {
        swift(src).unwrap_err().to_string()
    }

    #[test]
    fn the_todo_fixture_lowers_every_construct() {
        let out = swift(include_str!("../../tests/fixtures/native_todo.sao")).unwrap();
        let c = &out.code;
        for want in [
            "struct DemoScreen: View {",
            "_error = State(initialValue: \"\")",
            "_busy = State(initialValue: false)",
            "NativeShell(title: \"Việc cần làm\") {",
                        "TextField(\"Ví dụ: Đọc tài liệu Saola\", text: $title)",
            ".onSubmit { Task { _ = try? await add() } }",
            "Button(action: { Task { _ = try? await toggle(item) } }) {",
            "ForEach(saolaRows(items, key: { item in saolaKey(item.id) })) { row in",
            "let item = row.value",
            ".disabled(saolaTruthy(busy))",
            ".accessibilityLabel(Text(\"Xóa \\(saolaText(item.title))\"))",
            "if saolaTruthy((saolaLength(items) == 0)) {",
            "Text(\"\\(saolaText(done))/\\(saolaText(count)) đã xong\")",
            // script
            "extension DemoScreen {",
            "func change(_ method: String, _ route: String, _ params: SaolaValue = SaolaValue.null, _ payload: SaolaValue = SaolaValue.null) async throws -> Bool {",
            "self.busy = true",
            "let http = SaolaApp.http",
            "_ = try await http.request(method, SaolaRoutes.href(route, saolaOr(params, SaolaValue.object([:]))), saolaOr(payload, SaolaValue.null))",
            "let __t1 = try await http.get(SaolaRoutes.href(\"api.todos.index\"))",
            "self.done = saolaLength(saolaFilter(next, { (t: SaolaValue) -> Bool in saolaTruthy(t.done) }))",
            "} catch {",
            // `a && await b` giữ đoản mạch qua biến tạm
            "var __t2 = saolaTruthy(value)",
            "if __t2 {",
            "__t2 = __t3",
            "func toggle(_ item: SaolaValue) async throws {",
        ] {
            assert!(c.contains(want), "thiếu `{want}` trong:\n{c}");
        }
        assert_eq!(out.warnings.len(), 1, "layout web được thay bằng NativeShell: {:?}", out.warnings);
    }

    #[test]
    fn page_without_extends_has_no_warning() {
        let out = swift("<template>\n<p>xin chào</p>\n</template>").unwrap();
        assert!(out.warnings.is_empty());
        assert!(out.code.contains("Text(\"xin chào\")"));
    }

    #[test]
    fn unknown_names_and_calls_are_rejected_not_guessed() {
        assert!(err("<template>\n<p>{{ nope }}</p>\n</template>").contains("nope"));
        assert!(err("<template>\n<p>{{ window.alert(1) }}</p>\n</template>").contains("window"));
    }

    #[test]
    fn unsupported_markup_names_the_construct() {
        assert!(err("<template>\n<table></table>\n</template>").contains("<table>"));
        assert!(err("<template>\n<div @click(go())>x</div>\n</template>").contains("@click"));
        assert!(err("<template>\n@include('a.b')\n</template>").contains("@include"));
    }

    #[test]
    fn bind_needs_a_state_of_the_right_type() {
        let head = "<script setup>\n    @state(n: number = 0)\n</script>\n<template>\n";
        assert!(err(&format!("{head}<input @bind(n)>\n</template>")).contains("kiểu string"));
        assert!(err(&format!("{head}<input @bind(zzz)>\n</template>")).contains("không phải @state"));
    }

    #[test]
    fn layout_chain_is_resolved_when_a_loader_is_given() {
        let page = "<template>\n@extends('layouts.app')\n@block('content')\n<p>trang</p>\n@endblock\n</template>";
        let layout = parse_view("<footer>\n@useBlock('content')\n</footer>").unwrap();
        let load = |n: &str| (n == "layouts.app").then(|| layout.clone());
        let out = compile_swiftui(&SourceSplitter::default().split(page).unwrap(), "P", "p.sao", Some(&load)).unwrap();
        assert!(out.warnings.is_empty());
        assert!(out.code.contains("Text(\"trang\")"));
    }

    fn script(body: &str, template: &str) -> String {
        format!("<script setup lang=\"ts\">\n    @state(n: number = 0)\n    @state(s: string = '')\n    @let(x = 1)\n{body}\n</script>\n<template>\n{template}\n</template>").replace("    @let(x = 1)\n", "")
    }

    #[test]
    fn script_functions_are_typed_and_coerced() {
        let out = swift(&script("    function bump(by: number) { setN(n + by); }\n    function label(): string { return `n=${n}`; }", "<p>{{ label() }}</p>\n<button @click(bump(2))>+</button>")).unwrap();
        assert!(out.code.contains("func bump(_ by: Double) {"), "{}", out.code);
        assert!(out.code.contains("self.n = (self.n + by)"));
        assert!(out.code.contains("func label() -> String {"));
        assert!(out.code.contains("saolaText(label())"));
        assert!(out.code.contains("Button(action: { _ = bump(2) }) {"));
    }

    #[test]
    fn declare_function_is_left_to_the_native_file() {
        let out = swift(&script("    declare function save(): Promise<void>;", "<button @click(save())>x</button>")).unwrap();
        assert!(!out.code.contains("extension"), "không sinh thân cho declare:\n{}", out.code);
        assert!(out.code.contains("Task { _ = try? await save() }"));
    }

    #[test]
    fn script_outside_the_subset_is_a_named_error() {
        for (body, needle) in [
            ("    function a() { document.title = 'x'; }", "document"),
            ("    function a() { const f = new FormData(x); }", "new FormData"),
            ("    function a(e: any) { e.preventDefault(); }", "preventDefault"),
            ("    async function a() { setN(1); await Promise.resolve(); }", "Promise"),
            ("    function a() { setN(await b()); }", "await"),
            ("    function a() { return 1; }\n    function b(): number { a(); return 2 }\n    const q = 1;", "cấp ngoài"),
        ] {
            let e = err(&script(body, "<p>x</p>"));
            assert!(e.contains(needle), "{body} → {e}");
        }
    }

    #[test]
    fn vars_are_read_only_in_script() {
        let src = "<script setup lang=\"ts\">\n    @vars(v: number = 1)\n    function a() { v = 2; }\n</script>\n<template>\n<p>x</p>\n</template>";
        assert!(err(src).contains("chỉ đọc"));
    }
}
