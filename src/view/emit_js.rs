//! Emitter `js` của IR view: sinh thân `render()` đúng giao thức runtime của `@saolabs/client`.
//! Port có chọn lọc của `Emit/JsEmitter.php` (genHtml/genText/genEcho/genIf) cho tập con của lát cắt đầu.

use super::ast::*;
use super::parser::ViewError;
use crate::expr::{lower, print, Expr, LowerCtx, ObjectEntry, TemplatePart};
use crate::hydration::{hash, HydrateIdGenerator, IdMode};
use crate::preprocessor::{SymbolTable, SymbolType};
use crate::rx;
use std::collections::{BTreeSet, HashSet};

type R<T> = Result<T, ViewError>;

struct Emitter<'a> {
    ids: HydrateIdGenerator,
    symbols: &'a SymbolTable,
    user_methods: HashSet<String>,
    asset_prefix: &'a str,
    /// `options` tĩnh đã đưa lên hằng, theo thứ tự xuất hiện.
    hoisted: Vec<(String, String)>,
    /// Đầu ra TypeScript (có khai báo kiểu): tham số arrow thêm `: any`.
    ts: bool,
}

/// Thân `render()` ở dạng CUỐI CÙNG (đã thụt lề như khi PHP nhúng vào khung): từ `let parentElement…`
/// đến `]);`, mỗi dòng cách nhau `\n`, không có `\n` cuối.
pub fn render_body(view: &View, symbols: &SymbolTable, asset_prefix: &str, typescript: bool) -> R<String> {
    let mut e = Emitter { ids: HydrateIdGenerator::new(), symbols, user_methods: HashSet::new(), asset_prefix, hoisted: vec![], ts: typescript };
    let children = e.children_list(&view.children, "    ")?;
    let arrow = e.arrow_parent();
    let mut lines: Vec<String> = vec!["let parentElement = this.parentElement;".into(), "let parentReactive = null;".into()];
    for (opts, name) in &e.hoisted {
        lines.push(format!("const {name} = {opts};"));
    }
    lines.push(format!("return this.wrapper({arrow} ["));
    lines.push(children);
    lines.push("]);".into());
    Ok(reindent(&lines.join("\n")))
}

/// Cách PHP nhúng thân render vào khung: dòng không rỗng có thụt lề `raw` → `12 + max(0, raw - 4)`.
/// (Suy ra từ đầu ra thật của `generateStructuredRender` + `reindentBase`; cổng `view-render` kiểm lại.)
fn reindent(body: &str) -> String {
    body.split('\n')
        .map(|l| {
            if l.trim().is_empty() {
                String::new()
            } else {
                let raw = l.len() - l.trim_start_matches(' ').len();
                format!("{}{}", " ".repeat(12 + raw.saturating_sub(4)), l.trim_start_matches(' '))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl<'a> Emitter<'a> {
    fn param(&self, name: &str) -> String {
        if self.ts { format!("{name}: any") } else { name.to_string() }
    }
    fn arrow_parent(&self) -> String {
        format!("({}) =>", self.param("parentElement"))
    }
    fn arrow_reactive(&self) -> String {
        format!("({}, {}) =>", self.param("parentReactive"), self.param("parentElement"))
    }

    fn format_id(&self, base: &str) -> String {
        format!("`{}`", hash(base, IdMode::Terse))
    }

    fn children_list(&mut self, nodes: &[Node], indent: &str) -> R<String> {
        let mut items = Vec::new();
        for n in nodes {
            items.push(self.node(n, indent)?);
        }
        Ok(items.join(",\n"))
    }

    fn node(&mut self, n: &Node, indent: &str) -> R<String> {
        match n {
            Node::Element(el) => self.html(el, indent),
            Node::Text(t) => Ok(format!("{indent}this.text('{}')", js_text_literal(t)?)),
            Node::Echo { expr, escaped } => self.echo(expr, *escaped, indent),
            Node::If(block) => self.if_block(block, indent),
        }
    }

    fn js_expr(&self, e: &Expr, event: bool) -> String {
        let cx = LowerCtx { symbols: self.symbols, user_methods: &self.user_methods, event, asset_prefix: self.asset_prefix };
        print(&lower(e, &cx))
    }

    /// Tên state mà biểu thức đọc (đã sắp xếp, không trùng).
    fn state_vars(&self, e: &Expr, out: &mut BTreeSet<String>) {
        let mut visit = |name: &str| {
            if self.symbols.get(name).is_some_and(|s| matches!(s.ty, SymbolType::State | SymbolType::Var)) {
                out.insert(name.to_string());
            }
        };
        walk_idents(e, &mut visit);
    }

    fn json_list(values: &BTreeSet<String>) -> String {
        format!("[{}]", values.iter().map(|v| format!("\"{v}\"")).collect::<Vec<_>>().join(", "))
    }

    fn echo(&mut self, expr: &Expr, escaped: bool, indent: &str) -> R<String> {
        let mut keys = BTreeSet::new();
        self.state_vars(expr, &mut keys);
        let js = self.js_expr(expr, false);
        if escaped && keys.is_empty() {
            return Ok(format!("{indent}this.text(String({js} ?? ''))"));
        }
        let base = self.ids.next_output();
        let id = self.format_id(&base);
        Ok(format!(
            "{indent}this.output({id}, parentElement, {}, {}, {} {js})",
            if escaped { "true" } else { "false" },
            Self::json_list(&keys),
            self.arrow_parent()
        ))
    }

    /// Chuỗi có nội suy → `(template literal, biểu thức nếu nội suy phủ TRỌN chuỗi)`; gom state vào `keys`.
    fn template_js(&self, t: &AttrTemplate, keys: &mut BTreeSet<String>) -> R<(String, Option<String>)> {
        let mut lit = String::from("`");
        for part in &t.parts {
            match part {
                TemplatePart::Text(txt) => {
                    if txt.contains(['`', '\\', '$']) {
                        return Err(ViewError::Unsupported("văn bản trong thuộc tính chứa ` \\ $ (PHP không thoát)".into()));
                    }
                    lit.push_str(txt);
                }
                TemplatePart::Expr(e) => {
                    self.state_vars(e, keys);
                    lit.push_str(&format!("${{{}}}", self.js_expr(e, false)));
                }
            }
        }
        lit.push('`');
        let whole = match t.parts.as_slice() {
            [TemplatePart::Expr(e)] => Some(self.js_expr(e, false)),
            _ => None,
        };
        Ok((lit, whole))
    }

    /// `{ classes: […], attrs: {…}, props: {…}, events: {…} }` theo thứ tự của `genOptions`.
    fn options(&self, el: &Element) -> R<String> {
        let mut parts: Vec<String> = Vec::new();

        // classes: tĩnh trước, rồi từng token động
        let mut items: Vec<String> = el.classes.iter().map(|c| format!("{{ type: 'static', value: \"{c}\" }}")).collect();
        for dynamic in &el.dynamic_classes {
            let mut keys = BTreeSet::new();
            let (lit, _) = self.template_js(dynamic, &mut keys)?;
            items.push(format!("{{ type: 'dynamic', factory: () => {lit}, stateKeys: {} }}", Self::json_list(&keys)));
        }
        if !items.is_empty() {
            parts.push(format!("classes: [{}]", items.join(", ")));
        }

        // attrs: tĩnh (theo thứ tự nguồn) rồi động
        let mut attr_items: Vec<String> = Vec::new();
        for a in el.attrs.iter().filter(|a| !matches!(a.value, AttrValue::Binding(_))) {
            let v = match &a.value {
                AttrValue::True => "true".to_string(),
                AttrValue::Static(v) => format!("\"{}\"", v.replace('"', "\\\"")),
                AttrValue::Binding(_) => unreachable!(),
            };
            attr_items.push(format!("\"{}\": {{ type: 'static', value: {v} }}", a.name));
        }
        for a in &el.attrs {
            if let AttrValue::Binding(t) = &a.value {
                let mut keys = BTreeSet::new();
                let (lit, whole) = self.template_js(t, &mut keys)?;
                let raw = whole.unwrap_or(lit);
                attr_items.push(format!(
                    "\"{}\": {{ type: 'binding', value: {raw}, factory: () => {raw}, stateKeys: {} }}",
                    a.name,
                    Self::json_list(&keys)
                ));
            }
        }
        if !attr_items.is_empty() {
            parts.push(format!("attrs: {{ {} }}", attr_items.join(", ")));
        }

        // props (thuộc tính boolean của DOM)
        if !el.props.is_empty() {
            let mut items = Vec::new();
            for p in &el.props {
                let mut keys = BTreeSet::new();
                self.state_vars(&p.expr, &mut keys);
                items.push(format!("\"{}\": {{ type: 'binding', factory: () => {}, stateKeys: {} }}", p.name, self.js_expr(&p.expr, false), Self::json_list(&keys)));
            }
            parts.push(format!("props: {{ {} }}", items.join(", ")));
        }

        if !el.events.is_empty() {
            let mut by_name: Vec<(String, Vec<String>)> = Vec::new();
            for ev in &el.events {
                if ev.handler.len() != 1 {
                    return Err(ViewError::Unsupported("handler nhiều lệnh".into()));
                }
                // Chỉ dạng đã đối chiếu: gọi SETTER của state (`setN(n + 1)`). Mọi dạng khác (gọi hàm/method, biểu thức trần…)
                // PHP phát bằng descriptor `{"handler":…,"params":[…]}` hoặc dạng đặc biệt; chưa port nên từ chối.
                let is_setter_call = matches!(&ev.handler[0], Expr::Call { callee, .. }
                    if matches!(&**callee, Expr::Ident(n) if self.symbols.get(n).is_some_and(|s| s.ty == SymbolType::Setter)));
                if !is_setter_call {
                    return Err(ViewError::Unsupported("handler không phải lời gọi setter của state (PHP phát descriptor {handler, params} hoặc dạng đặc biệt)".into()));
                }
                if has_nested_call(&ev.handler[0]) {
                    return Err(ViewError::Unsupported("handler có lời gọi lồng nhau hoặc phép gán (PHP phát dạng descriptor {handler, params})".into()));
                }
                let h = format!("({}) => {}", self.param("event"), self.js_expr(&ev.handler[0], true));
                match by_name.iter_mut().find(|(n, _)| *n == ev.name) {
                    Some((_, hs)) => hs.push(h),
                    None => by_name.push((ev.name.clone(), vec![h])),
                }
            }
            let inner: Vec<String> = by_name.iter().map(|(n, hs)| format!("{n}: [{}]", hs.join(", "))).collect();
            parts.push(format!("events: {{ {} }}", inner.join(", ")));
        }
        Ok(if parts.is_empty() { "{}".into() } else { format!("{{ {} }}", parts.join(", ")) })
    }

    /// Config chỉ gồm class/attr/style/prop tĩnh được đưa lên hằng `__scN` (dùng chung giữa các lần render).
    fn hoist(&mut self, options: String) -> String {
        if options == "{}" {
            return options;
        }
        let bare = rx!(r#"(?-u)"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'"#).replace_all(options.as_bytes(), &b""[..]).into_owned();
        let tidy = rx!(r"(?-u)\A(?:[\s{}\[\]:,]|\b(?:classes|attrs|styles|props|type|value|true|false|null)\b|-?\d+(?:\.\d+)?)*\z");
        if !tidy.is_match(&bare) {
            return options;
        }
        if let Some((_, name)) = self.hoisted.iter().find(|(o, _)| *o == options) {
            return name.clone();
        }
        let name = format!("__sc{}", self.hoisted.len() + 1);
        self.hoisted.push((options, name.clone()));
        name
    }

    fn html(&mut self, el: &Element, indent: &str) -> R<String> {
        let base = if el.void { self.ids.next_element(&el.tag) } else { self.ids.push_element(&el.tag) };
        let id = self.format_id(&base);
        let options = self.options(el)?;
        let options = self.hoist(options);
        if el.void || el.children.is_empty() {
            if !el.void {
                self.ids.pop_scope();
            }
            return Ok(format!("{indent}this.html({id}, \"{}\", parentElement, {options})", el.tag));
        }
        let child_indent = format!("{indent}    ");
        let children = self.children_list(&el.children, &child_indent)?;
        self.ids.pop_scope();
        let arrow = self.arrow_parent();
        if options == "{}" {
            return Ok(format!("{indent}this.html({id}, \"{}\", parentElement, {{}}, {arrow} [\n{children}\n{indent}])", el.tag));
        }
        Ok(format!("{indent}this.html({id}, \"{}\", parentElement,\n{indent}    {options},\n{indent}    {arrow} [\n{children}\n{indent}    ])", el.tag))
    }

    fn if_block(&mut self, block: &IfBlock, indent: &str) -> R<String> {
        let base = self.ids.push_reactive("if");
        let id = self.format_id(&base);
        let mut keys = BTreeSet::new();
        for (cond, _) in &block.branches {
            if let Some(c) = cond {
                self.state_vars(c, &mut keys);
            }
        }
        let mut lines = vec![
            format!("{indent}this.reactive({id}, \"if\", parentReactive, parentElement, {}, {} {{", Self::json_list(&keys), self.arrow_reactive()),
            format!("{indent}    const reactiveContents = [];"),
        ];
        for (i, (cond, children)) in block.branches.iter().enumerate() {
            self.ids.push_case((i + 1) as i64);
            lines.push(match (i, cond) {
                (0, Some(c)) => format!("{indent}    if ({}) {{", self.js_expr(c, false)),
                (_, Some(c)) => format!("{indent}    else if ({}) {{", self.js_expr(c, false)),
                (_, None) => format!("{indent}    else {{"),
            });
            let inner = format!("{indent}        ");
            let mut items = Vec::new();
            for ch in children {
                items.push(self.node(ch, &inner)?);
            }
            if !items.is_empty() {
                lines.push(format!("{inner}reactiveContents.push("));
                lines.push(items.join(",\n"));
                lines.push(format!("{inner});"));
            }
            self.ids.pop_scope();
            lines.push(format!("{indent}    }}"));
        }
        lines.push(format!("{indent}    return reactiveContents;"));
        lines.push(format!("{indent}}})"));
        self.ids.pop_scope();
        Ok(lines.join("\n"))
    }
}

/// Giải mã entity HTML (tập thường gặp) rồi thoát cho chuỗi JS nháy đơn, như `jsTextLiteral` của PHP.
fn js_text_literal(text: &str) -> R<String> {
    let decoded = decode_entities(text)?;
    Ok(decoded.replace('\\', "\\\\").replace('\'', "\\'").replace('\r', "").replace('\n', "\\n"))
}

fn decode_entities(s: &str) -> R<String> {
    if !s.contains('&') {
        return Ok(s.to_string());
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(semi) = tail.find(';').filter(|&e| e <= 12) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let name = &tail[1..semi];
        let decoded = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            n if n.starts_with("#x") || n.starts_with("#X") => u32::from_str_radix(&n[2..], 16).ok().and_then(char::from_u32),
            n if n.starts_with('#') => n[1..].parse::<u32>().ok().and_then(char::from_u32),
            n if n.chars().all(|c| c.is_ascii_alphanumeric()) && !n.is_empty() => {
                return Err(ViewError::Unsupported(format!("entity `&{n};`")));
            }
            _ => None,
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// Gọi `f` với mọi định danh đứng độc lập (không phải thuộc tính sau `.`) trong biểu thức.
fn walk_idents(e: &Expr, f: &mut dyn FnMut(&str)) {
    match e {
        Expr::Ident(n) => f(n),
        Expr::Member { obj, .. } => walk_idents(obj, f),
        Expr::Index { obj, key, .. } => {
            walk_idents(obj, f);
            walk_idents(key, f);
        }
        Expr::Call { callee, args, .. } => {
            walk_idents(callee, f);
            args.iter().for_each(|a| walk_idents(a, f));
        }
        Expr::Unary { expr, .. } | Expr::Cast { expr, .. } => walk_idents(expr, f),
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
            walk_idents(left, f);
            walk_idents(right, f);
        }
        Expr::Ternary { cond, then, otherwise } => {
            walk_idents(cond, f);
            walk_idents(then, f);
            walk_idents(otherwise, f);
        }
        Expr::Array(xs) => xs.iter().for_each(|x| walk_idents(x, f)),
        Expr::Object(es) => es.iter().for_each(|en| match en {
            ObjectEntry::Flag(x) => walk_idents(x, f),
            ObjectEntry::Pair(k, v) => {
                if let crate::expr::ObjectKey::Computed(c) = k {
                    walk_idents(c, f);
                }
                walk_idents(v, f);
            }
        }),
        Expr::Template(ps) => ps.iter().for_each(|p| {
            if let TemplatePart::Expr(x) = p {
                walk_idents(x, f)
            }
        }),
        Expr::Arrow { body, .. } => walk_idents(body, f),
        Expr::Assign { target, value } => {
            walk_idents(target, f);
            walk_idents(value, f);
        }
        _ => {}
    }
}

/// Có lời gọi hàm nằm trong đối số của một lời gọi khác.
fn has_nested_call(e: &Expr) -> bool {
    fn contains_call(e: &Expr) -> bool {
        let mut found = false;
        walk_calls(e, &mut |_| found = true);
        found
    }
    let mut nested = false;
    walk_calls(e, &mut |call| {
        if let Expr::Call { args, .. } = call {
            if args.iter().any(contains_call) {
                nested = true;
            }
        }
    });
    nested
}

fn walk_calls(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    if matches!(e, Expr::Call { .. }) {
        f(e);
    }
    match e {
        Expr::Member { obj, .. } => walk_calls(obj, f),
        Expr::Index { obj, key, .. } => {
            walk_calls(obj, f);
            walk_calls(key, f);
        }
        Expr::Call { callee, args, .. } => {
            walk_calls(callee, f);
            args.iter().for_each(|a| walk_calls(a, f));
        }
        Expr::Unary { expr, .. } | Expr::Cast { expr, .. } => walk_calls(expr, f),
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
            walk_calls(left, f);
            walk_calls(right, f);
        }
        Expr::Ternary { cond, then, otherwise } => {
            walk_calls(cond, f);
            walk_calls(then, f);
            walk_calls(otherwise, f);
        }
        Expr::Array(xs) => xs.iter().for_each(|x| walk_calls(x, f)),
        Expr::Object(es) => es.iter().for_each(|en| match en {
            ObjectEntry::Flag(x) => walk_calls(x, f),
            ObjectEntry::Pair(_, v) => walk_calls(v, f),
        }),
        Expr::Arrow { body, .. } => walk_calls(body, f),
        Expr::Assign { target, value } => {
            walk_calls(target, f);
            walk_calls(value, f);
        }
        _ => {}
    }
}
