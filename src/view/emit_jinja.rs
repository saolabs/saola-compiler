//! Emitter `jinja` của IR view (đích SSR, lát 1): phần tử, văn bản, `{{ }}`/`{!! !!}`, marker `output`, id lớp `{viewId}-{id}`.
//! Cùng IR và cùng bộ sinh id với `emit_js`, nên id/marker chỉ có MỘT nguồn (xem SPEC §17). Mọi thứ chưa làm bị TỪ CHỐI, không phát gần đúng.
//!
//! Hợp đồng với client: marker là comment `<!--s:o:{{ __VIEW_ID__ }}-{id}-s-->` … `<!--s:o:{{ __VIEW_ID__ }}-{id}-e-->` (`MarkerRegistry.openComment`); id lớp của thẻ là
//! `{__VIEW_ID__}-{id}` (đúng như `@class([$__VIEW_ID__ . '-e1', …])` của Blade). Sự kiện, `@transition` là chỉ-CSR: bị bỏ, không để lại dấu vết.

use super::ast::*;
use super::emit_js::Emitter;
use super::parser::ViewError;
use crate::expr::{BinaryOp, Expr, LogicalOp, ObjectEntry, ObjectKey, TemplatePart, UnaryOp};
use crate::hydration::{hash, IdMode};
use crate::preprocessor::SymbolTable;
use std::collections::BTreeSet;

type R<T> = Result<T, ViewError>;

/// Hàm mà `saola-kit` PHẢI đăng ký trong MiniJinja (hợp đồng helper phía server; SPEC §17.14). Gọi tên khác khi SSR bị từ chối:
/// helper chỉ có ở client (`App.Helper.*`) không tồn tại ở Jinja, nên phát lời gọi sẽ lỗi lúc render.
pub const SSR_HELPERS: &[&str] = &["trans", "text", "__", "site_url", "site_app_url", "site_asset", "site_locale", "site_languages", "route", "href", "count", "sprintf", "json_encode", "range", "truthy", "empty", "index_of", "auth_user"];

thread_local! {
    /// Tên hàm định nghĩa trong `<script setup>` của view đang biên dịch: chạy được ở client nhưng KHÔNG tồn tại ở Jinja.
    static USER_FNS: std::cell::RefCell<std::collections::HashSet<String>> = Default::default();
}

/// Đặt tập hàm của script cho lần biên dịch SSR hiện tại (`compile_ssr` gọi trước khi phát).
pub(super) fn set_user_fns(names: std::collections::HashSet<String>) {
    USER_FNS.with(|u| *u.borrow_mut() = names);
}

fn no<T>(what: &str) -> R<T> {
    Err(ViewError::Unsupported(format!("SSR Jinja chưa hỗ trợ: {what}")))
}

/// Thân HTML Jinja của view (chưa có vỏ trang).
pub fn render(view: &View, symbols: &SymbolTable, scope_class: &str) -> R<String> {
    if let Some(ext) = &view.extends {
        return render_extends(view, ext, symbols, scope_class);
    }
    let mut e = Emitter::for_ssr(symbols, scope_class);
    // `@wrapper`: cặp marker `view` bao thân; client claim nó và (với component) đọc viewId của con từ đây
    let mut out = String::from("<!--s:v:{{ __VIEW_ID__ }}-s-->");
    for n in view.children.iter().filter(|n| n.head_section().is_none()) {
        node(&mut e, n, &mut out)?;
    }
    out.push_str("<!--s:v:{{ __VIEW_ID__ }}-e-->");
    Ok(out)
}

/// `{% block section__meta_… %}` của `@section('meta:…')` ở gốc view độc lập; đặt NGOÀI `{% block page %}` để view hệ thống in vào `<head>`.
pub fn head_sections(view: &View) -> R<String> {
    if view.extends.is_some() {
        return Ok(String::new());
    }
    let mut out = String::new();
    for (name, value) in view.children.iter().filter_map(|n| n.head_section()) {
        out.push_str(&format!("{{% block section__{} %}}{{{{ {} }}}}{{% endblock %}}", ident(name), jinja(value)?));
    }
    Ok(out)
}

/// View kế thừa layout: `{% extends %}` + mỗi `@block/@section` là một `{% block %}`. Chỉ `@block/@section` ở gốc được phát (như PHP/emit_js).
/// - id của trang giữ ở `__P…` (tên duy nhất theo layout + tên block, để chuỗi layout lồng nhau không ghi đè nhau);
/// - viewId của layout = `__VIEW_ID__ ~ '-{hash}'` (client khám phá id layout từ marker `s:v:` khác id trang);
/// - thân `@block` chạy lại với `__VIEW_ID__` = id trang (id phần tử/marker trong block thuộc về trang, không thuộc layout) và được bọc cặp marker `block`.
/// - section `@section('a:b', …)` thành block `section__a_b` (giá trị cho vỏ trang; layout của Rust chưa có `@yield`).
fn render_extends(view: &View, ext: &Extends, symbols: &SymbolTable, scope_class: &str) -> R<String> {
    use crate::view::ast::Layout;
    let layout = match &ext.layout {
        Layout::Literal(l) => format!("(__layout__ ~ {})", quote(l)),
        Layout::Concat(parts) => format!("({})", parts.join(" ~ ")),
    };
    let mut names = String::new();
    for n in &view.children {
        if let Node::Block { name, .. } | Node::LongSection { name, .. } | Node::Section { name, .. } = n {
            names.push_str(name);
        }
    }
    let tag = format!("{:x}", md5::compute(format!("{layout}{names}")));
    let (pid, lid) = (format!("__P{}", &tag[..8]), &tag[8..14]);
    let mut e = Emitter::for_ssr(symbols, scope_class);
    let mut out = format!("{{% set {pid} = __VIEW_ID__ %}}{{% set __VIEW_ID__ = __VIEW_ID__ ~ '-{lid}' %}}");
    for (k, v) in &ext.data {
        out.push_str(&format!("{{% set {k} = {} %}}", jinja(v)?));
    }
    out.push_str(&format!("{{% extends {layout} %}}"));
    for n in &view.children {
        match n {
            Node::Block { name, children, .. } => {
                e.ids.push_block(name);
                let mut body = String::new();
                for c in children {
                    node(&mut e, c, &mut body)?;
                }
                e.ids.pop_scope();
                out.push_str(&format!("{{% block {} %}}{{% set __VIEW_ID__ = {pid} %}}<!--s:b:{{{{ __VIEW_ID__ }}}}-block-{name}-s-->{body}<!--s:b:{{{{ __VIEW_ID__ }}}}-block-{name}-e-->{{% endblock %}}", ident(name)));
            }
            Node::Section { name, value, .. } => out.push_str(&format!("{{% block section__{} %}}{{% set __VIEW_ID__ = {pid} %}}{{{{ {} }}}}{{% endblock %}}", ident(name), jinja(value)?)),
            Node::LongSection { name, children, .. } => {
                let mut body = String::new();
                for c in children {
                    node(&mut e, c, &mut body)?;
                }
                out.push_str(&format!("{{% block section__{} %}}{{% set __VIEW_ID__ = {pid} %}}{body}{{% endblock %}}", ident(name)));
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Tên block Jinja từ tên block/section của `.sao` (`meta:title` → `meta_title`).
fn ident(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}

fn node(e: &mut Emitter, n: &Node, out: &mut String) -> R<()> {
    match n {
        Node::Text(t) => text(t, out),
        Node::Echo { expr, escaped } => echo(e, expr, *escaped, out),
        Node::Element(el) => element(e, el, out),
        Node::If(b) => if_block(e, b, out),
        Node::Foreach(f) => foreach(e, f, out),
        Node::Include(i) => include(e, i, out),
        // Blade: `{!! $__ONE_CHILDREN_CONTENT__ !!}` (không marker); chưa truyền thì rỗng
        Node::Children => {
            out.push_str("{{ __ONE_CHILDREN_CONTENT__ | default('') | safe }}");
            Ok(())
        }
        Node::Slot(name) => {
            out.push_str(&format!("{{{{ {} | default('') | safe }}}}", super::parser::slot_var(name)));
            Ok(())
        }
        Node::Fill { .. } => no("`#slot` ngoài thẻ component"),
        // layout: chỗ nhận `@block` của trang con = marker `blockoutlet` bao một `{% block %}` Jinja (xem `render_extends`)
        Node::BlockOutlet(name) => {
            let base = e.ids.next_block_outlet();
            let id = id_in_scope(e, &base);
            // Jinja cấm hai `{% block x %}` cùng tên (layout đặt `@useBlock('x')` ở nhiều nhánh `@if`): lần đầu định nghĩa, lần sau `self.x()` hiện lại cùng nội dung
            let n = ident(name);
            let body = if e.seen_blocks.insert(n.clone()) { format!("{{% block {n} %}}{{% endblock %}}") } else { format!("{{{{ self.{n}() }}}}") };
            out.push_str(&format!("<!--s:bo:{{{{ __VIEW_ID__ }}}}-{id}-s-->{body}<!--s:bo:{{{{ __VIEW_ID__ }}}}-{id}-e-->"));
            Ok(())
        }
        Node::Block { .. } | Node::Section { .. } | Node::LongSection { .. } | Node::CaseMark(_) => no("@block/@section/@case"),
    }
}

/// Id rút gọn kèm hậu tố của mọi vòng lặp đang mở: `e1l11-{{ __l1 }}` (cùng hình dạng với `-${khoá}` của JS).
fn id_in_scope(e: &Emitter, base: &str) -> String {
    let suffix: String = e.loop_scopes.iter().map(|v| format!("-{{{{ {v} }}}}")).collect();
    format!("{}{suffix}", hash(base, IdMode::Terse))
}

fn if_block(e: &mut Emitter, b: &IfBlock, out: &mut String) -> R<()> {
    if let Some(subject) = &b.switch {
        return switch_block(e, b, subject, out);
    }
    let base = e.ids.push_reactive("if");
    let id = id_in_scope(e, &base);
    out.push_str(&format!("<!--s:r:{{{{ __VIEW_ID__ }}}}-{id}-s-->"));
    for (i, (test, children)) in b.branches.iter().enumerate() {
        e.ids.push_case((i + 1) as i64);
        match (i, test) {
            (0, Some(c)) => out.push_str(&format!("{{% if {} %}}", cond(c)?)),
            (_, Some(c)) => out.push_str(&format!("{{% elif {} %}}", cond(c)?)),
            (_, None) => out.push_str("{% else %}"),
        }
        for ch in children {
            node(e, ch, out)?;
        }
        e.ids.pop_scope();
    }
    out.push_str("{% endif %}");
    e.ids.pop_scope();
    out.push_str(&format!("<!--s:r:{{{{ __VIEW_ID__ }}}}-{id}-e-->"));
    Ok(())
}

/// `@include(đường_dẫn, {…})` và thẻ component. Dữ liệu truyền bằng `{% with %}` quanh `{% include %}` (include của MiniJinja thấy phạm vi hiện tại);
/// nội dung con được bắt bằng `{% set %}…{% endset %}` (kết quả đã an toàn HTML) rồi đưa vào `__ONE_CHILDREN_CONTENT__`. Listener là chỉ-CSR: bỏ.
fn include(e: &mut Emitter, i: &Include, out: &mut String) -> R<()> {
    let has = !i.children.is_empty();
    let base = if has { e.ids.push_component() } else { e.ids.next_component() };
    let mut pairs = Vec::new();
    for (k, v) in &i.data {
        if !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || k.starts_with(|c: char| c.is_ascii_digit()) {
            return no("khoá dữ liệu của include không phải định danh Jinja");
        }
        pairs.push(format!("{k}={}", jinja(v)?));
    }
    let mut capture = String::new();
    if has {
        let (default, named) = i.slots();
        let group = ident(&hash(&base, IdMode::Terse));
        let all = (!default.is_empty()).then(|| ("default".to_string(), default)).into_iter().chain(named);
        for (name, nodes) in all {
            let var = if name == "default" { format!("__c_{group}") } else { format!("__c_{group}_{name}") };
            capture.push_str(&format!("{{% set {var} %}}"));
            for ch in &nodes {
                node(e, ch, &mut capture)?;
            }
            capture.push_str("{% endset %}");
            pairs.push(format!("{}={var}", super::parser::slot_var(&name)));
        }
        e.ids.pop_scope();
    }
    // viewId của view con: duy nhất theo vị trí include (và dòng lặp), để id lớp của con không đụng id của cha
    let mut vid = vec!["__VIEW_ID__".to_string(), quote(&format!("-{}", hash(&base, IdMode::Terse)))];
    for v in &e.loop_scopes {
        vid.push(quote("-"));
        vid.push(v.clone());
    }
    pairs.push(format!("__VIEW_ID__={}", vid.join(" ~ ")));
    let id = id_in_scope(e, &base);
    let path = jinja(&concat_path(&i.path))?;
    out.push_str(&capture);
    out.push_str(&format!("<!--s:c:{{{{ __VIEW_ID__ }}}}-{id}-s-->"));
    if pairs.is_empty() {
        out.push_str(&format!("{{% include {path} %}}"));
    } else {
        out.push_str(&format!("{{% with {} %}}{{% include {path} %}}{{% endwith %}}", pairs.join(", ")));
    }
    out.push_str(&format!("<!--s:c:{{{{ __VIEW_ID__ }}}}-{id}-e-->"));
    Ok(())
}

/// Đường dẫn view là chuỗi: `a + 'x'` của `.sao` nối chuỗi, ở Jinja phải là `~`.
fn concat_path(e: &Expr) -> Expr {
    match e {
        Expr::Binary { op: BinaryOp::Add, left, right } => Expr::Binary { op: BinaryOp::Concat, left: Box::new(concat_path(left)), right: Box::new(concat_path(right)) },
        other => other.clone(),
    }
}

/// Hàm toàn cục trong môi trường Jinja (minijinja + laravel-rust + saola-kit). Prop/biến vắng mặt trùng tên sẽ đọc ra hàm.
/// ponytail: danh sách tay; hàm app tự thêm qua `template.minijinja` chưa có ở đây.
const JINJA_GLOBALS: &[&str] = &[
    "range", "dict", "debug", "namespace", "error", "old", "session", "csrf_token", "csrf_field", "text", "trans", "__",
    "truthy", "empty", "index_of", "count", "sprintf", "json_encode", "auth_user", "site_locale", "href", "route",
    "site_url", "site_app_url", "site_asset", "site_languages",
];

/// Dòng khai báo đầu template: `@vars/@props` nhận từ dữ liệu (mặc định chỉ khi vắng), state/`let`/`const`/computed theo thứ tự nguồn
/// (state KHÔNG nhận từ dữ liệu: JS khởi tạo nó bằng literal đã khai, `commitConstructorData` → `update$n(0)`; cổng hydrate đã bắt lỗi này).
pub fn prelude(decls: &[super::shell::Decl], lower: &dyn Fn(&str) -> R<String>) -> R<String> {
    use super::shell::Decl;
    let mut out = String::new();
    for d in decls {
        match d {
            Decl::Data(vars) => {
                for v in vars {
                    let def = v.default.as_deref().map(lower).transpose()?;
                    if JINJA_GLOBALS.contains(&v.name.as_str()) {
                        // Tên trùng hàm toàn cục: vắng thì Jinja trả chính hàm đó (`default` không thay). Dữ liệu vào
                        // luôn là JSON nên chỉ nhận none/boolean/number/thứ lặp được; hàm thì coi như vắng.
                        let n = &v.name;
                        out.push_str(&format!(
                            "{{% set {n} = {n} if {n} is defined and ({n} is none or {n} is boolean or {n} is number or {n} is iterable) else {} %}}",
                            def.as_deref().unwrap_or("none")
                        ));
                    } else if let Some(def) = def {
                        out.push_str(&format!("{{% set {0} = {0} | default({1}) %}}", v.name, def));
                    }
                }
            }
            Decl::State(states) => {
                for st in states {
                    out.push_str(&format!("{{% set {} = {} %}}", st.name, st.initial));
                }
            }
            Decl::Computed(cs) => {
                for c in cs {
                    out.push_str(&format!("{{% set {} = {} %}}", c.name, c.value));
                }
            }
            Decl::Plain { name, value, .. } => out.push_str(&format!("{{% set {name} = {value} %}}")),
        }
    }
    Ok(out)
}

/// `@switch`: Jinja không có switch → `{% set %}` giá trị rồi chuỗi `if/elif`; `@default` luôn là `else` cuối (JS chỉ rơi vào default khi không case nào khớp).
/// Id nhánh theo VỊ TRÍ nguồn (`push_case(i+1)`) như `emit_js`.
fn switch_block(e: &mut Emitter, b: &IfBlock, subject: &Expr, out: &mut String) -> R<()> {
    let base = e.ids.push_reactive("switch");
    let id = id_in_scope(e, &base);
    let var = format!("__sw_{}", ident(&hash(&base, IdMode::Terse)));
    out.push_str(&format!("<!--s:r:{{{{ __VIEW_ID__ }}}}-{id}-s-->{{% set {var} = {} %}}", jinja(subject)?));
    let mut bodies: Vec<(Option<&Expr>, String)> = Vec::new();
    for (i, (test, children)) in b.branches.iter().enumerate() {
        e.ids.push_case((i + 1) as i64);
        let mut body = String::new();
        for ch in children {
            node(e, ch, &mut body)?;
        }
        e.ids.pop_scope();
        bodies.push((test.as_ref(), body));
    }
    let mut first = true;
    for (test, body) in bodies.iter().filter(|(t, _)| t.is_some()) {
        out.push_str(&format!("{{% {} {var} == {} %}}{body}", if first { "if" } else { "elif" }, jinja(test.unwrap())?));
        first = false;
    }
    if let Some((_, body)) = bodies.iter().find(|(t, _)| t.is_none()) {
        out.push_str(&if first { body.clone() } else { format!("{{% else %}}{body}") });
    }
    if !first {
        out.push_str("{% endif %}");
    }
    e.ids.pop_scope();
    out.push_str(&format!("<!--s:r:{{{{ __VIEW_ID__ }}}}-{id}-e-->"));
    Ok(())
}

/// `@for(i = a; i < b; i++)` → `{% for i in range(a, b) %}`; id trong thân có hậu tố `-{{ i }}` (biến đếm là khoá dòng, như JS).
fn count_loop(e: &mut Emitter, f: &Foreach, c: &CountLoop, out: &mut String) -> R<()> {
    let base = e.ids.push_reactive("for");
    let mut keys = BTreeSet::new();
    e.state_vars(&c.start, &mut keys);
    e.state_vars(&c.end, &mut keys);
    e.loop_scopes.push(f.item.clone());
    let mut body = String::new();
    for ch in &f.children {
        node(e, ch, &mut body)?;
    }
    e.loop_scopes.pop();
    e.ids.pop_scope();
    let marker = if keys.is_empty() { None } else { Some(id_in_scope(e, &base)) };
    if let Some(id) = &marker {
        out.push_str(&format!("<!--s:r:{{{{ __VIEW_ID__ }}}}-{id}-s-->"));
    }
    let end = if c.op == "<=" { format!("({}) + 1", jinja(&c.end)?) } else { jinja(&c.end)? };
    out.push_str(&format!("{{% for {} in range({}, {end}) %}}{body}{{% endfor %}}", f.item, jinja(&c.start)?));
    if let Some(id) = &marker {
        out.push_str(&format!("<!--s:r:{{{{ __VIEW_ID__ }}}}-{id}-e-->"));
    }
    Ok(())
}

fn foreach(e: &mut Emitter, f: &Foreach, out: &mut String) -> R<()> {
    if let Some(c) = &f.count {
        return count_loop(e, f, c, out);
    }
    let base = e.ids.push_reactive("foreach");
    let mut keys = BTreeSet::new();
    e.state_vars(&f.source, &mut keys);
    // biến định danh dòng: `loop.index0` (mặc định, như `__loopIdentity`) hoặc biểu thức `@key`; gán vào `__l{độ sâu}` vì `loop` bị vòng trong che
    let var = format!("__l{}", e.loop_scopes.len() + 1);
    let ident = match &f.key {
        Some(k) => jinja(k)?,
        None => "loop.index0".to_string(),
    };
    e.loop_scopes.push(var.clone());
    let mut body = String::new();
    for ch in &f.children {
        node(e, ch, &mut body)?;
    }
    e.loop_scopes.pop();
    e.ids.pop_scope();
    // cùng quyết định với `emit_js::foreach_block`: nguồn đụng state → bọc `reactive` (marker); không thì chỉ là dòng lặp trần
    let marker = if keys.is_empty() { None } else { Some(id_in_scope(e, &base)) };
    if let Some(id) = &marker {
        out.push_str(&format!("<!--s:r:{{{{ __VIEW_ID__ }}}}-{id}-s-->"));
    }
    out.push_str(&format!("{{% for {} in {} %}}{{% set {var} = {ident} %}}{body}{{% endfor %}}", f.item, jinja(&f.source)?));
    if let Some(id) = &marker {
        out.push_str(&format!("<!--s:r:{{{{ __VIEW_ID__ }}}}-{id}-e-->"));
    }
    Ok(())
}

/// Văn bản nguyên văn chứa `{{`, `{%`, `{#` (vd trang tài liệu) → in lại đúng chữ đó bằng biểu thức Jinja.
pub(super) fn escape_literal(t: &str) -> String {
    t.replace("{{", "{{ '{{' }}").replace("{%", "{{ '{%' }}").replace("{#", "{{ '{#' }}")
}

fn text(t: &str, out: &mut String) -> R<()> {
    out.push_str(&escape_literal(t));
    Ok(())
}

fn echo(e: &mut Emitter, expr: &Expr, escaped: bool, out: &mut String) -> R<()> {
    let mut keys = BTreeSet::new();
    e.state_vars(expr, &mut keys);
    let mut j = jinja(expr)?;
    // JS in `String(x ?? '')`: null/undefined là rỗng, còn Jinja in `None`. Biểu thức không thể là null (literal chuỗi/số/bool, nối `~`) thì không cần.
    if !matches!(expr, Expr::Str(_) | Expr::Num(_) | Expr::Bool(_) | Expr::Template(_)) {
        j = format!("'' if ({j}) is none else ({j})");
    }
    let body = if escaped { format!("{{{{ {j} }}}}") } else { format!("{{{{ {j} | safe }}}}") };
    // cùng quyết định với `emit_js::echo`: echo thoát, không phụ thuộc state, ngoài vòng lặp là text thường (không marker)
    if escaped && keys.is_empty() && e.loop_scopes.is_empty() {
        out.push_str(&body);
        return Ok(());
    }
    let base = e.ids.next_output();
    let id = id_in_scope(e, &base);
    out.push_str(&format!("<!--s:o:{{{{ __VIEW_ID__ }}}}-{id}-s-->{body}<!--s:o:{{{{ __VIEW_ID__ }}}}-{id}-e-->"));
    Ok(())
}

/// `<input @bind(x)>`: chữ ban đầu nằm sẵn trong HTML, như `<textarea @bind(x)>`; client đặt lại `.value` lúc hydrate.
/// Mật khẩu không in ra HTML; checkbox, radio, file không dùng `value` làm nội dung.
fn bound_value(el: &Element) -> R<String> {
    const NOT_TEXT: [&str; 4] = ["password", "checkbox", "radio", "file"];
    let (Some(key), "input") = (&el.bind, el.tag.as_str()) else { return Ok(String::new()) };
    if el.attrs.iter().any(|a| a.name.eq_ignore_ascii_case("value")) {
        return Ok(String::new());
    }
    let text = match el.attrs.iter().find(|a| a.name.eq_ignore_ascii_case("type")).map(|a| &a.value) {
        Some(AttrValue::Static(t)) if NOT_TEXT.contains(&t.to_ascii_lowercase().as_str()) => return Ok(String::new()),
        Some(AttrValue::Binding(t)) => match t.parts.as_slice() {
            [TemplatePart::Expr(x)] => format!(" and ({}) not in {NOT_TEXT:?}", jinja(x)?),
            _ => return Ok(String::new()),
        },
        _ => String::new(),
    };
    let value = jinja(&Expr::Ident(key.clone()))?;
    Ok(format!("{{% set __a = {value} | default(none) %}}{{% if __a is not none and __a is not false and __a != ''{text} %}} value=\"{{{{ __a }}}}\"{{% endif %}}"))
}

fn element(e: &mut Emitter, el: &Element, out: &mut String) -> R<()> {
    // cùng cách cấp id với `emit_js::html`: phần tử có cây con mở phạm vi id, phần tử void/rỗng thì không
    // như `emit_js::html`: `<textarea>` (nội dung là chuỗi) và phần tử void không mở phạm vi id
    let scoped = !el.void && el.content.is_none();
    let base = if scoped { e.ids.push_element(&el.tag) } else { e.ids.next_element(&el.tag) };
    let id = id_in_scope(e, &base);
    out.push_str(&format!("<{} class=\"{{{{ __VIEW_ID__ }}}}-{id}", el.tag));
    // thứ tự như `emit_js::options`: scope, class tĩnh, mục @class không điều kiện, mục có điều kiện, token động của `class=`
    if !e.scope_class.is_empty() {
        out.push(' ');
        out.push_str(&e.scope_class.clone());
    }
    for c in &el.classes {
        out.push(' ');
        out.push_str(c);
    }
    for c in el.class_items.iter().filter(|c| c.cond.is_none()) {
        out.push(' ');
        out.push_str(&c.name);
    }
    for c in &el.class_items {
        if let Some(cond) = &c.cond {
            out.push_str(&format!(" {{{{ {} if {} else '' }}}}", quote(&c.name), cond_expr(cond)?));
        }
    }
    for d in &el.dynamic_classes {
        out.push(' ');
        out.push_str(&template_text(d)?);
    }
    out.push('"');
    for a in &el.attrs {
        if a.name.eq_ignore_ascii_case("class") {
            return no("thuộc tính class lặp");
        }
        out.push(' ');
        out.push_str(&a.name);
        match &a.value {
            AttrValue::True => {}
            AttrValue::Static(v) => {
                out.push_str(&format!("=\"{}\"", escape_literal(&v.replace('"', "&quot;"))));
            }
            AttrValue::Binding(t) => {
                // bỏ lệnh `out.push_str(&a.name)` đã chạy: dựng lại cả thuộc tính
                let cut = out.len() - a.name.len() - 1;
                out.truncate(cut);
                match t.parts.as_slice() {
                    // `name="{{ expr }}"`: null/false → bỏ thuộc tính (như `setAttribute` của client với binding rỗng)
                    [TemplatePart::Expr(x)] => out.push_str(&format!("{{% set __a = {} %}}{{% if __a is not none and __a is not false %}} {}=\"{{{{ __a }}}}\"{{% endif %}}", jinja(x)?, a.name)),
                    _ => out.push_str(&format!(" {}=\"{}\"", a.name, template_text(t)?)),
                }
            }
        }
    }
    for p in &el.props {
        out.push_str(&format!("{{% if {} %}} {}{{% endif %}}", cond_expr(&p.expr)?, p.name));
    }
    out.push_str(&bound_value(el)?);
    out.push('>');
    if let Some(parts) = &el.content {
        // `<textarea>`: nội dung là văn bản có nội suy (không marker; client đặt lại từ `content`). Dòng trống đầu bị HTML parser nuốt → bù một dòng.
        let mut body = String::new();
        for p in parts {
            match p {
                Content::Text(t) => body.push_str(&escape_literal(t)),
                Content::Echo { expr, escaped: true } => body.push_str(&str_of(expr)?),
                Content::Echo { .. } => return no("`{!! !!}` trong <textarea>"),
            }
        }
        if body.starts_with('\n') {
            body.insert(0, '\n');
        }
        out.push_str(&body);
        out.push_str(&format!("</{}>", el.tag));
        return Ok(());
    }
    if scoped {
        for c in &el.children {
            node(e, c, out)?;
        }
        e.ids.pop_scope();
        out.push_str(&format!("</{}>", el.tag));
    } else if !super::parser::VOID_ELEMENTS.contains(&el.tag.as_str()) {
        // `<path/>`, `<div/>`: HTML bỏ qua dấu `/`, thiếu thẻ đóng thì phần tử kế tiếp bị lồng vào trong (SVG mất nét)
        out.push_str(&format!("</{}>", el.tag));
    }
    Ok(())
}

// ─── biểu thức → Jinja ──────────────────────────────────────────────────────────────────────────────────────

pub(super) fn jinja(e: &Expr) -> R<String> {
    Ok(match e {
        Expr::Null => "none".into(),
        Expr::Bool(b) => if *b { "true" } else { "false" }.into(),
        Expr::Num(n) => n.clone(),
        Expr::Str(s) => quote(s),
        Expr::Ident(n) if matches!(n.as_str(), "none" | "None" | "true" | "false" | "True" | "False" | "loop") => return no(&format!("biến tên `{n}` (từ khoá của Jinja)")),
        Expr::Ident(n) => n.clone(),
        // `x.length` của JS là số phần tử/ký tự: Jinja phải dùng bộ lọc `length`
        Expr::Member { obj, name, optional: false } if name == "length" => format!("({} | length)", jinja(obj)?),
        Expr::Member { obj, name, optional: false } => format!("{}.{name}", jinja(obj)?),
        Expr::Index { obj, key, optional: false } => format!("{}[{}]", jinja(obj)?, jinja(key)?),
        // `a?.b` / `a?.[k]`: null/undefined ở vế trái → null (không lỗi)
        Expr::Member { obj, name, optional: true } => {
            let o = jinja(obj)?;
            format!("({o}.{name} if ({o} is defined and {o} is not none) else none)")
        }
        Expr::Index { obj, key, optional: true } => {
            let o = jinja(obj)?;
            format!("({o}[{}] if ({o} is defined and {o} is not none) else none)", jinja(key)?)
        }
        Expr::Cast { expr, .. } => jinja(expr)?,
        // `a ?? b`: chỉ null/undefined mới rơi sang `b` (khác `||`)
        Expr::Logical { op: LogicalOp::Nullish, left, right } => {
            let l = jinja(left)?;
            format!("({l} if ({l} is defined and {l} is not none) else {})", jinja(right)?)
        }
        // `a || b`, `a && b` ở vị trí GIÁ TRỊ trả toán hạng theo truthiness JS (ở vị trí điều kiện đi qua `cond`, thành bool)
        Expr::Logical { op: LogicalOp::Or, left, right } => {
            let l = jinja(left)?;
            format!("({l} if truthy({l}) else {})", jinja(right)?)
        }
        Expr::Logical { op: LogicalOp::And, left, right } => {
            let l = jinja(left)?;
            format!("({} if truthy({l}) else {l})", jinja(right)?)
        }
        // `@useAuth` = `auth().user()`: người dùng đang đăng nhập (hoặc null) — server cấp bằng helper `auth_user()`; `auth().check()` = đã đăng nhập
        Expr::Call { callee, args, optional: false }
            if args.is_empty()
                && matches!(&**callee, Expr::Member { obj, name, optional: false } if (name == "user" || name == "check")
                    && matches!(&**obj, Expr::Call { callee: c, args: a, optional: false } if a.is_empty() && matches!(&**c, Expr::Ident(n) if n == "auth"))) =>
        {
            let Expr::Member { name, .. } = &**callee else { unreachable!() };
            if name == "check" { "(auth_user() is not none)".into() } else { "auth_user()".into() }
        }
        // vài phương thức JS có tương đương Jinja hiển nhiên; phương thức khác bị từ chối
        Expr::Call { callee, args, optional: false } if matches!(&**callee, Expr::Member { optional: false, .. }) => {
            let Expr::Member { obj, name, .. } = &**callee else { unreachable!() };
            let o = jinja(obj)?;
            let a = args.iter().map(jinja).collect::<R<Vec<_>>>()?;
            match (name.as_str(), a.as_slice()) {
                ("indexOf", [x]) => format!("index_of({o}, {x})"),
                ("includes", [x]) => format!("({x} in {o})"),
                ("slice", [from]) => format!("{o}[{from}:]"),
                ("slice", [from, to]) => format!("{o}[{from}:{to}]"),
                ("startsWith", [x]) => format!("(({o} | string)[:({x} | length)] == {x})"),
                ("toUpperCase", []) => format!("({o} | upper)"),
                ("toLowerCase", []) => format!("({o} | lower)"),
                ("trim", []) => format!("({o} | trim)"),
                ("join", [sep]) => format!("({o} | join({sep}))"),
                _ => return no(&format!("phương thức `.{name}(…)`")),
            }
        }
        Expr::Call { callee, optional: false, .. } if matches!(&**callee, Expr::Ident(n) if USER_FNS.with(|u| u.borrow().contains(n))) => {
            let Expr::Ident(n) = &**callee else { unreachable!() };
            return no(&format!("hàm `{n}(…)` của <script setup> (chỉ chạy ở client)"));
        }
        Expr::Call { callee, optional: false, .. } if matches!(&**callee, Expr::Ident(n) if crate::expr::lower_js::JS_BUILTINS.contains(&n.as_str())) => {
            let Expr::Ident(n) = &**callee else { unreachable!() };
            return no(&format!("hàm có sẵn của JS `{n}(…)` (Jinja không có tương đương xác định)"));
        }
        Expr::Call { callee, args, optional: false } if matches!(**callee, Expr::Ident(_)) => {
            let Expr::Ident(n) = &**callee else { unreachable!() };
            if !SSR_HELPERS.contains(&n.as_str()) {
                return no(&format!("helper `{n}(…)` không có trong danh sách helper SSR"));
            }
            let a = args.iter().map(jinja).collect::<R<Vec<_>>>()?;
            format!("{}({})", jinja(callee)?, a.join(", "))
        }
        Expr::Paren(x) => format!("({})", jinja(x)?),
        Expr::Unary { op: UnaryOp::Not, expr } => format!("(not {})", jinja(expr)?),
        Expr::Unary { op: UnaryOp::Neg, expr } => format!("(-{})", jinja(expr)?),
        Expr::Binary { op, left, right } => {
            let o = match op {
                // JS `+` nối chuỗi khi một vế là chuỗi (kể cả `2 + 'x'`), còn `+` của MiniJinja chỉ nối khi cả hai vế là chuỗi → dùng `~`.
                BinaryOp::Add if is_str_lit(left) || is_str_lit(right) => "~",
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
                BinaryOp::Concat => "~",
                _ => return no("toán tử `//`, `**`, `in`"),
            };
            format!("({} {o} {})", jinja(left)?, jinja(right)?)
        }
        Expr::Ternary { cond: c, then, otherwise } => format!("({} if {} else {})", jinja(then)?, cond(c)?, jinja(otherwise)?),
        Expr::Array(items) => format!("[{}]", items.iter().map(jinja).collect::<R<Vec<_>>>()?.join(", ")),
        Expr::Object(entries) => {
            let mut parts = Vec::new();
            for en in entries {
                match en {
                    ObjectEntry::Pair(ObjectKey::Ident(k) | ObjectKey::Str(k), v) => parts.push(format!("{}: {}", quote(k), jinja(v)?)),
                    _ => return no("object có khoá tính toán hoặc mục cờ"),
                }
            }
            format!("{{{}}}", parts.join(", "))
        }
        Expr::Template(parts) => {
            let mut items = Vec::new();
            for p in parts {
                items.push(match p {
                    TemplatePart::Text(t) => quote(t),
                    TemplatePart::Expr(x) => jinja(x)?,
                });
            }
            format!("({})", items.join(" ~ "))
        }
        other => return no(&format!("dạng biểu thức `{}`", format!("{other:?}").chars().take(60).collect::<String>())),
    })
}

/// Biểu thức ở chỗ cần đúng/sai (`@if`, điều kiện `?:`, vế của `&&`/`||`/`!`): truthiness của JS, không phải của Jinja
/// (`[]`/`{}` truthy ở JS, falsy ở Jinja). Phép so sánh, `in` và literal bool đã là bool nên giữ nguyên; còn lại bọc `truthy(…)`
/// — hàm do `saola-kit` đăng ký, hợp đồng: false/null/undefined/0/NaN/'' là sai, mọi thứ khác (kể cả `[]`, `{}`, `'0'`) là đúng.
fn cond(e: &Expr) -> R<String> {
    Ok(match e {
        Expr::Paren(x) => format!("({})", cond(x)?),
        Expr::Bool(_) => jinja(e)?,
        Expr::Unary { op: UnaryOp::Not, expr } => format!("(not {})", cond(expr)?),
        Expr::Binary { op: BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge | BinaryOp::Eq | BinaryOp::LooseEq | BinaryOp::Ne | BinaryOp::LooseNe, .. } => jinja(e)?,
        Expr::Logical { op: LogicalOp::And, left, right } => format!("({} and {})", cond(left)?, cond(right)?),
        Expr::Logical { op: LogicalOp::Or, left, right } => format!("({} or {})", cond(left)?, cond(right)?),
        _ => format!("truthy({})", jinja(e)?),
    })
}

fn cond_expr(e: &Expr) -> R<String> {
    cond(e)
}

/// In giá trị như `String(x ?? '')` của JS: null → rỗng.
fn str_of(e: &Expr) -> R<String> {
    let j = jinja(e)?;
    Ok(if matches!(e, Expr::Str(_) | Expr::Num(_) | Expr::Bool(_) | Expr::Template(_)) { format!("{{{{ {j} }}}}") } else { format!("{{{{ '' if ({j}) is none else ({j}) }}}}") })
}

/// Chuỗi có nội suy (token class động, thuộc tính nhiều mảnh) → văn bản Jinja.
fn template_text(t: &AttrTemplate) -> R<String> {
    let mut out = String::new();
    for p in &t.parts {
        match p {
            TemplatePart::Text(x) => out.push_str(&escape_literal(&x.replace('"', "&quot;"))),
            TemplatePart::Expr(x) => out.push_str(&str_of(x)?),
        }
    }
    Ok(out)
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'").replace('\n', "\\n"))
}

fn is_str_lit(e: &Expr) -> bool {
    match e {
        Expr::Str(_) | Expr::Template(_) => true,
        Expr::Paren(x) => is_str_lit(x),
        Expr::Binary { op: BinaryOp::Add | BinaryOp::Concat, left, right } => is_str_lit(left) || is_str_lit(right),
        _ => false,
    }
}
