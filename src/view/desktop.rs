//! `native-build --emit=rust`: `.sao` + CSS → mã Rust gọi `saolanative` (app desktop Linux/Windows, widget thật).
//! Mọi giá trị của script là `serde_json::Value` (ngữ nghĩa JS ở `saola_native::js`) nên không phải suy kiểu như đích Swift/Kotlin.
//! Bộ cascade CSS dùng chung với các đích native khác; điều kiện theo dữ liệu (`[aria-selected]`, `:disabled`, `+`) thành `if`.
//! Thứ chưa hỗ trợ trả lỗi, không bỏ im lặng làm đổi hành vi.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::style::{AttrVal, Computed, ElemInfo, Scheme};
use super::swift::{SwiftOutput, native_parts, page};
use super::swift_style::{StyleNode, Styler};
use super::ts::{self, Func, Stmt};
use super::{AttrValue, Decl, Element, Node, View, ViewError, check_scope, parse_scripts, parse_view, strip_await, strip_cache};
use crate::expr::{BinaryOp, Expr, LogicalOp, ObjectEntry, ObjectKey, TemplatePart, UnaryOp, parse_expr};
use crate::source::SourceParts;

type R<T> = Result<T, ViewError>;

fn unsupported<T>(what: impl Into<String>) -> R<T> {
    Err(ViewError::Unsupported(what.into()))
}

/// Thuộc tính mà bộ dựng widget đọc; phần còn lại của CSS không có nghĩa với nó.
const PROPS: &[&str] = &[
    "display", "flex-direction", "flex-grow", "gap", "row-gap", "column-gap", "align-items", "text-align", "width", "height", "min-width",
    "min-height", "max-width", "color", "background-color", "opacity", "font-size", "font-weight", "font-style", "letter-spacing",
    "text-decoration-line", "text-transform", "box-shadow",
];

fn keeps(prop: &str) -> bool {
    PROPS.contains(&prop) || ["margin-", "padding-", "border-"].iter().any(|p| prop.starts_with(p))
}

/// Literal chuỗi Rust.
fn lit(s: &str) -> String {
    format!("{s:?}")
}

fn value(s: &str) -> String {
    format!("json!({})", lit(s))
}

/// Gộp khoảng trắng như HTML, giữ một dấu cách ở hai đầu nếu nguồn có.
fn squeeze(s: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in s.chars() {
        if c.is_ascii_whitespace() {
            space = true;
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    if space {
        out.push(' ');
    }
    out
}

/// Tên tệp/mô-đun Rust của một view (`modules.todos.index` → `modules_todos_index`).
pub fn module_name(rel: &str) -> String {
    let name: String = rel.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    if name.starts_with(|c: char| c.is_ascii_digit()) { format!("v_{name}") } else { name }
}

struct Gen {
    states: HashSet<String>,
    computed: HashSet<String>,
    setters: HashMap<String, String>,
    fns: HashMap<String, Vec<ts::Param>>,
    /// biến cục bộ (tham số, `const`, biến lặp) — trong mã sinh ra có tiền tố `v_`
    locals: Vec<String>,
    /// biến giữ `App.API.getHttpService()` hay `App.Http`
    http: HashSet<String>,
    /// lời gọi có thể lỗi được lan bằng `?` (trong hàm của script và handler), ngoài đó lấy `Null`
    fallible: bool,
}

impl Gen {
    fn ident(&self, name: &str) -> R<String> {
        Ok(if self.locals.iter().any(|l| l == name) {
            format!("v_{name}.clone()")
        } else if self.states.contains(name) {
            format!("ctx.get({})", lit(name))
        } else if self.computed.contains(name) {
            format!("c_{name}(ctx)")
        } else if name == "undefined" {
            "Value::Null".into()
        } else {
            return unsupported(format!("tên `{name}` không khai báo trong view"));
        })
    }

    fn list(&mut self, items: &[Expr]) -> R<String> {
        Ok(items.iter().map(|e| self.expr(e)).collect::<R<Vec<_>>>()?.join(", "))
    }

    fn arg(&mut self, args: &[Expr], i: usize) -> R<String> {
        match args.get(i) {
            Some(a) => self.expr(a),
            None => Ok("Value::Null".into()),
        }
    }

    fn fail(&self, call: String) -> String {
        if self.fallible { format!("{call}?") } else { format!("{call}.unwrap_or_default()") }
    }

    fn is_http(&self, e: &Expr) -> bool {
        match e {
            Expr::Ident(n) => self.http.contains(n),
            Expr::Call { callee, .. } => path(callee).as_deref() == Some("App.API.getHttpService"),
            Expr::Member { .. } => path(e).as_deref() == Some("App.Http"),
            Expr::Paren(x) | Expr::Cast { expr: x, .. } => self.is_http(x),
            _ => false,
        }
    }

    /// Biểu thức JS → biểu thức Rust kiểu `Value`.
    fn expr(&mut self, e: &Expr) -> R<String> {
        Ok(match e {
            Expr::Null => "Value::Null".into(),
            Expr::Bool(b) => format!("json!({b})"),
            Expr::Num(n) => format!("json!({n})"),
            Expr::Str(s) => value(s),
            Expr::Template(parts) => {
                let mut out = Vec::new();
                for p in parts {
                    out.push(match p {
                        TemplatePart::Text(t) => value(t),
                        TemplatePart::Expr(x) => self.expr(x)?,
                    });
                }
                format!("js::concat(&[{}])", out.join(", "))
            }
            Expr::Ident(n) => self.ident(n)?,
            Expr::Member { obj, name, .. } => format!("js::get(&{}, {})", self.expr(obj)?, lit(name)),
            Expr::Index { obj, key, .. } => format!("js::at(&{}, &{})", self.expr(obj)?, self.expr(key)?),
            Expr::Paren(x) | Expr::Cast { expr: x, .. } => self.expr(x)?,
            Expr::Unary { op, expr } => {
                let x = self.expr(expr)?;
                match op {
                    UnaryOp::Not => format!("json!(!js::truthy(&{x}))"),
                    UnaryOp::Neg => format!("js::number(-js::num(&{x}))"),
                    UnaryOp::Plus => format!("js::number(js::num(&{x}))"),
                }
            }
            Expr::Binary { op, left, right } => {
                let (a, b) = (self.expr(left)?, self.expr(right)?);
                let math = |op: &str| format!("js::number(js::num(&{a}) {op} js::num(&{b}))");
                match op {
                    BinaryOp::Add => format!("js::add(&{a}, &{b})"),
                    BinaryOp::Sub => math("-"),
                    BinaryOp::Mul => math("*"),
                    BinaryOp::Div => math("/"),
                    BinaryOp::Mod => math("%"),
                    BinaryOp::Lt => format!("json!(js::less(&{a}, &{b}))"),
                    BinaryOp::Gt => format!("json!(js::less(&{b}, &{a}))"),
                    BinaryOp::Le => format!("json!(!js::less(&{b}, &{a}))"),
                    BinaryOp::Ge => format!("json!(!js::less(&{a}, &{b}))"),
                    BinaryOp::Eq | BinaryOp::LooseEq => format!("json!(js::eq(&{a}, &{b}))"),
                    BinaryOp::Ne | BinaryOp::LooseNe => format!("json!(!js::eq(&{a}, &{b}))"),
                    BinaryOp::Concat => format!("js::concat(&[{a}, {b}])"),
                    _ => return unsupported("toán tử chưa hỗ trợ"),
                }
            }
            Expr::Logical { op, left, right } => {
                let (a, b) = (self.expr(left)?, self.expr(right)?);
                match op {
                    LogicalOp::And => format!("{{ let a = {a}; if js::truthy(&a) {{ {b} }} else {{ a }} }}"),
                    LogicalOp::Or => format!("{{ let a = {a}; if js::truthy(&a) {{ a }} else {{ {b} }} }}"),
                    LogicalOp::Nullish => format!("{{ let a = {a}; if a.is_null() {{ {b} }} else {{ a }} }}"),
                }
            }
            Expr::Ternary { cond, then, otherwise } => {
                let (c, a, b) = (self.expr(cond)?, self.expr(then)?, self.expr(otherwise)?);
                format!("(if js::truthy(&{c}) {{ {a} }} else {{ {b} }})")
            }
            Expr::Array(items) => format!("Value::Array(vec![{}])", self.list(items)?),
            Expr::Object(entries) => {
                let mut pairs = Vec::new();
                for entry in entries {
                    let (key, v) = match entry {
                        ObjectEntry::Pair(ObjectKey::Ident(k) | ObjectKey::Str(k) | ObjectKey::Num(k), v) => (format!("{}.to_string()", lit(k)), self.expr(v)?),
                        ObjectEntry::Pair(ObjectKey::Computed(k), v) => (format!("js::text(&{})", self.expr(k)?), self.expr(v)?),
                        ObjectEntry::Flag(Expr::Ident(k)) => (format!("{}.to_string()", lit(k)), self.ident(k)?),
                        ObjectEntry::Flag(_) => return unsupported("mục object không có khoá"),
                    };
                    pairs.push(format!("({key}, {v})"));
                }
                format!("js::object(vec![{}])", pairs.join(", "))
            }
            Expr::Assign { target, value } => {
                let v = self.expr(value)?;
                match &**target {
                    Expr::Ident(n) if self.locals.iter().any(|l| l == n) => format!("{{ v_{n} = {v}; Value::Null }}"),
                    Expr::Ident(n) if self.states.contains(n) => format!("{{ let v = {v}; ctx.set({}, v); Value::Null }}", lit(n)),
                    _ => return unsupported("chỉ gán được cho state hoặc biến cục bộ"),
                }
            }
            Expr::Call { callee, args, .. } => self.call(callee, args)?,
            Expr::Arrow { .. } | Expr::Block(_) => return unsupported("hàm mũi tên chỉ dùng làm callback của filter/map/find/some/every"),
        })
    }

    fn call(&mut self, callee: &Expr, args: &[Expr]) -> R<String> {
        if let Expr::Ident(name) = callee {
            if name == ts::AWAIT {
                return self.arg(args, 0); // lời gọi bên trong đã chặn tới khi xong
            }
            if let Some(state) = self.setters.get(name).cloned() {
                let v = match args.first() {
                    Some(Expr::Arrow { params, body }) if params.len() == 1 => {
                        self.locals.push(params[0].clone());
                        let body = self.expr(body);
                        self.locals.pop();
                        format!("{{ let v_{} = ctx.get({}); {} }}", params[0], lit(&state), body?)
                    }
                    _ => self.arg(args, 0)?,
                };
                return Ok(format!("{{ let v = {v}; ctx.set({}, v); Value::Null }}", lit(&state)));
            }
            if let Some(params) = self.fns.get(name) {
                let count = params.len();
                let mut passed = Vec::new();
                for i in 0..count {
                    passed.push(self.arg(args, i)?);
                }
                // đối số tính trước khi vào hàm: chúng cũng có thể mượn `ctx`
                let lets: String = passed.iter().enumerate().map(|(i, v)| format!("let a{i} = {v}; ")).collect();
                let names: String = (0..count).map(|i| format!(", a{i}")).collect();
                let call = self.fail(format!("f_{name}(ctx{names})"));
                return Ok(if count == 0 { call } else { format!("{{ {lets}{call} }}") });
            }
            return match name.as_str() {
                "href" | "route" => Ok(format!("ctx.href(&{}, &{})", self.arg(args, 0)?, self.arg(args, 1)?)),
                "go" => Ok(format!("{{ ctx.navigate(&{}); Value::Null }}", self.arg(args, 0)?)),
                "String" => Ok(format!("json!(js::text(&{}))", self.arg(args, 0)?)),
                "Number" => Ok(format!("js::number(js::num(&{}))", self.arg(args, 0)?)),
                "Boolean" => Ok(format!("json!(js::truthy(&{}))", self.arg(args, 0)?)),
                _ => unsupported(format!("hàm `{name}` chưa có trên desktop")),
            };
        }
        let Expr::Member { obj, name, .. } = callee else { return unsupported("lời gọi này chưa hỗ trợ") };
        match path(callee).as_deref() {
            Some("App.Router.href") => return Ok(format!("ctx.href(&{}, &{})", self.arg(args, 0)?, self.arg(args, 1)?)),
            Some("App.Router.go" | "App.Router.push" | "App.Router.replace" | "App.Router.navigate") => {
                return Ok(format!("{{ ctx.navigate(&{}); Value::Null }}", self.arg(args, 0)?));
            }
            Some("App.Auth.user") => return Ok("ctx.auth_user()".into()),
            Some("App.Auth.restore") => return Ok(self.fail("ctx.auth_restore()".into())),
            Some("App.Auth.signIn") => {
                let (a, b) = (self.arg(args, 0)?, self.arg(args, 1)?);
                return Ok(self.fail(format!("ctx.auth_sign_in(&{a}, &{b})")));
            }
            Some("App.Auth.signOut") => return Ok(self.fail("ctx.auth_sign_out()".into())),
            Some(p) if p.starts_with("App.Native.") => {
                let passed = (0..args.len()).map(|i| self.arg(args, i)).collect::<R<Vec<_>>>()?;
                return Ok(self.fail(format!("ctx.native({}, vec![{}])", lit(name), passed.join(", "))));
            }
            _ => {}
        }
        if self.is_http(obj) {
            return match name.as_str() {
                "get" | "delete" => {
                    let url = self.arg(args, 0)?;
                    Ok(self.fail(format!("ctx.request(&{}, &{url}, &Value::Null)", value(&name.to_uppercase()))))
                }
                "post" | "put" | "patch" => {
                    let (url, body) = (self.arg(args, 0)?, self.arg(args, 1)?);
                    Ok(self.fail(format!("ctx.request(&{}, &{url}, &{body})", value(&name.to_uppercase()))))
                }
                "request" => {
                    let (m, url, body) = (self.arg(args, 0)?, self.arg(args, 1)?, self.arg(args, 2)?);
                    Ok(self.fail(format!("ctx.request(&{m}, &{url}, &{body})")))
                }
                "listen" => {
                    let url = self.arg(args, 0)?;
                    let show = self.callback(args.get(1))?;
                    Ok(format!("{{ ctx.listen(&{url}, {show}); Value::Null }}"))
                }
                _ => unsupported(format!("HttpService.{name} chưa hỗ trợ")),
            };
        }
        let target = self.expr(obj)?;
        let helper = match name.as_str() {
            "trim" => Some("trim"),
            "toLowerCase" => Some("lower"),
            "toUpperCase" => Some("upper"),
            _ => None,
        };
        if let Some(helper) = helper {
            return Ok(format!("js::{helper}(&{target})"));
        }
        match name.as_str() {
            "includes" | "join" => Ok(format!("js::{name}(&{target}, &{})", self.arg(args, 0)?)),
            "filter" | "map" | "find" | "some" | "every" => {
                let Some(Expr::Arrow { params, body }) = args.first() else { return unsupported(format!(".{name} cần hàm mũi tên")) };
                if params.len() != 1 {
                    return unsupported(format!("callback của .{name} chỉ nhận một tham số"));
                }
                let outer = std::mem::replace(&mut self.fallible, false);
                self.locals.push(params[0].clone());
                let body = self.expr(body);
                self.locals.pop();
                self.fallible = outer;
                Ok(format!("js::{name}(&{target}, |v_{}| {})", params[0], body?))
            }
            _ => unsupported(format!("phương thức .{name}() chưa hỗ trợ")),
        }
    }

    /// Callback `(data) => …` của `listen`: tên hàm của script hoặc hàm mũi tên gọi nó.
    fn callback(&mut self, e: Option<&Expr>) -> R<String> {
        match e {
            Some(Expr::Ident(name)) if self.fns.contains_key(name) => {
                let data = if self.fns[name].is_empty() { "" } else { ", data" };
                Ok(format!("|ctx, data| saola_native::report(f_{name}(ctx{data}))"))
            }
            _ => unsupported("listen cần tên một hàm của script"),
        }
    }

    fn stmts(&mut self, body: &[Stmt], in_try: bool) -> R<String> {
        let mark = self.locals.len();
        let mut out = String::new();
        for s in body {
            out.push_str(&self.stmt(s, in_try)?);
        }
        self.locals.truncate(mark);
        Ok(out)
    }

    fn stmt(&mut self, s: &Stmt, in_try: bool) -> R<String> {
        Ok(match s {
            Stmt::Let { name, init, .. } => {
                if init.as_ref().is_some_and(|i| self.is_http(i)) {
                    self.http.insert(name.clone());
                    return Ok(String::new());
                }
                let v = match init {
                    Some(i) => self.expr(i)?,
                    None => "Value::Null".into(),
                };
                self.locals.push(name.clone());
                format!("let mut v_{name} = {v};\n")
            }
            Stmt::Expr(e) => format!("let _ = {};\n", self.expr(e)?),
            Stmt::If { cond, then, otherwise } => {
                let c = self.expr(cond)?;
                let a = self.stmts(then, in_try)?;
                let b = self.stmts(otherwise, in_try)?;
                let other = if b.is_empty() { String::new() } else { format!(" else {{\n{b}}}") };
                format!("if js::truthy(&{c}) {{\n{a}}}{other}\n")
            }
            Stmt::Return(v) => {
                let v = match v {
                    Some(v) => self.expr(v)?,
                    None => "Value::Null".into(),
                };
                if in_try { format!("return Ok(Some({v}));\n") } else { format!("return Ok({v});\n") }
            }
            Stmt::Try { body, catch_name, handler } => {
                let body = self.stmts(body, true)?;
                let mark = self.locals.len();
                let bind = match catch_name {
                    Some(n) => {
                        self.locals.push(n.clone());
                        format!("v_{n}")
                    }
                    None => "_".into(),
                };
                let handler = self.stmts(handler, in_try)?;
                self.locals.truncate(mark);
                let ret = if in_try { "return Ok(Some(v))" } else { "return Ok(v)" };
                format!(
                    "match (|| -> Result<Option<Value>, Value> {{\n{body}Ok(None)\n}})() {{\nOk(Some(v)) => {ret},\nOk(None) => {{}}\nErr({bind}) => {{\n{handler}}}\n}}\n"
                )
            }
            Stmt::While { .. } | Stmt::Break | Stmt::Continue => return unsupported("`while`/`for` chưa hỗ trợ trên desktop"),
            Stmt::ForOf { name, iter, body } => {
                let iter = self.expr(iter)?;
                self.locals.push(name.clone());
                let body = self.stmts(body, in_try);
                self.locals.pop();
                format!("for mut v_{name} in js::array(&{iter}) {{\n{}}}\n", body?)
            }
        })
    }

    fn method(&mut self, f: &Func) -> R<String> {
        let Some(body) = &f.body else { return unsupported("`declare function` (cài tay) chưa hỗ trợ trên desktop") };
        self.locals.clear();
        self.fallible = true;
        let mut head = String::new();
        let mut args = String::new();
        for p in &f.params {
            args.push_str(&format!(", mut v_{}: Value", p.name));
            if let Some(d) = &p.default {
                let d = self.expr(d)?;
                head.push_str(&format!("if v_{0}.is_null() {{ v_{0} = {d}; }}\n", p.name));
            }
            self.locals.push(p.name.clone());
        }
        let body = self.stmts(body, false)?;
        self.locals.clear();
        Ok(format!("fn f_{}(ctx: &Ctx{args}) -> Result<Value, Value> {{\n{head}{body}Ok(Value::Null)\n}}\n", f.name))
    }
}

/// `a.b.c` nếu biểu thức chỉ gồm định danh và truy cập thành viên.
fn path(e: &Expr) -> Option<String> {
    match e {
        Expr::Ident(n) => Some(n.clone()),
        Expr::Member { obj, name, .. } => Some(format!("{}.{name}", path(obj)?)),
        _ => None,
    }
}

// ───────────── view → cây `Node` ─────────────

/// Vị trí của một nút giữa các anh em.
#[derive(Clone, Default)]
struct Sib {
    idx: usize,
    total: usize,
    prev: Option<Rc<ElemInfo>>,
    repeat: bool,
}

struct Emit<'a> {
    gen_: Gen,
    sty: &'a Styler,
    stack: Vec<StyleNode>,
    next_key: usize,
    warnings: Vec<String>,
    /// `@submit` của `<form>` bao ngoài, gắn vào nút `type="submit"` bên trong.
    /// ponytail: Enter trong ô nhập chưa gửi form; cần `on_submit` ở runtime.
    submit: Option<String>,
}

impl Emit<'_> {
    fn key(&mut self, row: bool) -> String {
        self.next_key += 1;
        if row { format!("format!(\"{}:{{}}\", row_key)", self.next_key) } else { lit(&self.next_key.to_string()) }
    }

    /// Lệnh `n.style…` cho phần CSS của riêng phần tử (GTK tự kế thừa màu/chữ).
    fn style(&self, node: &StyleNode) -> String {
        let own = Computed { own: node.comp.own.clone(), parent: None };
        let mut out = String::new();
        for prop in node.comp.own.keys().filter(|p| keeps(p)) {
            let resolve = |scheme| -> Vec<(Vec<String>, String)> {
                own.layers(prop, scheme)
                    .into_iter()
                    .filter_map(|(c, v)| node.comp.resolve_vars(&v, scheme).map(|v| (c, v.trim().to_string())))
                    .collect()
            };
            let (light, dark) = (resolve(Scheme::Light), resolve(Scheme::Dark));
            let set = |method: &str, conds: &[String], v: &str| {
                let line = format!("n.style.{method}({}, {});\n", lit(prop), lit(v));
                if conds.is_empty() { line } else { format!("if {} {{ {line}}}\n", conds.join(" && ")) }
            };
            if light == dark {
                light.iter().for_each(|(c, v)| out.push_str(&set("set", c, v)));
            } else {
                light.iter().for_each(|(c, v)| out.push_str(&set("light", c, v)));
                dark.iter().for_each(|(c, v)| out.push_str(&set("dark", c, v)));
            }
        }
        out
    }

    /// `::before`/`::after`.
    fn pseudo(&mut self, node: &StyleNode, which: &str) -> R<String> {
        let Some(p) = self.sty.pseudo(&self.stack, node, which) else { return Ok(String::new()) };
        let layers = p.comp.layers("content", Scheme::Light);
        let Some((_, content)) = layers.last() else { return Ok(String::new()) };
        let content = content.trim();
        if content == "none" {
            return Ok(String::new());
        }
        let text = content.trim_matches(|c| c == '"' || c == '\'');
        let text = if text.is_empty() { String::new() } else { format!("n.text = Some({}.to_string());\n", lit(text)) };
        let style = self.style(&p);
        let push = format!("out.push({{\nlet mut n = Node::new(\"span\", {});\n{text}{style}n\n}});\n", lit(which));
        // chỉ có `content` khi điều kiện đúng thì phần tử ảo cũng vậy
        Ok(match layers.iter().all(|(c, _)| !c.is_empty()) {
            true => format!("if {} {{\n{push}}}\n", layers.iter().map(|(c, _)| format!("({})", c.join(" && "))).collect::<Vec<_>>().join(" || ")),
            false => push,
        })
    }

    /// Nội dung chỉ gồm chữ và `{{ }}` → một chuỗi.
    fn inline_text(&mut self, nodes: &[&Node]) -> R<Option<String>> {
        let mut parts: Vec<(bool, String)> = Vec::new();
        for n in nodes {
            match n {
                // một đoạn chữ của nguồn có thể tới thành nhiều nút: gộp lại rồi mới dồn khoảng trắng
                Node::Text(t) => match parts.last_mut() {
                    Some((false, s)) => s.push_str(t),
                    _ => parts.push((false, t.clone())),
                },
                Node::Echo { expr, .. } => parts.push((true, self.gen_.expr(expr)?)),
                _ => return Ok(None),
            }
        }
        for (code, s) in &mut parts {
            if !*code {
                *s = squeeze(s);
            }
        }
        if let Some((false, s)) = parts.first_mut() {
            *s = s.trim_start().to_string();
        }
        if let Some((false, s)) = parts.last_mut() {
            *s = s.trim_end().to_string();
        }
        parts.retain(|(code, s)| *code || !s.is_empty());
        Ok(match parts.as_slice() {
            [] => None,
            [(false, s)] => Some(format!("{}.to_string()", lit(s))),
            _ => {
                let all: Vec<String> = parts.into_iter().map(|(code, s)| if code { s } else { value(&s) }).collect();
                Some(format!("js::text(&js::concat(&[{}])).trim().to_string()", all.join(", ")))
            }
        })
    }

    /// Danh sách nút con → các lệnh `out.push(…)`. `row`: đang ở thân `#foreach` (khoá theo dòng).
    fn nodes(&mut self, nodes: &[Node], row: bool) -> R<String> {
        let total = nodes.iter().filter(|n| matches!(n, Node::Element(_))).count();
        let mut sib = Sib { idx: 0, total, prev: None, repeat: row };
        let mut out = String::new();
        let mut i = 0;
        while i < nodes.len() {
            // chữ nằm lẫn giữa các phần tử: mỗi đoạn liền nhau thành một nút chữ
            let run: Vec<&Node> = nodes[i..].iter().take_while(|n| matches!(n, Node::Text(_) | Node::Echo { .. })).collect();
            if !run.is_empty() {
                i += run.len();
                if let Some(text) = self.inline_text(&run)? {
                    let key = self.key(row);
                    out.push_str(&format!("out.push({{\nlet mut n = Node::new(\"#text\", {key});\nn.text = Some({text});\nn\n}});\n"));
                }
                continue;
            }
            let node = &nodes[i];
            i += 1;
            match node {
                Node::Element(el) => {
                    let (code, info) = self.element(el, &sib, row)?;
                    out.push_str(&code);
                    sib.idx += 1;
                    sib.prev = Some(info);
                }
                Node::If(block) => {
                    let subject = match &block.switch {
                        Some(s) => Some(self.gen_.expr(s)?),
                        None => None,
                    };
                    let mut chain = String::new();
                    for (n, (cond, children)) in block.branches.iter().enumerate() {
                        let head = match cond {
                            Some(c) => {
                                let c = self.gen_.expr(c)?;
                                let test = if subject.is_some() { format!("js::eq(&subject, &{c})") } else { format!("js::truthy(&{c})") };
                                format!("{}if {test} ", if n == 0 { "" } else { " else " })
                            }
                            None if n == 0 => String::new(),
                            None => " else ".into(),
                        };
                        chain.push_str(&format!("{head}{{\n{}}}", self.nodes(children, row)?));
                    }
                    match subject {
                        Some(s) => out.push_str(&format!("{{\nlet subject = {s};\n{chain}\n}}\n")),
                        None => out.push_str(&format!("{chain}\n")),
                    }
                }
                Node::Foreach(each) => {
                    if each.count.is_some() {
                        return unsupported("@for đếm chưa hỗ trợ trên desktop");
                    }
                    let source = self.gen_.expr(&each.source)?;
                    self.gen_.locals.push(each.item.clone());
                    let key = match &each.key {
                        Some(k) => format!("js::text(&{})", self.gen_.expr(k)?),
                        None => "index.to_string()".into(),
                    };
                    let body = self.nodes(&each.children, true);
                    self.gen_.locals.pop();
                    out.push_str(&format!(
                        "{{\nlet items = js::array(&{source});\nlet count = items.len() as i64;\nfor (index, v_{item}) in items.into_iter().enumerate() {{\nlet index = index as i64;\nlet row_key = {key};\n{}}}\n}}\n",
                        body?,
                        item = each.item,
                    ));
                }
                Node::Block { children, .. } => out.push_str(&self.nodes(children, row)?),
                Node::Section { .. } | Node::CaseMark(..) => {}
                Node::Include(inc) if matches!(&inc.path, Expr::Str(v) if super::uilib::by_view(v).is_some()) => {
                    let Expr::Str(v) = &inc.path else { unreachable!() };
                    let (_, c) = super::uilib::by_view(v).unwrap();
                    return unsupported(format!("<{}> ({}::{}) trên desktop: emitter desktop chưa có @include, và hàm render của {} chưa thống nhất chữ ký", c.name, c.library, c.path, c.rust));
                }
                _ => return unsupported("chỉ thị này (@include, @children, @useBlock…) chưa hỗ trợ trên desktop"),
            }
        }
        Ok(out)
    }

    fn element(&mut self, el: &Element, sib: &Sib, row: bool) -> R<(String, Rc<ElemInfo>)> {
        let tag = el.tag.to_ascii_lowercase();
        if matches!(tag.as_str(), "select" | "textarea" | "table" | "video" | "iframe" | "svg" | "canvas") || el.tag.starts_with(char::is_uppercase) {
            return unsupported(format!("<{}> chưa hỗ trợ trên desktop", el.tag));
        }
        let mut info = ElemInfo {
            tag: tag.clone(),
            classes: el.classes.iter().map(|c| (c.clone(), None)).collect(),
            idx: sib.idx,
            total: sib.total,
            repeat: sib.repeat.then(|| ("index".to_string(), "count".to_string())),
            prev: sib.prev.clone(),
            ..Default::default()
        };
        if !el.dynamic_classes.is_empty() {
            self.warnings.push(format!("<{tag}>: class=\"{{{{ }}}}\" không áp được CSS trên native (dùng @class)"));
        }
        for item in &el.class_items {
            let cond = match &item.cond {
                Some(c) => Some(format!("js::truthy(&{})", self.gen_.expr(c)?)),
                None => None,
            };
            info.classes.push((item.name.clone(), cond));
        }
        let (mut input_type, mut placeholder, mut src) = (String::new(), None, None);
        for a in &el.attrs {
            let val = match &a.value {
                AttrValue::True => AttrVal::Static(String::new()),
                AttrValue::Static(s) => AttrVal::Static(s.clone()),
                AttrValue::Binding(t) => {
                    let code = self.gen_.expr(&Expr::Template(t.parts.clone()))?;
                    AttrVal::Dyn(format!("js::text(&{code})"))
                }
            };
            match (a.name.as_str(), &val) {
                ("id", AttrVal::Static(s)) => info.id = Some(s.clone()),
                ("type", AttrVal::Static(s)) => input_type = s.clone(),
                ("placeholder", AttrVal::Static(s)) => placeholder = Some(format!("{}.to_string()", lit(s))),
                ("placeholder", AttrVal::Dyn(code)) => placeholder = Some(code.clone()),
                ("src", AttrVal::Static(s)) if tag == "img" => src = Some(format!("{}.to_string()", lit(s))),
                ("src", AttrVal::Dyn(code)) if tag == "img" => src = Some(code.clone()),
                _ => {}
            }
            info.attrs.push((a.name.clone(), val));
        }
        if matches!(input_type.as_str(), "checkbox" | "radio" | "file" | "range" | "date" | "color") {
            return unsupported(format!("<input type={input_type}> chưa hỗ trợ trên desktop"));
        }
        let mut extra = String::new();
        for p in &el.props {
            let code = self.gen_.expr(&p.expr)?;
            if p.name == "disabled" {
                info.disabled = Some(format!("js::truthy(&{code})"));
                extra.push_str(&format!("n.disabled = js::truthy(&{code});\n"));
            } else {
                return unsupported(format!("@{} chưa hỗ trợ trên desktop", p.name));
            }
        }
        let outer_submit = self.submit.clone();
        let mut clicked = false;
        for ev in &el.events {
            let form = match ev.name.as_str() {
                "click" if tag == "button" || tag == "a" => false,
                "submit" if tag == "form" => true,
                other => return unsupported(format!("@{other} trên <{tag}> chưa hỗ trợ trên desktop")),
            };
            let outer = std::mem::replace(&mut self.gen_.fallible, true);
            let mut body = String::new();
            for e in &ev.handler {
                let e = match e {
                    Expr::Ident(n) if self.gen_.fns.contains_key(n) => Expr::Call { callee: Box::new(e.clone()), args: vec![], optional: false },
                    other => other.clone(),
                };
                body.push_str(&format!("let _ = {};\n", self.gen_.expr(&e)?));
            }
            self.gen_.fallible = outer;
            let captured: String = self.gen_.locals.iter().map(|l| format!("let v_{l} = v_{l}.clone();\n")).collect();
            let handler = format!(
                "Some({{\n{captured}std::sync::Arc::new(move |ctx: &Ctx| saola_native::report((|| -> Result<Value, Value> {{\n{body}Ok(Value::Null)\n}})()))\n}})"
            );
            if form {
                self.submit = Some(handler);
            } else {
                clicked = true;
                extra.push_str(&format!("n.on_click = {handler};\n"));
            }
        }
        if !clicked && tag == "button" && input_type == "submit" {
            if let Some(handler) = &self.submit {
                extra.push_str(&format!("n.on_click = {handler};\n"));
            }
        }
        if let Some(name) = &el.bind {
            if !self.gen_.states.contains(name) {
                return unsupported(format!("@bind({name}) cần một @state"));
            }
            extra.push_str(&format!("n.bind = Some({0});\nn.value = js::text(&ctx.get({0}));\n", lit(name)));
        }
        if input_type == "password" {
            extra.push_str("n.password = true;\n");
        }
        if let Some(p) = placeholder {
            extra.push_str(&format!("n.placeholder = {p};\n"));
        }
        if let Some(p) = src {
            extra.push_str(&format!("n.value = {p};\n"));
        }

        let node = self.sty.node(&self.stack, info);
        let style = self.style(&node);
        let before = self.pseudo(&node, "before")?;
        let after = self.pseudo(&node, "after")?;
        let children: Vec<&Node> = el.children.iter().collect();
        // chữ thuần thì là thuộc tính của chính phần tử (nhãn, nút)
        let text = self.inline_text(&children)?;
        let info = node.info.clone();
        self.stack.push(node);
        let mut inner = Ok(String::new());
        if text.is_none() {
            inner = self.nodes(&el.children, false);
        }
        self.stack.pop();
        self.submit = outer_submit;
        let key = self.key(row);
        let text = text.map(|t| format!("n.text = Some({t});\n")).unwrap_or_default();
        // phần tử chữ có `::before`: chữ phải đứng sau phần tử ảo — bộ dựng tự đặt `n.text` sau các con
        let inner = format!("{before}{}{after}", inner?);
        let children = if inner.is_empty() { String::new() } else { format!("n.children = {{\nlet mut out = Vec::new();\n{inner}out\n}};\n") };
        Ok((format!("out.push({{\nlet mut n = Node::new({}, {key});\n{style}{extra}{text}{children}n\n}});\n", lit(&tag)), info))
    }
}

/// Thụt lề theo ngoặc cho mã sinh ra dễ đọc (không đổi nghĩa; dòng trong chuỗi đã được `{:?}` thoát).
fn indent(code: &str) -> String {
    let mut depth = 0usize;
    let mut out = String::new();
    for line in code.lines() {
        let line = line.trim();
        let (mut open, mut close, mut quoted, mut escaped, mut leading) = (0usize, 0usize, false, false, true);
        let mut lead = 0usize;
        for c in line.chars() {
            if quoted {
                match c {
                    _ if escaped => escaped = false,
                    '\\' => escaped = true,
                    '"' => quoted = false,
                    _ => {}
                }
                continue;
            }
            match c {
                '"' => quoted = true,
                '{' | '(' | '[' => open += 1,
                '}' | ')' | ']' => {
                    close += 1;
                    if leading {
                        lead += 1;
                    }
                }
                _ => {}
            }
            leading &= matches!(c, '}' | ')' | ']');
        }
        if !line.is_empty() {
            out.push_str(&"    ".repeat(depth.saturating_sub(lead)));
        }
        out.push_str(line);
        out.push('\n');
        depth = (depth + open).saturating_sub(close);
    }
    out
}

/// Một tệp `.sao` → một mô-đun Rust có `pub fn screen() -> Screen`.
pub fn compile_desktop(parts: &SourceParts, source: &str, load: Option<&dyn Fn(&str) -> Option<View>>, css: &[&str]) -> R<SwiftOutput> {
    let (parts, decls, uses_auth) = native_parts(parts)?;
    check_scope(&parts)?;
    let script = parse_scripts(&parts.cleaned_content)?;
    let funcs = ts::parse_script(&script.setup_content.join("\n\n")).map_err(|e| ViewError::Unsupported(format!("<script setup>: {e}")))?;
    let (blade, _) = strip_cache(&parts.blade)?;
    let (blade, _) = strip_await(&blade);
    let view = parse_view(&blade)?;
    let mut warnings = Vec::new();
    let (nodes, title) = page(view, &module_name(source), load, &mut warnings)?;

    let mut gen_ = Gen {
        states: HashSet::new(),
        computed: HashSet::new(),
        setters: HashMap::new(),
        fns: funcs.iter().map(|f| (f.name.clone(), f.params.clone())).collect(),
        locals: Vec::new(),
        http: HashSet::new(),
        fallible: false,
    };
    // (tên, biểu thức) theo thứ tự khai báo
    let mut states: Vec<(String, Option<String>)> = Vec::new();
    let mut computed: Vec<(String, String)> = Vec::new();
    for d in &decls {
        match d {
            Decl::Data(vars) => states.extend(vars.iter().map(|v| (v.name.clone(), v.default.clone()))),
            Decl::State(list) => {
                for s in list {
                    states.push((s.name.clone(), Some(s.initial.clone())));
                    let setter = s.setter.clone().unwrap_or_else(|| {
                        let mut c = s.name.chars();
                        format!("set{}{}", c.next().map(|f| f.to_ascii_uppercase()).unwrap_or('_'), c.as_str())
                    });
                    gen_.setters.insert(setter, s.name.clone());
                }
            }
            Decl::Computed(list) => computed.extend(list.iter().map(|c| (c.name.clone(), c.value.clone()))),
            Decl::Plain { name, value, .. } => computed.push((name.clone(), value.clone())),
        }
    }
    gen_.states = states.iter().map(|(n, _)| n.clone()).collect();
    gen_.computed = computed.iter().map(|(n, _)| n.clone()).collect();
    if uses_auth && !gen_.computed.contains("__auth__") {
        return unsupported("@useAuth không dựng được `__auth__`");
    }
    let parse = |src: &str| parse_expr(src).map_err(|e| ViewError::Unsupported(format!("biểu thức `{src}`: {e:?}")));

    let mut init = String::new();
    for (name, initial) in &states {
        let v = match initial {
            Some(src) => gen_.expr(&parse(src)?)?,
            None => "Value::Null".into(),
        };
        init.push_str(&format!("ctx.set({}, {v});\n", lit(name)));
    }
    let mut derived = String::new();
    for (name, src) in &computed {
        let v = gen_.expr(&parse(src)?)?;
        derived.push_str(&format!("fn c_{name}(ctx: &Ctx) -> Value {{\n{v}\n}}\n"));
    }
    let mut methods = String::new();
    for f in &funcs {
        methods.push_str(&gen_.method(f).map_err(|e| match e {
            ViewError::Unsupported(m) => ViewError::Unsupported(format!("hàm `{}`: {m}", f.name)),
            other => other,
        })?);
    }
    gen_.fallible = false;
    gen_.locals.clear();

    let mut all_css = css.to_vec();
    if !parts.style.trim().is_empty() {
        all_css.push(&parts.style);
    }
    // một thân cho mỗi khoảng bề rộng; khoảng nào ra mã y hệt khoảng trước thì gộp
    let mut layouts: Vec<(f64, String)> = Vec::new();
    for width in Styler::widths(&all_css) {
        let styler = Styler::at(&all_css, width);
        let mut em = Emit { gen_, sty: &styler, stack: styler.roots(), next_key: 0, warnings, submit: None };
        // `html` rồi `body` cùng nằm trên nút gốc
        let root_style = format!("{}{}", em.style(&em.stack[0]), em.style(&em.stack[1]));
        let body = em.nodes(&nodes, false)?;
        (gen_, warnings) = (em.gen_, em.warnings);
        warnings.extend(styler.warns.take());
        let layout = format!("let mut n = Node::new(\"body\", \"body\");\n{root_style}n.children = {{\nlet mut out = Vec::new();\n{body}out\n}};\nn\n");
        if layouts.last().is_none_or(|(_, last)| *last != layout) {
            layouts.push((width, layout));
        }
    }
    warnings.sort();
    warnings.dedup();
    let render = match layouts.as_slice() {
        [(_, only)] => format!("fn render(ctx: &Ctx) -> Node {{\n{only}}}\n"),
        _ => {
            let mut pick = String::from("fn render(ctx: &Ctx) -> Node {\n");
            for (i, (width, _)) in layouts.iter().enumerate().skip(1).rev() {
                pick.push_str(&format!("if ctx.width() >= {width:?} {{\nreturn render_{i}(ctx);\n}}\n"));
            }
            pick.push_str("render_0(ctx)\n}\n");
            for (i, (_, layout)) in layouts.iter().enumerate() {
                pick.push_str(&format!("fn render_{i}(ctx: &Ctx) -> Node {{\n{layout}}}\n"));
            }
            pick
        }
    };

    let title = match title {
        Some(Expr::Str(s)) => s,
        _ => String::new(),
    };
    let hook = |names: [&str; 2]| match funcs.iter().find(|f| names.contains(&f.name.as_str()) && f.params.is_empty() && f.body.is_some()) {
        Some(f) => format!("Some(|ctx| saola_native::report(f_{}(ctx)))", f.name),
        None => "None".into(),
    };
    let code = format!(
        "// Sinh bởi rust-saoc từ {source}. Không sửa tay.\n\
         #![allow(unused, non_snake_case, clippy::all)]\n\
         use saola_native::{{Ctx, Node, Screen, Value, js, json}};\n\n\
         pub fn screen() -> Screen {{\nScreen {{ title: {title}, init, render, mounted: {mounted}, unmounted: {unmounted} }}\n}}\n\n\
         fn init(ctx: &Ctx) {{\n{init}}}\n\n\
         {derived}\n{methods}\n\
         {render}",
        title = lit(&title),
        mounted = hook(["mounted", "onMounted"]),
        unmounted = hook(["unmounted", "onUnmounted"]),
    );
    Ok(SwiftOutput { code: indent(&code), warnings })
}

/// `mod.rs`: khai báo các view và `APP` (route, máy chủ API) từ `dist-runtime.json`.
/// `views`: (tên view như `modules.todos.index`) đã biên dịch được.
pub fn app_module(runtime: Option<(&str, &str)>, views: &[String], id: &str, title: &str) -> Result<String, String> {
    let mut mods = String::new();
    for v in views {
        mods.push_str(&format!("mod {};\n", module_name(v)));
    }
    let (mut routes, mut arms, mut api, mut initial) = (String::new(), String::new(), String::new(), None::<(usize, String)>);
    if let Some((json, context)) = runtime {
        let root: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("dist-runtime.json: {e}"))?;
        let ctx = root.get(context).ok_or_else(|| format!("dist-runtime.json không có context `{context}`"))?;
        api = ctx["href"]["primary"].as_str().unwrap_or_default().to_string();
        for (name, link) in ctx["href"]["links"].as_object().into_iter().flatten() {
            if let Some(path) = link[1].as_str() {
                routes.push_str(&format!("({}, {}),\n", lit(name), lit(path)));
            }
        }
        for route in ctx["routes"].as_array().into_iter().flatten() {
            let (Some(name), Some(path), Some(component)) = (route["name"].as_str(), route["path"].as_str(), route["component"].as_str()) else { continue };
            routes.push_str(&format!("({}, {}),\n", lit(name), lit(path)));
            let view = component.strip_prefix(&format!("{context}.")).unwrap_or(component);
            if views.iter().any(|v| v == view) {
                arms.push_str(&format!("{} => Some({}::screen()),\n", lit(name), module_name(view)));
                // màn đầu: route không tham số có đường dẫn ngắn nhất (gốc của context)
                if !path.contains('{') && initial.as_ref().is_none_or(|(len, _)| path.len() < *len) {
                    initial = Some((path.len(), name.to_string()));
                }
            }
        }
    }
    let initial = initial.map(|(_, n)| n).ok_or("không route nào của context trỏ tới view biên dịch được (cần --runtime và --context)")?;
    Ok(indent(&format!(
        "// Sinh bởi rust-saoc từ dist-runtime.json. Không sửa tay.\n{mods}\n\
         pub const APP: saola_native::App = saola_native::App {{\nid: {},\ntitle: {},\napi_url: {},\nroutes: &[\n{routes}],\ninitial: {},\nscreen,\n}};\n\n\
         fn screen(name: &str) -> Option<saola_native::Screen> {{\nmatch name {{\n{arms}_ => None,\n}}\n}}\n",
        lit(id),
        lit(title),
        lit(&api),
        lit(&initial),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SourceSplitter;

    #[test]
    fn compiles_state_events_and_css_to_rust() {
        let sao = "<script setup>\n@state(n: number = 1)\nfunction inc() { setN(n + 1) }\n</script>\n<template>\n<button class=\"b\" @click(inc())>Đếm {{ n }}</button>\n</template>";
        let parts = SourceSplitter::default().split(sao).unwrap();
        let out = compile_desktop(&parts, "home", None, &[".b { color: #123456 }"]).unwrap().code;
        assert!(out.contains("ctx.set(\"n\", json!(1));"), "{out}");
        assert!(out.contains("fn f_inc(ctx: &Ctx)") && out.contains("n.style.set(\"color\", \"#123456\")"), "{out}");
        assert!(out.contains("n.on_click = Some(") && out.contains("js::concat(&[json!(\"Đếm \"), ctx.get(\"n\")])"), "{out}");
        assert!(!out.contains("#text"), "khoảng trắng giữa các thẻ không thành nút chữ: {out}");
    }

    #[test]
    fn app_http_is_the_same_service_as_get_http_service() {
        let compile = |http: &str| {
            let sao = format!("<script setup>\n@state(rows: any[] = [])\nfunction show(data: any) {{ setRows(data); }}\nasync function load() {{ const http = {http}; const r = await http.get(App.Router.href('api.a')); setRows(r.data); await {http}.post(App.Router.href('api.b'), {{ a: 1 }}); }}\nfunction mounted() {{ {http}.listen(App.Router.href('api.s'), show); }}\n</script>\n<template>\n<button @click(load())>A</button>\n</template>");
            compile_desktop(&SourceSplitter::default().split(&sao).unwrap(), "home", None, &[]).unwrap().code
        };
        let new = compile("App.Http");
        assert!(new.contains("ctx.listen(") && new.contains("ctx.request("), "{new}");
        assert_eq!(new, compile("App.API.getHttpService()"));
    }

    #[test]
    fn device_features_go_through_one_call() {
        let sao = "<script setup>\n@state(note: string = '')\nasync function ping() { const r = await App.Native.notify('a', 'b', 5); setNote(r.error); }\n</script>\n<template>\n<button @click(ping())>A</button>\n</template>";
        let parts = SourceSplitter::default().split(sao).unwrap();
        let out = compile_desktop(&parts, "home", None, &[]).unwrap().code;
        assert!(out.contains("ctx.native(\"notify\", vec![") , "{out}");
    }

    #[test]
    fn a_picture_keeps_its_path() {
        let parts = SourceSplitter::default().split("<script setup>\n@state(photo: string = '')\n</script>\n<template>\n<img src=\"{{ photo }}\" />\n</template>").unwrap();
        let out = compile_desktop(&parts, "home", None, &[]).unwrap().code;
        assert!(out.contains("Node::new(\"img\"") && out.contains("n.value = "), "{out}");
    }

    #[test]
    fn form_submit_goes_to_the_submit_button() {
        let sao = "<script setup>\n@state(ok: boolean = false)\nfunction send() { setOk(true) }\n</script>\n<template>\n<form @submit(send())><button type=\"submit\">Gửi</button><button type=\"button\">Huỷ</button></form>\n</template>";
        let parts = SourceSplitter::default().split(sao).unwrap();
        let out = compile_desktop(&parts, "home", None, &[]).unwrap().code;
        assert_eq!(out.matches("n.on_click = Some(").count(), 1, "{out}");
        assert!(out.contains("f_send(ctx)"), "{out}");
    }
}
