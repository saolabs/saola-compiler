//! IR-1: hạ IR biểu thức xuống dạng JS đã phân giải tên (cho đích `js`). Cùng chính sách với
//! `HelperResolver` của compiler PHP, TRỪ những chỗ đã quyết định khác (xem `docs/SAOLA_IR_SPEC` §15):
//! giữ phương thức JS gốc (`includes`, `join`, `startsWith`, `.length`) và giữ object rỗng `{}`.
//!
//! Kết quả vẫn là `Expr` (với chuỗi truy cập `App.Helper.f`, `this.view.f`) nên dùng lại `print`.

use super::ast::*;
use crate::preprocessor::{SymbolTable, SymbolType};
use std::collections::HashSet;

/// Hàm thuộc `App.View` (phần còn lại rơi về `App.Helper`). Khớp `KnownFunctions::VIEW`.
const VIEW_FUNCS: &[&str] = &[
    "generateViewId", "execute", "evaluate", "escString", "templateToDom", "view", "loadView", "renderView",
    "include", "includeIf", "extendView", "setSuperViewPath", "addViewEngine", "callViewEngineMounted",
    "startWrapper", "endWrapper", "registerSubscribe", "section", "yield", "yieldContent", "renderSections",
    "hasSection", "getChangedSections", "resetChangedSections", "isChangedSection", "emitChangedSections",
    "push", "stack", "once", "on", "off", "emit", "init", "setApp", "setContainer", "clearOldRendering",
    "isAuth", "can", "cannot", "hasError", "firstError", "csrfToken", "foreach", "foreachTemplate",
];

/// Tên có sẵn của JS/TS: không bao giờ gắn tiền tố. Khớp `KnownFunctions::JS_BUILTINS`.
pub(crate) const JS_BUILTINS: &[&str] = &[
    "function", "return", "if", "else", "for", "while", "do", "switch", "case", "break", "continue", "new",
    "delete", "typeof", "instanceof", "void", "throw", "try", "catch", "finally", "class", "extends", "import",
    "export", "default", "const", "let", "var", "async", "await", "yield", "super", "this", "true", "false",
    "null", "undefined", "Array", "Object", "String", "Number", "Boolean", "Symbol", "BigInt", "Math", "JSON",
    "Date", "RegExp", "Error", "Map", "Set", "WeakMap", "WeakSet", "Promise", "Proxy", "Reflect", "parseInt",
    "parseFloat", "isNaN", "isFinite", "encodeURIComponent", "decodeURIComponent", "encodeURI", "decodeURI",
    "escape", "unescape", "eval", "console", "setTimeout", "setInterval", "clearTimeout", "clearInterval",
    "requestAnimationFrame", "cancelAnimationFrame", "useState", "updateRealState", "lockUpdateRealState",
    "updateStateByKey",
];

/// Tiền tố của lời gọi hàm `import` trong biểu thức; không bao giờ có mặt trong đầu ra hợp lệ.
pub(crate) const IMPORTED_CALL: &str = "__SAO_IMPORTED_CALL__";

pub struct LowerCtx<'a> {
    pub symbols: &'a SymbolTable,
    /// Tên method khai trong `<script setup>` của view đang biên dịch.
    pub user_methods: &'a HashSet<String>,
    /// `true` trong handler sự kiện: chỉ method của view, `emit` và `__`/`text` được xử lý.
    pub event: bool,
    /// Tiền tố đường dẫn asset, kết thúc bằng `/`.
    pub asset_prefix: &'a str,
}

fn ident(n: &str) -> Expr {
    Expr::Ident(n.to_string())
}
fn member(obj: Expr, name: &str) -> Expr {
    Expr::Member { obj: Box::new(obj), name: name.to_string(), optional: false }
}
fn ns(path: &[&str]) -> Expr {
    let mut e = ident(path[0]);
    for p in &path[1..] {
        e = member(e, p);
    }
    e
}

pub fn lower(e: &Expr, cx: &LowerCtx) -> Expr {
    let l = |x: &Expr| Box::new(lower(x, cx));
    match e {
        Expr::Ident(n) => lower_ident(n, cx),
        Expr::Member { obj, name, optional } => Expr::Member { obj: l(obj), name: name.clone(), optional: *optional },
        Expr::Index { obj, key, optional } => Expr::Index { obj: l(obj), key: l(key), optional: *optional },
        Expr::Call { callee, args, optional } => {
            let mut args: Vec<Expr> = args.iter().map(|a| lower(a, cx)).collect();
            let callee = match &**callee {
                Expr::Ident(name) => lower_callee(name, &mut args, cx),
                other => lower(other, cx),
            };
            Expr::Call { callee: Box::new(callee), args, optional: *optional }
        }
        Expr::Paren(inner) => Expr::Paren(l(inner)),
        Expr::Unary { op, expr } => Expr::Unary { op: *op, expr: l(expr) },
        Expr::Binary { op, left, right } => lower_jinja_binary(*op, l(left), l(right)),
        Expr::Logical { op, left, right } => Expr::Logical { op: *op, left: l(left), right: l(right) },
        Expr::Ternary { cond, then, otherwise } => Expr::Ternary { cond: l(cond), then: l(then), otherwise: l(otherwise) },
        Expr::Array(xs) => Expr::Array(xs.iter().map(|x| lower(x, cx)).collect()),
        Expr::Object(es) => Expr::Object(
            es.iter()
                .map(|en| match en {
                    ObjectEntry::Flag(x) => ObjectEntry::Flag(lower(x, cx)),
                    ObjectEntry::Pair(k, v) => ObjectEntry::Pair(
                        match k {
                            ObjectKey::Computed(c) => ObjectKey::Computed(lower(c, cx)),
                            other => other.clone(),
                        },
                        lower(v, cx),
                    ),
                })
                .collect(),
        ),
        Expr::Template(parts) => Expr::Template(
            parts
                .iter()
                .map(|p| match p {
                    TemplatePart::Expr(x) => TemplatePart::Expr(lower(x, cx)),
                    t => t.clone(),
                })
                .collect(),
        ),
        Expr::Arrow { params, body } => Expr::Arrow { params: params.clone(), body: l(body) },
        Expr::Block(items) => Expr::Block(items.iter().map(|x| lower(x, cx)).collect()),
        Expr::Cast { expr, ty } => Expr::Cast { expr: l(expr), ty: ty.clone() },
        Expr::Assign { target, value } => Expr::Assign { target: l(target), value: l(value) },
        lit => lit.clone(),
    }
}

fn lower_ident(name: &str, cx: &LowerCtx) -> Expr {
    match name {
        "$event" => ident("event"),
        // Mọi bí danh `loop` đã gom về `loop`; trong callback JS tên thật là `__loop`.
        "loop" => ident("__loop"),
        _ => match cx.symbols.get(name) {
            // `@asset(logo = '…')` không sinh biến runtime: mỗi chỗ dùng bung thành asset(prefix + path).
            Some(s) if s.ty == SymbolType::Asset => Expr::Call {
                callee: Box::new(ns(&["App", "Helper", "asset"])),
                args: vec![Expr::Str(format!("{}{}", cx.asset_prefix, s.asset_path.as_deref().unwrap_or(""))) ],
                optional: false,
            },
            // `@computed(total = …)`: giá trị đọc qua hàm `get$total()` (bộ nhớ đệm của runtime)
            Some(s) if s.ty == SymbolType::Computed => Expr::Call { callee: Box::new(ident(&format!("get${name}"))), args: vec![], optional: false },
            _ => ident(name),
        },
    }
}

/// Phân giải lời gọi hàm trần theo chính sách của `HelperResolver`.
fn lower_callee(name: &str, args: &mut Vec<Expr>, cx: &LowerCtx) -> Expr {
    // Hàm khai báo bằng `@let/@const(f = (x) => …)` là biến cục bộ của view, KHÔNG phải helper: gọi trực tiếp.
    // (PHP phát `App.Helper.f(…)`, gọi một helper không tồn tại.)
    if cx.symbols.get(name).is_some_and(|s| s.ty == SymbolType::Func) {
        return ident(name);
    }
    if cx.event {
        // Chỉ method của view, `emit`, `__`/`text`.
        if name == "__" || name == "text" {
            return ns(&["App", "Helper", "text"]);
        }
        if cx.user_methods.contains(name) {
            return ns(&["this", "view", name]);
        }
        if name == "emit" {
            return ns(&["this", "view", "emit"]);
        }
        return match super::shortcuts::path(name) {
            Some(path) if cx.symbols.get(name).is_none() => ns(path),
            _ => ident(name),
        };
    }
    if name == "route" {
        // Cờ `absolute` của Laravel chỉ có ở server: router phía client luôn dùng origin hiện tại.
        args.truncate(2);
        return ns(&["App", "Router", "getURL"]);
    }
    if name == "href" || (name == "go" && cx.symbols.get(name).is_none()) {
        return ns(&["App", "Router", name]);
    }
    if JS_BUILTINS.contains(&name) {
        return ident(name);
    }
    if name == "emit" {
        return ns(&["this", "view", "emit"]);
    }
    // Hàm `import` của view: ở đây nó sẽ thành `App.Helper.f` không tồn tại. Đánh dấu để `view` từ chối biên dịch.
    if !matches!(name, "__" | "text") && !VIEW_FUNCS.contains(&name) && cx.symbols.get(name).is_some_and(|s| s.ty == SymbolType::Import) {
        return ident(&format!("{IMPORTED_CALL}{name}"));
    }
    let base = if VIEW_FUNCS.contains(&name) { "View" } else { "Helper" };
    ns(&["App", base, if name == "__" { "text" } else { name }])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::{parse_expr, parse_handler, print};

    fn js(src: &str, event: bool, methods: &[&str]) -> String {
        let table = SymbolTable::default();
        let user: HashSet<String> = methods.iter().map(|m| m.to_string()).collect();
        let cx = LowerCtx { symbols: &table, user_methods: &user, event, asset_prefix: "assets/" };
        let es = if event { parse_handler(src).unwrap() } else { vec![parse_expr(src).unwrap()] };
        es.iter().map(|e| print(&lower(e, &cx))).collect::<Vec<_>>().join("; ")
    }

    #[test]
    fn helpers_get_namespaces() {
        assert_eq!(js("text('a') + __('b')", false, &[]), "App.Helper.text('a') + App.Helper.text('b')");
        assert_eq!(js("count(xs) > 0", false, &[]), "App.Helper.count(xs) > 0");
        assert_eq!(js("emit('x')", false, &[]), "this.view.emit('x')");
        assert_eq!(js("Number(a) + Math.max(b, 1)", false, &[]), "Number(a) + Math.max(b, 1)");
    }

    #[test]
    fn view_functions_use_the_view_namespace() {
        // Không biểu thức nào trong corpus gọi hàm thuộc App.View, nên chỉ test này bảo vệ nhánh đó.
        assert_eq!(js("section('x')", false, &[]), "App.View.section('x')");
        assert_eq!(js("can('edit') && foo()", false, &[]), "App.View.can('edit') && App.Helper.foo()");
    }

    #[test]
    fn declared_local_functions_are_called_directly() {
        use crate::preprocessor::{Symbol, SymbolType};
        let mut table = SymbolTable::default();
        table.add("f", Symbol::new(SymbolType::Func, "@const"));
        let user = HashSet::new();
        let cx = LowerCtx { symbols: &table, user_methods: &user, event: false, asset_prefix: "a/" };
        let e = parse_expr("f(1) + g(2)").unwrap();
        assert_eq!(print(&lower(&e, &cx)), "f(1) + App.Helper.g(2)");
    }

    #[test]
    fn route_drops_server_only_absolute_flag() {
        assert_eq!(js("route('a.b', {id: x}, false)", false, &[]), "App.Router.getURL('a.b', {id: x})");
    }

    #[test]
    fn js_methods_and_empty_objects_stay_native() {
        // Quyết định 02/12: không đổi sang in_array/implode/count(); `{}` giữ là object.
        assert_eq!(js("['a'].includes(x)", false, &[]), "['a'].includes(x)");
        assert_eq!(js("xs.join(', ') + xs.length", false, &[]), "xs.join(', ') + xs.length");
        assert_eq!(js("f({})", false, &[]), "App.Helper.f({})");
    }

    #[test]
    fn handlers_only_resolve_view_methods() {
        assert_eq!(js("save(item); other('k')", true, &["save"]), "this.view.save(item); other('k')");
        assert_eq!(js("close($event)", true, &[]), "close(event)");
        assert_eq!(js("emit('a', $event)", true, &[]), "this.view.emit('a', event)");
    }

    #[test]
    fn shortcuts_work_in_handlers_and_expressions() {
        assert_eq!(js("setUrl(href('a', {id: x})); go('b'); trans('k')", true, &["setUrl"]), "this.view.setUrl(App.Router.href('a', {id: x})); App.Router.go('b'); App.Helper.trans('k')");
        // thân của `@let(f = () => go('b'))` hạ như biểu thức
        assert_eq!(js("go('b')", false, &[]), "App.Router.go('b')");
    }

    #[test]
    fn loop_and_event_renaming() {
        assert_eq!(js("loop.index + 1", false, &[]), "__loop.index + 1");
        assert_eq!(js("'loop'", false, &[]), "'loop'");
    }
}

/// Toán tử Jinja → dạng JS. `a ~ b` → `String(a) + String(b)`; `a // b` → `Math.floor(a / b)`; `a in b` → `b.includes(a)` (mảng/chuỗi literal)
/// hoặc `App.Helper.contains(b, a)` (kiểu chưa biết: mảng, chuỗi hay khoá của đối tượng — helper chạy ở client); `not in` là phủ định của `in`.
/// Lệch Python/Jinja ở rìa (có chủ đích): `none ~ 'x'` cho `nullx` thay vì `Nonex`.
fn lower_jinja_binary(op: BinaryOp, left: Box<Expr>, right: Box<Expr>) -> Expr {
    let call = |callee: Expr, args: Vec<Expr>| Expr::Call { callee: Box::new(callee), args, optional: false };
    let ident = |n: &str| Expr::Ident(n.to_string());
    let member = |o: Expr, n: &str| Expr::Member { obj: Box::new(o), name: n.to_string(), optional: false };
    match op {
        BinaryOp::Concat => Expr::Binary {
            op: BinaryOp::Add,
            left: Box::new(call(ident("String"), vec![*left])),
            right: Box::new(call(ident("String"), vec![*right])),
        },
        BinaryOp::FloorDiv => call(member(ident("Math"), "floor"), vec![Expr::Binary { op: BinaryOp::Div, left, right }]),
        BinaryOp::In | BinaryOp::NotIn => {
            let literal = matches!(&*right, Expr::Array(_) | Expr::Str(_));
            let test = if literal {
                call(member(*right, "includes"), vec![*left])
            } else {
                call(member(member(ident("App"), "Helper"), "contains"), vec![*right, *left])
            };
            if op == BinaryOp::NotIn { Expr::Unary { op: UnaryOp::Not, expr: Box::new(test) } } else { test }
        }
        other => Expr::Binary { op: other, left, right },
    }
}
