//! Emitter `js` của IR view: sinh thân `render()` đúng giao thức runtime của `@saolabs/client`.
//! Port có chọn lọc của `Emit/JsEmitter.php` (genHtml/genText/genEcho/genIf) cho tập con của lát cắt đầu.

use super::ast::*;
use super::parser::ViewError;
use crate::expr::{lower, print, Expr, LogicalOp, LowerCtx, ObjectEntry, ObjectKey, TemplatePart};
use super::memo::foreach_memo_mode;
use crate::hydration::{hash, HydrateIdGenerator, IdMode};
use crate::preprocessor::{SymbolTable, SymbolType};
use crate::rx;
use std::collections::{BTreeSet, HashSet};

type R<T> = Result<T, ViewError>;

pub(super) struct Emitter<'a> {
    /// Khoá của từng vòng lặp đang mở (`__loopIdentity` hoặc biểu thức `@key`): mọi id trong vòng lặp có hậu tố `-${khoá}`.
    pub(super) loop_scopes: Vec<String>,
    /// Tên `@useBlock` đã phát thành `{% block %}` (Jinja cấm định nghĩa trùng): lần sau dùng `self.tên()` (đích SSR).
    pub(super) seen_blocks: HashSet<String>,
    /// Biến đếm của `@for` đang mở: PHP coi chúng là khoá phản ứng của mọi biểu thức trong thân.
    count_vars: HashSet<String>,
    /// `true` = hành vi cũ của PHP: tham số descriptor là chuỗi truy cập (`items[0]`, `row.id`) được đưa vào dưới dạng GIÁ TRỊ lúc gắn.
    /// `false` (mặc định, quyết định 02/12): bọc hàm để tính LÚC BẤM. Cờ này chỉ để đo độ khớp với PHP.
    pub(super) legacy_access_params: bool,
    pub(super) ids: HydrateIdGenerator,
    pub(super) symbols: &'a SymbolTable,
    user_methods: HashSet<String>,
    /// Method của view (hàm `<script setup>`) dùng cho arrow viết tay của listener `on$…`: PHP phân giải `go(x)` → `this.view.go(x)` ở nhánh này
    /// (khác nhánh biểu thức → arrow, nơi nó để trần).
    pub(super) listener_methods: HashSet<String>,
    /// Class scope của `<style scoped>`: đứng đầu danh sách class của mọi phần tử (rỗng nếu không có).
    pub(super) scope_class: String,
    asset_prefix: &'a str,
    /// `options` tĩnh đã đưa lên hằng, theo thứ tự xuất hiện.
    hoisted: Vec<(String, String)>,
    /// Đầu ra TypeScript (có khai báo kiểu): tham số arrow thêm `: any`.
    ts: bool,
}

/// Thân `render()` ở dạng CUỐI CÙNG (đã thụt lề như khi PHP nhúng vào khung): từ `let parentElement…`
/// đến `]);`, mỗi dòng cách nhau `\n`, không có `\n` cuối.
pub fn render_body(view: &View, symbols: &SymbolTable, asset_prefix: &str, typescript: bool, legacy_access_params: bool) -> R<String> {
    render_body_with(view, symbols, asset_prefix, typescript, legacy_access_params, HashSet::new(), &HashSet::new(), "")
}

/// Như `render_body`; `user_methods` là tên method của view (hàm cấp ngoài cùng của `<script setup>`, method của `export default`);
/// `pre` là tên section của view kế thừa mà `render()` bỏ ra vì chúng được phát ở `prerender()`.
pub fn render_body_with(view: &View, symbols: &SymbolTable, asset_prefix: &str, typescript: bool, legacy_access_params: bool, user_methods: HashSet<String>, pre: &HashSet<String>, scope_class: &str) -> R<String> {
    render_inner(view, symbols, asset_prefix, typescript, legacy_access_params, user_methods, pre, false, false, scope_class)
}

/// Phần TĨNH của view kế thừa mà `render()` bỏ ra khi trang có `@await`: các section trong `pre` cùng lời gọi `extendView`, ở dạng thô
/// (chưa thụt lề). Đây là thân của `prerender()`; sinh bằng một bộ phát MỚI nên id và hằng `__scN` đánh số lại từ đầu.
pub fn prerender_static_body(view: &View, symbols: &SymbolTable, asset_prefix: &str, typescript: bool, legacy_access_params: bool, pre: &HashSet<String>, scope_class: &str) -> R<String> {
    render_inner(view, symbols, asset_prefix, typescript, legacy_access_params, HashSet::new(), pre, true, true, scope_class)
}

/// `pre`: tên section bị `render()` loại (khi `only_pre = false`) hoặc là thứ duy nhất được phát (khi `only_pre = true`). `raw`: không thụt lề.
#[allow(clippy::too_many_arguments)]
fn render_inner(view: &View, symbols: &SymbolTable, asset_prefix: &str, typescript: bool, legacy_access_params: bool, user_methods: HashSet<String>, pre: &HashSet<String>, only_pre: bool, raw: bool, scope_class: &str) -> R<String> {
    let mut e = Emitter { seen_blocks: HashSet::new(), loop_scopes: vec![], count_vars: HashSet::new(), legacy_access_params, ids: HydrateIdGenerator::new(), symbols, user_methods: HashSet::new(), listener_methods: user_methods, scope_class: scope_class.to_string(), asset_prefix, hoisted: vec![], ts: typescript };
    let mut body: Vec<String> = Vec::new();
    if let Some(ext) = &view.extends {
        // View kế thừa layout: chỉ `@block/@section` ở gốc được phát (theo thứ tự nguồn); mọi thứ khác ở gốc bị bỏ, như PHP.
        for n in &view.children {
            let wanted = |name: &str| pre.contains(name) == only_pre;
            match n {
                Node::Block { name, children, .. } if wanted(name) => body.push(e.block(name, children)?),
                Node::Section { name, value, .. } if wanted(name) => body.push(e.section(name, value)),
                Node::LongSection { name, children, .. } if wanted(name) => body.push(e.long_section(name, children)?),
                _ => {}
            }
        }
        body.extend(e.extends_lines(ext));
    } else {
        // View độc lập: `@section('meta:…')` ở gốc đăng ký trước `wrapper` (section tĩnh của trang `@await` nằm ở `prerender()`).
        let mut nodes = Vec::new();
        for n in &view.children {
            match n.head_section() {
                Some((name, value)) => {
                    if !pre.contains(name) {
                        body.push(e.section(name, value));
                    }
                }
                None => nodes.push(n.clone()),
            }
        }
        let children = e.children_list(&nodes, "    ")?;
        body.push(format!("return this.wrapper({} [", e.arrow_parent()));
        body.push(children);
        body.push("]);".into());
    }
    let mut lines: Vec<String> = vec!["let parentElement = this.parentElement;".into(), "let parentReactive = null;".into()];
    for (opts, name) in &e.hoisted {
        lines.push(format!("const {name} = {opts};"));
    }
    lines.extend(body);
    let text = lines.join("\n");
    Ok(if raw { text } else { reindent(&text) })
}

/// Giá trị chỉ gồm literal (chuỗi, số, bool, null, mảng/object của chúng) → JSON `, ` / `: ` như `json_encode` của PHP
/// (chuỗi nháy kép, khoá object có nháy). `None` nếu có thành phần động; khi đó dùng đường biểu thức thường.
pub(super) fn json_literal(e: &Expr) -> Option<String> {
    match e {
        Expr::Null => Some("null".into()),
        Expr::Bool(b) => Some(b.to_string()),
        Expr::Num(n) => Some(n.clone()),
        Expr::Str(s) => Some(serde_json::to_string(s).ok()?),
        Expr::Array(items) => Some(format!("[{}]", items.iter().map(json_literal).collect::<Option<Vec<_>>>()?.join(", "))),
        Expr::Object(entries) => {
            let mut out = Vec::new();
            for entry in entries {
                match entry {
                    ObjectEntry::Pair(ObjectKey::Ident(k) | ObjectKey::Str(k), v) => out.push(format!("{}: {}", serde_json::to_string(k).ok()?, json_literal(v)?)),
                    _ => return None,
                }
            }
            Some(format!("{{{}}}", out.join(", ")))
        }
        _ => None,
    }
}

/// Biểu thức tên layout: chuỗi thuần → `__layout__ + 'x'`; nối `+` → template literal bọc cả biểu thức như PHP.
pub fn layout_expr(layout: &Layout) -> String {
    match layout {
        Layout::Literal(v) => format!("__layout__ + '{v}'"),
        Layout::Concat(pieces) => format!("`${{{}}}`", pieces.join("+")),
    }
}

/// `this.section('meta:…', …)` của view độc lập cho các tên trong `pre` (thân đầu của `prerender()` khi trang `@await`).
pub fn head_section_lines(view: &View, symbols: &SymbolTable, asset_prefix: &str, typescript: bool, scope_class: &str, pre: &HashSet<String>) -> Vec<String> {
    let mut e = Emitter { seen_blocks: HashSet::new(), loop_scopes: vec![], count_vars: HashSet::new(), legacy_access_params: false, ids: HydrateIdGenerator::new(), symbols, user_methods: HashSet::new(), listener_methods: HashSet::new(), scope_class: scope_class.to_string(), asset_prefix, hoisted: vec![], ts: typescript };
    view.children.iter().filter_map(|n| n.head_section()).filter(|(name, _)| pre.contains(*name)).map(|(name, value)| e.section(name, value)).collect()
}

/// Hai dòng `this.superViewPath = …; return this.extendView(…)` của view kế thừa (thân `prerender()` khi trang `@await` không có section tĩnh).
pub fn extends_lines(view: &View, symbols: &SymbolTable, asset_prefix: &str, typescript: bool, scope_class: &str) -> Option<[String; 2]> {
    let e = Emitter { seen_blocks: HashSet::new(), loop_scopes: vec![], count_vars: HashSet::new(), legacy_access_params: false, ids: HydrateIdGenerator::new(), symbols, user_methods: HashSet::new(), listener_methods: HashSet::new(), scope_class: scope_class.to_string(), asset_prefix, hoisted: vec![], ts: typescript };
    view.extends.as_ref().map(|x| e.extends_lines(x))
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
    /// Bộ phát cho đích SSR: chỉ dùng bộ sinh id và phân loại state, nên dùng chung đúng quyết định với emitter JS.
    pub(super) fn for_ssr(symbols: &'a SymbolTable, scope_class: &str) -> Self {
        Emitter { seen_blocks: HashSet::new(), loop_scopes: vec![], count_vars: HashSet::new(), legacy_access_params: false, ids: HydrateIdGenerator::new(), symbols, user_methods: HashSet::new(), listener_methods: HashSet::new(), scope_class: scope_class.to_string(), asset_prefix: "", hoisted: vec![], ts: false }
    }
    pub(super) fn param(&self, name: &str) -> String {
        if self.ts { format!("{name}: any") } else { name.to_string() }
    }
    fn arrow_parent(&self) -> String {
        format!("({}) =>", self.param("parentElement"))
    }
    fn arrow_reactive(&self) -> String {
        format!("({}, {}) =>", self.param("parentReactive"), self.param("parentElement"))
    }

    fn format_id(&self, base: &str) -> String {
        let suffix: String = self.loop_scopes.iter().map(|k| format!("-${{{k}}}")).collect();
        format!("`{}{suffix}`", hash(base, IdMode::Terse))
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
            Node::Foreach(f) => self.foreach_block(f, indent),
            Node::Include(i) => self.include(i, indent),
            Node::Children => Ok(format!("{indent}...this.__children(__ONE_CHILDREN_CONTENT__, parentElement)")),
            Node::Slot(name) => Ok(format!("{indent}...this.__children({}, parentElement)", super::parser::slot_var(name))),
            Node::Fill { .. } => Err(ViewError::Structure("`#slot` ngoài thẻ component".into())),
            Node::CaseMark(_) => Err(ViewError::Structure("`#case`/`#default` ngoài thẻ `#switch`".into())),
            Node::BlockOutlet(name) => {
                let base = self.ids.next_block_outlet();
                Ok(format!("{indent}this.blockOutlet({}, \"{name}\", parentElement)", self.format_id(&base)))
            }
            Node::Block { name, .. } | Node::LongSection { name, .. } | Node::Section { name, .. } => {
                Err(ViewError::Unsupported(format!("@block/@section('{name}') chỉ có nghĩa ở gốc của view có @extends (PHP báo lỗi hoặc phát JS hỏng)")))
            }
        }
    }

    /// Hai dòng cuối của `render()` (và của `prerender()` khi không có phần tĩnh) của view kế thừa.
    fn extends_lines(&self, ext: &Extends) -> [String; 2] {
        let data = ext.data.iter().map(|(k, v)| format!("{}: {}", json_key(k), json_literal(v).unwrap_or_else(|| self.js_expr(v, false)))).collect::<Vec<_>>().join(", ");
        [format!("this.superViewPath = {};", layout_expr(&ext.layout)), format!("return this.extendView(this.superViewPath, {{{data}}});")]
    }

    /// `@block('tên')`: câu lệnh đăng ký nội dung cho vùng của layout; id hydrate bên trong có tiền tố `s<tên>-`.
    fn block(&mut self, name: &str, children: &[Node]) -> R<String> {
        self.ids.push_block(name);
        let list = self.children_list(children, "    ")?;
        self.ids.pop_scope();
        Ok(format!("this.block('block-{name}', '{name}', {} [\n{list}\n]);", self.arrow_parent()))
    }

    /// `@section('tên', giá_trị)`.
    fn section(&mut self, name: &str, value: &Expr) -> String {
        let mut keys = BTreeSet::new();
        self.state_vars(value, &mut keys);
        format!("this.section('{name}', {{ type: '{}', contentType: 'text', stateKeys: {} }}, () => {});", if keys.is_empty() { "static" } else { "reactive" }, Self::json_list(&keys), self.js_expr(value, false))
    }

    /// `@section('tên') … @endsection`: như block nhưng KHÔNG đổi tiền tố id.
    fn long_section(&mut self, name: &str, children: &[Node]) -> R<String> {
        let mut keys = BTreeSet::new();
        self.collect_state(children, &mut keys);
        let list = self.children_list(children, "    ")?;
        Ok(format!("this.section('{name}', {{ type: '{}', contentType: 'html', stateKeys: {} }}, {} [\n{list}\n]);", if keys.is_empty() { "static" } else { "reactive" }, Self::json_list(&keys), self.arrow_parent()))
    }

    /// `collectStateVariables` của PHP: hợp `stateVars` của các nút có thuộc tính đó (echo, `@if`, `@foreach`, `@include`, section) đi xuống mọi con.
    /// Thuộc tính phần tử (`class`, `attr`, sự kiện) KHÔNG tính.
    fn collect_state(&self, nodes: &[Node], out: &mut BTreeSet<String>) {
        for n in nodes {
            match n {
                Node::Echo { expr, .. } => self.state_vars(expr, out),
                Node::If(b) => {
                    if let Some(s) = &b.switch {
                        self.state_vars(s, out);
                    }
                    for (cond, body) in &b.branches {
                        if let Some(c) = cond {
                            self.state_vars(c, out);
                        }
                        self.collect_state(body, out);
                    }
                }
                Node::Foreach(f) => {
                    self.state_vars(&f.source, out);
                    self.collect_state(&f.children, out);
                }
                Node::Include(i) => {
                    i.data.iter().for_each(|(_, v)| self.state_vars(v, out));
                    self.collect_state(&i.children, out);
                }
                Node::BlockOutlet(_) | Node::Children | Node::Slot(_) | Node::CaseMark(_) => {}
                Node::Fill { children, .. } => self.collect_state(children, out),
                Node::Element(e) => self.collect_state(&e.children, out),
                Node::Block { children, .. } | Node::LongSection { children, .. } => self.collect_state(children, out),
                Node::Section { value, .. } => self.state_vars(value, out),
                Node::Text(_) => {}
            }
        }
    }

    pub(super) fn js_expr(&self, e: &Expr, event: bool) -> String {
        let cx = LowerCtx { symbols: self.symbols, user_methods: &self.user_methods, event, asset_prefix: self.asset_prefix };
        print(&lower(e, &cx))
    }

    /// Mọi tên mà bộ quét memo coi là state: state, biến dữ liệu và setter (đúng `stateVariables` của PHP).
    fn state_names(&self) -> std::collections::HashSet<String> {
        self.symbols
            .root_entries()
            .filter(|(_, s)| matches!(s.ty, SymbolType::State | SymbolType::Var | SymbolType::Setter))
            .map(|(n, _)| n.clone())
            .collect()
    }

    /// `(a, b) => thân`: luôn có ngoặc quanh tham số (PHP giữ cách viết của tác giả, thường có ngoặc).
    fn listener_js(&self, event: &str, e: &Expr) -> String {
        // `emit` / `$view.emit`: chuyển tiếp sự kiện lên cha
        let forward = matches!(e, Expr::Ident(n) if n == "emit") || matches!(e, Expr::Member { obj, name, optional: false } if name == "emit" && matches!(&**obj, Expr::Ident(v) if v == "$view"));
        if forward {
            return format!("({}) => $view.emit('{event}', ...args)", if self.ts { "...args: any[]" } else { "...args" });
        }
        if let Expr::Ident(name) = e {
            return name.clone();
        }
        let Expr::Arrow { params, body } = e else { unreachable!("parser chỉ nhận arrow hoặc tên hàm") };
        let ps: Vec<String> = params
            .iter()
            .map(|p| if p.starts_with("...") { if self.ts { format!("{p}: any[]") } else { p.clone() } } else { self.param(p) })
            .collect();
        let cx = LowerCtx { symbols: self.symbols, user_methods: &self.listener_methods, event: true, asset_prefix: self.asset_prefix };
        let body_js = print(&lower(body, &cx));
        format!("({}) => {body_js}", ps.join(", "))
    }

    /// `this.include(id, đường_dẫn, parentElement, khoá, (parentElement) => ({"tên": giá_trị, …}))`. Khoá phản ứng chỉ lấy từ DỮ LIỆU (như PHP), không từ đường dẫn.
    fn include(&mut self, i: &Include, indent: &str) -> R<String> {
        let mut keys = BTreeSet::new();
        for (_, v) in &i.data {
            self.state_vars(v, &mut keys);
        }
        let path = compact_plus(&self.js_expr(&i.path, false));
        let data = i.data.iter().map(|(k, v)| format!("{}: {}", json_key(k), self.include_value(i, k, v))).collect::<Vec<_>>().join(", ");
        let has = !i.children.is_empty();
        let base = if has { self.ids.push_component() } else { self.ids.next_component() };
        let id = self.format_id(&base);
        // listener: `{ "tên": (đối_số) => …, … }`; thân arrow giữ như tác giả viết, chỉ `emit`/`__`/`text` được phân giải (như PHP), tham số `: any` ở đầu ra TS
        let listeners = if i.listeners.is_empty() {
            String::new()
        } else {
            let items: Vec<String> = i.listeners.iter().map(|(n, e)| format!("\"{n}\": {}", self.listener_js(n, e))).collect();
            format!(", {{ {} }}", items.join(", "))
        };
        if !has {
            return Ok(format!("{indent}this.include({id}, {path}, parentElement, {}, {} ({{{data}}}){listeners})", Self::json_list(&keys), self.arrow_parent()));
        }
        // thẻ component có nội dung: mỗi mục một dòng, nội dung là `__ONE_CHILDREN_CONTENT__` (PHP `genImportInclude`)
        let mut parts: Vec<String> = i.data.iter().map(|(k, v)| format!("{}: {}", json_key(k), self.include_value(i, k, v))).collect();
        let (default, named) = i.slots();
        if !default.is_empty() {
            let list = self.children_list(&default, &format!("{indent}        "))?;
            parts.push(format!("__ONE_CHILDREN_CONTENT__: {} [\n{list}\n{indent}    ]", self.arrow_parent()));
        }
        // slot có tên: mỗi slot một factory riêng, dựng trong phạm vi của nơi dùng như `@children`
        for (name, nodes) in &named {
            let list = self.children_list(nodes, &format!("{indent}        "))?;
            parts.push(format!("{}: {} [\n{list}\n{indent}    ]", super::parser::slot_var(name), self.arrow_parent()));
        }
        self.ids.pop_scope();
        let inner = parts.iter().map(|p| format!("{indent}        {p}")).collect::<Vec<_>>().join(",\n");
        Ok(format!("{indent}this.include({id}, {path}, parentElement, {}, {} ({{\n{inner}\n{indent}    }}){listeners})", Self::json_list(&keys), self.arrow_parent()))
    }

    /// Giá trị một khoá dữ liệu của include. Thuộc tính tĩnh của thẻ component: `"giá trị"`, hoặc `` `giá trị` `` khi có dấu chấm VÀ thẻ có nội dung (đường `genImportInclude` của PHP đổi chuỗi kép thành template literal; thẻ tự đóng giữ `"…"`).
    fn include_value(&self, i: &Include, key: &str, v: &Expr) -> String {
        match v {
            Expr::Str(s) if i.static_keys.iter().any(|k| k == key) => {
                if s.contains('.') && !i.children.is_empty() {
                    format!("`{s}`")
                } else {
                    format!("\"{s}\"")
                }
            }
            _ => self.js_expr(v, false),
        }
    }

    /// `@for(i = a; i < b; i++)`: `this.__for("increment", a, b, …)` quanh vòng `for` thật; biến đếm vào khoá của mọi echo trong thân.
    fn count_block(&mut self, f: &Foreach, c: &CountLoop, indent: &str) -> R<String> {
        let base = self.ids.push_reactive("for");
        let mut keys = BTreeSet::new();
        self.state_vars(&c.start, &mut keys);
        self.state_vars(&c.end, &mut keys);
        self.loop_scopes.push(f.item.clone());
        let fresh = self.count_vars.insert(f.item.clone());
        let inner = format!("{indent}            ");
        let mut items = Vec::new();
        for ch in &f.children {
            items.push(self.node(ch, &inner)?);
        }
        if fresh {
            self.count_vars.remove(&f.item);
        }
        self.loop_scopes.pop();
        self.ids.pop_scope();
        let id = self.format_id(&base);
        let (start, end, var) = (self.js_expr(&c.start, false), self.js_expr(&c.end, false), &f.item);
        let loop_param = self.param("__loop");
        let mut lines = Vec::new();
        if keys.is_empty() {
            lines.push(format!("{indent}this.__for(\"increment\", {start}, {end}, ({loop_param}) => {{"));
        } else {
            lines.push(format!("{indent}this.reactive({id}, \"for\", parentReactive, parentElement, {}, {} {{", Self::json_list(&keys), self.arrow_reactive()));
            lines.push(format!("{indent}    return this.__for(\"increment\", {start}, {end}, ({loop_param}) => {{"));
        }
        lines.push(format!("{indent}        let __forOutput = [];"));
        lines.push(format!("{indent}        for (let {var} = {start}; {var} {} {end}; {var}++) {{", c.op));
        lines.push(format!("{indent}            __loop.setCurrentTimes({var});"));
        if !items.is_empty() {
            lines.push(format!("{indent}            __forOutput.push("));
            lines.push(items.join(",\n"));
            lines.push(format!("{indent}            );"));
        }
        lines.push(format!("{indent}        }}"));
        lines.push(format!("{indent}        return __forOutput;"));
        lines.push(format!("{indent}    }})"));
        if !keys.is_empty() {
            lines.push(format!("{indent}}})"));
        }
        Ok(lines.join("\n"))
    }

    fn foreach_block(&mut self, f: &Foreach, indent: &str) -> R<String> {
        if let Some(c) = &f.count {
            return self.count_block(f, c, indent);
        }
        let base = self.ids.push_reactive("foreach");
        let mut keys = BTreeSet::new();
        self.state_vars(&f.source, &mut keys);
        let key_js = f.key.as_ref().map(|k| self.js_expr(k, false));
        let depth = self.loop_scopes.len();
        let id_var = if depth == 0 {
            "__loopIdentity".to_string()
        } else {
            format!("__loopIdentity{}", depth + 1)
        };
        self.loop_scopes.push(key_js.clone().unwrap_or_else(|| id_var.clone()));
        let params = if self.ts {
            format!("({}: any, __loopKey: any, __loopIndex: any, __loop: any, {id_var}: any)", f.item)
        } else {
            format!("({}, __loopKey, __loopIndex, __loop, {id_var})", f.item)
        };
        let children = self.children_list(&f.children, &format!("{indent}        "))?;
        let memo = foreach_memo_mode(&children, &f.item, false, &keys, &self.state_names());
        self.loop_scopes.pop();
        self.ids.pop_scope();
        let id = self.format_id(&base);
        let array = self.js_expr(&f.source, false);
        let key_fn = match &key_js {
            Some(k) => format!(", ({}) => {k}", self.param(&f.item)),
            None => ", undefined".to_string(),
        };
        let tail = format!("{key_fn}, true, \"{base}\", {memo}");
        if keys.is_empty() {
            return Ok(format!("{indent}...this.__foreach({array}, {params} => [\n{children}\n{indent}]{tail})"));
        }
        Ok(format!(
            "{indent}this.reactive({id}, \"foreach\", parentReactive, parentElement, {}, {} {{\n{indent}    return this.__foreach({array}, {params} => [\n{children}\n{indent}    ]{tail})\n{indent}}})",
            Self::json_list(&keys),
            self.arrow_reactive()
        ))
    }

    /// Tên state mà biểu thức đọc (đã sắp xếp, không trùng).
    pub(super) fn state_vars(&self, e: &Expr, out: &mut BTreeSet<String>) {
        walk_names(e, &mut |name, called| {
            let symbol = self.symbols.get(name);
            if self.count_vars.contains(name) || symbol.is_some_and(|s| matches!(s.ty, SymbolType::State | SymbolType::Var | SymbolType::Computed)) {
                out.insert(name.to_string());
            }
            if called {
                out.extend(symbol.into_iter().flat_map(|s| s.reads.iter().cloned()));
            }
        });
    }

    fn json_list(values: &BTreeSet<String>) -> String {
        format!("[{}]", values.iter().map(|v| format!("\"{v}\"")).collect::<Vec<_>>().join(", "))
    }

    fn echo(&mut self, expr: &Expr, escaped: bool, indent: &str) -> R<String> {
        let mut keys = BTreeSet::new();
        self.state_vars(expr, &mut keys);
        let js = self.js_expr(expr, false);
        // trong vòng lặp mọi echo đều là `output` (id phải mang hậu tố theo dòng)
        if escaped && keys.is_empty() && self.loop_scopes.is_empty() {
            return Ok(format!("{indent}this.text(String({} ?? ''))", coalesce_operand(expr, &js)));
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

        // classes (thứ tự của PHP): tĩnh (`class=` rồi mục không điều kiện của @class), rồi mục có điều kiện của @class, cuối cùng token động của `class=`
        let mut items: Vec<String> = el.classes.iter().map(|c| format!("{{ type: 'static', value: \"{c}\" }}")).collect();
        if !self.scope_class.is_empty() {
            items.insert(0, format!("{{ type: 'static', value: \"{}\" }}", self.scope_class));
        }
        for c in el.class_items.iter().filter(|c| c.cond.is_none()) {
            items.push(format!("{{ type: 'static', value: \"{}\" }}", c.name));
        }
        for c in &el.class_items {
            if let Some(cond) = &c.cond {
                let mut keys = BTreeSet::new();
                self.state_vars(cond, &mut keys);
                items.push(format!("{{ type: 'binding', value: \"{}\", factory: () => {}, stateKeys: {} }}", c.name, self.js_expr(cond, false), Self::json_list(&keys)));
            }
        }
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
            parts.push(format!("events: {{ {} }}", self.events_js(&el.events)?));
            let mut mods: Vec<(&str, Vec<&str>)> = Vec::new();
            for ev in &el.events {
                for m in &ev.modifiers {
                    match mods.iter_mut().find(|(n, _)| *n == ev.name) {
                        Some((_, l)) => {
                            if !l.contains(&m.as_str()) {
                                l.push(m);
                            }
                        }
                        None => mods.push((&ev.name, vec![m])),
                    }
                }
            }
            if !mods.is_empty() {
                // `jsonList` của PHP sắp xếp theo chữ cái
                mods.iter_mut().for_each(|(_, l)| l.sort_unstable());
                let items = mods.iter().map(|(n, l)| format!("{n}: [{}]", l.iter().map(|m| format!("\"{m}\"")).collect::<Vec<_>>().join(", "))).collect::<Vec<_>>().join(", ");
                parts.push(format!("eventModifiers: {{ {items} }}"));
            }
        }
        if let Some(key) = &el.bind {
            parts.push(format!("bind: {{ key: '{key}' }}"));
        }
        if let Some(name) = &el.transition {
            parts.push(format!("transition: {{ name: '{name}' }}"));
        }
        if let Some(content) = &el.content {
            parts.push(self.textarea_content_js(content)?);
        }
        Ok(if parts.is_empty() { "{}".into() } else { format!("{{ {} }}", parts.join(", ")) })
    }

    /// `content: { factory: () => 'chữ' + String(x ?? '') + '\n' …, stateKeys: […] }` của `<textarea>`: văn bản tách ở mỗi xuống dòng, nối bằng ` + `.
    /// `{!! !!}` đi qua `this.decodeTextContent`.
    fn textarea_content_js(&self, content: &[Content]) -> R<String> {
        let (mut pieces, mut keys) = (Vec::new(), BTreeSet::new());
        for c in content {
            match c {
                Content::Text(t) => {
                    for line in t.split_inclusive('\n') {
                        let (body, nl) = match line.strip_suffix('\n') {
                            Some(b) => (b, true),
                            None => (line, false),
                        };
                        if !body.is_empty() {
                            pieces.push(format!("'{}'", js_text_literal(body)?));
                        }
                        if nl {
                            pieces.push("'\\n'".to_string());
                        }
                    }
                }
                Content::Echo { expr, escaped } => {
                    self.state_vars(expr, &mut keys);
                    let s = format!("String({} ?? '')", coalesce_operand(expr, &self.js_expr(expr, false)));
                    pieces.push(if *escaped { s } else { format!("this.decodeTextContent({s})") });
                }
            }
        }
        let factory = if pieces.is_empty() { "''".to_string() } else { pieces.join(" + ") };
        Ok(format!("content: {{ factory: () => {factory}, stateKeys: {} }}", Self::json_list(&keys)))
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
        // `<textarea>` không có cây con nên không mở phạm vi id (như phần tử void)
        let scoped = !el.void && el.content.is_none();
        let base = if scoped { self.ids.push_element(&el.tag) } else { self.ids.next_element(&el.tag) };
        let id = self.format_id(&base);
        let options = self.options(el)?;
        let options = self.hoist(options);
        if !scoped || el.children.is_empty() {
            if scoped {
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

    fn switch_block(&mut self, block: &IfBlock, subject: &Expr, indent: &str) -> R<String> {
        let base = self.ids.push_reactive("switch");
        let id = self.format_id(&base);
        let mut keys = BTreeSet::new();
        self.state_vars(subject, &mut keys);
        for (cond, _) in &block.branches {
            if let Some(c) = cond {
                self.state_vars(c, &mut keys);
            }
        }
        let mut lines = vec![
            format!("{indent}this.reactive({id}, \"switch\", parentReactive, parentElement, {}, {} {{", Self::json_list(&keys), self.arrow_reactive()),
            format!("{indent}    const reactiveContents = [];"),
            format!("{indent}    switch ({}) {{", self.js_expr(subject, false)),
        ];
        for (i, (cond, children)) in block.branches.iter().enumerate() {
            self.ids.push_case((i + 1) as i64);
            lines.push(match cond {
                Some(c) => format!("{indent}        case {}:", self.js_expr(c, false)),
                None => format!("{indent}        default:"),
            });
            let inner = format!("{indent}            ");
            let mut items = Vec::new();
            for ch in children {
                items.push(self.node(ch, &inner)?);
            }
            if !items.is_empty() {
                lines.push(format!("{inner}reactiveContents.push("));
                lines.push(items.join(",\n"));
                lines.push(format!("{inner});"));
            }
            lines.push(format!("{inner}break;"));
            self.ids.pop_scope();
        }
        lines.push(format!("{indent}    }}"));
        lines.push(format!("{indent}    return reactiveContents;"));
        lines.push(format!("{indent}}})"));
        self.ids.pop_scope();
        Ok(lines.join("\n"))
    }

    fn if_block(&mut self, block: &IfBlock, indent: &str) -> R<String> {
        if let Some(subject) = &block.switch {
            return self.switch_block(block, subject, indent);
        }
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

pub(super) fn decode_entities(s: &str) -> R<String> {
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
            "times" => Some('×'),
            "middot" => Some('·'),
            "hellip" => Some('…'),
            "mdash" => Some('—'),
            "ndash" => Some('–'),
            "laquo" => Some('«'),
            "raquo" => Some('»'),
            "copy" => Some('©'),
            "reg" => Some('®'),
            "trade" => Some('™'),
            "rarr" => Some('→'),
            "larr" => Some('←'),
            "uarr" => Some('↑'),
            "darr" => Some('↓'),
            "hearts" => Some('♥'),
            "bull" => Some('•'),
            "deg" => Some('°'),
            "plusmn" => Some('±'),
            "divide" => Some('÷'),
            "minus" => Some('−'),
            "euro" => Some('€'),
            "pound" => Some('£'),
            "yen" => Some('¥'),
            "cent" => Some('¢'),
            "sect" => Some('§'),
            "para" => Some('¶'),
            "lsquo" => Some('‘'),
            "rsquo" => Some('’'),
            "ldquo" => Some('“'),
            "rdquo" => Some('”'),
            "ne" => Some('≠'),
            "le" => Some('≤'),
            "ge" => Some('≥'),
            "infin" => Some('∞'),
            "check" => Some('✓'),
            "star" => Some('☆'),
            "starf" => Some('★'),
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
pub(super) fn walk_idents(e: &Expr, f: &mut dyn FnMut(&str)) {
    walk_names(e, &mut |n, _| f(n));
}

/// Mọi tên trong biểu thức, kèm cờ «được gọi» (`ham(…)`).
pub(super) fn walk_names(e: &Expr, f: &mut dyn FnMut(&str, bool)) {
    match e {
        Expr::Ident(n) => f(n, false),
        Expr::Member { obj, .. } => walk_names(obj, f),
        Expr::Index { obj, key, .. } => {
            walk_names(obj, f);
            walk_names(key, f);
        }
        Expr::Call { callee, args, .. } => {
            match callee.as_ref() {
                Expr::Ident(n) => f(n, true),
                other => walk_names(other, f),
            }
            args.iter().for_each(|a| walk_names(a, f));
        }
        Expr::Unary { expr, .. } | Expr::Cast { expr, .. } | Expr::Paren(expr) => walk_names(expr, f),
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
            walk_names(left, f);
            walk_names(right, f);
        }
        Expr::Ternary { cond, then, otherwise } => {
            walk_names(cond, f);
            walk_names(then, f);
            walk_names(otherwise, f);
        }
        Expr::Array(xs) => xs.iter().for_each(|x| walk_names(x, f)),
        Expr::Object(es) => es.iter().for_each(|en| match en {
            ObjectEntry::Flag(x) => walk_names(x, f),
            ObjectEntry::Pair(k, v) => {
                if let crate::expr::ObjectKey::Computed(c) = k {
                    walk_names(c, f);
                }
                walk_names(v, f);
            }
        }),
        Expr::Template(ps) => ps.iter().for_each(|p| {
            if let TemplatePart::Expr(x) = p {
                walk_names(x, f)
            }
        }),
        Expr::Arrow { body, .. } => walk_names(body, f),
        Expr::Block(items) => items.iter().for_each(|x| walk_names(x, f)),
        Expr::Assign { target, value } => {
            walk_names(target, f);
            walk_names(value, f);
        }
        _ => {}
    }
}

/// Khoá object theo kiểu JSON (PHP phát `{"tên": …}`).
fn json_key(k: &str) -> String {
    format!("\"{}\"", k.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Đường dẫn `a + 'b'`: PHP giữ nguyên văn bản đã chuẩn hoá của preprocessor, không có khoảng trắng quanh `+` (ngoài chuỗi nháy).
pub(super) fn compact_plus(js: &str) -> String {
    let (mut out, mut quote) = (String::with_capacity(js.len()), None::<char>);
    let chars: Vec<char> = js.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        match quote {
            Some(q) => {
                out.push(c);
                if c == q && chars.get(i.wrapping_sub(1)) != Some(&'\\') {
                    quote = None;
                }
            }
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                out.push(c);
            }
            None if c == ' ' && (chars.get(i + 1) == Some(&'+') || (i > 0 && chars[i - 1] == '+')) => {}
            None => out.push(c),
        }
    }
    out
}

/// Toán hạng trái của `?? ''`: JS cấm trộn `??` với `||`/`&&` không có ngoặc (`a || '' ?? ''` là lỗi cú pháp), nên bọc ngoặc khi biểu thức
/// cấp ngoài cùng là `||`/`&&`. Các biểu thức khác giữ nguyên để đầu ra không đổi.
fn coalesce_operand(expr: &Expr, js: &str) -> String {
    match expr {
        Expr::Logical { op: LogicalOp::And | LogicalOp::Or, .. } => format!("({js})"),
        _ => js.to_string(),
    }
}
