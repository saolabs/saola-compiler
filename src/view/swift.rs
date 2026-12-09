//! Emitter SwiftUI (N1 của `docs/NATIVE_CODEGEN_PLAN_2026-12-09.md`): một view `.sao` thành một `struct …: View`.
//!
//! Phạm vi N1: phần tử HTML thông dụng (bảng thẻ ở `element`), `{{ }}`, `#if/#else`, `#foreach` (+ `#key`), `@click`, `@submit`,
//! `@bind`, `@disabled`, khai báo `@vars/@state`. Hàm trong `<script setup>` KHÔNG được dịch: template gọi chúng như method của
//! view, bản cài đặt là `extension` viết tay (`*.native.swift`). Mọi thứ ngoài phạm vi là `ViewError::Unsupported` có tên cụ thể,
//! không bao giờ dịch sai trong im lặng. Runtime phía Swift là `SaolaKit` (`native/swift/`).
use super::emit_js::decode_entities;
use super::layout;
use super::shell::{self, Decl};
use super::{check_scope, parse_scripts, parse_view, strip_await, strip_cache, Element, Foreach, IfBlock, Node, View, ViewError};
use crate::expr::{parse_expr, BinaryOp, Expr, LogicalOp, ObjectEntry, ObjectKey, TemplatePart, UnaryOp};
use crate::source::SourceParts;
use std::collections::{HashMap, HashSet};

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
    let methods = script.method_names();
    let (blade, _cache) = strip_cache(&parts.blade)?;
    let (blade, _await) = strip_await(&blade);
    let view = parse_view(&blade)?;
    let mut warnings = Vec::new();
    let (nodes, title) = page(view, name, load, &mut warnings)?;

    // lượt 1: lấy tên đã khai báo; lượt 2: dịch giá trị khởi tạo với đủ tên
    let names_only = shell::parse_decls(&parts.declarations, &|s: &str| Ok(s.to_string()))?;
    let mut cx = Cx::new(methods);
    for d in &names_only {
        cx.declare(d)?;
    }
    let lower = |src: &str| -> R<String> {
        let e = parse_expr(src.trim()).map_err(|error| ViewError::Expr { source: src.to_string(), error })?;
        cx.expr(&e, false)
    };
    let decls = shell::parse_decls(&parts.declarations, &lower)?;

    let mut out = String::new();
    out.push_str(&format!("// Sinh bởi rust-saoc view-swiftui từ {source}. Đừng sửa: sửa view .sao.\nimport SwiftUI\nimport SaolaKit\n\n"));
    out.push_str(&format!("struct {name}: View {{\n"));
    let mut params = Vec::new();
    let mut inits = Vec::new();
    for d in &decls {
        match d {
            Decl::Data(vars) => {
                for v in vars {
                    let ty = swift_ty(v.ty.as_deref());
                    out.push_str(&format!("    let {}: {ty}\n", ident(&v.name)));
                    let default = match &v.default {
                        Some(src) => lower(src)?,
                        None => default_of(ty).to_string(),
                    };
                    params.push(format!("{}: {ty} = {default}", ident(&v.name)));
                    inits.push(format!("self.{0} = {0}", ident(&v.name)));
                }
            }
            Decl::State(states) => {
                for s in states {
                    let ty = swift_ty(s.ty.as_deref());
                    out.push_str(&format!("    @State var {}: {ty}\n", ident(&s.name)));
                    inits.push(format!("_{} = State(initialValue: {})", ident(&s.name), lower(&s.initial)?));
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
        Some(t) => format!("title: {}", cx.expr(t, false)?),
        None => "title: \"\"".to_string(),
    };
    out.push_str(&format!("        NativeShell({title_arg}) {{\n"));
    let mut em = Emit { cx: &mut cx, form_submit: None };
    for line in em.nodes(&nodes, 3)? {
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str("        }\n    }\n}\n");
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

/// Kiểu Swift của kiểu TS đã khai báo.
fn swift_ty(ty: Option<&str>) -> &'static str {
    match ty.map(str::trim) {
        Some("string") => "String",
        Some("boolean") => "Bool",
        Some("number") => "Double",
        _ => "SaolaValue",
    }
}

fn default_of(ty: &str) -> &'static str {
    match ty {
        "String" => "\"\"",
        "Bool" => "false",
        "Double" => "0",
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

/// Tên mà biểu thức được phép nhắc tới.
struct Cx {
    names: HashMap<String, (Kind, Option<String>)>,
    /// tên setter → state (`setCount` → `count`, hoặc tên người dùng đặt)
    setters: HashMap<String, String>,
    locals: Vec<String>,
    methods: HashSet<String>,
}

impl Cx {
    fn new(methods: HashSet<String>) -> Self {
        Cx { names: HashMap::new(), setters: HashMap::new(), locals: vec![], methods }
    }

    fn declare(&mut self, d: &Decl) -> R<()> {
        match d {
            Decl::Data(vars) => vars.iter().for_each(|v| {
                self.names.insert(v.name.clone(), (Kind::Var, v.ty.clone()));
            }),
            Decl::State(states) => {
                for s in states {
                    self.names.insert(s.name.clone(), (Kind::State, s.ty.clone()));
                    let setter = s.setter.clone().unwrap_or_else(|| {
                        let mut c = s.name.chars();
                        format!("set{}{}", c.next().map(|f| f.to_ascii_uppercase()).unwrap_or('_'), c.as_str())
                    });
                    self.setters.insert(setter, s.name.clone());
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn known(&self, name: &str) -> bool {
        self.locals.iter().any(|l| l == name) || self.names.contains_key(name)
    }

    fn ty_of(&self, name: &str) -> Option<&'static str> {
        self.names.get(name).map(|(_, ty)| swift_ty(ty.as_deref()))
    }

    /// `handler`: trong lệnh sự kiện, lời gọi method của view là `await`.
    fn expr(&self, e: &Expr, handler: bool) -> R<String> {
        Ok(match e {
            Expr::Null => "SaolaValue.null".into(),
            Expr::Bool(b) => b.to_string(),
            Expr::Num(n) => n.clone(),
            Expr::Str(s) => swift_str(s),
            Expr::Template(parts) => template(parts, |x| self.expr(x, handler))?,
            Expr::Ident(name) => {
                if !self.known(name) {
                    return unsupported(format!("tên `{name}` trong biểu thức (chỉ nhận @vars/@state/biến vòng lặp)"));
                }
                ident(name)
            }
            Expr::Paren(inner) => format!("({})", self.expr(inner, handler)?),
            Expr::Cast { expr, .. } => self.expr(expr, handler)?,
            Expr::Member { obj, name, .. } => {
                let o = self.expr(obj, handler)?;
                if name == "length" { format!("saolaLength({o})") } else { format!("{o}.{}", ident(name)) }
            }
            Expr::Index { obj, key, .. } => format!("{}[{}]", self.expr(obj, handler)?, self.expr(key, handler)?),
            Expr::Unary { op, expr } => {
                let x = self.expr(expr, handler)?;
                match op {
                    UnaryOp::Not => format!("!saolaTruthy({x})"),
                    UnaryOp::Neg => format!("(-{x})"),
                    UnaryOp::Plus => x,
                }
            }
            Expr::Binary { op, left, right } => {
                let (l, r) = (self.expr(left, handler)?, self.expr(right, handler)?);
                let texty = |x: &Expr| matches!(x, Expr::Str(_) | Expr::Template(_));
                let sym = match op {
                    BinaryOp::Add if texty(left) || texty(right) => return Ok(format!("(saolaText({l}) + saolaText({r}))")),
                    BinaryOp::Add => "+",
                    BinaryOp::Sub => "-",
                    BinaryOp::Mul => "*",
                    BinaryOp::Div => "/",
                    BinaryOp::Mod => "%",
                    BinaryOp::Lt => "<",
                    BinaryOp::Le => "<=",
                    BinaryOp::Gt => ">",
                    BinaryOp::Ge => ">=",
                    BinaryOp::Eq | BinaryOp::LooseEq => "==",
                    BinaryOp::Ne | BinaryOp::LooseNe => "!=",
                    BinaryOp::Concat => return Ok(format!("(saolaText({l}) + saolaText({r}))")),
                    other => return unsupported(format!("toán tử {other:?}")),
                };
                format!("({l} {sym} {r})")
            }
            Expr::Logical { op, left, right } => {
                let (l, r) = (self.expr(left, handler)?, self.expr(right, handler)?);
                match op {
                    LogicalOp::And => format!("(saolaTruthy({l}) && saolaTruthy({r}))"),
                    LogicalOp::Or => format!("(saolaTruthy({l}) || saolaTruthy({r}))"),
                    LogicalOp::Nullish => format!("saolaOr({l}, {r})"),
                }
            }
            Expr::Ternary { cond, then, otherwise } => {
                format!("(saolaTruthy({}) ? {} : {})", self.expr(cond, handler)?, self.expr(then, handler)?, self.expr(otherwise, handler)?)
            }
            Expr::Array(items) => {
                let items = items.iter().map(|i| self.expr(i, handler).map(|s| format!("SaolaValue({s})"))).collect::<R<Vec<_>>>()?;
                format!("SaolaValue.array([{}])", items.join(", "))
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
                            out.push(format!("{key}: SaolaValue({})", self.expr(value, handler)?));
                        }
                        ObjectEntry::Flag(_) => return unsupported("mục object không có giá trị"),
                    }
                }
                if out.is_empty() { "SaolaValue.object([:])".into() } else { format!("SaolaValue.object([{}])", out.join(", ")) }
            }
            Expr::Call { callee, args, .. } => self.call(callee, args, handler)?,
            Expr::Arrow { .. } | Expr::Block(_) => return unsupported("hàm mũi tên trong view (dùng method của view)"),
            Expr::Assign { .. } => return unsupported("phép gán ngoài lệnh sự kiện"),
        })
    }

    fn call(&self, callee: &Expr, args: &[Expr], handler: bool) -> R<String> {
        let lowered = |cx: &Cx| args.iter().map(|a| cx.expr(a, handler)).collect::<R<Vec<_>>>();
        match callee {
            Expr::Ident(name) if name == "href" => Ok(format!("SaolaRoutes.href({})", lowered(self)?.join(", "))),
            Expr::Ident(name) if self.methods.contains(name) => {
                let call = format!("{}({})", ident(name), lowered(self)?.join(", "));
                Ok(if handler { format!("await {call}") } else { call })
            }
            Expr::Ident(name) => unsupported(format!("lời gọi `{name}(…)` (chỉ nhận href và method khai báo trong <script setup>)")),
            Expr::Member { obj, name, .. } => {
                let o = self.expr(obj, handler)?;
                let a = lowered(self)?;
                match (name.as_str(), a.len()) {
                    ("includes", 1) => Ok(format!("saolaIncludes({o}, {})", a[0])),
                    ("trim", 0) => Ok(format!("saolaTrim({o})")),
                    _ => unsupported(format!("phương thức `.{name}(…)` (nhận includes, trim)")),
                }
            }
            _ => unsupported("lời gọi hàm không có tên"),
        }
    }

    /// Một lệnh của handler: gán state, `setX(v)`, hoặc gọi method.
    fn stmt(&self, e: &Expr) -> R<String> {
        match e {
            Expr::Assign { target, value } => match &**target {
                Expr::Ident(n) if self.names.get(n).is_some_and(|(k, _)| *k == Kind::State) => Ok(format!("{} = {}", ident(n), self.expr(value, true)?)),
                _ => unsupported("gán vào thứ không phải @state"),
            },
            Expr::Call { callee, args, .. } if matches!(&**callee, Expr::Ident(n) if self.setters.contains_key(n)) => {
                let Expr::Ident(n) = &**callee else { unreachable!() };
                if args.len() != 1 {
                    return unsupported(format!("{n} cần đúng một đối số"));
                }
                Ok(format!("{} = {}", ident(&self.setters[n]), self.expr(&args[0], true)?))
            }
            other => Ok(format!("_ = {}", self.expr(other, true)?)),
        }
    }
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
            Node::Echo { expr, .. } => Ok(vec![format!("{p}Text(saolaText({}))", self.cx.expr(expr, false)?)]),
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
                (0, Some(c)) => format!("{p}if saolaTruthy({}) {{", self.cx.expr(c, false)?),
                (_, Some(c)) => format!("{p}}} else if saolaTruthy({}) {{", self.cx.expr(c, false)?),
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
        let source = self.cx.expr(&f.source, false)?;
        let item = ident(&f.item);
        self.cx.locals.push(f.item.clone());
        let key = match &f.key {
            Some(k) => format!(", key: {{ {item} in saolaKey({}) }}", self.cx.expr(k, false)?),
            None => String::new(),
        };
        let mut out = vec![format!("{p}ForEach(saolaRows({source}{key})) {{ row in"), format!("{p}    let {item} = row.value")];
        out.extend(self.nodes(&f.children, ind + 1)?);
        self.cx.locals.pop();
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
        Ok(Some(template(&parts, |e| self.cx.expr(e, false))?))
    }

    fn attr(&self, e: &Element, name: &str) -> R<Option<String>> {
        use super::AttrValue;
        for a in &e.attrs {
            if a.name == name {
                return Ok(Some(match &a.value {
                    AttrValue::True => "\"\"".into(),
                    AttrValue::Static(s) => swift_str(&decode_entities(s)?),
                    AttrValue::Binding(t) => template(&t.parts, |x| self.cx.expr(x, false))?,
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
        let stmts = ev.handler.iter().map(|s| self.cx.stmt(s)).collect::<R<Vec<_>>>()?;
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
                "disabled" => mods.push(format!(".disabled(saolaTruthy({}))", self.cx.expr(&prop.expr, false)?)),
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
                if !self.cx.known(bound) || self.cx.names.get(bound).is_some_and(|(k, _)| *k != Kind::State) {
                    return unsupported(format!("@bind({bound}): không phải @state"));
                }
                let kind = self.attr(e, "type")?.unwrap_or_else(|| "\"text\"".into());
                let b = ident(bound);
                let mut v = if kind == "\"checkbox\"" {
                    if self.cx.ty_of(bound) != Some("Bool") {
                        return unsupported(format!("@bind({bound}) với checkbox cần @state kiểu boolean"));
                    }
                    vec![format!("{p}Toggle(\"\", isOn: ${b})")]
                } else {
                    if self.cx.ty_of(bound) != Some("String") {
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
            "Text(\"\\(saolaText(saolaLength(items))) việc\")",
            "TextField(\"Ví dụ: Đọc tài liệu Saola\", text: $title)",
            ".onSubmit { Task { _ = await add() } }",
            "Button(action: { Task { _ = await toggle(item) } }) {",
            "ForEach(saolaRows(items, key: { item in saolaKey(item.id) })) { row in",
            "let item = row.value",
            ".disabled(saolaTruthy(busy))",
            ".accessibilityLabel(Text(\"Xóa \\(saolaText(item.title))\"))",
            "if saolaTruthy((saolaLength(items) == 0)) {",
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
}

