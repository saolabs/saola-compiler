//! Emitter SwiftUI (N1 của `docs/NATIVE_CODEGEN_PLAN_2026-12-09.md`): một view `.sao` thành một `struct …: View`.
//!
//! Phạm vi N1: phần tử HTML thông dụng (bảng thẻ ở `element`), `{{ }}`, `#if/#else`, `#foreach` (+ `#key`), `@click`, `@submit`,
//! `@bind`, `@disabled`, khai báo `@vars/@state`. Hàm trong `<script setup>` KHÔNG được dịch: template gọi chúng như method của
//! view, bản cài đặt là `extension` viết tay (`*.native.swift`). Mọi thứ ngoài phạm vi là `ViewError::Unsupported` có tên cụ thể,
//! không bao giờ dịch sai trong im lặng. Runtime phía Swift là `SaolaNative` (`native/swift/`).
use super::emit_js::decode_entities;
use super::layout;
use super::shell::{self, Decl, StateDecl};
use super::ts::{self, Func, Param, Stmt, Ty, AWAIT};
use super::style::{AttrVal, ElemInfo, EmptyState, Scheme};
use super::swift_style::{Align, Flow, Justify, Look, Parent, StyleNode, Styler};
use super::{check_scope, parse_scripts, parse_view, strip_await, strip_cache, Element, Foreach, IfBlock, Node, View, ViewError};
use crate::expr::{parse_expr, BinaryOp, Expr, LogicalOp, ObjectEntry, ObjectKey, TemplatePart, UnaryOp};
use crate::source::SourceParts;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use super::style::trim_f;

type R<T> = Result<T, ViewError>;

thread_local! {
    /// Ngôn ngữ đích của lượt dịch đang chạy: `false` = Swift (SwiftUI), `true` = Kotlin (Compose). Đặt ở đầu mỗi `compile_*`;
    /// tầng biểu thức/câu lệnh (`Cx`) dùng chung cho cả hai nên chỉ khác ở chỗ cú pháp (ba ngôi, closure, await, literal).
    static KOTLIN: Cell<bool> = const { Cell::new(false) };
}

mod compose;
pub use compose::{compile_compose_css, routes_kotlin};

pub(super) fn set_kotlin(on: bool) {
    KOTLIN.with(|k| k.set(on));
}

pub(super) fn kt() -> bool {
    KOTLIN.with(|k| k.get())
}

fn unsupported<T>(what: impl Into<String>) -> R<T> {
    Err(ViewError::Unsupported(what.into()))
}

const NATIVE_HELPERS: &[&str] = &[
    "isset", "empty", "is_null", "is_array", "is_string", "is_numeric", "is_object", "is_bool", "is_int", "is_float",
    "count", "sizeof", "intval", "floatval", "strval", "boolval", "gettype",
    "strlen", "mb_strlen", "substr", "mb_substr", "trim", "ltrim", "rtrim", "strtolower", "strtoupper", "mb_strtolower", "mb_strtoupper",
    "ucfirst", "lcfirst", "ucwords", "str_replace", "str_ireplace", "explode", "implode", "str_repeat", "str_pad",
    "str_contains", "str_starts_with", "str_ends_with", "str_word_count", "str_split", "substr_count", "substr_replace",
    "nl2br", "wordwrap", "chunk_split", "sprintf", "strpos", "stripos", "strrpos", "str_getcsv",
    "htmlspecialchars", "htmlspecialchars_decode", "escapeHtml", "escString", "strip_tags", "addslashes", "stripslashes",
    "urlencode", "rawurlencode", "urldecode", "rawurldecode", "base64_encode", "base64_decode", "md5", "sha1", "crc32",
    "array_merge", "array_keys", "array_values", "array_reverse", "array_unique", "array_slice", "array_map", "array_filter",
    "array_reduce", "array_find", "array_find_key", "array_column", "array_combine", "array_chunk", "array_pad", "array_flip",
    "array_sum", "array_product", "array_count_values", "array_fill", "array_fill_keys", "array_intersect", "array_diff",
    "array_intersect_key", "array_diff_key", "array_search", "in_array", "array_key_exists", "ksort", "krsort", "uksort",
    "range", "head", "last",
    "min", "max", "abs", "ceil", "floor", "round", "sqrt", "pow", "log", "log10", "exp", "fmod", "intdiv",
    "pi", "rand", "mt_rand", "array_rand",
    "json_encode", "json_decode", "number_format", "formatNumber", "formatCurrency",
    "time", "microtime", "date", "strtotime", "mktime", "formatDate", "diffInDays", "diffInHours", "diffInMinutes", "diffInSeconds",
    "__", "trans", "lang", "text", "choice", "trans_choice", "getLocale", "setLocale", "getLanguageScope",
    "initTranslations", "applyLanguageConfig", "installLanguage",
    "slug", "truncate", "deepClone", "data_get", "data_set", "old", "url", "asset", "uniqid",
    "execute", "exec", "dump", "var_dump", "print_r", "class_exists", "function_exists", "setConfig", "isAuth", "contains",
];

/// Kết quả: mã Swift và các điều đáng báo (layout web bị thay bằng layout hệ thống…).
/// `{!! !!}` in HTML thô; native không có trình dựng HTML nên chuỗi hiện nguyên văn: báo, đừng im lặng.
pub(super) const RAW_ECHO_NOTE: &str = "`{!! !!}` (HTML thô) không dựng được trên native: hiện nguyên văn dạng chữ; gửi dữ liệu có cấu trúc (khối, đoạn) rồi render bằng thẻ";
/// Thẻ viết trong view, khi native vẽ nó bằng thẻ khác (`<div contenteditable data-native-model>` → `textarea`).
const CSS_TAG: &str = "data-native-css-tag";

fn css_tag(e: &Element) -> Option<&str> {
    e.attrs.iter().find(|a| a.name == CSS_TAG).and_then(|a| match &a.value {
        super::AttrValue::Static(t) => Some(t.as_str()),
        _ => None,
    })
}

/// Nơi CSS đặt màu chữ gợi ý: `::placeholder` của ô nhập, `:empty::before { content: attr(data-placeholder) }` của `contenteditable`.
fn hint_pseudo(e: &Element) -> &'static str {
    if css_tag(e).is_some() { "before" } else { "placeholder" }
}


#[derive(Debug, PartialEq, Eq)]
pub struct SwiftOutput {
    pub code: String,
    pub warnings: Vec<String>,
}

/// `name`: tên struct; `source`: tên tệp ghi trong chú thích; `load`: nạp layout (`layouts.x` → view đã parse) hoặc `None` để dùng layout
/// hệ thống `NativeShell` (ưu tiên 4 ở §2.2: layout web không có nghĩa trên native, nội dung các `@block` của trang đi vào khung hệ thống).
pub fn compile_swiftui(parts: &SourceParts, name: &str, source: &str, load: Option<&dyn Fn(&str) -> Option<View>>) -> R<SwiftOutput> {
    compile_swiftui_css(parts, name, source, load, &[])
}

pub(super) fn native_parts<'a>(parts: &'a SourceParts) -> R<(std::borrow::Cow<'a, SourceParts>, Vec<Decl>, bool)> {
    let parts = super::with_shortcuts(std::borrow::Cow::Borrowed(parts))?;
    let mut uses_auth = false;
    let mut transformed = Vec::with_capacity(parts.declarations.len());
    let mut auth_count = 0usize;
    for d in &parts.declarations {
        if let Some((line, type_only)) = super::imports::js_import_decl(d) {
            if type_only {
                continue;
            }
            // module TS của app được dịch sang Swift/Kotlin chạy trên runtime JS (`jsmod`); chưa cài cầu nối (desktop) thì từ chối như trước
            if super::jsmod::bridge::active() {
                super::jsmod::bridge::record(&line).map_err(|e| ViewError::Unsupported(format!("native: {e}: {line}")))?;
                continue;
            }
            return unsupported(format!("native: import JS/TS cần triển khai runtime tương ứng: {line}"));
        }
        let trim = d.trim();
        let lower = trim.to_ascii_lowercase();
        if lower == "@useauth" || (lower.starts_with("@useauth") && lower.trim_end().ends_with(')') && lower["@useauth".len()..lower.len() - 1].trim() == "(") {
            auth_count += 1;
            if auth_count > 1 {
                return Err(ViewError::Structure("@useAuth khai báo hai lần".into()));
            }
            uses_auth = true;
            transformed.push("@computed(__auth__: any = App.Auth.user())".to_string());
        } else {
            transformed.push(d.clone());
        }
    }
    if uses_auth && parts.declarations.iter().any(|d| !d.trim().to_ascii_lowercase().starts_with("@useauth") && d.contains("__auth__")) {
        return Err(ViewError::Unsupported("khai báo dùng tên `__auth__` cùng @useAuth".into()));
    }
    let (mut imports, transformed) = super::imports::Imports::collect(&transformed)?;
    for (_, path) in &mut imports.0 {
        if let Some(rest) = path.strip_prefix("__component__").and_then(|r| r.trim_start().strip_prefix('+')) {
            if let Ok(Expr::Str(name)) = parse_expr(rest.trim()) {
                *path = format!("'components.{}'", name.trim_end_matches(".sao").replace('/', ".").replace('\'', "\'"));
            }
        }
    }
    let decls = shell::parse_decls(&transformed, &|s: &str| Ok(s.to_string()), &|_| Vec::new())?;
    let mut cow = if uses_auth || transformed.len() != parts.declarations.len() {
        let mut p = parts.into_owned();
        p.blade = imports.resolve(&p.blade)?;
        p.declarations = transformed;
        std::borrow::Cow::Owned(p)
    } else {
        parts
    };
    let styles = crate::source::styles(&cow.cleaned_content);
    if styles != cow.style {
        cow.to_mut().style = styles;
    }
    Ok((cow, decls, uses_auth))
}

/// Như `compile_swiftui` nhưng áp CSS của dự án (`css`: nội dung các tệp .css) và `<style>` của view lên bố cục/kiểu (N3).
/// Không có CSS nào (kể cả `<style>`) thì giữ ánh xạ mặc định.
pub fn compile_swiftui_css(parts: &SourceParts, name: &str, source: &str, load: Option<&dyn Fn(&str) -> Option<View>>, css: &[&str]) -> R<SwiftOutput> {
    reset_lib_imports();
    match compile_swiftui_inner(parts, name, source, load, css, false) {
        // script ngoài tập con "portable" (hoặc hàm của script layout được nút layout gọi): dịch nguyên văn qua `jsmod`
        // (chỉ khi cầu nối module TS đã cài, tức đích SwiftUI). Không có script nào để dịch thì giữ lỗi ban đầu.
        Err(first @ ViewError::Unsupported(_)) if !kt() && super::jsmod::bridge::active() => match compile_swiftui_inner(parts, name, source, load, css, true) {
            Err(ViewError::Unsupported(m)) if m.starts_with("không có <script setup>") => Err(first),
            r => r,
        },
        r => r,
    }
}

/// `<script setup>` dịch qua jsmod: hàm của layout chạy cùng script của trang (một hàm `__setup`); trùng tên là lỗi, không để cái này đè cái kia.
fn script_setup_text(page_script: &str, layout_scripts: &[String]) -> R<String> {
    let mut text = page_script.to_string();
    if !layout_scripts.is_empty() {
        let mut seen: Vec<String> = super::jsmod::script_shape(page_script).map(|s| s.names.into_iter().map(|(n, _)| n).collect()).unwrap_or_default();
        let mut parts = Vec::new();
        for t in layout_scripts {
            let shape = super::jsmod::script_shape(t).map_err(|e| ViewError::Unsupported(format!("<script setup> của layout: {e}")))?;
            for (n, _) in &shape.names {
                if seen.contains(n) {
                    return unsupported(format!("`{n}` khai báo cả ở layout lẫn ở trang (hai script chạy chung một hàm)"));
                }
                seen.push(n.clone());
            }
            parts.push(t.clone());
        }
        parts.push(page_script.to_string());
        text = parts.join("\n\n");
    }
    if text.trim().is_empty() {
        return unsupported("không có <script setup> để dịch qua jsmod");
    }
    Ok(text)
}

fn compile_swiftui_inner(parts: &SourceParts, name: &str, source: &str, load: Option<&dyn Fn(&str) -> Option<View>>, css: &[&str], script_mode: bool) -> R<SwiftOutput> {
    let (parts, names_only, uses_auth) = native_parts(parts)?;
    check_scope(&parts)?;
    let script = parse_scripts(&parts.cleaned_content)?;
    let page_script = script.setup_content.join("\n\n");
    let funcs = if script_mode { Vec::new() } else { ts::parse_script(&page_script).map_err(|e| ViewError::Unsupported(format!("<script setup>: {e}")))? };
    let (blade, _cache) = strip_cache(&parts.blade)?;
    let (blade, _await) = strip_await(&blade);
    let view = parse_view(&blade)?;
    let layout_css = layout_styles(view.clone(), name, load);
    let mut warnings = Vec::new();
    let (nodes, title, layout_vars, layout_scripts, layout_states) = page_with_vars(view, name, load, &mut warnings)?;
    let mut names_only = names_only;
    // state của layout thành state của trang (trùng tên với trang: dùng của trang)
    let own: Vec<String> = names_only.iter().flat_map(|d| match d { Decl::State(v) => v.iter().map(|s| s.name.clone()).collect(), _ => Vec::new() }).collect();
    let extra: Vec<StateDecl> = layout_states.into_iter().filter(|s| !own.contains(&s.name)).collect();
    if !extra.is_empty() {
        names_only.insert(0, Decl::State(extra));
    }
    let setup_text = if script_mode { script_setup_text(&page_script, &layout_scripts)? } else { page_script.clone() };

    let mut cx = Cx::new();
    cx.layout_vars = layout_vars.into_iter().map(|(n, t, e)| (n, (t, e))).collect();
    if uses_auth {
        cx.reactive_global.set(true);
    }
    for d in &names_only {
        cx.declare(d);
    }
    for f in &funcs {
        cx.fns.insert(f.name.clone(), FnSig { params: f.params.clone(), ret: f.ret, is_async: f.is_async });
    }
    // script dịch qua jsmod: tên của view (state/vars/computed + hàm đặt giá trị) là thứ script được đọc/ghi qua `__scope`
    let mut script_info = None;
    let mut script_scope: Vec<String> = Vec::new();
    if script_mode {
        script_scope = cx.names.keys().cloned().chain(cx.setters.keys().cloned()).chain(["$view".to_string()]).collect();
        script_scope.sort();
        script_info = Some(super::jsmod::bridge::script(name, &setup_text, &script_scope).map_err(|e| ViewError::Unsupported(format!("<script setup>: {e}")))?);
    }
    let uses_live = !script_mode && script.setup_content.iter().any(|c| c.contains(".listen("));
    let mut out = String::new();
    out.push_str(&format!("// Sinh bởi rust-saoc view-swiftui từ {source}. Đừng sửa: sửa view .sao.\nimport SwiftUI\nimport SaolaNative\n\n"));
    let has_children = super::contains_children(&nodes);
    out.push_str(&format!("struct {name}{}: View {{\n", if has_children { "<Children: View>" } else { "" }));
    if has_children {
        out.push_str("    let children: Children\n");
    }
    let mut params = Vec::new();
    let mut inits = Vec::new();
    let mut page_args: Vec<String> = Vec::new();
    for d in &names_only {
        let clash = match d {
            Decl::Data(vars) => vars.iter().any(|v| v.name == "body"),
            Decl::State(states) => states.iter().any(|s| s.name == "body"),
            Decl::Computed(cs) => cs.iter().any(|c| c.name == "body"),
            Decl::Plain { name, .. } => name == "body",
        };
        if clash {
            return unsupported("tên `body` trùng với `View.body` của SwiftUI, hãy đổi tên state/prop này".to_string());
        }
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
                    let conv = match ty {
                        Ty::Str => "saolaText",
                        Ty::Bool => "saolaTruthy",
                        Ty::Num => "saolaNumber",
                        _ => "",
                    };
                    page_args.push(format!("{0}: d.{0} == .null ? {default} : {conv}(d.{0})", ident(&v.name)));
                }
            }
            Decl::State(states) => {
                for s in states {
                    let ty = ty_of(s.ty.as_deref());
                    out.push_str(&format!("    @State var {}: {}\n", ident(&s.name), swift_name(ty)));
                    inits.push(format!("_{} = State(initialValue: {})", ident(&s.name), cx.value(&s.initial, ty)?));
                }
            }
            // chỉ đọc, tính lại mỗi lần vẽ (kể cả @let/@const: Swift không cho giá trị khởi tạo tham chiếu thuộc tính khác)
            Decl::Computed(cs) => {
                for c in cs {
                    let ty = ty_of(c.ty.as_deref());
                    out.push_str(&format!("    var {}: {} {{ {} }}\n", ident(&c.name), swift_name(ty), cx.value(&c.value, ty)?));
                }
            }
            Decl::Plain { name, ty, value, .. } => {
                let ty = ty_of(ty.as_deref());
                out.push_str(&format!("    var {}: {} {{ {} }}\n", ident(name), swift_name(ty), cx.value(value, ty)?));
            }
        }
    }
    if uses_live {
        out.push_str("    @State private var __live = SaolaLive()\n");
    }
    let reactive_marker = "    /*__SAOLA_OBSERVED_APP__*/\n";
    out.push_str(reactive_marker);
    // listener của cha cho sự kiện `$view.emit` của view này (`<Tag @edit(…)>`)
    out.push_str("    let __on: [String: SaolaFn]\n");
    params.push("__on: [String: SaolaFn] = [:]".into());
    inits.push("self.__on = __on".into());
    if has_children {
        // giá trị mặc định: thẻ không có nội dung (hoặc nội dung chỉ dành cho nền tảng khác) gọi `Comp()` không closure
        params.push("@ViewBuilder children: () -> Children = { EmptyView() }".into());
        inits.push("self.children = children()".into());
    }
    out.push_str(&format!("\n    init({}) {{\n", params.join(", ")));
    for line in &inits {
        out.push_str(&format!("        {line}\n"));
    }
    out.push_str("    }\n");
    // a route's screen built from the page data the server sends (`@props` of the handler): a missing key keeps its default
    if !has_children {
        out.push_str(&format!("\n    static func page(_ d: SaolaValue) -> Self {{\n        Self({})\n    }}\n", page_args.join(", ")));
    }
    if let Some(info) = &script_info {
        let mut setters: Vec<(&String, &String)> = cx.setters.iter().collect();
        setters.sort();
        let setter_list: Vec<String> = setters.iter().map(|(f, st)| format!("({}, {})", swift_str(f), swift_str(st))).collect();
        let names: Vec<String> = script_scope.iter().filter(|n| cx.names.contains_key(*n)).map(|n| swift_str(n)).collect();
        out.push_str(&format!(
            "\n    @StateObject private var __script = JSScript(setup: {{ {}.ex(\"__setup\") }}, names: [{}], setterNames: [{}])\n",
            info.ident,
            names.join(", "),
            setter_list.join(", ")
        ));
    }
    out.push_str("\n    var body: some View {\n");
    if script_info.is_some() {
        let mut gets = Vec::new();
        let mut sets = Vec::new();
        let mut keys: Vec<&String> = cx.names.keys().collect();
        keys.sort();
        for n in keys {
            let (kind, ty) = cx.names[n];
            let id = ident(n);
            gets.push(format!("{}: {{ SaolaValue({id}) }}", swift_str(n)));
            if kind == Kind::State {
                let conv = match ty {
                    Ty::Str => "saolaText($0)",
                    Ty::Bool => "saolaTruthy($0)",
                    Ty::Num => "saolaNumber($0)",
                    _ => "$0",
                };
                sets.push(format!("{}: {{ {id} = {conv} }}", swift_str(n)));
            }
        }
        let dict = |v: Vec<String>| if v.is_empty() { "[:]".to_string() } else { format!("[{}]", v.join(", ")) };
        out.push_str(&format!("        let _ = __script.bind(get: {}, set: {}, on: __on)\n", dict(gets), dict(sets)));
    }
    let title_arg = match &title {
        Some(t) => format!("title: {}", cx.expr(t)?),
        None => "title: \"\"".to_string(),
    };
    let mut all_css: Vec<&str> = css.to_vec();
    all_css.extend(layout_css.iter().map(String::as_str));
    if !parts.style.trim().is_empty() {
        all_css.push(&parts.style);
    }
    // một thân cho mỗi khoảng bề rộng của `@media`; khoảng nào ra mã y hệt khoảng trước thì gộp
    let stylers: Vec<(f64, Option<Styler>)> = if all_css.is_empty() {
        vec![(0.0, None)]
    } else {
        Styler::widths(&all_css).into_iter().map(|w| (w, Some(Styler::at(&all_css, w)))).collect()
    };
    let mut layouts: Vec<(f64, Vec<String>)> = Vec::new();
    let mut shell_args = String::new();
    for (width, styler) in &stylers {
        let mut em = Emit {
            cx: &mut cx,
            form_submit: None,
            label_name: None,
            in_form: false,
            sty: styler.as_ref(),
            stack: Vec::new(),
            parent: Parent { flow: Flow::Block, stretch: true, overlay: false },
            sib: Sib::default(),
            last_info: None,
            last_mb: 0.0,
            pending_repeat: None,
            floats: None,
            depth: 0,
        };
        let mut root_mods: Vec<String> = Vec::new();
        if let Some(st) = em.sty {
            em.stack = st.roots();
            let root = Parent { flow: Flow::Block, stretch: true, overlay: false };
            let html = st.look(&em.stack[0], root, None, "html");
            let body = st.look(&em.stack[1], root, None, "body");
            // `body` (trong) đứng trước `html` (ngoài): thuộc tính môi trường của phần tử gần hơn thắng
            root_mods.extend(body.text.iter().cloned());
            root_mods.extend(html.text.iter().cloned());
            root_mods.extend(body.boxed.iter().filter(|m| !m.starts_with(".background(") && !m.starts_with(".frame(")).cloned());
            root_mods.extend(body.outer.iter().cloned());
            if st.has_user_css && layouts.is_empty() {
                shell_args = format!(", padded: false{}", st.page_background(&em.stack).map(|c| format!(", background: {c}")).unwrap_or_default());
            }
        }
        let wrap = em.sty.is_some();
        let mut lines = em.nodes(&nodes, if wrap { 4 } else { 3 })?;
        if wrap {
            lines.insert(0, "            VStack(alignment: .leading, spacing: 0) {".into());
            lines.push("            }".into());
            lines.extend(root_mods.iter().map(|m| format!("            {m}")));
        }
        if let Some(st) = styler {
            warnings.extend(st.warns.take());
        }
        if layouts.last().is_none_or(|(_, last)| *last != lines) {
            layouts.push((*width, lines));
        }
    }
    warnings.extend(cx.notes.take());
    let declared = funcs.iter().map(|f| f.name.as_str()).chain(script_info.iter().flat_map(|i| i.names.iter().map(|(n, _)| n.as_str())));
    warnings.extend(dead_hooks(declared, &["mounted", "onMounted"]));
    warnings.sort();
    warnings.dedup();
    out.push_str(&format!("        NativeShell({title_arg}{shell_args}{}) {{\n", full_screen_arg()));
    if let [(_, only)] = layouts.as_slice() {
        for line in only {
            out.push_str(line);
            out.push('\n');
        }
    } else {
        out.push_str("            SaolaAdaptive { __w in\n");
        for (i, (width, _)) in layouts.iter().enumerate().skip(1).rev() {
            out.push_str(&format!("                {}if __w >= {width} {{ __layout{i} }}\n", if i + 1 == layouts.len() { "" } else { "else " }));
        }
        out.push_str("                else { __layout0 }\n            }\n");
    }
    out.push_str("        }\n");
    // vòng đời: hàm `mounted()` của script chạy khi màn hình hiện (SwiftUI `.task`)
    if let Some(f) = funcs.iter().find(|f| matches!(f.name.as_str(), "mounted" | "onMounted") && f.params.is_empty() && f.body.is_some()) {
        out.push_str(&format!("        .task {{ {} }}\n", if f.is_async { format!("_ = try? await {}()", ident(&f.name)) } else { format!("{}()", ident(&f.name)) }));
    }
    let script_hook = |names: &[&str]| script_info.as_ref().and_then(|i| i.names.iter().find(|(n, _)| names.contains(&n.as_str())).cloned());
    if let Some((n, is_async)) = script_hook(&["mounted", "onMounted"]) {
        let f = format!("__script.ex({})", swift_str(&n));
        out.push_str(&format!("        .task {{ {} }}\n", if is_async { format!("_ = try? await JSBridge.callAsync({f}, [])") } else { format!("_ = JSBridge.call({f}, [])") }));
    }
    if uses_live {
        // luồng thời gian thực theo màn hình: mở khi hiện, đóng khi ẩn (app xuống nền thì SaolaLive tự tạm dừng)
        out.push_str("        .onAppear { __live.start() }\n");
    }
    let mut disappear = Vec::new();
    if uses_live {
        disappear.push("__live.stop()".to_string());
    }
    if let Some(f) = funcs.iter().find(|f| matches!(f.name.as_str(), "unmounted" | "onUnmounted") && f.params.is_empty() && f.body.is_some()) {
        disappear.push(if f.is_async {
            format!("Task {{ _ = try? await {}() }}", ident(&f.name))
        } else {
            format!("{}()", ident(&f.name))
        });
    }
    if let Some((n, is_async)) = script_hook(&["unmounted", "onUnmounted"]) {
        let f = format!("__script.ex({})", swift_str(&n));
        disappear.push(if is_async { format!("Task {{ _ = try? await JSBridge.callAsync({f}, []) }}") } else { format!("_ = JSBridge.call({f}, [])") });
    }
    if !disappear.is_empty() {
        out.push_str(&format!("        .onDisappear {{ {} }}\n", disappear.join("; ")));
    }
    out.push_str("    }\n");
    if layouts.len() > 1 {
        for (i, (_, lines)) in layouts.iter().enumerate() {
            out.push_str(&format!("\n    @ViewBuilder private var __layout{i}: some View {{\n{}\n    }}\n", lines.join("\n")));
        }
    }
    for f in cx.hoisted.take() {
        out.push_str(&f);
    }
    out.push_str("}\n");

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
    let observed_line = if cx.reactive_global.get() {
        "    @ObservedObject private var __app = SaolaAppState.shared\n"
    } else {
        ""
    };
    out = out.replacen(reactive_marker, observed_line, 1);
    let out = splice_lib_imports(out, "import SaolaNative\n");
    Ok(SwiftOutput { code: out, warnings })
}

/// Màn mở đầu: route gốc của context (không tham số, đường dẫn ngắn nhất), như bản desktop.
/// Không lấy route đầu danh sách: thứ tự theo tên, thêm một route mới là đổi màn mở app.
fn initial_route(routes: &[serde_json::Value]) -> Option<&str> {
    let plain = routes.iter().filter(|r| r["path"].as_str().is_some_and(|p| !p.contains('{')));
    plain.min_by_key(|r| r["path"].as_str().map_or(0, str::len)).or_else(|| routes.first())?["name"].as_str()
}

/// Bảng route và màn hình cho Swift, sinh từ `dist-runtime.json` của một context (`web`, `admin`…): `SaolaGenerated.boot()` đăng ký
/// route với `SaolaRoutes`, `screen(_:)` trả struct của view theo `component` (tên theo `view_struct_name` sau khi bỏ tiền tố context).
pub fn routes_swift(json: &str, context: &str, source: &str) -> Result<String, String> {
    let root: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("dist-runtime.json: {e}"))?;
    let ctx = root.get(context).ok_or_else(|| format!("dist-runtime.json không có context `{context}`"))?;
    let routes = ctx.get("routes").and_then(|r| r.as_array()).ok_or("thiếu `routes`")?;
    let mut table: Vec<(String, String, String)> = Vec::new();
    for r in routes {
        let (Some(name), Some(path)) = (r["name"].as_str(), r["path"].as_str()) else { return Err("route thiếu name/path".into()) };
        table.push((name.to_string(), context.to_string(), path.to_string()));
    }
    if let Some(links) = ctx["href"]["links"].as_object() {
        for (name, v) in links {
            if let (Some(c), Some(path)) = (v[0].as_str(), v[1].as_str()) {
                if !table.iter().any(|(n, _, _)| n == name) {
                    table.push((name.clone(), c.to_string(), path.to_string()));
                }
            }
        }
    }
    let primary = ctx["href"]["primary"].as_str().unwrap_or("");
    let q = |s: &str| swift_str(s);
    let mut out = format!("// Sinh bởi rust-saoc native-routes từ {source} (context {context}). Đừng sửa.\nimport SwiftUI\nimport SaolaNative\n\nenum SaolaGenerated {{\n");
    match initial_route(routes) {
        Some(first) => out.push_str(&format!("    static let initial = {}\n\n", q(first))),
        None => return Err(format!("context `{context}` chưa có route trang nào")),
    }
    out.push_str(&format!("    /// `apiURL`: gốc của route context `api` (mặc định là địa chỉ chính trong cấu hình dist).\n    static func boot(apiURL: String = {}) {{\n        SaolaRoutes.apiURL = apiURL\n        SaolaRoutes.register([\n", q(primary)));
    for (name, c, path) in &table {
        out.push_str(&format!("            {}: (context: {}, path: {}),\n", q(name), q(c), q(path)));
    }
    // Bảng ngôn ngữ nhúng lúc build (`dist.locales`): app native không có trình duyệt nên không có gì khác để nạp `text()`.
    let i18n = ctx["i18n"].as_object().filter(|c| c.get("catalogs").and_then(|c| c.as_object()).is_some_and(|c| !c.is_empty()));
    let boot_i18n = if i18n.is_some() { "        if let config = JS.jsonParse(i18nJSON) { try? SaolaApp.i18n.applyLanguageConfig(config) }\n" } else { "" };
    let icons = ICON_SYMBOLS.with(|t| t.borrow().clone());
    let boot_icons = if icons.is_empty() {
        String::new()
    } else {
        let rows: Vec<String> = icons.iter().map(|(id, (vb, svg))| format!("            {}: ({}, {}),", q(id), q(vb), q(svg))).collect();
        format!("        SaolaIcons.register([\n{}\n        ])\n", rows.join("\n"))
    };
    out.push_str(&format!("        ])\n        SaolaRouter.setInitial(initial)\n{boot_i18n}{boot_icons}        Task {{ await SaolaHttp.syncContext({}) }}\n    }}\n\n", q(context)));
    if let Some(config) = i18n {
        out.push_str(&format!("    private static let i18nJSON = {}\n\n", q(&serde_json::Value::Object(config.clone()).to_string())));
    }
    out.push_str("    static func screen(_ route: SaolaRoute) -> AnyView {\n        switch route.name {\n");
    let prefix = format!("{context}.");
    for r in routes {
        let (Some(name), Some(component)) = (r["name"].as_str(), r["component"].as_str()) else { continue };
        let view = view_struct_name(component.strip_prefix(&prefix).unwrap_or(component));
        out.push_str(&format!("        case {}: return AnyView(SaolaPageData(route: route) {{ d in {view}.page(d) }})\n", q(name)));
    }
    out.push_str("        default: return AnyView(SaolaMissingScreen(route: route))\n        }\n    }\n}\n");
    Ok(out)
}

/// `components.todo-item` → `ComponentsTodoItem`: tên struct của view con (CLI `compile` đặt tên tệp theo cùng quy tắc).
pub fn view_struct_name(path: &str) -> String {
    path.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect()
}

/// Nội dung màn hình và tiêu đề: nếu trang `@extends`, gộp qua `layout::resolve` khi có `load`, không thì lấy nội dung các `@block`.
pub(super) fn page(view: View, name: &str, load: Option<&dyn Fn(&str) -> Option<View>>, warnings: &mut Vec<String>) -> R<(Vec<Node>, Option<Expr>)> {
    page_with_vars(view, name, load, warnings).map(|(n, t, _, _, _)| (n, t))
}

/// Biến `@vars` của layout (tên, kiểu, nguồn giá trị mặc định), ghi bởi bộ nạp layout của `native_build` để `page_with_vars` đọc.
type LayoutDecl = (String, Ty, Option<String>);
thread_local! {
    static LAYOUT_VARS: RefCell<HashMap<String, Vec<LayoutDecl>>> = RefCell::new(HashMap::new());
    /// `<script setup>` của layout: hàm của nó (vd `closeNav`) được nút layout gọi sau khi trải phẳng, nên đi cùng script của trang.
    static LAYOUT_SCRIPTS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    /// `<style>` của layout: trải phẳng vào trang thì quy tắc của nó phải đi theo, như CSS toàn trang trên web.
    static LAYOUT_STYLES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    /// `@state` của layout: sau khi trải phẳng, nút của layout đọc/ghi chúng nên chúng là state của trang.
    static LAYOUT_STATES: RefCell<HashMap<String, Vec<StateDecl>>> = RefCell::new(HashMap::new());
}

thread_local! {
    /// `<symbol id>` → (viewBox, phần tử con) gom từ mọi view của dự án: nguồn icon cho `<svg><use href="#id">`.
    static ICON_SYMBOLS: RefCell<std::collections::BTreeMap<String, (String, String)>> = RefCell::new(Default::default());
}

/// Đoạn SVG tĩnh (chỉ phần tử + thuộc tính tĩnh) thành markup cho `SVGFragment`; có `{{ }}`/sự kiện/khối điều kiện thì `None`.
fn svg_markup(nodes: &[Node]) -> Option<String> {
    use super::AttrValue;
    let mut out = String::new();
    for n in nodes {
        match n {
            Node::Text(t) if t.trim().is_empty() => {}
            Node::Element(e) if e.events.is_empty() && e.props.is_empty() && e.dynamic_classes.is_empty() && e.class_items.is_empty() => {
                out.push('<');
                out.push_str(&e.tag);
                for a in &e.attrs {
                    match &a.value {
                        AttrValue::Static(v) => out.push_str(&format!(" {}=\"{}\"", a.name, v)),
                        AttrValue::True => out.push_str(&format!(" {}", a.name)),
                        AttrValue::Binding(_) => return None,
                    }
                }
                out.push('>');
                out.push_str(&svg_markup(&e.children)?);
                out.push_str(&format!("</{}>", e.tag));
            }
            _ => return None,
        }
    }
    Some(out)
}

/// Gom mọi `<symbol id="…" viewBox="…">…</symbol>` trong nguồn view (bản sao sau thắng bản trước).
pub fn set_icon_symbols<'a>(sources: impl Iterator<Item = &'a str>) {
    let mut table = std::collections::BTreeMap::new();
    for src in sources {
        let mut rest = src;
        while let Some(at) = rest.find("<symbol") {
            rest = &rest[at + 7..];
            let Some(open_end) = rest.find('>') else { break };
            let head = &rest[..open_end];
            let Some(close) = rest.find("</symbol>") else { break };
            let attr = |name: &str| -> Option<String> {
                let key = format!("{name}=\"");
                let i = head.find(&key)? + key.len();
                Some(head[i..i + head[i..].find('"')?].to_string())
            };
            if let (Some(id), true) = (attr("id"), close >= open_end + 1) {
                table.insert(id, (attr("viewBox").unwrap_or_else(|| "0 0 24 24".into()), rest[open_end + 1..close].trim().to_string()));
            }
            rest = &rest[close + 9..];
        }
    }
    ICON_SYMBOLS.with(|t| *t.borrow_mut() = table);
}

thread_local! {
    /// Dòng `import` của các thư viện component mà view đang dịch có dùng (gom ở `library_call`, chèn vào đầu tệp khi xong).
    static LIB_IMPORTS: RefCell<std::collections::BTreeSet<String>> = RefCell::new(Default::default());
}

thread_local! {
    /// View có component chiếm cả màn hình (`Scaffold`): vỏ trang không bọc ScrollView, như `100dvh` của web.
    static FULL_SCREEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Bắt đầu một lượt dịch: quên import thư viện của view trước.
pub(super) fn reset_lib_imports() {
    LIB_IMPORTS.with(|s| s.borrow_mut().clear());
    FULL_SCREEN.with(|f| f.set(false));
}

/// `, scrollable: false` / `, scrollable = false` khi view dùng component chiếm cả màn hình.
pub(super) fn full_screen_arg() -> &'static str {
    match (FULL_SCREEN.with(|f| f.get()), kt()) {
        (false, _) => "",
        (true, false) => ", scrollable: false",
        (true, true) => ", scrollable = false",
    }
}

/// Chèn import thư viện ngay sau dòng `after` (lần đầu gặp).
pub(super) fn splice_lib_imports(code: String, after: &str) -> String {
    let lines: Vec<String> = LIB_IMPORTS.with(|s| s.borrow().iter().cloned().collect());
    if lines.is_empty() {
        return code;
    }
    code.replacen(after, &format!("{after}{}\n", lines.join("\n")), 1)
}

thread_local! {
    /// Prop (`@vars`/`@props`) của từng view theo tên struct: cha ép đối số `<Tag :x="…">` về đúng kiểu của con, prop con không khai báo bị bỏ kèm cảnh báo.
    static COMPONENT_PROPS: RefCell<HashMap<String, Vec<(String, Ty)>>> = RefCell::new(HashMap::new());
}

pub(super) fn register_component_props(struct_name: &str, decls: &[Decl]) {
    let props: Vec<(String, Ty)> = decls
        .iter()
        .filter_map(|d| if let Decl::Data(v) = d { Some(v) } else { None })
        .flatten()
        .map(|v| (v.name.clone(), ty_of(v.ty.as_deref())))
        .collect();
    COMPONENT_PROPS.with(|m| m.borrow_mut().insert(struct_name.to_string(), props));
}

pub(super) fn register_layout_script(layout: &str, parts: &SourceParts) {
    let text = parse_scripts(&parts.cleaned_content).map(|s| s.setup_content.join("\n\n")).unwrap_or_default();
    LAYOUT_SCRIPTS.with(|m| m.borrow_mut().insert(layout.to_string(), text));
    LAYOUT_STYLES.with(|m| m.borrow_mut().insert(layout.to_string(), parts.style.clone()));
}

/// `<style>` của chuỗi layout mà trang `@extends`, layout ngoài cùng trước (quy tắc trong hơn và của trang thắng).
fn layout_styles(view: View, name: &str, load: Option<&dyn Fn(&str) -> Option<View>>) -> Vec<String> {
    let Some(load) = load else { return Vec::new() };
    let used: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let record = |n: &str| {
        used.borrow_mut().push(n.to_string());
        load(n)
    };
    // lỗi layout được lượt dịch chính báo
    let _ = page(view, name, Some(&record), &mut Vec::new());
    let used = used.into_inner();
    LAYOUT_STYLES.with(|m| used.iter().rev().filter_map(|n| m.borrow().get(n).filter(|s| !s.trim().is_empty()).cloned()).collect())
}

pub(super) fn register_layout_vars(layout: &str, decls: &[Decl]) {
    let vars: Vec<LayoutDecl> = decls
        .iter()
        .filter_map(|d| if let Decl::Data(v) = d { Some(v) } else { None })
        .flatten()
        .map(|v| (v.name.clone(), ty_of(v.ty.as_deref()), v.default.clone()))
        .collect();
    LAYOUT_VARS.with(|m| m.borrow_mut().insert(layout.to_string(), vars));
    let states: Vec<StateDecl> = decls.iter().filter_map(|d| if let Decl::State(v) = d { Some(v.clone()) } else { None }).flatten().collect();
    LAYOUT_STATES.with(|m| m.borrow_mut().insert(layout.to_string(), states));
}

/// Như `page`, kèm giá trị của biến layout: `@extends(layout, {section: 'agents'})` gán `section` cho `@vars` của layout (không có thì mặc định
/// của layout); các nút của layout sau khi trải phẳng nhắc tới chúng như hằng.
pub(super) fn page_with_vars(view: View, name: &str, load: Option<&dyn Fn(&str) -> Option<View>>, warnings: &mut Vec<String>) -> R<(Vec<Node>, Option<Expr>, Vec<(String, Ty, Expr)>, Vec<String>, Vec<StateDecl>)> {
    let title_of = |nodes: &[&Node]| {
        nodes.iter().find_map(|n| if let Node::Section { name, value, .. } = n { (name == "title").then(|| value.clone()) } else { None })
    };
    if view.extends.is_none() {
        return Ok((view.children, None, Vec::new(), Vec::new(), Vec::new()));
    }
    if let Some(load) = load {
        let consts = HashMap::from([("__layout__".to_string(), String::new()), ("__base__".to_string(), String::new())]);
        let chain = layout::resolve(view, name, load, &consts).map_err(|e| ViewError::Structure(e.to_string()))?;
        warnings.extend(chain.warnings.iter().cloned());
        let title = title_of(&chain.sections());
        let mut vars: Vec<(String, Ty, Expr)> = Vec::new();
        for pair in chain.layers.windows(2) {
            let (child, layer) = (&pair[0], &pair[1]);
            let declared = LAYOUT_VARS.with(|m| m.borrow().get(&layer.name).cloned().unwrap_or_default());
            for (vname, ty, default) in declared {
                let given = child.data.iter().find(|(k, _)| *k == vname).map(|(_, e)| e.clone());
                let e = given.or_else(|| parse_expr(default.as_deref().unwrap_or(match ty { Ty::Str => "''", Ty::Bool => "false", Ty::Num => "0", _ => "null" })).ok());
                if let Some(e) = e {
                    vars.push((vname, ty, e));
                }
            }
        }
        // script của các layout, từ layout gốc tới layout gần trang nhất
        let scripts: Vec<String> = chain.layers.iter().skip(1).rev().filter_map(|l| LAYOUT_SCRIPTS.with(|m| m.borrow().get(&l.name).cloned())).filter(|t| !t.trim().is_empty()).collect();
        let states: Vec<StateDecl> = chain.layers.iter().skip(1).rev().flat_map(|l| LAYOUT_STATES.with(|m| m.borrow().get(&l.name).cloned().unwrap_or_default())).collect();
        return Ok((chain.flatten().children, title, vars, scripts, states));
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
    Ok((body, title, Vec::new(), Vec::new(), Vec::new()))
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
    if kt() {
        return match ty {
            Ty::Str => "String",
            Ty::Bool => "Boolean",
            Ty::Num => "Double",
            Ty::Int => "Long",
            Ty::Val => "SaolaValue",
            Ty::Http => "SaolaHttpService",
            Ty::Void => "Unit",
        };
    }
    match ty {
        Ty::Str => "String",
        Ty::Bool => "Bool",
        Ty::Num => "Double",
        Ty::Int => "Int",
        Ty::Val => "SaolaValue",
        Ty::Http => "SaolaHttpService",
        Ty::Void => "Void",
    }
}

fn default_of(ty: Ty) -> &'static str {
    match ty {
        Ty::Str => "\"\"",
        Ty::Bool => "false",
        Ty::Num if kt() => "0.0",
        Ty::Num | Ty::Int => "0",
        _ if kt() => "SaolaValue.Null",
        _ => "SaolaValue.null",
    }
}

fn null_code() -> &'static str {
    if kt() { "SaolaValue.Null" } else { "SaolaValue.null" }
}

/// Số trong nguồn thành literal đích (Kotlin không nhận `0` cho Double).
fn num_lit(n: &str) -> String {
    if kt() && !n.contains(['.', 'e', 'E']) { format!("{n}.0") } else { n.to_string() }
}

const KEYWORDS: &[&str] = &[
    "default", "class", "in", "is", "as", "func", "let", "var", "if", "else", "for", "while", "switch", "case", "return", "self", "super", "init", "deinit", "protocol",
    "struct", "enum", "extension", "import", "operator", "subscript", "static", "public", "private", "internal", "where", "true", "false", "nil", "repeat", "break",
    "continue", "guard", "defer", "do", "try", "catch", "throw", "throws", "Type", "Self", "associatedtype", "typealias",
];

const KT_KEYWORDS: &[&str] = &[
    "as", "break", "class", "continue", "do", "else", "false", "for", "fun", "if", "in", "interface", "is", "null", "object", "package", "return", "super", "this", "throw",
    "true", "try", "typealias", "typeof", "val", "var", "when", "while", "it",
];

fn ident(name: &str) -> String {
    // Compose đặt model của trang là `m`: biến `m` của view (vd `@foreach(list as m)`) sẽ đè lên nó
    if kt() && name == "m" {
        return "m_".into();
    }
    if (if kt() { KT_KEYWORDS } else { KEYWORDS }).contains(&name) { format!("`{name}`") } else { name.to_string() }
}

/// `Text("…")` của SwiftUI đọc literal như markdown và tự biến email, URL thành link; `verbatim:` giữ nguyên chữ như web.
/// Các mảnh chữ liền nhau thành một (parser tách chữ theo dòng): khoảng trắng giữa chúng mới gộp đúng như HTML.
fn merge_text(parts: Vec<TemplatePart>) -> Vec<TemplatePart> {
    let mut out: Vec<TemplatePart> = Vec::with_capacity(parts.len());
    for part in parts {
        match (out.last_mut(), part) {
            (Some(TemplatePart::Text(a)), TemplatePart::Text(b)) => a.push_str(&b),
            (_, part) => out.push(part),
        }
    }
    out
}

fn literal_text(arg: &str) -> String {
    let linkish = arg.starts_with('"') && ["@", "://", "www.", "**", "`", "]("].iter().any(|m| arg.contains(m));
    if linkish && !kt() { format!("verbatim: {arg}") } else { arg.to_string() }
}

fn swift_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '$' if kt() => out.push_str("\\$"),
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
    /// `@computed/@let/@const`: chỉ đọc như `Var`, nhưng ở Kotlin nằm trong model (`m.x`) chứ không phải tham số composable
    Computed,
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
    /// Bộ đếm của hàm đang dịch (xem `ts::int_counters`).
    counters: RefCell<std::collections::HashSet<String>>,
    /// cây con lớn tách thành hàm `@ViewBuilder` riêng: Swift giải cả `body` thành một hệ ràng buộc kiểu, thời gian tăng phi tuyến theo cỡ body
    hoisted: RefCell<Vec<String>>,
    /// biến vòng lặp và `__form` đang mở: (tên, kiểu Swift)
    loops: RefCell<Vec<(String, &'static str)>>,
    hoist_names: RefCell<HashMap<String, String>>,
    /// biến `@vars` của layout đã trải phẳng vào view: giá trị cố định từ `@extends(layout, {…})` hoặc mặc định của layout
    layout_vars: HashMap<String, (Ty, Expr)>,
    layout_depth: Cell<u8>,
    /// cảnh báo của bộ phát widget (phần tử/sự kiện bị bỏ qua vì không có trên native)
    notes: RefCell<Vec<String>>,
    /// mã Swift của `event` trong handler đang dịch (ô nhập có giá trị thật); không đặt thì là object rỗng kiểu DOM
    event_code: RefCell<Option<String>>,
    /// tham số sự kiện của component thư viện đang dịch (`@change(setX($event))`): `$event` là dữ liệu của sự kiện, không phải sự kiện DOM
    event_param: RefCell<Option<(String, Ty)>>,
    /// đang dịch thân một hàm của script: state viết `self.x`, được dùng `await`
    in_method: Cell<bool>,
    in_async: Cell<bool>,
    /// dòng cần chạy TRƯỚC câu lệnh đang dịch (kết quả `await` đưa vào biến tạm: Swift cấm `await` bên phải toán tử)
    pre: RefCell<Vec<String>>,
    tmp: Cell<u32>,
    reactive_global: Cell<bool>,
}

fn coerce(code: &str, from: Ty, to: Ty) -> R<String> {
    use Ty::*;
    if from == to {
        return Ok(code.to_string());
    }
    if from == Int {
        let number = if kt() { format!("{code}.toDouble()") } else { format!("Double({code})") };
        return coerce(&number, Num, to);
    }
    Ok(match (from, to) {
        (Void, _) | (_, Void) => return unsupported("giá trị rỗng (Void) dùng như một giá trị"),
        (Http, _) | (_, Http) => return unsupported("đối tượng HTTP chỉ để gọi request/get/post/put/patch/delete"),
        (_, Val) => format!("SaolaValue({code})"),
        // literal số nguyên trần (`0`, `1`) khớp cả Double lẫn SaolaValue: ép Double cho Swift khỏi mơ hồ
        (Num, Bool) if !kt() && code.chars().all(|c| c.is_ascii_digit()) => format!("saolaTruthy({code}.0)"),
        (Val | Num | Str, Bool) => format!("saolaTruthy({code})"),
        // số trần khớp nhiều bản `saolaText` làm Swift mơ hồ
        (Num, Str) if !kt() && code.chars().all(|c| c.is_ascii_digit()) => format!("saolaText({code}.0)"),
        (Val | Num | Bool, Str) => format!("saolaText({code})"),
        (Val, Num) => format!("saolaNumber({code})"),
        (Str, Num) => format!("saolaNumber(SaolaValue({code}))"),
        (Bool, Num) if kt() => format!("(if ({code}) 1.0 else 0.0)"),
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
            counters: Default::default(),
            hoisted: RefCell::new(vec![]),
            loops: RefCell::new(vec![]),
            hoist_names: RefCell::new(HashMap::new()),
            layout_vars: HashMap::new(),
            layout_depth: Cell::new(0),
            notes: RefCell::new(Vec::new()),
            event_code: RefCell::new(None),
            event_param: RefCell::new(None),
            in_method: Cell::new(false),
            in_async: Cell::new(false),
            pre: RefCell::new(vec![]),
            tmp: Cell::new(0),
            reactive_global: Cell::new(false),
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
            Decl::Computed(cs) => cs.iter().for_each(|c| {
                self.names.insert(c.name.clone(), (Kind::Computed, ty_of(c.ty.as_deref())));
            }),
            Decl::Plain { name, ty, .. } => {
                self.names.insert(name.clone(), (Kind::Computed, ty_of(ty.as_deref())));
            }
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
        if name == "$event" {
            if let Some(p) = self.event_param.borrow().clone() {
                return Some(p);
            }
        }
        if let Some((_, t)) = self.locals.borrow().iter().rev().find(|(n, _)| n == name) {
            if *t == Ty::Int {
                let id = ident(name);
                return Some((if kt() { format!("{id}.toDouble()") } else { format!("Double({id})") }, Ty::Num));
            }
            return Some((ident(name), *t));
        }
        if !self.names.contains_key(name) {
            if let Some((ty, e)) = self.layout_vars.get(name) {
                if self.layout_depth.get() >= 8 {
                    return None;
                }
                self.layout_depth.set(self.layout_depth.get() + 1);
                let r = self.tx(e).ok().and_then(|(c, t)| coerce(&c, t, *ty).ok());
                self.layout_depth.set(self.layout_depth.get() - 1);
                return r.map(|c| (format!("({c})"), *ty));
            }
        }
        self.names.get(name).map(|(k, t)| {
            let id = ident(name);
            let code = match (self.in_method.get(), kt(), k) {
                (true, true, _) => format!("this.{id}"),
                (true, false, _) => format!("self.{id}"),
                (false, true, Kind::State | Kind::Computed) => format!("m.{id}"),
                (false, _, _) => id,
            };
            (code, *t)
        })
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

    /// `data-native-scroll-if="biểu thức"`: phần tử thành khung cuộn dọc khi biểu thức đúng (web bỏ qua `data-*`).
    fn scroll_if(&self, e: &Element) -> R<Option<String>> {
        let src = e.attrs.iter().find(|a| a.name == "data-native-scroll-if").and_then(|a| match &a.value {
            super::AttrValue::Static(v) => Some(v),
            _ => None,
        });
        src.map(|v| self.value(&decode_entities(v)?, Ty::Bool)).transpose()
    }

    fn expr(&self, e: &Expr) -> R<String> {
        Ok(self.tx(e)?.0)
    }

    fn tx(&self, e: &Expr) -> R<(String, Ty)> {
        use Ty::*;
        Ok(match e {
            Expr::Null => (null_code().into(), Val),
            Expr::Bool(b) => (b.to_string(), Bool),
            Expr::Num(n) => (num_lit(n), Num),
            Expr::Str(s) => (swift_str(s), Str),
            Expr::Template(parts) => (template(parts, |x| self.expr(x))?, Str),
            Expr::Ident(name) => match self.lookup(name) {
                Some(found) => found,
                None if super::jsmod::bridge::lookup(name).is_some_and(|r| r.unsupported.is_none() && r.name != "*") => {
                    let r = super::jsmod::bridge::lookup(name).expect("vừa kiểm");
                    (format!("JSBridge.value({}.ex({}))", r.ident, swift_str(&r.name)), Val)
                }
                // `event`/`$event` của handler: object kiểu DOM (target.value, currentTarget, preventDefault…) để mã dịch nguyên văn chạy được
                None if matches!(name.as_str(), "event" | "$event") => (self.event_code.borrow().clone().unwrap_or_else(|| "JSBridge.event()".to_string()), Val),
                // hàm đặt giá trị của @state làm giá trị (`:onChange="setBirthMonth"`): callback cho component con
                None if !kt() && self.setters.contains_key(name) => {
                    let state = self.setters[name].clone();
                    let stmt = self.assign(&state, "(__a.first ?? .null)", Val)?;
                    (format!("SaolaValue.function(SaolaFn {{ __a in {stmt}; return .null }})"), Val)
                }
                // biến hệ thống của website (`__site.locale`, `__site.branding…`): native lấy từ dữ liệu `SaolaApp.setSite`
                // người dùng đăng nhập khi view không khai báo @useAuth (biến toàn cục của view trên web)
                None if !kt() && name == "__auth__" => {
                    self.reactive_global.set(true);
                    ("SaolaAuth.user()".to_string(), Val)
                }
                None if name == "undefined" => (null_code().into(), Val),
                None if name == "__site" => ("SaolaApp.site()".to_string(), Val),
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
            Expr::Member { obj, name, .. } if name == "Http" && matches!(&**obj, Expr::Ident(a) if a == "App") => ("SaolaApp.http".into(), Http),
            Expr::Member { obj, name, .. } => {
                let (o, t) = self.tx(obj)?;
                match (t, name.as_str()) {
                    (Val | Str, "length") => (format!("saolaLength({o})"), Num),
                    (Val, _) if kt() => (format!("{o}[{}]", swift_str(name)), Val),
                    (Val, _) => (format!("{o}.{}", ident(name)), Val),
                    _ => return unsupported(format!("thuộc tính `.{name}` trên giá trị không phải object ({t:?}: `{o}`)")),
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
                    UnaryOp::Not => {
                        let inner = truthy(&x, t)?;
                        // `!!x`: Swift cấm hai toán tử một ngôi dính nhau
                        (if inner.starts_with('!') { format!("!({inner})") } else { format!("!{inner}") }, Bool)
                    }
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
                    // hai giá trị động: nối hay cộng chỉ biết lúc chạy
                    BinaryOp::Add if lt == Val && rt == Val => (format!("saolaAdd({l}, {r})"), Val),
                    BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge if lt == Str && rt == Str => {
                        let sym = match op {
                            BinaryOp::Lt => "<",
                            BinaryOp::Le => "<=",
                            BinaryOp::Gt => ">",
                            _ => ">=",
                        };
                        (format!("({l} {sym} {r})"), Bool)
                    }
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
                        (if kt() { format!("({a} % {b})") } else { format!("{a}.truncatingRemainder(dividingBy: {b})") }, Num)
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
                    let neg = if and { "" } else { "!" };
                    self.pre.borrow_mut().push(if kt() { format!("if ({neg}{t}) {{") } else { format!("if {neg}{t} {{") });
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
                    // `a || []`, `a || 'x'`, `a && 'x'`: JS trả về một trong hai toán hạng, không phải boolean
                    if rt != Bool {
                        let (lv, rv) = (coerce(&l, lt, Val)?, coerce(&r, rt, Val)?);
                        if kt() {
                            // viết tại chỗ để giữ đoản mạch như JS: vế phải chỉ tính khi cần
                            let (yes, no) = if and { (rv.as_str(), "__v") } else { ("__v", rv.as_str()) };
                            return Ok((format!("({lv}).let {{ __v -> if (saolaTruthy(__v)) {yes} else {no} }}"), Val));
                        }
                        return Ok((format!("saolaLogical{}({lv}, {rv})", if and { "And" } else { "Or" }), Val));
                    }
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
                (if kt() { format!("(if ({}) {a} else {b})", truthy(&c, ct)?) } else { format!("({} ? {a} : {b})", truthy(&c, ct)?) }, t)
            }
            Expr::Array(items) => {
                let items = items.iter().map(|i| self.tx(i).and_then(|(c, t)| coerce(&c, t, Val))).collect::<R<Vec<_>>>()?;
                (if kt() { format!("SaolaValue.Arr(listOf({}))", items.join(", ")) } else { format!("SaolaValue.array([{}])", items.join(", ")) }, Val)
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
                            out.push(if kt() { format!("{key} to {}", coerce(&c, t, Val)?) } else { format!("{key}: {}", coerce(&c, t, Val)?) });
                        }
                        ObjectEntry::Flag(_) => return unsupported("mục object không có giá trị"),
                    }
                }
                let code = match (kt(), out.is_empty()) {
                    (true, true) => "SaolaValue.Obj(emptyMap())".to_string(),
                    (true, false) => format!("SaolaValue.Obj(mapOf({}))", out.join(", ")),
                    (false, true) => "SaolaValue.object([:])".to_string(),
                    (false, false) => format!("SaolaValue.object([{}])", out.join(", ")),
                };
                (code, Val)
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
            self.pre.borrow_mut().push(if kt() { code } else { format!("try await {code}") });
            return Ok(("()".into(), Ty::Void));
        }
        let t = self.fresh();
        self.pre.borrow_mut().push(if kt() { format!("val {t} = {code}") } else { format!("let {t} = try await {code}") });
        Ok((t, ty))
    }

    fn val_list(&self, args: &[Expr]) -> R<String> {
        let vals = args.iter().map(|a| self.tx(a).and_then(|(c, t)| coerce(&c, t, Ty::Val))).collect::<R<Vec<_>>>()?;
        Ok(match (kt(), vals.is_empty()) {
            (true, true) => "emptyList()".into(),
            (true, false) => format!("listOf({})", vals.join(", ")),
            (false, _) => format!("[{}]", vals.join(", ")),
        })
    }

    fn helper_call(&self, name: &str, args: &[Expr]) -> R<(String, Ty, bool)> {
        if matches!(name, "__" | "trans" | "lang" | "text" | "choice" | "trans_choice" | "getLocale" | "setLocale" | "getLanguageScope" | "isAuth") {
            self.reactive_global.set(true);
        }
        let list = self.val_list(args)?;
        Ok((format!("SaolaHelper.call({}, {list})", swift_str(name)), Ty::Val, false))
    }

    fn args(&self, args: &[Expr], want: &[Ty]) -> R<Vec<String>> {
        if args.len() > want.len() {
            return unsupported(format!("nhiều đối số hơn khai báo ({} > {})", args.len(), want.len()));
        }
        args.iter().zip(want).map(|(a, w)| self.tx(a).and_then(|(c, t)| coerce(&c, t, *w))).collect()
    }

    /// `App.Http.listen(url, hàm)`: SSE, luồng đóng theo màn.
    fn listen(&self, args: &[Expr]) -> R<(String, Ty, bool)> {
        use Ty::*;
        let [url, Expr::Ident(f)] = args else { return unsupported("listen(url, hàm) cần một URL và tên một hàm của script") };
        let ok = self.fns.get(f).is_some_and(|sig| sig.params.len() == 1 && sig.params[0].ty == Val && !sig.is_async && sig.ret == Void);
        if !ok {
            return unsupported(format!("listen: `{f}` phải là hàm của script không async, nhận một tham số kiểu any, không trả giá trị"));
        }
        let u = self.args(std::slice::from_ref(url), &[Str])?.remove(0);
        let cb = if kt() { format!("{{ __v -> {}(__v) }}", ident(f)) } else { format!("{{ __v in {}(__v) }}", ident(f)) };
        Ok((format!("__live.listen({u}) {cb}"), Void, false))
    }

    /// (mã, kiểu, có phải async).
    fn call(&self, callee: &Expr, args: &[Expr]) -> R<(String, Ty, bool)> {
        use Ty::*;
        let route = |this: &Self| -> R<(String, Ty, bool)> { Ok((format!("SaolaRoutes.href({})", this.args(args, &[Str, Val])?.join(", ")), Str, false)) };
        match callee {
            Expr::Ident(name) if matches!(name.as_str(), "href" | "route") => route(self),
            Expr::Ident(name) if name == "String" => Ok((text_arg(self, args)?, Str, false)),
            Expr::Ident(name) if matches!(name.as_str(), "encodeURIComponent" | "decodeURIComponent") && self.lookup(name).is_none() && !self.fns.contains_key(name) => {
                let f = if name == "encodeURIComponent" { "saolaEncodeURIComponent" } else { "saolaDecodeURIComponent" };
                Ok((format!("{f}({})", text_arg(self, args)?), Str, false))
            }
            Expr::Ident(name) if name == "Number" => Ok((format!("saolaNumber({})", self.args(args, &[Val])?[0]), Num, false)),
            Expr::Ident(name) if self.lookup(name).is_none() && self.fns.contains_key(name) => {
                let sig = &self.fns[name];
                let want: Vec<Ty> = sig.params.iter().map(|p| p.ty).collect();
                let owner = if kt() && !self.in_method.get() { "m." } else { "" };
                Ok((format!("{owner}{}({})", ident(name), self.args(args, &want)?.join(", ")), sig.ret, sig.is_async))
            }
            Expr::Ident(name) if self.lookup(name).is_none() && super::jsmod::bridge::lookup(name).is_some() => {
                let r = super::jsmod::bridge::lookup(name).expect("vừa kiểm");
                if r.name == "*" {
                    return unsupported(format!("`{name}(…)`: import `* as` không gọi trực tiếp"));
                }
                if let Some(why) = &r.unsupported {
                    return unsupported(format!("`{name}` (module TS) không dịch được: {why}"));
                }
                let list = self.val_list(args)?;
                let f = format!("{}.ex({})", r.ident, swift_str(&r.name));
                if r.is_async {
                    Ok((format!("JSBridge.callAsync({f}, {list})"), Val, true))
                } else {
                    Ok((format!("JSBridge.call({f}, {list})"), Val, false))
                }
            }
            Expr::Ident(name) if self.lookup(name).is_none() && NATIVE_HELPERS.contains(&name.as_str()) => {
                self.helper_call(name, args)
            }
            Expr::Ident(name) if name == "go" && self.lookup(name).is_none() => Ok((format!("SaolaRouter.go({})", self.args(args, &[Str, Val])?.join(", ")), Void, false)),
            // prop kiểu hàm do cha truyền xuống (`change: ((...args) => void) | null`): gọi nếu là hàm, không thì không làm gì
            Expr::Ident(name) if !kt() && self.lookup(name).is_some_and(|(_, t)| t == Val) => {
                let (code, _) = self.lookup(name).expect("vừa kiểm");
                Ok((format!("saolaCall({code}, {})", self.val_list(args)?), Val, false))
            }
            Expr::Ident(name) => unsupported(format!("lời gọi `{name}(…)` (chỉ nhận href, hàm của script, String, Number hoặc helper chuẩn)")),
            Expr::Member { obj, name, .. } => {
                if matches!(&**obj, Expr::Ident(a) if a == "App") {
                    return match name.as_str() {
                        "shared" | "site" => {
                            let ps = self.args(args, &[Str, Val])?;
                            let code = match ps.len() {
                                0 => format!("SaolaApp.{name}()"),
                                1 => format!("SaolaApp.{name}({})", ps[0]),
                                _ if kt() => format!("SaolaApp.{name}({}, {})", ps[0], ps[1]),
                                _ => format!("SaolaApp.{name}({}, fallback: {})", ps[0], ps[1]),
                            };
                            Ok((code, Val, false))
                        }
                        _ => unsupported(format!("App.{name}(…) chưa có trên native")),
                    };
                }
                // App.Auth.client.<name>(…): đăng nhập theo phiên cookie như web (`api.auth.login|logout|session`)
                if matches!(&**obj, Expr::Member { obj: auth, name: client, .. } if client == "client"
                    && matches!(&**auth, Expr::Member { obj: app, name: sub, .. } if sub == "Auth" && matches!(&**app, Expr::Ident(a) if a == "App")))
                {
                    let action = match name.as_str() {
                        "login" | "logout" => name.as_str(),
                        "refresh" => "session",
                        _ => return unsupported(format!("App.Auth.client.{name}(…) chưa có trên native (nhận login/logout/refresh)")),
                    };
                    self.reactive_global.set(true);
                    let mut ps = vec![swift_str(action)];
                    ps.extend(self.args(args, &[Val])?);
                    return Ok((format!("SaolaAuth.session({})", ps.join(", ")), Void, true));
                }
                // App.<Sub>.<name>(…)
                if let Expr::Member { obj: root, name: sub, .. } = &**obj {
                    if matches!(&**root, Expr::Ident(a) if a == "App") {
                        return match (sub.as_str(), name.as_str()) {
                            ("Helper", fn_name) => self.helper_call(fn_name, args),
                            ("Router", "href" | "getURL") => route(self),
                            ("Router", "go") => Ok((format!("SaolaRouter.go({})", self.args(args, &[Str, Val])?.join(", ")), Void, false)),
                            ("Router", "navigate") => Ok((format!("SaolaRouter.navigate({})", self.args(args, &[Str, Val])?.join(", ")), Void, false)),
                            ("Router", "replace") => Ok((format!("SaolaRouter.replace({})", self.args(args, &[Str, Val])?.join(", ")), Void, false)),
                            ("Router", "back") => Ok(("SaolaRouter.back()".into(), Void, false)),
                            ("Router", "current" | "currentRoute") => {
                                let _ = self.args(args, &[])?;
                                Ok(("SaolaRouter.currentRouteValue()".into(), Val, false))
                            }
                            ("API", "getHttpService") => Ok(("SaolaApp.http".into(), Http, false)),
                            ("API", "getViewData") => Ok((format!("SaolaApp.api.getViewData({})", self.args(args, &[Str])?.join(", ")), Val, true)),
                            ("API", "getSystemConfig") => {
                                let _ = self.args(args, &[])?;
                                Ok(("SaolaApp.api.getSystemConfig()".into(), Val, true))
                            }
                            ("API", "getSystemData") => {
                                let _ = self.args(args, &[])?;
                                Ok(("SaolaApp.api.getSystemData()".into(), Val, true))
                            }
                            ("API", "setEndpoint") => Ok((format!("SaolaApp.api.setEndpoint({})", self.args(args, &[Str, Val])?.join(", ")), Void, false)),
                            ("Http", "listen") => self.listen(args),
                            ("Http", "request") => Ok((format!("SaolaApp.http.request({})", self.args(args, &[Str, Str, Val])?.join(", ")), Val, true)),
                            ("Http", "get" | "delete") => Ok((format!("SaolaApp.http.{name}({})", self.args(args, &[Str])?.join(", ")), Val, true)),
                            ("Http", "post" | "put" | "patch") => Ok((format!("SaolaApp.http.{name}({})", self.args(args, &[Str, Val])?.join(", ")), Val, true)),
                            ("Http", "upload") => Ok((format!("SaolaApp.http.upload({})", self.args(args, &[Str, Str, Str, Val])?.join(", ")), Val, true)),
                            ("Http", "setBaseUrl" | "removeHeader") => Ok((format!("SaolaApp.http.{name}({})", self.args(args, &[Str])?.join(", ")), Void, false)),
                            ("Http", "setHeader") => Ok((format!("SaolaApp.http.setHeader({})", self.args(args, &[Str, Str])?.join(", ")), Void, false)),
                            ("Http", "setTimeout") => Ok((format!("SaolaApp.http.setTimeout({})", self.args(args, &[Num])?.join(", ")), Void, false)),
                            ("Event", "emit") => {
                                if args.is_empty() {
                                    return unsupported("App.Event.emit cần tên sự kiện");
                                }
                                let ev = self.args(&args[..1], &[Str])?.remove(0);
                                if args.len() == 1 {
                                    Ok((format!("SaolaApp.event.emit({ev})"), Void, false))
                                } else {
                                    let rest = self.val_list(&args[1..])?;
                                    Ok((format!("SaolaApp.event.emit({ev}, {rest})"), Void, false))
                                }
                            }
                            ("Event", "off") => Ok((format!("SaolaApp.event.off({})", self.args(args, &[Str])?.join(", ")), Void, false)),
                            ("Event", "clear") => {
                                let _ = self.args(args, &[])?;
                                Ok(("SaolaApp.event.clear()".into(), Void, false))
                            }
                            ("Event", "listenerCount") => {
                                let ps = self.args(args, &[Str])?;
                                let code = if kt() {
                                    format!("SaolaApp.event.listenerCount({}).toDouble()", ps[0])
                                } else {
                                    format!("Double(SaolaApp.event.listenerCount({}))", ps[0])
                                };
                                Ok((code, Num, false))
                            }
                            ("Event", "hasListeners") => Ok((format!("SaolaApp.event.hasListeners({})", self.args(args, &[Str])?.join(", ")), Bool, false)),
                            ("Store", "get" | "remove") => {
                                self.reactive_global.set(true);
                                Ok((format!("SaolaApp.store.{name}({})", self.args(args, &[Str])?.join(", ")), Val, false))
                            }
                            ("Store", "has") => {
                                self.reactive_global.set(true);
                                Ok((format!("SaolaApp.store.has({})", self.args(args, &[Str])?.join(", ")), Bool, false))
                            }
                            ("Store", "set") => {
                                self.reactive_global.set(true);
                                let ps = self.args(args, &[Str, Val, Num])?;
                                let code = match ps.len() {
                                    2 => format!("SaolaApp.store.set({}, {})", ps[0], ps[1]),
                                    3 if kt() => format!("SaolaApp.store.set({}, {}, {})", ps[0], ps[1], ps[2]),
                                    3 => format!("SaolaApp.store.set({}, {}, ttl: {})", ps[0], ps[1], ps[2]),
                                    _ => return unsupported("App.Store.set cần (key, value, ttl?)"),
                                };
                                Ok((code, Void, false))
                            }
                            ("Store", "clear") => {
                                self.reactive_global.set(true);
                                let _ = self.args(args, &[])?;
                                Ok(("SaolaApp.store.clear()".into(), Void, false))
                            }
                            ("Storage", "get") => {
                                let ps = self.args(args, &[Str, Val])?;
                                let code = match ps.len() {
                                    1 => format!("SaolaApp.storage.get({})", ps[0]),
                                    2 if kt() => format!("SaolaApp.storage.get({}, {})", ps[0], ps[1]),
                                    2 => format!("SaolaApp.storage.get({}, default: {})", ps[0], ps[1]),
                                    _ => return unsupported("App.Storage.get cần (key, default?)"),
                                };
                                Ok((code, Val, false))
                            }
                            ("Storage", "set") => {
                                let ps = self.args(args, &[Str, Val, Num])?;
                                let code = match ps.len() {
                                    2 => format!("SaolaApp.storage.set({}, {})", ps[0], ps[1]),
                                    3 if kt() => format!("SaolaApp.storage.set({}, {}, {})", ps[0], ps[1], ps[2]),
                                    3 => format!("SaolaApp.storage.set({}, {}, ttl: {})", ps[0], ps[1], ps[2]),
                                    _ => return unsupported("App.Storage.set cần (key, value, ttl?)"),
                                };
                                Ok((code, Bool, false))
                            }
                            ("Storage", "has" | "remove") => Ok((format!("SaolaApp.storage.{name}({})", self.args(args, &[Str])?.join(", ")), Bool, false)),
                            ("Storage", "clear") => {
                                let _ = self.args(args, &[])?;
                                Ok(("SaolaApp.storage.clear()".into(), Void, false))
                            }
                            ("Storage", "size") => {
                                let _ = self.args(args, &[])?;
                                Ok((if kt() { "SaolaApp.storage.size().toDouble()".into() } else { "Double(SaolaApp.storage.size())".into() }, Num, false))
                            }
                            ("Storage", "isEmpty") => {
                                let _ = self.args(args, &[])?;
                                Ok(("SaolaApp.storage.isEmpty()".into(), Bool, false))
                            }
                            // Tính năng thiết bị (thông báo, ghi âm, tệp…): một lối gọi chung, tên nào có là việc của SaolaNative
                            ("Native", _) => Ok((format!("SaolaNative.call({}, {})", swift_str(name), self.val_list(args)?), Val, true)),
                            ("Logger", "debug" | "info" | "log" | "warn" | "error") => {
                                let list = self.val_list(args)?;
                                Ok((format!("SaolaApp.logger.{name}({list})"), Void, false))
                            }
                            ("Logger", "setPrefix") => Ok((format!("SaolaApp.logger.setPrefix({})", self.args(args, &[Str])?.join(", ")), Void, false)),
                            ("Logger", "enable" | "disable" | "clearHistory") => {
                                let _ = self.args(args, &[])?;
                                Ok((format!("SaolaApp.logger.{name}()"), Void, false))
                            }
                            ("Auth", "check" | "guest") => {
                                self.reactive_global.set(true);
                                let ps = self.args(args, &[Str])?;
                                let code = match ps.len() {
                                    0 => format!("SaolaAuth.{name}()"),
                                    _ if kt() => format!("SaolaAuth.{name}({})", ps[0]),
                                    _ => format!("SaolaAuth.{name}(guard: {})", ps[0]),
                                };
                                Ok((code, Bool, false))
                            }
                            ("Auth", "user" | "id") => {
                                self.reactive_global.set(true);
                                let ps = self.args(args, &[Str])?;
                                let code = match ps.len() {
                                    0 => format!("SaolaAuth.{name}()"),
                                    _ if kt() => format!("SaolaAuth.{name}({})", ps[0]),
                                    _ => format!("SaolaAuth.{name}(guard: {})", ps[0]),
                                };
                                Ok((code, Val, false))
                            }
                            ("Auth", "logout") => {
                                self.reactive_global.set(true);
                                let ps = self.args(args, &[Str])?;
                                let code = match ps.len() {
                                    0 => "SaolaAuth.logout()".into(),
                                    _ if kt() => format!("SaolaAuth.logout({})", ps[0]),
                                    _ => format!("SaolaAuth.logout(guard: {})", ps[0]),
                                };
                                Ok((code, Void, false))
                            }
                            ("Auth", "signIn") => {
                                self.reactive_global.set(true);
                                let ps = self.args(args, &[Str, Str, Str])?;
                                let code = match ps.len() {
                                    2 if kt() => format!("SaolaAuth.signIn({}, {})", ps[0], ps[1]),
                                    2 => format!("SaolaAuth.signIn(email: {}, password: {})", ps[0], ps[1]),
                                    3 if kt() => format!("SaolaAuth.signIn({}, {}, {})", ps[0], ps[1], ps[2]),
                                    3 => format!("SaolaAuth.signIn(email: {}, password: {}, deviceName: {})", ps[0], ps[1], ps[2]),
                                    _ => return unsupported("App.Auth.signIn cần (email, password, deviceName?)"),
                                };
                                Ok((code, Void, true))
                            }
                            ("Auth", "signOut") => {
                                self.reactive_global.set(true);
                                let _ = self.args(args, &[])?;
                                Ok(("SaolaAuth.signOut()".into(), Void, true))
                            }
                            ("Auth", "restore") => {
                                self.reactive_global.set(true);
                                let _ = self.args(args, &[])?;
                                Ok(("SaolaAuth.restore()".into(), Bool, true))
                            }
                            // dịch vụ riêng của khung trang web (thu gọn thanh bên, cuộn…): không có khái niệm tương ứng trên native
                            ("Web", _) => {
                                self.notes.borrow_mut().push(format!("App.Web.{name}(…) chỉ có trên web, bị bỏ qua trên native"));
                                Ok(("()".into(), Void, false))
                            }
                            _ => unsupported(format!("App.{sub}.{name}(…) chưa có trên native")),
                        };
                    }
                }
                // `$view.emit('sự_kiện', …)`: báo lên listener `<Tag @sự_kiện(…)>` của cha (bảng `__on` của view)
                if !kt() && name == "emit" && matches!(&**obj, Expr::Ident(n) if n == "$view") {
                    let Some(Expr::Str(ev)) = args.first() else { return unsupported("$view.emit cần tên sự kiện là chuỗi") };
                    let list = self.val_list(&args[1..])?;
                    return Ok((format!("(__on[{}]?.call({list}) ?? .null)", swift_str(ev)), Val, false));
                }
                if !kt() && name == "randomUUID" && matches!(&**obj, Expr::Ident(n) if n == "crypto") && self.lookup("crypto").is_none() {
                    return Ok(("UUID().uuidString.lowercased()".into(), Str, false));
                }
                // phương thức của giá trị JS (đối tượng của script/module TS: `client.newProject()`): gọi trong runtime JS, giữ nguyên đối tượng
                if let Expr::Ident(n) = &**obj {
                    if self.lookup(n).is_none() {
                        if let Some(r) = super::jsmod::bridge::lookup(n).filter(|r| r.unsupported.is_none() && r.name != "*") {
                            let list = self.val_list(args)?;
                            return Ok((format!("JSBridge.callMethod({}.ex({}), {}, {list})", r.ident, swift_str(&r.name), swift_str(name)), Val, false));
                        }
                    }
                }
                // `Math.*` là thư viện chuẩn của SaolaScript, chạy bằng helper của runtime (trên đích không có cầu JS)
                if matches!(&**obj, Expr::Ident(n) if n == "Math" && self.lookup(n).is_none()) && matches!(name.as_str(), "min" | "max" | "floor" | "ceil" | "round" | "abs") {
                    let mut list = args.iter().map(|a| self.tx(a).and_then(|(c, t)| coerce(&c, t, Val))).collect::<R<Vec<_>>>()?;
                    // `Math.round` làm tròn nửa lên (-2.5 → -2), khác `round` của PHP
                    let helper = if name == "round" {
                        let [x] = args else { return unsupported("Math.round cần đúng một đối số") };
                        let shifted = Expr::Binary { op: crate::expr::BinaryOp::Add, left: Box::new(x.clone()), right: Box::new(Expr::Num("0.5".into())) };
                        list = vec![self.tx(&shifted).and_then(|(c, t)| coerce(&c, t, Val))?];
                        "floor"
                    } else {
                        name.as_str()
                    };
                    let call = format!("SaolaHelper.call({}, {})", swift_str(helper), helper_args(&list));
                    return Ok((coerce(&call, Val, Num)?, Num, false));
                }
                let (o, t) = self.tx(obj)?;
                // phương thức JS chạy bằng helper cùng nghĩa của runtime
                let helper = |h: &str, parts: Vec<String>| format!("SaolaHelper.call({}, {})", swift_str(h), helper_args(&parts));
                let val = |e: &Expr| self.tx(e).and_then(|(c, t)| coerce(&c, t, Val));
                match (t, name.as_str(), args) {
                    (Str | Val, "split", [sep @ Expr::Str(text)]) if !text.is_empty() => return Ok((helper("explode", vec![val(sep)?, coerce(&o, t, Val)?]), Val, false)),
                    (Val, "join", [] | [_]) => {
                        let glue = match args.first() {
                            Some(sep) => val(sep)?,
                            None => val(&Expr::Str(",".into()))?,
                        };
                        return Ok((coerce(&helper("implode", vec![glue, o.clone()]), Val, Str)?, Str, false));
                    }
                    (Str | Val, "replaceAll", [from, to]) => {
                        let call = helper("str_replace", vec![val(from)?, val(to)?, coerce(&o, t, Val)?]);
                        return Ok((coerce(&call, Val, Str)?, Str, false));
                    }
                    (Str | Val, "startsWith" | "endsWith", [part]) => {
                        let call = helper(if name == "startsWith" { "str_starts_with" } else { "str_ends_with" }, vec![coerce(&o, t, Val)?, val(part)?]);
                        return Ok((coerce(&call, Val, Bool)?, Bool, false));
                    }
                    _ => {}
                }
                match (t, name.as_str()) {
                    (Http, "listen") => self.listen(args),
                    (Http, "request") => Ok((format!("{o}.request({})", self.args(args, &[Str, Str, Val])?.join(", ")), Val, true)),
                    (Http, "get" | "delete") => Ok((format!("{o}.{name}({})", self.args(args, &[Str])?.join(", ")), Val, true)),
                    (Http, "post" | "put" | "patch") => Ok((format!("{o}.{name}({})", self.args(args, &[Str, Val])?.join(", ")), Val, true)),
                    (Http, "upload") => Ok((format!("{o}.upload({})", self.args(args, &[Str, Str, Str, Val])?.join(", ")), Val, true)),
                    (Val, "filter" | "find") => Ok((format!("saola{}({o}, {})", if name == "filter" { "Filter" } else { "Find" }, self.arrow(args, Bool)?), Val, false)),
                    (Val, "map") => Ok((format!("saolaMap({o}, {})", self.arrow(args, Val)?), Val, false)),
                    (Val, "some" | "every") => Ok((format!("saola{}({o}, {})", if name == "some" { "Some" } else { "Every" }, self.arrow(args, Bool)?), Bool, false)),
                    // `a.concat(b, x)` (và spread `[...a, x]`): mảng mới; đối số là mảng thì trải ra, không thì thêm nguyên như JS
                    (Val, "concat") => {
                        let rest: Vec<String> = args.iter().map(|a| self.tx(a).and_then(|(c, t)| coerce(&c, t, Val))).collect::<R<_>>()?;
                        Ok((format!("saolaConcat({o}{})", rest.iter().map(|r| format!(", {r}")).collect::<String>()), Val, false))
                    }
                    (Val, "includes") => Ok((format!("saolaIncludes({o}, {})", self.args(args, &[Val])?[0]), Bool, false)),
                    (Str, "includes") => Ok((format!("saolaIncludes({o}, {})", self.args(args, &[Str])?[0]), Bool, false)),
                    (Str, "concat") => {
                        let mut parts = vec![o.clone()];
                        for a in args {
                            let (c, t) = self.tx(a)?;
                            parts.push(text(&c, t)?);
                        }
                        Ok((format!("({})", parts.join(" + ")), Str, false))
                    }
                    (Str, "trim") => Ok((format!("saolaTrim({o})"), Str, false)),
                    (Str, "toLowerCase") => Ok((format!("{o}.{}()", if kt() { "lowercase" } else { "lowercased" }), Str, false)),
                    (Str, "toUpperCase") => Ok((format!("{o}.{}()", if kt() { "uppercase" } else { "uppercased" }), Str, false)),
                    // còn lại (`slice`, `indexOf`, `toFixed`…): gọi bằng runtime JS trên giá trị đã đổi sang JS (chỉ khi có cầu nối JS)
                    (Val | Str | Num | Bool, _) if super::jsmod::bridge::active() => {
                        let recv = coerce(&o, t, Val)?;
                        let list = self.val_list(args)?;
                        Ok((format!("JSBridge.callMethod({recv}, {}, {list})", swift_str(name)), Val, false))
                    }
                    _ => unsupported(format!("phương thức `.{name}(…)` (nhận filter/map/find/some/every/includes/concat/join, split/replaceAll/startsWith/endsWith/trim/toLowerCase/toUpperCase, Math.min/max/floor/ceil/round/abs, HTTP)")),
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
        Ok(if kt() { format!("{{ {}: SaolaValue -> {} }}", ident(p), r?) } else { format!("{{ ({}: SaolaValue) -> {} in {} }}", ident(p), swift_name(want), r?) })
    }

    // ───── câu lệnh ─────

    fn assign(&self, name: &str, code: &str, ty: Ty) -> R<String> {
        if let Some((target, t)) = self.locals.borrow().iter().rev().find(|(n, _)| n == name).map(|(n, t)| (ident(n), *t)) {
            return Ok(format!("{target} = {}", coerce(code, ty, t)?));
        }
        match self.names.get(name) {
            Some((Kind::State, t)) => Ok(format!("{} = {}", self.lookup(name).unwrap().0, coerce(code, ty, *t)?)),
            Some((Kind::Var | Kind::Computed, _)) => unsupported(format!("`{name}` là @vars/@props (chỉ đọc); dùng @state để gán")),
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
                Ok(match (kt(), is_async) {
                    (true, true) => format!("scope.launch {{ runCatching {{ {code} }} }}"),
                    (true, false) => code,
                    (false, true) => format!("_ = try? await {code}"),
                    (false, false) => format!("_ = {code}"),
                })
            }
            other if kt() => self.expr(other),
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
                let kw = if *mutable { "var" } else if kt() { "val" } else { "let" };
                if let (true, Some(Expr::Num(first))) = (self.counters.borrow().contains(name), init) {
                    out.push(format!("{p}var {}: {} = {first}", ident(name), swift_name(Ty::Int)));
                    self.push_local(name, Ty::Int);
                    return Ok(());
                }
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
                                // Không để compiler đích tự suy: `0` thành Int trong Swift, `[]`/`null` thành kiểu con `Arr`/`Null` trong Kotlin.
                                let note = if matches!(t, Ty::Num | Ty::Val) { format!(": {}", swift_name(t)) } else { String::new() };
                                out.push(format!("{p}{kw} {}{note} = {c}", ident(name)));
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
                out.push(if kt() { format!("{p}if ({}) {{", truthy(&c, t)?) } else { format!("{p}if {} {{", truthy(&c, t)?) });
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
                out.push(format!("{p}{}", if kt() { "try {" } else { "do {" }));
                out.extend(self.block(body, ind + 1, ret)?);
                out.push(format!("{p}}} catch {} {{", if kt() { "(e: Exception)" } else { "" }).replace("  {", " {"));
                if let Some(n) = catch_name {
                    // như `Error` của client web: `e.message`, `e.status`, `e.errors`
                    out.push(if kt() { format!("{p}    val {} = saolaError(e)", ident(n)) } else { format!("{p}    let {} = saolaError(error)", ident(n)) });
                    self.push_local(n, Ty::Val);
                }
                out.extend(self.block(handler, ind + 1, ret)?);
                if catch_name.is_some() {
                    self.pop_local();
                }
                out.push(format!("{p}}}"));
            }
            Stmt::While { cond, body } => {
                if contains_await(cond) {
                    return unsupported("`await` trong điều kiện `while`/`for`: đặt vào thân vòng lặp");
                }
                let (c, t) = self.tx(cond)?;
                self.flush(&p, out);
                out.push(if kt() { format!("{p}while ({}) {{", truthy(&c, t)?) } else { format!("{p}while {} {{", truthy(&c, t)?) });
                out.extend(self.block(body, ind + 1, ret)?);
                out.push(format!("{p}}}"));
            }
            Stmt::Break => out.push(format!("{p}break")),
            Stmt::Continue => out.push(format!("{p}continue")),
            Stmt::ForOf { name, iter, body } => {
                let (c, t) = self.tx(iter)?;
                self.flush(&p, out);
                out.push(if kt() {
                    format!("{p}for ({} in saolaItems({})) {{", ident(name), coerce(&c, t, Ty::Val)?)
                } else {
                    format!("{p}for {} in saolaItems({}) {{", ident(name), coerce(&c, t, Ty::Val)?)
                });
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
                if self.locals.borrow().iter().rev().find(|(l, _)| l == n).is_some_and(|(_, t)| *t == Ty::Int) {
                    let Some((sym, step)) = super::ts::int_step(n, value) else { return unsupported(format!("bộ đếm `{n}` chỉ nhận `++`, `--`, `+=`, `-=` số nguyên")) };
                    out.push(format!("{p}{} {sym} {step}", ident(n)));
                    return Ok(());
                }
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
                out.push(if kt() { format!("{p}{code}") } else { format!("{p}_ = try await {code}") });
            }
            other => {
                let (c, _) = self.tx(other)?;
                self.flush(p, out);
                out.push(if kt() { format!("{p}{c}") } else { format!("{p}_ = {c}") });
            }
        }
        Ok(())
    }

    /// Một hàm của script thành method Swift (trong `extension`).
    fn method(&self, f: &Func) -> R<Vec<String>> {
        self.in_method.set(true);
        self.in_async.set(f.is_async);
        self.locals.borrow_mut().clear();
        *self.counters.borrow_mut() = super::ts::int_counters(f.body.as_deref().unwrap_or(&[]));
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
                    (None, true) => format!(" = {}", null_code()),
                    _ => String::new(),
                };
                ps.push(format!("{}{}: {}{dflt}", if kt() { "" } else { "_ " }, ident(&param.name), swift_name(param.ty)));
                self.push_local(&param.name, param.ty);
            }
            let mut out = if kt() {
                let ret = if f.ret != Ty::Void { format!(": {}", swift_name(f.ret)) } else { String::new() };
                vec![format!("    {}fun {}({}){ret} {{", if f.is_async { "suspend " } else { "" }, ident(&f.name), ps.join(", "))]
            } else {
                let ret = if f.ret != Ty::Void { format!(" -> {}", swift_name(f.ret)) } else { String::new() };
                vec![format!("    func {}({}){}{ret} {{", ident(&f.name), ps.join(", "), if f.is_async { " async throws" } else { "" })]
            };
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

/// Danh sách đối số của `SaolaHelper.call`, mỗi phần đã là giá trị động.
fn helper_args(parts: &[String]) -> String {
    let joined = parts.join(", ");
    if kt() { if parts.is_empty() { "emptyList()".into() } else { format!("listOf({joined})") } } else { format!("[{joined}]") }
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
            TemplatePart::Expr(e) if kt() => out.push_str(&format!("${{saolaText({})}}", lower(e)?)),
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
    /// Đang dựng ruột của `<label>` bọc ô tích: tên cho ô đó, ô nhận thì lấy ra.
    label_name: Option<String>,
    /// Đang ở trong `<form>` mà `@submit` nhận `event`: ô có `name` phải gửi giá trị theo form.
    in_form: bool,
    /// Bộ CSS; `None` = không có CSS dự án và view không có `<style>` (giữ ánh xạ mặc định cũ).
    sty: Option<&'a Styler>,
    /// tổ tiên đã tính style, từ `html` tới cha của phần tử đang dịch
    stack: Vec<StyleNode>,
    /// cách cha bày con (cho `flex: 1`, giãn ngang, gộp margin)
    parent: Parent,
    sib: Sib,
    /// kết quả của `element()` cho vòng lặp anh em: thông tin phần tử và `margin-bottom`
    last_info: Option<Rc<ElemInfo>>,
    last_mb: f64,
    /// vòng `#foreach` của thân đang dịch: (mã chỉ số, mã số dòng)
    pending_repeat: Option<(String, String)>,
    /// Hộp đang bày con nhận con `position: absolute`: dòng của chúng gom vào đây để hộp vẽ thành lớp phủ.
    floats: Option<Vec<String>>,
    depth: usize,
}

#[derive(Clone, Default)]
struct Sib {
    idx: usize,
    total: usize,
    prev: Option<Rc<ElemInfo>>,
    prev_mb: Option<f64>,
    repeat: Option<(String, String)>,
}

/// `word` đứng riêng như một định danh trong `text` (không dính ký tự định danh hai bên).
fn has_word(text: &str, word: &str) -> bool {
    let is_id = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(i, _)| {
        !text[..i].chars().next_back().is_some_and(is_id) && !text[i + word.len()..].chars().next().is_some_and(is_id)
    })
}

fn pad(n: usize) -> String {
    "    ".repeat(n)
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Thụt thêm một cấp cho mọi dòng.
fn indent(lines: Vec<String>) -> Vec<String> {
    lines.into_iter().map(|l| format!("    {l}")).collect()
}

fn valign(a: Align) -> &'static str {
    match a {
        Align::Start => ".top",
        Align::End => ".bottom",
        Align::Baseline => ".firstTextBaseline",
        _ => ".center",
    }
}

fn halign(a: Align) -> &'static str {
    match a {
        Align::Center => ".center",
        Align::End => ".trailing",
        _ => ".leading",
    }
}

pub(super) fn scrolls_x(code: &[String], nowrap: &str) -> bool {
    code.iter().any(|l| l.contains(nowrap)) && !code.iter().any(|l| l.contains("SaolaTable"))
}

/// `min-width` (px) của bảng trong hộp `overflow-x: auto`: hộp hẹp hơn thì cuộn ngang, bảng giữ bề ngang đó như web.
pub(super) fn table_min_width(code: &[String]) -> Option<&str> {
    let at = code.iter().position(|l| l.trim_start().starts_with("SaolaTable("))?;
    let depth = |l: &str| l.len() - l.trim_start().len();
    let (line, key) = if kt() {
        (&code[at], ".widthIn(min = ")
    } else {
        let close = at + code[at..].iter().position(|l| l.trim() == "}" && depth(l) == depth(&code[at]))?;
        (code[close + 1..].iter().take_while(|l| l.trim_start().starts_with('.')).find(|l| l.contains(".frame(minWidth: "))?, ".frame(minWidth: ")
    };
    let rest = line.split_once(key)?.1;
    let len = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
    Some(rest[..len].trim_end_matches('.')).filter(|n| n.parse::<f64>().is_ok_and(|n| n > 0.0))
}

/// CSS đổi `display` của bảng (vd thẻ hoá trên màn hẹp) thì dựng theo CSS, không theo lưới.
fn table_flow(tag: &str, l: &Look) -> bool {
    l.grid.is_none() && l.flow == if tag == "tr" { Flow::Row } else { Flow::Block }
}

/// `<table>` thẳng cột: `SaolaTable` của runtime; `thead`/`tbody` trong suốt.
fn table_head(tag: &str) -> Option<&'static str> {
    match tag {
        "table" => Some("SaolaTable()"),
        "tr" => Some("SaolaTableRow"),
        "thead" | "tbody" | "tfoot" => Some("SaolaTableGroup"),
        _ => None,
    }
}

/// Chữ của thư viện (`<Text>`) tự giãn hết bề ngang; trong một hàng flex web cho nó ôm nội dung, không thì
/// `justify-content` và phần tử cạnh nó bị đẩy lệch.
fn hug_row_text(l: Option<&Look>, lines: &[String]) -> Option<&'static str> {
    (!kt() && l.is_some_and(|l| l.flow == Flow::Row) && lines.iter().any(|x| x.trim_start().starts_with("SUIText(")))
        .then_some(".environment(\\.suiTextHug, true)")
}

/// Ô chữ đi qua `SaolaTextInput` của saola-native: SwiftUI bỏ sót phím tới giữa lúc đang vẽ.
fn text_input(p: &str, field: &str, placeholder: &str, binding: &str, rest: &str, enter: Option<String>) -> String {
    let enter = enter.map(|submit| format!(", onEnter: {{ {submit} }}")).unwrap_or_default();
    format!("{p}SaolaTextInput({binding}{enter}) {{ __text in {field}({placeholder}, text: __text{rest}) }}")
}

/// View của ô chữ và đối số cuối. `<textarea>` là `SaolaTextArea`: Return xuống dòng trên mọi bàn phím.
fn input_view(e: &Element, kind: &str, project_css: bool) -> (&'static str, &'static str) {
    match (e.tag.as_str(), kind) {
        ("textarea", _) => ("SaolaTextArea", if project_css { "" } else { ", bordered: true" }),
        (_, "\"password\"") => ("SecureField", ""),
        _ => ("TextField", ""),
    }
}

/// Có gì cho VoiceOver đọc riêng bên trong: chữ, ô nhập, nút, ảnh, component. Chỉ có `<svg>` thì không.
fn speaks(n: &Node) -> bool {
    match n {
        Node::Text(t) => !t.trim().is_empty(),
        Node::Element(e) => e.tag != "svg" && (matches!(e.tag.as_str(), "button" | "a" | "input" | "select" | "textarea" | "img") || e.children.iter().any(speaks)),
        Node::If(b) => b.branches.iter().any(|(_, body)| body.iter().any(speaks)),
        Node::Foreach(f) => f.children.iter().any(speaks),
        _ => true,
    }
}

/// Ô mà `<label>` điều khiển theo HTML: ô nhập đầu tiên nằm trong nó. `true` khi ô nằm trong `@if`/`@foreach`.
fn labelled_field(nodes: &[Node]) -> Option<(&Element, bool)> {
    nodes.iter().find_map(|n| match n {
        Node::Element(e) if matches!(e.tag.as_str(), "input" | "select" | "textarea" | "button") => Some((e, false)),
        Node::Element(e) => labelled_field(&e.children),
        Node::If(b) => b.branches.iter().find_map(|(_, body)| labelled_field(body)).map(|(f, _)| (f, true)),
        Node::Foreach(f) => labelled_field(&f.children).map(|(f, _)| (f, true)),
        _ => None,
    })
}

/// Chữ của nhãn, làm tên cho ô tích bên trong.
/// ponytail: bỏ chữ nằm trong `@if`/`@foreach` (vẫn đọc được ở phần tử của nó); cần thì ghép thành biểu thức điều kiện.
fn label_words(nodes: &[Node], out: &mut Vec<Node>) {
    for n in nodes {
        match n {
            Node::Text(_) | Node::Echo { .. } => out.push(n.clone()),
            Node::Element(e) if !matches!(e.tag.as_str(), "svg" | "input" | "select" | "textarea" | "button") => {
                out.push(Node::Text(" ".into()));
                label_words(&e.children, out);
                out.push(Node::Text(" ".into()));
            }
            _ => {}
        }
    }
}

fn is_toggle(kind: &str, e: &Element) -> bool {
    e.tag == "input" && matches!(kind, "\"checkbox\"" | "\"radio\"")
}

fn stack_head(l: &Look) -> String {
    if let Some(cols) = &l.grid {
        return format!("LazyVGrid(columns: [{}], alignment: .center, spacing: {})", cols.join(", "), trim_f(l.gap));
    }
    match l.flow {
        Flow::Block => "VStack(alignment: .leading, spacing: 0)".into(),
        Flow::Col => format!("VStack(alignment: {}, spacing: {})", halign(l.cross), trim_f(l.gap)),
        Flow::Row => match l.wrap {
            // flex-wrap: wrap → Layout của saola-native, xuống dòng khi hết chỗ
            Some(row_gap) => {
                let centered = if matches!(l.justify, Justify::Center) { ", centered: true" } else { "" };
                format!("SaolaWrapRow(spacing: {}, rowSpacing: {}, alignment: {}{centered})", trim_f(l.gap), trim_f(row_gap), valign(l.cross))
            }
            None => format!("HStack(alignment: {}, spacing: {})", valign(l.cross), trim_f(l.gap)),
        },
    }
}

/// Hook vòng đời mà bản native không gọi: phải báo, không để màn chết im lặng.
fn dead_hooks<'a>(names: impl Iterator<Item = &'a str>, run: &[&str]) -> Vec<String> {
    names
        .filter(|n| super::script::LIFECYCLE.contains(n) && !run.contains(n))
        .map(|n| format!("`{n}()` không được gọi trên native: đưa việc cần làm vào `mounted()`"))
        .collect()
}

/// Nhóm con luôn có mặt và giãn theo trục chính (`flex: 1`).
fn grows(l: &Look, group: &[String], ind: usize) -> bool {
    if !kt() {
        let key = if l.flow == Flow::Row { "maxWidth: .infinity" } else { "maxHeight: .infinity" };
        let modifier = format!("{}    .frame(", pad(ind));
        return group.iter().any(|m| m.starts_with(&modifier) && m.contains(key));
    }
    group.iter().find(|m| !["ProvideTextStyle(", "CompositionLocalProvider("].iter().any(|w| m.trim_start().starts_with(w)))
        .is_some_and(|m| m.contains("(modifier = Modifier") && (m.contains(".weight(1f") || m.contains(".saolaFlex(") && !m.contains(".saolaFlex(0.0f")))
}

/// `justify-content` thành các `Spacer` xen giữa các nhóm con.
fn justify(l: &Look, groups: Vec<Vec<String>>, ind: usize) -> Vec<String> {
    // trong SaolaFlexRow (Kotlin) không có RowScope.weight: khoảng giãn là con flex-grow
    let grow = if l.flow == Flow::Row { "Spacer(Modifier.saolaFlex(1f))" } else { "Spacer(Modifier.weight(1f))" };
    let sp = || vec![format!("{}{}", pad(ind), if kt() { grow } else { "Spacer(minLength: 0)" })];
    // hàng xuống dòng căn giữa do layout tự canh từng dòng; `Spacer` hai đầu sẽ thành một mục, đẩy lệch hàng
    if l.flow == Flow::Block || groups.is_empty() || l.grid.is_some() || (l.flow == Flow::Row && l.wrap.is_some() && matches!(l.justify, Justify::Center)) {
        return groups.concat();
    }
    // con `flex: 1` đã nhận hết chỗ thừa; thêm `Spacer` thì nó chỉ còn một phần
    if groups.iter().any(|g| grows(l, g, ind)) {
        return groups.concat();
    }
    let mut out = Vec::new();
    match l.justify {
        Justify::Start => return groups.concat(),
        Justify::Center => {
            out.extend(sp());
            out.extend(groups.concat());
            out.extend(sp());
        }
        Justify::End => {
            out.extend(sp());
            out.extend(groups.concat());
        }
        Justify::Between | Justify::Around => {
            if l.justify == Justify::Around {
                out.extend(sp());
            }
            let n = groups.len();
            for (i, g) in groups.into_iter().enumerate() {
                out.extend(g);
                if i + 1 < n {
                    out.extend(sp());
                }
            }
            if l.justify == Justify::Around {
                out.extend(sp());
            }
        }
    }
    out
}

/// Class của một `class="… {{ … }}"` khi mọi nhánh là chuỗi hằng: (tên, điều kiện bật). `None` nếu có phần không tĩnh.
fn class_items_of(parts: &[crate::expr::TemplatePart]) -> Option<Vec<(String, Option<crate::expr::Expr>)>> {
    use crate::expr::{BinaryOp, Expr, LogicalOp, TemplatePart, UnaryOp};
    fn conj(a: &Option<Expr>, b: Expr) -> Option<Expr> {
        Some(match a {
            Some(a) => Expr::Logical { op: LogicalOp::And, left: Box::new(a.clone()), right: Box::new(b) },
            None => b,
        })
    }
    fn walk(e: &Expr, cond: &Option<Expr>, out: &mut Vec<(String, Option<Expr>)>) -> Option<()> {
        match e {
            Expr::Str(s) => {
                out.extend(s.split_whitespace().map(|n| (n.to_string(), cond.clone())));
                Some(())
            }
            Expr::Paren(inner) => walk(inner, cond, out),
            Expr::Binary { op: BinaryOp::Add, left, right } => {
                walk(left, cond, out)?;
                walk(right, cond, out)
            }
            Expr::Ternary { cond: c, then, otherwise } => {
                walk(then, &conj(cond, (**c).clone()), out)?;
                walk(otherwise, &conj(cond, Expr::Unary { op: UnaryOp::Not, expr: Box::new(Expr::Paren(c.clone())) }), out)
            }
            _ => None,
        }
    }
    let mut out = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        match part {
            // `a-{{ x }}` cho ra một token ghép, không phải hai class riêng
            TemplatePart::Text(t) if (i > 0 && !t.starts_with(char::is_whitespace)) || (i + 1 < parts.len() && !t.ends_with(char::is_whitespace)) => return None,
            TemplatePart::Text(t) => out.extend(t.split_whitespace().map(|n| (n.to_string(), None))),
            TemplatePart::Expr(e) => walk(e, &None, &mut out)?,
        }
    }
    Some(out)
}

fn wrap_hidden(lines: Vec<String>, hidden: &Option<String>, ind: usize) -> Vec<String> {
    match hidden {
        None => lines,
        Some(h) => {
            let mut v = vec![if kt() { format!("{}if (!({h})) {{", pad(ind)) } else { format!("{}if !({h}) {{", pad(ind)) }];
            v.extend(indent(lines));
            v.push(format!("{}}}", pad(ind)));
            v
        }
    }
}

impl Emit<'_> {
    fn nodes(&mut self, nodes: &[Node], ind: usize) -> R<Vec<String>> {
        Ok(self.groups(nodes, ind)?.concat())
    }

    /// Mỗi nút gốc của danh sách → một nhóm dòng (để chèn `Spacer` theo `justify-content`).
    fn groups(&mut self, nodes: &[Node], ind: usize) -> R<Vec<Vec<String>>> {
        let mut tagged = self.groups_ordered(nodes, ind)?;
        // CSS `order`: sắp ổn định theo giá trị, chỉ khi có con khác 0
        if tagged.iter().any(|(o, _)| *o != 0) {
            tagged.sort_by_key(|(o, _)| *o);
        }
        Ok(tagged.into_iter().map(|(_, g)| g).collect())
    }

    /// Như `groups` nhưng giữ `order` của từng nhóm; con `display: contents` được trải vào đây (vẫn có cha trong ngăn style).
    fn groups_ordered(&mut self, nodes: &[Node], ind: usize) -> R<Vec<(i64, Vec<String>)>> {
        let repeat = self.pending_repeat.take();
        // chỉ con trực tiếp: cháu không thấy lớp phủ này
        let mut floats = self.floats.take();
        let total = nodes.iter().filter(|n| matches!(n, Node::Element(_))).count();
        let (mut idx, mut prev, mut prev_mb) = (0usize, None::<Rc<ElemInfo>>, None::<f64>);
        let mut out = Vec::new();
        for node in nodes {
            let is_el = matches!(node, Node::Element(_));
            if is_el {
                self.sib = Sib { idx, total, prev: prev.clone(), prev_mb, repeat: repeat.clone() };
            }
            let mut order = 0;
            if let (Node::Element(e), Some(st), false) = (node, self.sty, kt()) {
                let n = st.node(&self.stack, self.elem_info(e)?);
                if st.is_contents(&n) {
                    self.last_info = Some(n.info.clone());
                    self.stack.push(StyleNode { info: n.info.clone(), comp: n.comp.clone() });
                    self.floats = floats.take();
                    let inner = self.groups_ordered(&e.children, ind);
                    floats = self.floats.take();
                    self.stack.pop();
                    out.extend(inner?);
                    prev = self.last_info.take();
                    idx += 1;
                    continue;
                }
                order = st.order(&n);
            } else if let (Node::If(b), Some(st), false) = (node, self.sty, kt()) {
                // khối `#if/#else` (vd nút gửi/dừng): `order` theo phần tử đầu của nhánh đầu
                let first = b.branches.iter().flat_map(|(_, body)| body.iter()).find_map(|c| if let Node::Element(e) = c { Some(e) } else { None });
                if let Some(e) = first {
                    let saved = std::mem::replace(&mut self.sib, Sib { idx, total, prev: prev.clone(), prev_mb, repeat: repeat.clone() });
                    let n = st.node(&self.stack, self.elem_info(e)?);
                    self.sib = saved;
                    order = st.order(&n);
                }
            }
            if let Some(over) = floats.as_mut() {
                let sib = Sib { idx, total, prev: prev.clone(), prev_mb, repeat: repeat.clone() };
                if self.is_absolute(node, &sib)? {
                    let parent = std::mem::replace(&mut self.parent, Parent { flow: Flow::Col, stretch: false, overlay: true });
                    let lines = self.node(node, ind);
                    self.parent = parent;
                    over.extend(self.hoist(lines?, ind));
                    if is_el {
                        prev = self.last_info.take();
                        idx += 1;
                    }
                    continue;
                }
            }
            let lines = self.node(node, ind)?;
            let lines = if matches!(node, Node::Element(_) | Node::If(_) | Node::Foreach(_)) { self.hoist(lines, ind) } else { lines };
            if is_el {
                prev = self.last_info.take();
                prev_mb = Some(self.last_mb);
                idx += 1;
            }
            if !lines.is_empty() {
                out.push((order, lines));
            }
        }
        self.floats = floats;
        Ok(out)
    }

    /// Nút neo được vào hộp cha: phần tử `position: absolute`, hoặc khối `#if` mà nhánh nào cũng chỉ có phần tử như thế.
    fn is_absolute(&mut self, node: &Node, sib: &Sib) -> R<bool> {
        let Some(st) = self.sty else { return Ok(false) };
        Ok(match node {
            Node::Element(e) => {
                let saved = std::mem::replace(&mut self.sib, sib.clone());
                let info = self.elem_info(e);
                let n = st.node(&self.stack, info?);
                self.sib = saved;
                st.absolute(&n).is_some()
            }
            Node::If(b) => {
                let mut any = false;
                for c in b.branches.iter().flat_map(|(_, body)| body).filter(|c| !matches!(c, Node::Text(t) if t.trim().is_empty())) {
                    if !self.is_absolute(c, sib)? {
                        return Ok(false);
                    }
                    any = true;
                }
                any
            }
            _ => false,
        })
    }

    /// Như `children_of`, thêm dòng của các con `position: absolute` khi hộp có `position` (hộp cuộn thì chúng cuộn theo, nên ở lại trong luồng).
    fn children_and_floats(&mut self, e: &Element, node: Option<&StyleNode>, look: &Look, ind: usize) -> R<(Vec<String>, Vec<String>)> {
        let holds = !look.scroll_x && !look.scroll_y && matches!((self.sty, node), (Some(st), Some(n)) if st.positioned(n));
        self.floats = holds.then(Vec::new);
        let inner = self.children_of(e, node, Some(look), ind)?;
        Ok((inner, self.floats.take().unwrap_or_default()))
    }

    /// Cây con từ `HOIST_LINES` dòng: thành `__partN(biến bao quanh)`; chỉ tham số nào thật sự được nhắc tới mới truyền.
    /// Trả `AnyView`: kiểu opaque lồng nhau quá lớn làm Swift báo "opaque type in terms of itself" (đã gặp ở view 30 nghìn dòng).
    fn hoist(&mut self, lines: Vec<String>, ind: usize) -> Vec<String> {
        const HOIST_LINES: usize = 80;
        if kt() || lines.len() < HOIST_LINES || lines[0].trim_start().starts_with("let ") {
            return lines;
        }
        let text = lines.join("\n");
        let mut params: Vec<(String, &str)> = Vec::new();
        for (n, t) in self.cx.locals.borrow().iter() {
            let ty = match t {
                Ty::Val => "SaolaValue",
                Ty::Num => "Double",
                Ty::Str => "String",
                Ty::Bool => "Bool",
                _ => return lines,
            };
            let id = ident(n);
            if has_word(&text, &id) && !params.iter().any(|(p, _)| *p == id) {
                params.push((id, ty));
            }
        }
        for (id, ty) in self.cx.loops.borrow().iter() {
            if has_word(&text, id) {
                params.push((id.clone(), *ty));
            }
        }
        let sig = params.iter().map(|(n, t)| format!("_ {n}: {t}")).collect::<Vec<_>>().join(", ");
        let body: Vec<String> = lines.iter().map(|l| format!("        {}", l.strip_prefix(&pad(ind)).unwrap_or(l))).collect();
        let key = format!("{sig}\n{}", body.join("\n"));
        let name = {
            let mut names = self.cx.hoist_names.borrow_mut();
            match names.get(&key) {
                Some(n) => n.clone(),
                None => {
                    let n = format!("__part{}", names.len());
                    self.cx.hoisted.borrow_mut().push(format!("\n    private func {n}({sig}) -> AnyView {{\n        AnyView(Group {{\n{}\n        }})\n    }}\n", body.join("\n")));
                    names.insert(key, n.clone());
                    n
                }
            }
        };
        vec![format!("{}{name}({})", pad(ind), params.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", "))]
    }

    fn node(&mut self, node: &Node, ind: usize) -> R<Vec<String>> {
        if kt() {
            return self.node_kt(node, ind);
        }
        let p = pad(ind);
        match node {
            Node::Text(t) => {
                let text = collapse(&decode_entities(t)?);
                Ok(if text.is_empty() { vec![] } else { vec![format!("{p}Text({})", literal_text(&swift_str(&text)))] })
            }
            Node::Echo { expr, escaped } => {
                if !escaped {
                    self.cx.notes.borrow_mut().push(RAW_ECHO_NOTE.into());
                }
                Ok(vec![format!("{p}Text(saolaText({}))", self.cx.expr(expr)?)])
            }
            Node::If(block) => self.if_block(block, ind),
            Node::Foreach(f) => self.foreach(f, ind),
            Node::Element(e) => self.element(e, ind),
            Node::Section { .. } | Node::LongSection { .. } => Ok(vec![]),
            Node::Include(i) => self.include(i, ind),
            Node::BlockOutlet(n) => unsupported(format!("@useBlock('{n}') chưa được điền (layout chưa giải)")),
            Node::Children => Ok(vec![format!("{p}children")]),
            Node::Slot(n) => unsupported(format!("@slot('{n}') của component dự án trên native (chỉ component thư viện nhận slot có tên)")),
            Node::Fill { name, .. } => unsupported(format!("#slot=\"{name}\" ngoài thẻ component thư viện")),
            Node::Block { name, .. } => unsupported(format!("@block('{name}') còn sót")),
            Node::CaseMark(_) => unsupported("@case ngoài @switch"),
        }
    }

    fn if_block(&mut self, block: &IfBlock, ind: usize) -> R<Vec<String>> {
        let p = pad(ind);
        let mut out = Vec::new();
        for (i, (cond, body)) in block.branches.iter().enumerate() {
            // @switch: nhánh `@case v` là `switch === v`
            let cond = match (&block.switch, cond) {
                (Some(sw), Some(v)) => Some(Expr::Binary { op: BinaryOp::Eq, left: Box::new(sw.clone()), right: Box::new(v.clone()) }),
                (_, c) => c.clone(),
            };
            let head = match (i, &cond) {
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
        if let Some(c) = &f.count {
            return self.count_loop(f, c, ind);
        }
        let p = pad(ind);
        let source = self.cx.expr(&f.source)?;
        let item = ident(&f.item);
        self.cx.push_local(&f.item, Ty::Val);
        let key = match &f.key {
            Some(k) => format!(", key: {{ {item} in saolaKey({}) }}", self.cx.expr(k)?),
            None => String::new(),
        };
        let row = if self.depth == 0 { "row".to_string() } else { format!("row{}", self.depth) };
        let mut out = vec![format!("{p}ForEach(saolaRows({source}{key})) {{ {row} in"), format!("{p}    let {item} = {row}.value")];
        self.pending_repeat = Some((format!("{row}.index"), format!("saolaItems({source}).count")));
        self.depth += 1;
        self.cx.loops.borrow_mut().push((row.clone(), "SaolaRow"));
        out.extend(self.nodes(&f.children, ind + 1)?);
        self.cx.loops.borrow_mut().pop();
        self.pending_repeat = None;
        self.depth -= 1;
        self.cx.pop_local();
        out.push(format!("{p}}}"));
        Ok(out)
    }

    /// `@for(i = a; i < b; i++)` → `ForEach` trên `saolaRange` (biến đếm là số).
    fn count_loop(&mut self, f: &Foreach, c: &super::CountLoop, ind: usize) -> R<Vec<String>> {
        let p = pad(ind);
        let num = |e: &Expr| -> R<String> {
            let (code, ty) = self.cx.tx(e)?;
            coerce(&code, ty, Ty::Num)
        };
        let (a, b) = (num(&c.start)?, num(&c.end)?);
        let range = format!("saolaRange({a}, {b}{})", if c.op == "<=" { ", inclusive: true" } else { "" });
        let item = ident(&f.item);
        let n = if self.depth == 0 { "n".to_string() } else { format!("n{}", self.depth) };
        self.cx.push_local(&f.item, Ty::Num);
        let mut out = vec![format!("{p}ForEach(Array({range}.enumerated()), id: \\.offset) {{ {n}, {item}Index in"), format!("{p}    let {item} = Double({item}Index)")];
        self.pending_repeat = Some((n.clone(), format!("{range}.count")));
        self.depth += 1;
        self.cx.loops.borrow_mut().push((n.clone(), "Int"));
        let body = self.nodes(&f.children, ind + 1);
        self.cx.loops.borrow_mut().pop();
        self.pending_repeat = None;
        self.depth -= 1;
        self.cx.pop_local();
        out.extend(body?);
        out.push(format!("{p}}}"));
        Ok(out)
    }

    /// Listener của cha cho sự kiện `event` của con (`<Tag @edit(…)>` / `on$edit`) thành `SaolaFn`: đối số của `$view.emit` là `__a`.
    /// Arrow `(e) => …` gán `e` = đối số thứ nhất…; tên hàm trần được gọi với các đối số; `emit`/`$view.emit` chuyển tiếp lên cha của cha.
    fn listener(&mut self, event: &str, e: &Expr) -> R<String> {
        let forward = matches!(e, Expr::Ident(n) if n == "emit") || matches!(e, Expr::Member { obj, name, .. } if name == "emit" && matches!(&**obj, Expr::Ident(v) if v == "$view"));
        if forward {
            return Ok(format!("SaolaFn {{ __a in __on[{}]?.call(__a) ?? .null }}", swift_str(event)));
        }
        let (params, body): (Vec<String>, Expr) = match e {
            Expr::Arrow { params, body } => (params.clone(), (**body).clone()),
            Expr::Ident(name) => (vec!["event".into()], Expr::Call { callee: Box::new(Expr::Ident(name.clone())), args: vec![Expr::Ident("event".into())], optional: false }),
            _ => return unsupported(format!("listener `{event}` không phải arrow hay tên hàm")),
        };
        if params.iter().any(|p| p.starts_with("...")) {
            return unsupported(format!("listener `{event}`: tham số `...rest` chưa hỗ trợ"));
        }
        let mut lines = Vec::new();
        for (i, name) in params.iter().enumerate() {
            self.cx.push_local(name, Ty::Val);
            lines.push(format!("let {}: SaolaValue = __a.count > {i} ? __a[{i}] : .null", ident(name)));
        }
        let stmts: R<Vec<String>> = match &body {
            Expr::Block(v) => v.iter().map(|x| self.cx.handler_stmt(x)).collect(),
            other => self.cx.handler_stmt(other).map(|x| vec![x]),
        };
        for _ in &params {
            self.cx.pop_local();
        }
        let stmts = stmts?;
        let joined = stmts.join("; ");
        lines.push(if joined.contains("await ") { format!("Task {{ {joined} }}") } else { joined });
        Ok(format!("SaolaFn {{ __a in {}; return .null }}", lines.join("; ")))
    }

    /// `@include('a.b', {x: e})` / `<ABComponent x="e">…</…>` → `AB(x: e) { nội dung con }`.
    fn include(&mut self, i: &super::Include, ind: usize) -> R<Vec<String>> {
        let p = pad(ind);
        let Expr::Str(path) = &i.path else { return unsupported("@include với đường dẫn động") };
        if let Some((lib, c)) = super::uilib::by_view(path) {
            return self.library_call(&lib, &c, i, ind);
        }
        let mut args = Vec::new();
        let known = COMPONENT_PROPS.with(|m| m.borrow().get(&view_struct_name(path)).cloned());
        // `native-build` đăng ký mọi view của thư mục; thiếu tên nghĩa là mã sinh ra sẽ gọi struct không tồn tại
        if known.is_none() && COMPONENT_PROPS.with(|m| !m.borrow().is_empty()) {
            return unsupported(&format!("component `{path}` không có trong thư mục view của bản native"));
        }
        for (k, e) in &i.data {
            let want = match &known {
                Some(props) => match props.iter().find(|(n, _)| n == k) {
                    Some((_, t)) => Some(*t),
                    None => {
                        // web bỏ qua prop con không khai báo; Swift không có init nhận đối số thừa
                        self.cx.notes.borrow_mut().push(format!("<{}> không khai báo prop `{k}`: bị bỏ qua", view_struct_name(path)));
                        continue;
                    }
                },
                None => None,
            };
            let v = match e {
                // hàm mũi tên truyền làm prop (`:onPick="(x) => go(x)"`)
                Expr::Arrow { .. } if !kt() => format!("SaolaValue.function({})", self.listener(k, e)?),
                _ => match want {
                    Some(t) => {
                        let (c, ct) = self.cx.tx(e)?;
                        coerce(&c, ct, t)?
                    }
                    None => self.cx.expr(e)?,
                },
            };
            // Swift bắt đối số theo thứ tự khai báo của con
            let at = known.as_ref().and_then(|ps| ps.iter().position(|(n, _)| n == k)).unwrap_or(usize::MAX);
            args.push((at, format!("{}: {v}", ident(k))));
        }
        args.sort_by_key(|(at, _)| *at);
        let mut args: Vec<String> = args.into_iter().map(|(_, a)| a).collect();
        if !i.listeners.is_empty() {
            let mut items = Vec::new();
            for (name, e) in &i.listeners {
                items.push(format!("{}: {}", swift_str(name), self.listener(name, e)?));
            }
            args.push(format!("__on: [{}]", items.join(", ")));
        }
        if let Some(st) = self.sty {
            if st.has_user_css {
                st.warns.add("CSS: selector theo quan hệ cha–con không đi qua ranh giới component (@include/thẻ component)");
            }
        }
        let call = format!("{}({})", view_struct_name(path), args.join(", "));
        if i.children.is_empty() {
            return Ok(vec![format!("{p}{call}")]);
        }
        let mut v = vec![format!("{p}{call} {{")];
        v.extend(self.nodes(&i.children, ind + 1)?);
        v.push(format!("{p}}}"));
        Ok(v)
    }

    /// Thẻ component thư viện (`@use saolaui::…`): gọi thẳng bản cài native theo manifest (`SUIButton(…)`), không dịch DOM của bản web.
    /// Đối số theo thứ tự prop trong spec (Swift bắt thứ tự), rồi `layout:`, rồi `on<Sự kiện>:`, cuối cùng là nội dung con.
    pub(super) fn library_call(&mut self, lib: &super::uilib::Library, c: &super::uilib::Component, i: &super::Include, ind: usize) -> R<Vec<String>> {
        use super::uilib::PropTy;
        let p = pad(ind);
        let (eq, k) = if kt() { (" = ", true) } else { (": ", false) };
        if (if k { &c.kotlin } else { &c.swift }).is_empty() {
            return unsupported(format!("<{}> ({}::{}): thư viện không có bản {}", c.name, c.library, c.path, if k { "Compose" } else { "SwiftUI" }));
        }
        let ty_of = |t: PropTy| match t {
            PropTy::Str => Ty::Str,
            PropTy::Bool => Ty::Bool,
            PropTy::Num => Ty::Num,
            PropTy::Any => Ty::Val,
        };
        let value = |this: &Self, e: &Expr, want: Ty| -> R<String> {
            // giá trị tĩnh `size="18"` đến dưới dạng chuỗi: số thì in thẳng số
            if let (Expr::Str(s), Ty::Num) = (e, want) {
                if let Ok(n) = s.trim().parse::<f64>() {
                    return Ok(num_lit(&super::uilib_num(n)));
                }
            }
            if let (Expr::Str(s), Ty::Bool) = (e, want) {
                return Ok((s != "false").to_string());
            }
            let (code, from) = this.cx.tx(e)?;
            coerce(&code, from, want)
        };
        let mut args = Vec::new();
        for prop in &c.props {
            if let Some((_, e)) = i.data.iter().find(|(n, _)| *n == prop.name) {
                args.push(format!("{}{eq}{}", ident(&prop.name), value(self, e, ty_of(prop.ty))?));
            }
        }
        // prop bố cục ngoài: cùng một bộ tham số (`SUILayoutProps`) trên Swift và Kotlin
        let mut layout = Vec::new();
        for name in &lib.layout_props {
            // prop riêng của component cùng tên (`ScrollView anchor`) thắng prop bố cục
            if c.props.iter().any(|p| &p.name == name) {
                continue;
            }
            let Some((_, e)) = i.data.iter().find(|(n, _)| n == name) else { continue };
            let code = match name.as_str() {
                "minWidth" | "maxWidth" | "minHeight" | "maxHeight" | "grow" | "shrink" => value(self, e, Ty::Num)?,
                "fill" | "hidden" => value(self, e, Ty::Bool)?,
                "span" | "order" => {
                    let n = value(self, e, Ty::Num)?;
                    if k { format!("({n}).toInt()") } else { format!("Int({n})") }
                }
                "offset" => return unsupported(format!("<{}> prop bố cục `offset` (cần `Layer`)", c.name)),
                _ => value(self, e, Ty::Str)?,
            };
            layout.push(format!("{}{eq}{code}", ident(name)));
        }
        if !layout.is_empty() {
            let ctor = if k { "SUILayoutProps.create" } else { "SUILayoutProps" };
            args.push(format!("layout{eq}{ctor}({})", layout.join(", ")));
        }
        if i.data.iter().any(|(n, _)| n == "suiClass" || n == "suiStyle") {
            self.cx.notes.borrow_mut().push(format!("<{}>: `class`/`style` chỉ có tác dụng trên web; trên native dùng prop và prop bố cục (§6.3)", c.name));
        }
        for (name, e) in &i.listeners {
            let payload = c.event(name).and_then(|(_, t)| *t);
            let (params, body): (Vec<String>, Expr) = match e {
                Expr::Arrow { params, body } => (params.clone(), (**body).clone()),
                // `@click(f)`: gọi `f(event)` khi sự kiện mang dữ liệu, `f()` khi không (như web)
                Expr::Ident(f) if payload.is_some() => (vec!["event".into()], Expr::Call { callee: Box::new(Expr::Ident(f.clone())), args: vec![Expr::Ident("event".into())], optional: false }),
                Expr::Ident(f) => (vec![], Expr::Call { callee: Box::new(Expr::Ident(f.clone())), args: vec![], optional: false }),
                _ => return unsupported(format!("<{}> @{name}: chuyển tiếp `emit` qua component thư viện", c.name)),
            };
            if params.len() > 1 || (payload.is_none() && !params.is_empty() && super::handler::mentions_event(&body)) {
                return unsupported(format!("<{}> @{name} không mang dữ liệu (`event`)", c.name));
            }
            let param = params.first().filter(|_| payload.is_some());
            if let Some(v) = param {
                self.cx.push_local(v, ty_of(payload.unwrap()));
                *self.cx.event_param.borrow_mut() = Some((ident(v), ty_of(payload.unwrap())));
            }
            let stmts: R<Vec<String>> = match &body {
                Expr::Block(v) => v.iter().map(|x| self.cx.handler_stmt(x)).collect(),
                other => self.cx.handler_stmt(other).map(|x| vec![x]),
            };
            *self.cx.event_param.borrow_mut() = None;
            if param.is_some() {
                self.cx.pop_local();
            }
            let mut body = stmts?.join("; ");
            if !k && body.contains("await ") {
                body = format!("Task {{ {body} }}");
            }
            let head = match (param, payload.is_some(), k) {
                (Some(v), _, true) => format!("{} -> ", ident(v)),
                (Some(v), _, false) => format!("{} in ", ident(v)),
                (None, true, _) => "_ in ".into(),
                (None, false, _) => String::new(),
            };
            let head = if k && head == "_ in " { "_ -> ".into() } else { head };
            let mut ev = name.clone();
            ev[..1].make_ascii_uppercase();
            args.push(format!("on{ev}{eq}{{ {head}{body} }}"));
        }
        let import = if k { lib.kotlin_package.as_ref().map(|p| format!("import {p}.*")) } else { lib.swift_module.as_ref().map(|m| format!("import {m}")) };
        if let Some(line) = import {
            LIB_IMPORTS.with(|s| s.borrow_mut().insert(line));
        }
        if c.path == "layout::Scaffold" {
            FULL_SCREEN.with(|f| f.set(true));
        }
        let symbol = if k { &c.kotlin } else { &c.swift };
        // slot có tên: tham số closure cùng tên (`header: { … }` / `header = { … }`), trước closure nội dung mặc định
        let (default, mut named) = i.slots();
        // Swift bắt tham số theo đúng thứ tự khai báo: xếp theo spec, không theo thứ tự viết trong view
        if let Some((name, _)) = named.iter().find(|(n, _)| !c.slots.contains(n)) {
            return unsupported(format!("<{}> không có slot `{name}` (có: {})", c.name, c.slots.join(", ")));
        }
        named.sort_by_key(|(n, _)| c.slots.iter().position(|s| s == n));
        for (name, nodes) in &named {
            // `leading`/`trailing` là hàng ở mọi component: con ôm nội dung, không giãn theo cha của component
            let outer = self.parent;
            if matches!(name.as_str(), "leading" | "trailing") {
                self.parent = Parent { flow: Flow::Row, stretch: false, overlay: false };
            }
            let body = self.nodes(nodes, ind + 1);
            self.parent = outer;
            let mut body = body?;
            if body.is_empty() && !k {
                body.push(format!("{}EmptyView()", pad(ind + 1)));
            }
            args.push(format!("{name}{eq}{{\n{}\n{p}}}", body.join("\n")));
        }
        // component chữ: nội dung là một đoạn chữ (chuỗi hoặc `spans`), không phải các view xếp chồng
        if matches!(c.role.as_str(), "text" | "strong" | "emphasis") && !default.is_empty() {
            let spans = self.inline_spans(&default, &c.name)?;
            let first = match spans.as_slice() {
                [(None, t)] => if k { format!("text = {t}") } else { t.clone() },
                _ if c.role != "text" => return unsupported(format!("<{}> chỉ nhận chữ và `{{{{ }}}}` (lồng <Strong>/<Em>/<Link> thì đặt trong <Text>)", c.name)),
                _ => {
                    let items: Vec<String> = spans.iter().map(|(kind, code)| match (kind.as_deref(), k) {
                        (None, false) => format!(".plain({code})"),
                        (None, true) => format!("SUITextSpan.Plain({code})"),
                        (Some(kind), false) => format!(".{kind}({code})"),
                        (Some(kind), true) => format!("SUITextSpan.{}{}({code})", kind[..1].to_ascii_uppercase(), &kind[1..]),
                    }).collect();
                    if k { format!("spans = listOf({})", items.join(", ")) } else { format!("spans: [{}]", items.join(", ")) }
                }
            };
            args.insert(0, first);
            return Ok(vec![format!("{p}{symbol}({})", args.join(", "))]);
        }
        let call = format!("{symbol}({})", args.join(", "));
        if !c.slots.iter().any(|s| s == "default") {
            // không có slot mặc định: closure cuối sẽ bị Swift gán nhầm vào slot có tên sau cùng
            if default.iter().any(|n| !matches!(n, Node::Text(t) if t.trim().is_empty())) {
                return unsupported(format!("<{}> không nhận nội dung trực tiếp (slot: {})", c.name, if c.slots.is_empty() { "không có".into() } else { c.slots.join(", ") }));
            }
            return Ok(vec![format!("{p}{call}")]);
        }
        if default.is_empty() {
            return Ok(vec![format!("{p}{call} {{ {} }}", if k { "" } else { "EmptyView()" })]);
        }
        let mut v = vec![format!("{p}{call} {{")];
        // chữ trộn `{{ }}` là một dòng chữ như trên web, không phải nhiều `Text` xếp cạnh nhau
        match self.text_of(&default)? {
            Some(t) => {
                // khoảng trắng đầu/cuối nhãn (sát thẻ mở/đóng) không hiện trên web
                let t = match t.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
                    Some(inner) => format!("\"{}\"", inner.trim_matches(' ')),
                    None => t,
                };
                v.push(format!("{}Text({})", pad(ind + 1), literal_text(&t)));
            }
            None => v.extend(self.nodes(&default, ind + 1)?),
        }
        v.push(format!("{p}}}"));
        Ok(v)
    }

    /// Nội dung của component chữ thành các đoạn liền nhau: (`None` = chữ thường | `strong`/`em`/`link`, mã chuỗi).
    /// Khoảng trắng gộp như HTML; đoạn chỉ có khoảng trắng giữa hai đoạn kiểu thành một dấu cách.
    fn inline_spans(&mut self, children: &[Node], owner: &str) -> R<Vec<(Option<String>, String)>> {
        let bad = || unsupported::<Vec<(Option<String>, String)>>(format!("<{owner}> chỉ nhận chữ, `{{{{ }}}}`, <Strong>, <Em>, <Link>"));
        // gom các mảnh: chữ thường liền nhau thành một nhóm
        enum Seg { Plain(Vec<TemplatePart>), Styled(String, String) }
        let mut segs: Vec<Seg> = Vec::new();
        for c in children {
            let part = match c {
                Node::Text(t) => TemplatePart::Text(decode_entities(t)?),
                Node::Echo { expr, escaped } => {
                    if !escaped {
                        self.cx.notes.borrow_mut().push(RAW_ECHO_NOTE.into());
                    }
                    TemplatePart::Expr(expr.clone())
                }
                Node::Include(i) => {
                    let Expr::Str(path) = &i.path else { return bad() };
                    let Some((_, inner)) = super::uilib::by_view(path) else { return bad() };
                    let (kind, label) = match inner.role.as_str() {
                        "strong" => ("strong", self.text_of(&i.children)?),
                        "emphasis" => ("em", self.text_of(&i.children)?),
                        "link" => ("link", self.text_of(&i.children)?),
                        _ => return bad(),
                    };
                    let Some(label) = label else { return bad() };
                    let code = if kind != "link" {
                        label
                    } else {
                        let arg = |this: &Self, name: &str, want: Ty| -> R<Option<String>> {
                            let Some((_, e)) = i.data.iter().find(|(n, _)| n == name) else { return Ok(None) };
                            if let (Expr::Str(s), Ty::Bool) = (e, want) {
                                return Ok(Some((s != "false").to_string()));
                            }
                            let (code, from) = this.cx.tx(e)?;
                            coerce(&code, from, want).map(Some)
                        };
                        let eq = if kt() { " = " } else { ": " };
                        let Some(to) = arg(self, "to", Ty::Str)? else { return unsupported("<Link> trong <Text> thiếu `to`") };
                        let mut a = vec![format!("label{eq}{label}"), format!("to{eq}{to}")];
                        if let Some(v) = arg(self, "params", Ty::Val)? { a.push(format!("params{eq}{v}")); }
                        if let Some(v) = arg(self, "external", Ty::Bool)? { a.push(format!("external{eq}{v}")); }
                        if i.data.iter().any(|(n, _)| !matches!(n.as_str(), "to" | "params" | "external")) || !i.listeners.is_empty() {
                            return unsupported("<Link> trong <Text> chỉ nhận `to`, `params`, `external` (cần prop/sự kiện khác thì đặt <Link> ngoài <Text>)");
                        }
                        a.join(", ")
                    };
                    segs.push(Seg::Styled(kind.into(), code));
                    continue;
                }
                _ => return bad(),
            };
            match segs.last_mut() {
                Some(Seg::Plain(v)) => v.push(part),
                _ => segs.push(Seg::Plain(vec![part])),
            }
        }
        let last = segs.len().saturating_sub(1);
        let mut out = Vec::new();
        for (n, seg) in segs.into_iter().enumerate() {
            match seg {
                Seg::Styled(kind, code) => out.push((Some(kind), code)),
                Seg::Plain(parts) => {
                    let mut parts = merge_text(parts);
                    let end = parts.len() - 1;
                    for (j, part) in parts.iter_mut().enumerate() {
                        if let TemplatePart::Text(t) = part {
                            let lead = t.starts_with(char::is_whitespace) && (j > 0 || n > 0);
                            let trail = t.ends_with(char::is_whitespace) && (j < end || n < last);
                            let core = collapse(t);
                            *t = if core.is_empty() { (if lead || trail { " " } else { "" }).into() } else { format!("{}{core}{}", if lead { " " } else { "" }, if trail { " " } else { "" }) };
                        }
                    }
                    if parts.iter().all(|p| matches!(p, TemplatePart::Text(t) if t.is_empty())) {
                        continue;
                    }
                    out.push((None, template(&parts, |e| self.cx.expr(e))?));
                }
            }
        }
        if out.is_empty() {
            out.push((None, "\"\"".into()));
        }
        Ok(out)
    }

    /// Inline tags a run of text may hold (`<p>A <b>b</b> {{ x }}.</p>`): drawn as one `Text` joined with `+`, not one view each.
    const INLINE_TAGS: &'static [&'static str] = &["strong", "b", "em", "i", "code", "kbd", "samp", "span", "a", "small", "u", "s", "del", "ins", "mark", "sub", "sup", "abbr", "cite", "q", "time", "var"];

    /// Gộp con thành một `Text`: chỉ chữ và thẻ inline, và CSS không biến thẻ con nào thành khối
    /// (`<small>` với `display: block|flex|-webkit-box`, hay mọi con của hộp flex/grid, phải tách ra như web).
    fn joins_as_text(&mut self, e: &Element) -> R<bool> {
        if !Self::inline_only(&e.children) {
            return Ok(false);
        }
        let Some(st) = self.sty else { return Ok(true) };
        let saved = self.stack.len();
        let own = st.node(&self.stack, self.elem_info(e)?);
        self.stack.push(StyleNode { info: own.info.clone(), comp: own.comp.clone() });
        let mut inline = !st.blockifies(&own);
        for c in &e.children {
            if let Node::Element(c) = c {
                inline &= st.is_inline(&st.node(&self.stack, self.elem_info(c)?));
            }
        }
        self.stack.truncate(saved);
        Ok(inline)
    }

    /// CSS đặt một thẻ con thành khối (`<td><span class="name">…</span>` với `display: block`): mỗi con một dòng, không xếp hàng ngang.
    fn has_block_child(&mut self, e: &Element) -> R<bool> {
        let Some(st) = self.sty else { return Ok(false) };
        let saved = self.stack.len();
        let own = st.node(&self.stack, self.elem_info(e)?);
        self.stack.push(StyleNode { info: own.info, comp: own.comp });
        let mut block = false;
        for c in &e.children {
            if let Node::Element(c) = c {
                block |= st.is_block(&st.node(&self.stack, self.elem_info(c)?));
            }
        }
        self.stack.truncate(saved);
        Ok(block)
    }

    /// Children made only of text, `{{ }}`, inline tags without events, `#if` and `@foreach` of those, with at least one tag or block.
    fn inline_only(children: &[Node]) -> bool {
        fn ok(n: &Node) -> bool {
            match n {
                Node::Text(_) | Node::Echo { .. } => true,
                Node::Element(e) => Emit::INLINE_TAGS.contains(&e.tag.as_str()) && e.events.is_empty() && e.children.iter().all(ok),
                Node::If(b) => b.switch.is_none() && b.branches.iter().all(|(_, body)| body.iter().all(ok)),
                Node::Foreach(f) => f.count.is_none() && f.children.iter().all(ok),
                _ => false,
            }
        }
        // some words to draw: empty styled spans (a logo, a dot) stay boxes
        fn words(n: &Node) -> bool {
            match n {
                Node::Text(t) => !t.trim().is_empty(),
                Node::Echo { .. } => true,
                Node::Element(e) => e.children.iter().any(words),
                Node::If(b) => b.branches.iter().any(|(_, body)| body.iter().any(words)),
                Node::Foreach(f) => f.children.iter().any(words),
                _ => false,
            }
        }
        children.iter().all(ok) && children.iter().any(|n| !matches!(n, Node::Text(_) | Node::Echo { .. })) && children.iter().any(words)
    }

    /// One `Text` for `inline_only` children (Swift). Styles of the tags become `Text` modifiers; CSS on inline tags is not drawn.
    /// `link`: the arguments after the label of `saolaLinkText` when the children sit inside an `<a href>`, so every word of it can be tapped.
    fn rich_text(&mut self, children: &[Node], link: Option<&str>) -> R<String> {
        let words = |code: String| match link {
            Some(l) => format!("saolaLinkText({code}{l})"),
            None => format!("Text(verbatim: {code})"),
        };
        let mut terms = Vec::new();
        for n in children {
            let term = match n {
                Node::Text(t) => {
                    let t = decode_entities(t)?;
                    let mut flat = String::new();
                    for (i, w) in t.split(char::is_whitespace).enumerate() {
                        if i > 0 && !flat.ends_with(' ') {
                            flat.push(' ');
                        }
                        flat.push_str(w);
                    }
                    // a line break alone is the source's layout (`<p>\n  A …\n</p>`), not a space to draw
                    if flat.is_empty() || (flat.trim().is_empty() && t.contains('\n')) {
                        continue;
                    }
                    words(swift_str(&flat))
                }
                Node::Echo { expr, escaped } => {
                    if !escaped {
                        self.cx.notes.borrow_mut().push(RAW_ECHO_NOTE.into());
                    }
                    words(template(&[TemplatePart::Expr(expr.clone())], |e| self.cx.expr(e))?)
                }
                Node::Element(e) => {
                    if e.tag == "a"
                        && let Some(href) = self.attr(e, "href")?
                    {
                        let (color, underline) = match self.sty {
                            Some(st) => {
                                let saved = self.stack.len();
                                let node = st.node(&self.stack, self.elem_info(e)?);
                                self.stack.truncate(saved);
                                st.link_look(&node)
                            }
                            None => (None, None),
                        };
                        let mut extra = format!(", href: {href}");
                        if let Some(c) = color {
                            extra.push_str(&format!(", color: {c}"));
                        }
                        if underline == Some(false) {
                            extra.push_str(", underline: false");
                        }
                        terms.push(match self.text_of(&e.children)? {
                            Some(label) => format!("saolaLinkText({label}{extra})"),
                            None => self.rich_text(&e.children, Some(&extra))?,
                        });
                        continue;
                    }
                    let saved = self.stack.len();
                    let mut font = None;
                    if let Some(st) = self.sty {
                        let node = st.node(&self.stack, self.elem_info(e)?);
                        font = st.inline_font(&node);
                        self.stack.push(node);
                    }
                    let inner = self.rich_text(&e.children, link);
                    self.stack.truncate(saved);
                    let inner = inner?;
                    let style = match e.tag.as_str() {
                        // `.font` tính từ CSS đã gồm độ đậm, cỡ và họ phông của các thẻ này
                        "strong" | "b" | "code" | "kbd" | "samp" | "small" if font.is_some() => "",
                        "strong" | "b" => ".bold()",
                        "em" | "i" | "cite" | "var" => ".italic()",
                        "code" | "kbd" | "samp" => ".font(.system(.body, design: .monospaced))",
                        "small" => ".font(.caption)",
                        "u" | "ins" => ".underline()",
                        "s" | "del" => ".strikethrough()",
                        "a" => {
                            self.cx.notes.borrow_mut().push("<a> trong một đoạn chữ chưa bấm được trên native (chỉ tô màu); cần bấm thì đặt <a> ra ngoài đoạn chữ".into());
                            ".foregroundColor(.accentColor).underline()"
                        }
                        _ => "",
                    };
                    format!("({inner}){}{style}", font.unwrap_or_default())
                }
                Node::If(b) => {
                    let mut body = String::from("({ () -> Text in ");
                    let mut has_else = false;
                    for (cond, nodes) in &b.branches {
                        let t = self.rich_text(nodes, link)?;
                        match cond {
                            Some(c) => body.push_str(&format!("if saolaTruthy({}) {{ return {t} }}; ", self.cx.expr(c)?)),
                            None => {
                                body.push_str(&format!("return {t} "));
                                has_else = true;
                            }
                        }
                    }
                    if !has_else {
                        body.push_str("return Text(verbatim: \"\") ");
                    }
                    body.push_str("})()");
                    body
                }
                Node::Foreach(f) => {
                    let source = self.cx.expr(&f.source)?;
                    let item = ident(&f.item);
                    let row = format!("row{}", self.depth + 1);
                    self.cx.push_local(&f.item, Ty::Val);
                    self.cx.loops.borrow_mut().push((row.clone(), "SaolaRow"));
                    let inner = self.rich_text(&f.children, link);
                    self.cx.loops.borrow_mut().pop();
                    self.cx.pop_local();
                    format!("saolaRows({source}).reduce(Text(verbatim: \"\")) {{ __t, {row} in let {item} = {row}.value; return __t + {} }}", inner?)
                }
                _ => return unsupported("đoạn chữ trộn thẻ không phải inline"),
            };
            terms.push(term);
        }
        Ok(match terms.len() {
            0 => "Text(verbatim: \"\")".into(),
            1 => terms.remove(0),
            // parenthesised: the element's own modifiers follow and must cover every term
            _ => format!("({})", terms.join(" + ")),
        })
    }

    /// `Text(…)` nếu mọi con là chữ hoặc `{{ }}`; `None` nếu có phần tử con.
    fn text_of(&self, children: &[Node]) -> R<Option<String>> {
        let mut parts = Vec::new();
        for c in children {
            match c {
                Node::Text(t) => parts.push(TemplatePart::Text(decode_entities(t)?)),
                Node::Echo { expr, escaped } => {
                    if !escaped {
                        self.cx.notes.borrow_mut().push(RAW_ECHO_NOTE.into());
                    }
                    parts.push(TemplatePart::Expr(expr.clone()))
                }
                _ => return Ok(None),
            }
        }
        // gộp khoảng trắng của các mảnh chữ, bỏ khoảng trắng đầu và cuối
        let mut parts = merge_text(parts);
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

    /// Giá trị ban đầu của ô chữ không `@bind`: `value="…"`, riêng `<textarea>` là nội dung của thẻ. `None`: view không khai.
    fn field_value(&self, e: &Element) -> R<Option<String>> {
        use super::Content;
        let Some(content) = &e.content else { return self.attr(e, "value") };
        let parts = content.iter().enumerate().map(|(i, c)| Ok(match c {
            // HTML bỏ dấu xuống dòng ngay sau thẻ mở
            Content::Text(t) => TemplatePart::Text(decode_entities(t.strip_prefix('\n').filter(|_| i == 0).unwrap_or(t))?),
            Content::Echo { expr, .. } => TemplatePart::Expr(expr.clone()),
        })).collect::<R<Vec<_>>>()?;
        if parts.iter().all(|p| matches!(p, TemplatePart::Text(t) if t.trim().is_empty())) {
            return self.attr(e, "value");
        }
        template(&parts, |x| self.cx.expr(x)).map(Some)
    }

    /// `(name, giá trị)` mà ô gửi theo form; `checked`: ô tích/chọn chỉ gửi khi điều kiện đúng. `None`: không cần gửi.
    fn form_value(&self, e: &Element, value: &str, checked: Option<&str>) -> R<Option<(String, String)>> {
        let Some(name) = self.attr(e, "name")?.filter(|_| self.in_form) else { return Ok(None) };
        let Some(c) = checked else { return Ok(Some((name, value.into()))) };
        let on = self.attr(e, "value")?.unwrap_or_else(|| "\"on\"".into());
        Ok(Some((name, if kt() { format!("if ({c}) {on} else null") } else { format!("({c}) ? {on} : nil") })))
    }

    /// Lệnh của `@submit`; có dùng `event` thì `event.currentTarget` là form (`__form` do `form_scope` khai).
    fn submit_handler(&self, e: &Element) -> R<Option<String>> {
        *self.cx.event_code.borrow_mut() = Some(if kt() { "JSBridge.event(form = __form)" } else { "JSBridge.event(form: __form)" }.into());
        let h = self.handler(e, "submit");
        *self.cx.event_code.borrow_mut() = None;
        h
    }

    /// `<textarea data-native-enter="submit">` (ô chat): lệnh gửi form khi bấm Enter ở bàn phím rời. Trên web việc này do script DOM làm.
    fn area_enter(&self, e: &Element) -> R<Option<String>> {
        let Some(on) = self.attr(e, "data-native-enter")?.filter(|_| e.tag == "textarea") else { return Ok(None) };
        if on != "\"submit\"" || self.form_submit.is_none() {
            self.cx.notes.borrow_mut().push("data-native-enter chỉ nhận \"submit\", trong <form @submit(…)>: Enter vẫn xuống dòng".into());
            return Ok(None);
        }
        Ok(self.form_submit.clone())
    }

    /// Bọc `<form>` bằng `SaolaFormScope` khi `@submit` cần đọc các ô.
    fn form_scope(&self, lines: Vec<String>, ind: usize) -> Vec<String> {
        if !self.in_form {
            return lines;
        }
        let p = pad(ind);
        let mut v = vec![format!("{p}SaolaFormScope {{ __form {}", if kt() { "->" } else { "in" })];
        v.extend(indent(lines));
        v.push(format!("{p}}}"));
        v
    }

    /// Lệnh của `@input`/`@change`; `event` là mã dựng sự kiện từ giá trị mới `__v`.
    fn change(&self, e: &Element, event: &str) -> R<String> {
        *self.cx.event_code.borrow_mut() = Some(event.to_string());
        let a = self.handler(e, "input");
        let b = self.handler(e, "change");
        *self.cx.event_code.borrow_mut() = None;
        Ok([a?, b?].into_iter().flatten().collect::<Vec<_>>().join("; "))
    }

    /// Ô tích: (trạng thái, lệnh khi đổi với `__v` là trạng thái mới).
    fn toggle_state(&self, e: &Element) -> R<(String, String)> {
        if let Some(b) = &e.bind {
            let b = ident(b);
            return Ok((b.clone(), format!("{b} = __v")));
        }
        let checked = match e.props.iter().find(|x| x.name == "checked") {
            Some(prop) => {
                let (c, t) = self.cx.tx(&prop.expr)?;
                truthy(&c, t)?
            }
            None => match e.attrs.iter().find(|a| a.name == "checked").map(|a| &a.value) {
                Some(super::AttrValue::Binding(t)) => match t.parts.as_slice() {
                    [TemplatePart::Expr(x)] => {
                        let (c, t) = self.cx.tx(x)?;
                        truthy(&c, t)?
                    }
                    _ => return unsupported("checked=\"…\" chỉ nhận một biểu thức {{ }}"),
                },
                Some(super::AttrValue::True) => "true".into(),
                _ => "false".into(),
            },
        };
        Ok((checked, self.change(e, "JSBridge.event(checked: __v)")?))
    }

    /// Ô tích/radio mà `<label>` này bọc; chưa nối được thì báo.
    fn label_toggle<'a>(&self, label: &'a Element) -> R<Option<&'a Element>> {
        let Some((field, nested)) = (label.tag == "label").then(|| labelled_field(&label.children)).flatten() else { return Ok(None) };
        if !is_toggle(&self.attr(field, "type")?.unwrap_or_default(), field) {
            return Ok(None);
        }
        if nested || label.events.iter().any(|x| x.name == "click") {
            self.cx.notes.borrow_mut().push("<label> có @click, hoặc bọc ô tích nằm trong @if/@foreach: chạm vào chữ của nhãn không đổi ô tích trên native".into());
            return Ok(None);
        }
        Ok(Some(field))
    }

    /// Tên ô tích đọc từ chữ của nhãn.
    fn label_text(&self, label: &Element) -> R<Option<String>> {
        let mut words = Vec::new();
        label_words(&label.children, &mut words);
        let blank = |n: &Node| matches!(n, Node::Text(t) if t.trim().is_empty());
        words.truncate(words.iter().rposition(|n| !blank(n)).map_or(0, |i| i + 1));
        words.drain(..words.iter().take_while(|n| blank(n)).count());
        let name = self.text_of(&words)?.filter(|t| t != "\"\"");
        if name.is_none() {
            self.cx.notes.borrow_mut().push("<label> của ô tích không có chữ nào ngoài @if/@foreach: đặt aria-label cho ô để trình đọc màn hình đọc được".into());
        }
        Ok(name)
    }

    /// Ô nhập "điều khiển" (không `@bind`): giá trị từ `value="{{ … }}"`/`@checked(…)`, thay đổi chạy `@input(…)`/`@change(…)` với `event.target.value`.
    fn controlled_field(&self, e: &Element, p: &str, project_css: bool) -> R<Vec<String>> {
        let kind = self.attr(e, "type")?.unwrap_or_else(|| "\"text\"".into());
        if is_toggle(&kind, e) {
            let (checked, set) = self.toggle_state(e)?;
            if set.is_empty() && !e.props.iter().any(|x| x.name == "checked") {
                self.cx.notes.borrow_mut().push("checkbox/radio không có @bind hay sự kiện change: bấm trên native không đổi trạng thái, dùng @bind".into());
            }
            let mut v = vec![format!("{p}Toggle(\"\", isOn: Binding(get: {{ {checked} }}, set: {{ __v in {set} }}))")];
            if kind == "\"checkbox\"" && !kt() {
                v.push(format!("{p}    .toggleStyle(SaolaCheckboxStyle())"));
            }
            if let Some((name, on)) = self.form_value(e, "", Some(&checked))? {
                v.push(format!("{p}    .saolaFormValue({name}, {on})"));
            }
            return Ok(v);
        }
        let value = self.field_value(e)?;
        let set = self.change(e, "JSBridge.event(value: __v)")?;
        // view không giữ chữ người dùng gõ (không có `value`, hoặc không nghe `@input`/`@change`) thì ô tự giữ, như trình duyệt
        let own = value.is_none() || set.is_empty();
        let value = value.unwrap_or_else(|| "\"\"".into());
        let placeholder = self.attr(e, "placeholder")?.unwrap_or_else(|| "\"\"".into());
        let (field, area) = input_view(e, &kind, project_css);
        let enter = self.area_enter(e)?;
        let mut v = vec![if own {
            let name = self.attr(e, "name")?.map(|n| format!("name: {n}, ")).unwrap_or_default();
            let heard = if set.is_empty() { String::new() } else { format!(", onInput: {{ __v in {set} }}") };
            format!("{p}SaolaField({name}value: {value}{heard}) {{ __field in {} }}", text_input("", field, &placeholder, "__field", area, enter))
        } else {
            text_input(p, field, &placeholder, &format!("Binding(get: {{ {value} }}, set: {{ __v in {set} }})"), area, enter)
        }];
        v.push(format!("{p}    .textFieldStyle({})", if project_css { ".plain" } else { ".roundedBorder" }));
        if let Some((name, value)) = self.form_value(e, &value, None)?.filter(|_| !own) {
            v.push(format!("{p}    .saolaFormValue({name}, {value})"));
        }
        match kind.as_str() {
            "\"email\"" => v.extend([format!("{p}    #if os(iOS)"), format!("{p}    .keyboardType(.emailAddress)"), format!("{p}    .textInputAutocapitalization(.never)"), format!("{p}    #endif")]),
            "\"url\"" => v.extend([format!("{p}    #if os(iOS)"), format!("{p}    .keyboardType(.URL)"), format!("{p}    .textInputAutocapitalization(.never)"), format!("{p}    #endif")]),
            "\"number\"" => v.extend([format!("{p}    #if os(iOS)"), format!("{p}    .keyboardType(.decimalPad)"), format!("{p}    #endif")]),
            _ => {}
        }
        // Return trong `<textarea>` xuống dòng như web, không gửi form
        if let Some(submit) = self.form_submit.as_ref().filter(|_| e.tag != "textarea") {
            v.push(format!("{p}    .onSubmit {{ {submit} }}"));
        }
        Ok(v)
    }

    /// `<select value="{{ x }}" @change(…)>` thành `Picker`; mỗi `<option>` là `Text(…).tag(giá trị)`.
    fn controlled_select(&mut self, e: &Element, p: &str, ind: usize) -> R<Vec<String>> {
        let given = self.attr(e, "value")?;
        self.select_notes(e, given.is_some());
        let value = given.unwrap_or_else(|| "\"\"".into());
        *self.cx.event_code.borrow_mut() = Some("JSBridge.event(value: __v)".into());
        let h = self.handler(e, "change");
        *self.cx.event_code.borrow_mut() = None;
        let set = h?.unwrap_or_default();
        let inner = self.nodes(&e.children, ind + 1)?;
        let mut v = vec![format!("{p}Picker(\"\", selection: Binding(get: {{ {value} }}, set: {{ __v in {set} }})) {{")];
        v.extend(inner);
        v.push(format!("{p}}}"));
        if let Some((name, value)) = self.form_value(e, &value, None)? {
            v.push(format!("{p}    .saolaFormValue({name}, {value})"));
        }
        Ok(v)
    }

    /// `<select>` chọn theo `value` và báo qua `@change`: thiếu thì nói, đừng để chọn xong mất im lặng.
    fn select_notes(&self, e: &Element, has_value: bool) {
        if !e.events.iter().any(|x| x.name == "change" || x.name == "input") {
            self.cx.notes.borrow_mut().push("<select> không có @bind hay sự kiện change: chọn trên native không đổi, dùng @bind".into());
        }
        if !has_value && self.in_form && e.attrs.iter().any(|a| a.name == "name") {
            self.cx.notes.borrow_mut().push("<select name> không có value=\"{{ … }}\": form trên native gửi giá trị rỗng cho ô này".into());
        }
    }

    /// Mã của tên icon cho một `<svg>`: `<use href="#id">` tra bảng `<symbol>` của dự án (kể cả chọn lúc chạy),
    /// hoặc hình vẽ tĩnh tại chỗ thành icon ẩn danh trong cùng bảng. `None`: không dựng được (đã ghi cảnh báo).
    fn icon_id(&self, e: &Element) -> R<Option<String>> {
        use super::AttrValue;
        let href = e.children.iter().find_map(|c| match c {
            Node::Element(u) if u.tag == "use" => u.attrs.iter().find(|a| a.name == "href" || a.name == "xlink:href"),
            _ => None,
        });
        if let Some(AttrValue::Binding(t)) = href.map(|a| &a.value) {
            let ex = template(&t.parts, |x| self.cx.expr(x))?;
            return Ok(Some(if kt() { format!("({ex}).trimStart('#')") } else { format!("String(({ex}).drop(while: {{ $0 == \"#\" }}))") }));
        }
        let symbol = match href.map(|a| &a.value) {
            Some(AttrValue::Static(s)) => s.strip_prefix('#').map(str::to_string),
            _ => None,
        };
        if let Some(markup) = symbol.is_none().then(|| svg_markup(&e.children)).flatten().filter(|m| !m.is_empty()) {
            // `<svg viewBox="…"><path d="…"/></svg>` vẽ trực tiếp (chỉ thuộc tính tĩnh)
            let vb = e.attrs.iter().find(|a| a.name.eq_ignore_ascii_case("viewBox")).and_then(|a| match &a.value {
                AttrValue::Static(s) => Some(s.clone()),
                _ => None,
            });
            let vb = vb.unwrap_or_else(|| "0 0 24 24".into());
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (&vb, &markup).hash(&mut h);
            let id = format!("inline-{:x}", h.finish());
            ICON_SYMBOLS.with(|t| t.borrow_mut().insert(id.clone(), (vb, markup)));
            return Ok(Some(swift_str(&id)));
        }
        Ok(match symbol.filter(|id| ICON_SYMBOLS.with(|t| t.borrow().contains_key(id))) {
            Some(id) => Some(swift_str(&id)),
            None => {
                self.cx.notes.borrow_mut().push("<svg> bị bỏ qua trên native: chỉ nhận <svg><use href=\"#id\"> với <symbol id> có trong dự án".into());
                None
            }
        })
    }

    fn link_action(&self, e: &Element) -> R<String> {
        // route `api.*`: runtime tải tệp về rồi mở (saola-native từ 0.4.12)
        if e.attrs.iter().any(|a| a.name == "download") && !self.attr(e, "href")?.is_some_and(|h| h.contains("SaolaRoutes.href(\"api.")) {
            self.cx.notes.borrow_mut().push("<a download> ngoài route `api.*` chỉ mở liên kết trên native, không tải tệp về".into());
        }
        if let Some(super::AttrValue::Binding(binding)) = e.attrs.iter().find(|a| a.name == "href").map(|a| &a.value) {
            if let [TemplatePart::Expr(Expr::Call { callee, args, .. })] = binding.parts.as_slice() {
                if matches!(&**callee, Expr::Ident(n) if n == "href" || n == "route") && !args.is_empty() {
                    let args = self.cx.args(args, &[Ty::Str, Ty::Val])?;
                    return Ok(format!("SaolaRouter.navigate({})", args.join(", ")));
                }
            }
        }
        // href lấy từ dữ liệu (`href="{{ url }}"`) hoặc literal: http/mailto/tel mở ngoài app, còn lại là đường dẫn của app
        if let Some(code) = self.attr(e, "href")? {
            return Ok(format!("SaolaRouter.open({code})"));
        }
        unsupported("native link requires href(route name) or route(route name)")
    }

    /// Như HTML: `<a href @click>` vẫn theo liên kết, trừ khi viết `@click.prevent`.
    fn link_follows(&self, e: &Element) -> R<bool> {
        let prevent = e.events.iter().any(|x| x.name == "click" && x.modifiers.iter().any(|m| m == "prevent"));
        Ok(!prevent && e.attrs.iter().any(|a| a.name == "href") && self.attr(e, "href")?.is_none_or(|h| h != "\"#\""))
    }

    /// Handler rồi liên kết. SwiftUI: handler gọi `event.preventDefault()` thì ở lại.
    fn link_click(&self, e: &Element) -> R<String> {
        let follow = self.link_action(e)?;
        if kt() {
            return Ok(format!("{}; {follow}", self.handler(e, "click")?.unwrap_or_default()));
        }
        *self.cx.event_code.borrow_mut() = Some("__e".into());
        let run = self.handler(e, "click");
        *self.cx.event_code.borrow_mut() = None;
        let run = run?.unwrap_or_default();
        // handler async đã được `handler` bọc trong `Task`; ở đây `JSBridge.link` tự mở Task nên bỏ lớp bọc
        let run = run.strip_prefix("Task { ").and_then(|r| r.strip_suffix(" }")).unwrap_or(&run);
        Ok(format!("JSBridge.link({{ __e in {run} }}, follow: {{ {follow} }})"))
    }

    fn handler(&self, e: &Element, event: &str) -> R<Option<String>> {
        let Some(ev) = e.events.iter().find(|x| x.name == event) else { return Ok(None) };
        if let Some(m) = ev.modifiers.iter().find(|m| *m != "prevent") {
            return unsupported(format!("@{event}.{m} (chỉ nhận .prevent)"));
        }
        let stmts = ev.handler.iter().map(|s| self.cx.handler_stmt(s)).collect::<R<Vec<_>>>()?;
        let async_call = stmts.iter().any(|s| s.contains("await "));
        Ok(Some(if async_call && !kt() { format!("Task {{ {} }}", stmts.join("; ")) } else { stmts.join("; ") }))
    }

    // ───── CSS ─────

    /// Thông tin để khớp selector của một phần tử, gồm điều kiện động (class có điều kiện, thuộc tính ràng buộc, `@disabled`).
    fn elem_info(&self, e: &Element) -> R<ElemInfo> {
        use super::AttrValue;
        let mut info = ElemInfo {
            tag: css_tag(e).unwrap_or(&e.tag).to_ascii_lowercase(),
            idx: self.sib.idx,
            total: self.sib.total.max(1),
            prev: self.sib.prev.clone(),
            repeat: self.sib.repeat.clone(),
            ..Default::default()
        };
        info.classes = e.classes.iter().map(|c| (c.clone(), None)).collect();
        for it in &e.class_items {
            let cond = match &it.cond {
                Some(c) => Some(format!("saolaTruthy({})", self.cx.expr(c)?)),
                None => None,
            };
            info.classes.push((it.name.clone(), cond));
        }
        for dynamic in &e.dynamic_classes {
            // `{{ c ? 'a' : 'b' }}` (kể cả nối bằng `+`) với nhánh là chuỗi hằng: chính là `@class({ a: c, b: !c })`
            match class_items_of(&dynamic.parts) {
                Some(items) => {
                    for (name, cond) in items {
                        let cond = match cond {
                            Some(c) => Some(format!("saolaTruthy({})", self.cx.expr(&c)?)),
                            None => None,
                        };
                        info.classes.push((name, cond));
                    }
                }
                None => {
                    if let Some(st) = self.sty {
                        st.warns.add("class có {{ }} (vd class=\"a-{{ x }}\") không dùng để khớp CSS: dùng @class({ ten: dieu_kien })");
                    }
                }
            }
        }
        // component của thư viện UI vẽ bằng mã native riêng: CSS `.sui-…` của thư viện không theo sang, thẻ viết tay class đó mất kiểu
        if let Some(st) = self.sty {
            let in_css = |c: &String| st.sheet.rules.iter().any(|r| r.selectors.iter().any(|s| s.parts.iter().any(|(_, p)| p.classes.contains(c))));
            // CSS dự án khai một class `sui-…` của thẻ (`.sui-icon-btn.send-button`) là đã tự lo kiểu cho thẻ đó
            let sui: Vec<&String> = info.classes.iter().map(|(c, _)| c).filter(|c| c.starts_with("sui-")).collect();
            if let Some(c) = sui.first().filter(|_| !sui.iter().any(|c| in_css(c))) {
                self.cx.notes.borrow_mut().push(format!(
                    "<{} class=\"{c}\">: class của thư viện UI không có kiểu trên native, dùng component của thư viện (vd <MenuItem href>, <Button>)",
                    e.tag
                ));
            }
        }
        for a in &e.attrs {
            let val = match &a.value {
                AttrValue::True => AttrVal::Static(String::new()),
                AttrValue::Static(s) => AttrVal::Static(decode_entities(s)?),
                AttrValue::Binding(t) => AttrVal::Dyn(template(&t.parts, |x| self.cx.expr(x))?),
            };
            if a.name == "id" {
                if let AttrVal::Static(v) = &val {
                    info.id = Some(v.clone());
                }
            }
            info.attrs.push((a.name.to_ascii_lowercase(), val));
        }
        info.disabled = match e.disabled() {
            Some(Some(x)) => Some(format!("saolaTruthy({})", self.cx.expr(x)?)),
            Some(None) => Some("true".into()),
            None => None,
        };
        let kids: Vec<&Node> = e.children.iter().filter(|n| !matches!(n, Node::Text(t) if t.trim().is_empty())).collect();
        info.empty = Some(if kids.is_empty() {
            EmptyState::Yes
        } else if kids.iter().all(|n| matches!(n, Node::Foreach(f) if f.count.is_none())) {
            let mut conds = Vec::new();
            for n in &kids {
                if let Node::Foreach(f) = n {
                    conds.push(format!("saolaItems({}).isEmpty{}", self.cx.expr(&f.source)?, if kt() { "()" } else { "" }));
                }
            }
            EmptyState::When(conds.join(" && "))
        } else {
            EmptyState::No
        });
        Ok(info)
    }

    /// Dòng của `::before`/`::after` (con ảo): ô nền/viền (`content: ""`) hoặc chữ.
    fn pseudo_lines(&self, n: &StyleNode, which: &str, parent: Parent, ind: usize) -> Vec<String> {
        if kt() {
            return self.pseudo_lines_kt(n, which, parent, ind);
        }
        let Some(st) = self.sty else { return vec![] };
        let Some(pn) = st.pseudo(&self.stack, n, which) else { return vec![] };
        let look = st.look(&pn, parent, None, "");
        if look.hidden.as_deref() == Some("true") {
            return vec![];
        }
        let p = pad(ind);
        let content = pn.comp.base("content", Scheme::Light).unwrap_or_default();
        // `content: attr(data-x)`: giá trị thuộc tính của phần tử (tĩnh hoặc theo biểu thức)
        let attr_text = content.trim().strip_prefix("attr(").and_then(|r| r.strip_suffix(')')).and_then(|name| {
            n.info.attrs.iter().find(|(k, _)| k == name.trim()).map(|(_, v)| match v {
                crate::view::style::AttrVal::Static(t) => swift_str(t),
                crate::view::style::AttrVal::Dyn(e) => e.clone(),
            })
        });
        let content = content.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
        let mut lines = if let Some(text) = attr_text {
            vec![format!("{p}Text({})", literal_text(&text))]
        } else if content.starts_with("attr(") {
            return vec![];
        } else if content.is_empty() {
            if !look.boxed.iter().any(|m| m.starts_with(".frame(")) {
                return vec![];
            }
            vec![format!("{p}Color.clear")]
        } else {
            vec![format!("{p}Text({})", literal_text(&swift_str(&content)))]
        };
        for m in look.text.iter().chain(&look.boxed).chain(&look.outer) {
            lines.push(format!("{p}    {m}"));
        }
        wrap_hidden(lines, &look.hidden, ind)
    }

    /// Dựng thân của một phần tử bày con: đẩy nó vào stack, dịch con và `::before/::after`, rồi bày theo flex/block.
    /// Trả các nhóm dòng (đã gồm `Spacer` của `justify-content`).
    fn children_of(&mut self, e: &Element, node: Option<&StyleNode>, look: Option<&Look>, ind: usize) -> R<Vec<String>> {
        let (Some(n), Some(l)) = (node, look) else { return self.nodes(&e.children, ind) };
        let parent = Parent { flow: l.flow, stretch: l.flow != Flow::Row && l.cross == Align::Stretch, overlay: false };
        let before = self.pseudo_lines(n, "before", parent, ind);
        let after = self.pseudo_lines(n, "after", parent, ind);
        let saved = (std::mem::replace(&mut self.parent, parent), self.stack.len());
        self.stack.push(StyleNode { info: n.info.clone(), comp: n.comp.clone() });
        let kids = self.groups(&e.children, ind);
        self.stack.truncate(saved.1);
        self.parent = saved.0;
        let mut groups = kids?;
        if !before.is_empty() {
            groups.insert(0, before);
        }
        if !after.is_empty() {
            groups.push(after);
        }
        // dấu đầu dòng của <li> khối
        if let (Some(m), "li", Flow::Block) = (&l.marker, e.tag.as_str(), l.flow) {
            if kt() {
                return Ok(compose::marker_kt(m, justify(l, groups, ind + 2), ind));
            }
            let inner = justify(l, groups, ind + 2);
            let mut v = vec![format!("{}HStack(alignment: .firstTextBaseline, spacing: 8) {{", pad(ind)), format!("{}    Text({m})", pad(ind)), format!("{}    VStack(alignment: .leading, spacing: 0) {{", pad(ind))];
            v.extend(inner);
            v.push(format!("{}    }}", pad(ind)));
            v.push(format!("{}}}", pad(ind)));
            return Ok(v);
        }
        Ok(justify(l, groups, ind))
    }

    fn element(&mut self, e: &Element, ind: usize) -> R<Vec<String>> {
        // `contenteditable` do script DOM điều khiển trên web; native không có DOM nên dùng ô nhập nhiều dòng gắn với
        // state ghi ở `data-native-model` (web bỏ qua `data-*`), placeholder lấy từ `data-placeholder`
        if let Some(ce) = e.attrs.iter().find(|a| a.name.eq_ignore_ascii_case("contenteditable")) {
            use super::AttrValue;
            if !matches!(&ce.value, AttrValue::Static(v) if v == "false") {
                let model = e.attrs.iter().find(|a| a.name == "data-native-model").and_then(|a| match &a.value {
                    AttrValue::Static(v) if !v.trim().is_empty() => Some(v.trim().to_string()),
                    _ => None,
                });
                match model {
                    Some(m) => {
                        let mut t = e.clone();
                        t.tag = "textarea".into();
                        t.bind = Some(m);
                        t.children.clear();
                        t.content = None;
                        t.attrs.retain(|a| !matches!(a.name.as_str(), "contenteditable" | "data-native-model" | "role" | "spellcheck"));
                        for a in &mut t.attrs {
                            if a.name == "data-placeholder" {
                                a.name = "placeholder".into();
                            }
                        }
                        // CSS vẫn khớp theo thẻ viết trong view: `.box textarea { … }` không áp vào ô này trên web
                        t.attrs.push(super::Attr { name: CSS_TAG.into(), value: AttrValue::Static(e.tag.clone()) });
                        return self.element(&t, ind);
                    }
                    None => self.cx.notes.borrow_mut().push(format!(
                        "<{} contenteditable> không gõ được trên native (không có DOM): thêm data-native-model=\"tên_state\" để thành ô nhập gắn state đó, hoặc viết cặp *.native.sao",
                        e.tag
                    )),
                }
            }
        }
        // `data-native-markdown` trên khối bọc `{!! md(x) !!}`: web dựng HTML như cũ; native không có thư viện
        // Markdown của web nên `md` trả nguyên văn, runtime dựng nó bằng `SaolaMarkdown`
        if e.tag == "saola-markdown" {
            if let [Node::Echo { expr, .. }] = e.children.as_slice() {
                return Ok(vec![format!("{}SaolaMarkdown(saolaText({}))", pad(ind), self.cx.expr(expr)?)]);
            }
        }
        if e.attrs.iter().any(|a| a.name == "data-native-markdown") {
            let mut echo = e.children.iter().filter(|c| !matches!(c, Node::Text(t) if t.trim().is_empty()));
            match (echo.next(), echo.next()) {
                (Some(Node::Echo { expr, escaped: false }), None) => {
                    let mut inner = e.clone();
                    inner.tag = "saola-markdown".into();
                    inner.attrs.clear();
                    inner.classes.clear();
                    inner.dynamic_classes.clear();
                    inner.class_items.clear();
                    inner.events.clear();
                    inner.children = vec![Node::Echo { expr: expr.clone(), escaped: false }];
                    let mut outer = e.clone();
                    outer.attrs.retain(|a| a.name != "data-native-markdown");
                    outer.children = vec![Node::Element(inner)];
                    return self.element(&outer, ind);
                }
                _ => self.cx.notes.borrow_mut().push("data-native-markdown cần đúng một `{!! … !!}` bên trong".into()),
            }
        }
        // không được rơi xuống nhánh ô nhập chữ: ô chọn tệp (thường ẩn) sẽ chiếm chỗ trong hàng
        if e.tag == "input" && self.attr(e, "type")?.as_deref() == Some("\"file\"") {
            self.cx.notes.borrow_mut().push("<input type=\"file\"> chưa có trên native: không chọn được tệp ở đây (cần cặp *.native.sao)".into());
            return Ok(Vec::new());
        }
        // ô ẩn không vẽ gì, chỉ gửi giá trị theo form
        if e.tag == "input" && self.attr(e, "type")?.as_deref() == Some("\"hidden\"") {
            let value = match &e.bind {
                Some(b) if kt() => format!("saolaText(SaolaValue.of(m.{}))", ident(b)),
                Some(b) => format!("saolaText({})", ident(b)),
                None => self.attr(e, "value")?.unwrap_or_else(|| "\"\"".into()),
            };
            let entry = self.form_value(e, &value, None)?;
            return Ok(if kt() {
                compose::form_value_kt(&pad(ind), entry)
            } else {
                entry.map(|(n, v)| format!("{}SaolaFormValue(name: {n}, value: {v})", pad(ind))).into_iter().collect()
            });
        }
        for ev in &e.events {
            match ev.name.as_str() {
                "click" | "submit" => {}
                "input" | "change" if matches!(e.tag.as_str(), "input" | "textarea" | "select") => {}
                // bàn phím/con trỏ/focus/cuộn không có trên màn hình cảm ứng: bỏ qua nhưng báo, không im lặng
                "keydown" | "keyup" | "keypress" | "blur" | "focus" | "focusin" | "focusout" | "mouseenter" | "mouseleave" | "mouseover" | "mouseout" | "mousedown" | "mouseup" | "mousemove" | "paste" | "cut" | "copy" | "pointerdown" | "pointerup" | "pointermove" | "pointerenter" | "pointerleave" | "touchstart" | "touchend" | "touchmove" | "dblclick" | "drop" | "dragstart" | "dragend" | "contextmenu" | "scroll" | "resize" | "wheel" | "dragover" | "dragenter" | "dragleave" => {
                    self.cx.notes.borrow_mut().push(format!("@{}(…) trên <{}> bị bỏ qua: sự kiện này không có trên native", ev.name, e.tag));
                }
                other => return unsupported(format!("@{other}(…) trên <{}> (nhận click, submit)", e.tag)),
            }
        }
        if kt() {
            return self.element_kt(e, ind);
        }
        let p = pad(ind);
        if e.transition.is_some() {
            return unsupported("@transition");
        }
        let sty = self.sty;
        let project_css = sty.is_some_and(|s| s.has_user_css);
        let (node, look) = match sty {
            Some(st) => {
                let info = self.elem_info(e)?;
                let node = st.node(&self.stack, info);
                let look = st.look(&node, self.parent, self.sib.prev_mb, &e.tag);
                (Some(node), Some(look))
            }
            None => (None, None),
        };
        if let (Some(n), Some(l)) = (&node, &look) {
            self.last_info = Some(n.info.clone());
            self.last_mb = l.margin_bottom;
        }
        // phần tử `display: none` vẫn phải được dịch (điều kiện có thể động), nhưng không ảnh hưởng gộp margin
        let mut mods: Vec<String> = Vec::new();
        let named = if e.tag == "input" { self.label_name.take() } else { None };
        if let Some(label) = self.attr(e, "aria-label")?.or(named) {
            mods.push(format!(".accessibilityLabel(Text({label}))"));
        }
        match e.disabled() {
            Some(Some(x)) => mods.push(format!(".disabled(saolaTruthy({}))", self.cx.expr(x)?)),
            Some(None) => mods.push(".disabled(true)".into()),
            None => {}
        }
        for prop in &e.props {
            match prop.name.as_str() {
                "disabled" => {}
                // đã thể hiện ở nơi khác (Picker/Toggle lấy giá trị từ select/ô nhập) hoặc là kiểm tra của trình duyệt
                "selected" | "checked" | "required" | "readonly" | "autofocus" | "multiple" => {}
                other => return unsupported(format!("@{other}(…) trên <{}>", e.tag)),
            }
        }
        // kiểu (text, hộp, ngoài) theo thứ tự áp dụng; nhánh cũ chỉ có `mods`
        let style_mods = |look: &Option<Look>, text: bool, boxed: bool, outer: bool| -> Vec<String> {
            let mut v = Vec::new();
            if let Some(l) = look {
                if text {
                    v.extend(l.text.iter().cloned());
                }
                if boxed {
                    v.extend(l.boxed.iter().cloned());
                }
                if outer {
                    v.extend(l.outer.iter().cloned());
                }
            }
            v
        };
        let tag = e.tag.as_str();
        let mut floats: Vec<String> = Vec::new();
        let mut lines = match tag {
            "button" | "a" => {
                let action = match self.handler(e, "click")? {
                    None if tag == "a" => self.link_action(e)?,
                    Some(_) if tag == "a" && self.link_follows(e)? => self.link_click(e)?,
                    Some(a) => a,
                    // như HTML: `<button>` không ghi `type` là nút gửi của form đang mở
                    None if self.attr(e, "type")?.is_none_or(|t| t == "\"submit\"") => self.form_submit.clone().unwrap_or_default(),
                    None => String::new(),
                };
                let label = match (&look, self.text_of(&e.children)?) {
                    (Some(l), text) if l.flow != Flow::Block || text.is_none() || node.as_ref().is_some_and(|n| sty.is_some_and(|st| st.pseudo(&self.stack, n, "before").is_some() || st.pseudo(&self.stack, n, "after").is_some())) => {
                        // nhãn là một ngăn xếp flex (có `::before` hoặc `display: flex`)
                        let inner = match text {
                            Some(t) if node.as_ref().is_none_or(|n| sty.is_some_and(|st| st.pseudo(&self.stack, n, "before").is_none() && st.pseudo(&self.stack, n, "after").is_none())) => vec![format!("{p}    Text({})", literal_text(&t))],
                            Some(t) => {
                                let parent = Parent { flow: l.flow, stretch: false, overlay: false };
                                let n = node.as_ref().unwrap();
                                let mut g = Vec::new();
                                let b = self.pseudo_lines(n, "before", parent, ind + 2);
                                if !b.is_empty() {
                                    g.extend(b);
                                }
                                g.push(format!("{p}        Text({})", literal_text(&t)));
                                g.extend(self.pseudo_lines(n, "after", parent, ind + 2));
                                let head = if l.flow == Flow::Col { stack_head(l) } else if l.flow == Flow::Row { stack_head(l) } else { "HStack(alignment: .center, spacing: 0)".into() };
                                let mut v = vec![format!("{p}    {head} {{")];
                                v.extend(g);
                                v.push(format!("{p}    }}"));
                                v
                            }
                            // nhãn nhiều phần tử (icon + chữ): xếp theo flex của chính nút, không để `Group` trải thành nhiều ô
                            None => {
                                let (n, l) = (node.as_ref().map(|n| StyleNode { info: n.info.clone(), comp: n.comp.clone() }), l.clone_layout());
                                let head = if l.flow == Flow::Block { "VStack(alignment: .leading, spacing: 0)".to_string() } else { stack_head(&l) };
                                let mut v = vec![format!("{p}    {head} {{")];
                                v.extend(self.children_of(e, n.as_ref(), Some(&l), ind + 2)?);
                                v.push(format!("{p}    }}"));
                                v
                            }
                        };
                        inner
                    }
                    (_, Some(t)) => vec![format!("{p}    Text({})", literal_text(&t))],
                    (_, None) => self.nodes(&e.children, ind + 1)?,
                };
                let mut v = vec![format!("{p}Button(action: {{ {action} }}) {{")];
                // nhãn có nhiều nút con hay khối `if`: Swift không cho gắn modifier lên đó, nên bọc `Group`
                let wrap = project_css && label.iter().filter(|l| l.starts_with(&format!("{p}    ")) && !l.starts_with(&format!("{p}     ")) && !l.trim_start().starts_with('}')).count() > 1
                    || label.iter().any(|l| l.trim_start().starts_with("if "));
                if wrap {
                    v.push(format!("{p}    Group {{"));
                }
                v.extend(label);
                if wrap {
                    v.push(format!("{p}    }}"));
                }
                if project_css {
                    for m in style_mods(&look, true, true, false) {
                        v.push(format!("{p}    {m}"));
                    }
                    v.push(format!("{p}    .contentShape(Rectangle())"));
                }
                v.push(format!("{p}}}"));
                if project_css {
                    v.push(format!("{p}.buttonStyle(.plain)"));
                    for m in style_mods(&look, false, false, true) {
                        v.push(format!("{p}{m}"));
                    }
                    if let Some(m) = hug_row_text(look.as_ref(), &v) {
                        v.push(format!("{p}{m}"));
                    }
                    // `mods` (disabled, nhãn trợ năng) đứng ngoài và thụt như nhánh cũ
                    for m in &mods {
                        v.push(format!("{p}{m}"));
                    }
                    if let Some(f) = look.as_ref().and_then(|l| l.fixed.as_ref()) {
                        v.push(format!("{p}.{f}"));
                    }
                    return Ok(wrap_hidden(v.into_iter().map(|l| l.to_string()).collect(), &look.as_ref().and_then(|l| l.hidden.clone()), ind));
                }
                v
            }
            "input" | "textarea" if e.bind.is_none() => self.controlled_field(e, &p, project_css)?,
            "select" => self.controlled_select(e, &p, ind)?,
            "option" => {
                match self.text_of(&e.children)? {
                    Some(label) => {
                        let value = self.attr(e, "value")?.unwrap_or_else(|| label.clone());
                        vec![format!("{p}Text({}).tag({value})", literal_text(&label))]
                    }
                    // nhãn có @if/@foreach: nhóm các Text rồi gắn tag chung
                    None => {
                        let Some(value) = self.attr(e, "value")? else { return unsupported("<option> chứa phần tử con cần value") };
                        let mut v = vec![format!("{p}Group {{")];
                        v.extend(self.nodes(&e.children, ind + 1)?);
                        v.push(format!("{p}}}.tag({value})"));
                        v
                    }
                }
            }
            "input" | "textarea" => {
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
                    let mut v = vec![format!("{p}Toggle(\"\", isOn: ${b})")];
                    if !kt() {
                        v.push(format!("{p}    .toggleStyle(SaolaCheckboxStyle())"));
                    }
                    if let Some((name, on)) = self.form_value(e, "", Some(&b))? {
                        v.push(format!("{p}    .saolaFormValue({name}, {on})"));
                    }
                    v
                } else {
                    if self.cx.state_ty(bound) != Some(Ty::Str) {
                        return unsupported(format!("@bind({bound}) cần @state kiểu string"));
                    }
                    let placeholder = self.attr(e, "placeholder")?.unwrap_or_else(|| "\"\"".into());
                    let (field, area) = input_view(e, &kind, project_css);
                    // màu chữ gợi ý từ `::placeholder`; chữ có email/URL phải `verbatim:` kẻo SwiftUI tô thành link
                    let hint = literal_text(&placeholder);
                    let prompt = match (sty, &node) {
                        (Some(st), Some(n)) => st
                            .pseudo(&self.stack, n, hint_pseudo(e))
                            .and_then(|pn| st.color_of(&pn))
                            .map(|c| format!(", prompt: Text({hint}).foregroundStyle({c})")),
                        _ => None,
                    }
                    .or_else(|| (hint != placeholder).then(|| format!(", prompt: Text({hint})")));
                    let first = if prompt.is_some() { "\"\"".to_string() } else { placeholder };
                    let mut v = vec![text_input(&p, field, &first, &format!("${b}"), &format!("{}{area}", prompt.unwrap_or_default()), self.area_enter(e)?)];
                    v.push(format!("{p}    .textFieldStyle({})", if project_css { ".plain" } else { ".roundedBorder" }));
                    match kind.as_str() {
                        "\"email\"" => {
                            v.push(format!("{p}    #if os(iOS)"));
                            v.push(format!("{p}    .keyboardType(.emailAddress)"));
                            v.push(format!("{p}    .textInputAutocapitalization(.never)"));
                            v.push(format!("{p}    #endif"));
                            v.push(format!("{p}    .autocorrectionDisabled()"));
                        }
                        "\"password\"" => {
                            v.push(format!("{p}    #if os(iOS)"));
                            v.push(format!("{p}    .textInputAutocapitalization(.never)"));
                            v.push(format!("{p}    #endif"));
                            v.push(format!("{p}    .autocorrectionDisabled()"));
                        }
                        "\"url\"" => {
                            v.push(format!("{p}    #if os(iOS)"));
                            v.push(format!("{p}    .keyboardType(.URL)"));
                            v.push(format!("{p}    .textInputAutocapitalization(.never)"));
                            v.push(format!("{p}    #endif"));
                            v.push(format!("{p}    .autocorrectionDisabled()"));
                        }
                        "\"number\"" => {
                            v.push(format!("{p}    #if os(iOS)"));
                            v.push(format!("{p}    .keyboardType(.decimalPad)"));
                            v.push(format!("{p}    #endif"));
                        }
                        "\"tel\"" => {
                            v.push(format!("{p}    #if os(iOS)"));
                            v.push(format!("{p}    .keyboardType(.phonePad)"));
                            v.push(format!("{p}    #endif"));
                        }
                        _ => {}
                    }
                    if let Some((name, value)) = self.form_value(e, &b, None)? {
                        v.push(format!("{p}    .saolaFormValue({name}, {value})"));
                    }
                    v
                };
                if let Some(submit) = self.form_submit.as_ref().filter(|_| e.tag != "textarea") {
                    v.push(format!("{p}    .onSubmit {{ {submit} }}"));
                }
                v
            }
            "form" => {
                let saved = (self.form_submit.clone(), self.in_form);
                self.form_submit = self.submit_handler(e)?;
                self.in_form = self.form_submit.as_ref().is_some_and(|s| s.contains("form: __form"));
                if self.in_form {
                    // phần thân tách thành `__partN` cũng cần `__form`
                    self.cx.loops.borrow_mut().push(("__form".into(), "SaolaForm"));
                }
                let (head, inner) = match &look {
                    Some(l) => (stack_head(l), self.children_of(e, node.as_ref(), look.as_ref(), ind + 1)),
                    None => ("VStack(alignment: .leading, spacing: 12)".into(), self.nodes(&e.children, ind + 1)),
                };
                if self.in_form {
                    self.cx.loops.borrow_mut().pop();
                }
                let v = inner.map(|lines| {
                    let mut v = vec![format!("{p}{head} {{")];
                    v.extend(lines);
                    v.push(format!("{p}}}"));
                    self.form_scope(v, ind)
                });
                (self.form_submit, self.in_form) = saved;
                v?
            }
            _ if matches!(tag, "main" | "div" | "section" | "header" | "footer" | "nav" | "article" | "aside" | "ul" | "ol" | "fieldset" | "li" | "dl" | "details" | "figure" | "blockquote" | "hgroup" | "table" | "thead" | "tbody" | "tfoot" | "tr")
                || (matches!(tag, "span" | "p") && self.text_of(&e.children)?.is_none() && (kt() || !self.joins_as_text(e)?)) => {
                if let Some(c) = self.cx.scroll_if(e)? {
                    mods.insert(0, format!(".saolaScrollY(when: {c})"));
                }
                if let Some(action) = self.handler(e, "click")? {
                    // vùng bấm không phải nút (nền mờ, hàng danh sách…): chạm vào là chạy lệnh
                    mods.push(".contentShape(Rectangle())".into());
                    mods.push(format!(".onTapGesture {{ {action} }}"));
                    mods.push(".accessibilityAddTraits(.isButton)".into());
                }
                match &look {
                    Some(l) => {
                        let text = self.text_of(&e.children)?;
                        match text.filter(|_| node.as_ref().is_none_or(|n| sty.is_some_and(|st| st.pseudo(&self.stack, n, "before").is_none() && st.pseudo(&self.stack, n, "after").is_none()))) {
                            Some(t) => vec![format!("{p}Text({})", literal_text(&t))],
                            None => {
                                let inner;
                                (inner, floats) = self.children_and_floats(e, node.as_ref(), l, ind + 1)?;
                                let head = table_head(tag).filter(|_| table_flow(tag, l)).map_or_else(|| stack_head(l), str::to_string);
                                let mut v = vec![format!("{p}{head} {{")];
                                v.extend(inner);
                                v.push(format!("{p}}}"));
                                // có con không xuống dòng (`white-space: pre|nowrap`) thì cuộn; bảng tự co cột nên không cuộn
                                if l.scroll_x && scrolls_x(&v, ".fixedSize(horizontal: true") {
                                    mods.insert(0, ".saolaScrollX()".into());
                                } else if l.scroll_x && let Some(min) = table_min_width(&v) {
                                    mods.insert(0, format!(".saolaScrollX(min: {min})"));
                                }
                                if l.scroll_y && !kt() {
                                    // `data-native-scroll="bottom"`: khung chat bám đáy, như script web vẫn cuộn xuống
                                    let bottom = self.attr(e, "data-native-scroll")?.as_deref() == Some("\"bottom\"");
                                    v.insert(0, format!("{p}ScrollView {{"));
                                    v.push(format!("{p}    .frame(maxWidth: .infinity, alignment: .topLeading)"));
                                    v.push(format!("{p}}}"));
                                    if bottom {
                                        mods.insert(0, ".defaultScrollAnchor(.bottom)".into());
                                    }
                                }
                                v
                            }
                        }
                    }
                    None => {
                        let row = matches!(tag, "li" | "span" | "p" | "tr") || e.classes.iter().any(|c| c == "row");
                        let head = table_head(tag).unwrap_or(if row { "HStack(spacing: 12)" } else { "VStack(alignment: .leading, spacing: 12)" });
                        let inner = self.nodes(&e.children, ind + 1)?;
                        let mut v = vec![format!("{p}{head} {{")];
                        v.extend(inner);
                        v.push(format!("{p}}}"));
                        v
                    }
                }
            }
            "p" | "span" | "code" | "label" | "legend" | "small" | "strong" | "b" | "em" | "i" | "pre" | "td" | "th" | "caption" | "time" | "kbd" | "mark" | "abbr" | "cite" | "dt" | "dd" | "summary" | "figcaption" | "sub" | "sup" | "u" | "s" | "del" | "ins" | "q" | "samp" | "var" | "address" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let text = self.text_of(&e.children)?;
                if let Some(action) = self.handler(e, "click")? {
                    mods.push(".contentShape(Rectangle())".into());
                    mods.push(format!(".onTapGesture {{ {action} }}"));
                    mods.push(".accessibilityAddTraits(.isButton)".into());
                }
                // như trình duyệt: chạm vào chữ của nhãn là chạm vào ô tích nó bọc (liên kết và nút bên trong vẫn nhận chạm của mình)
                if let Some(field) = self.label_toggle(e)? {
                    let (checked, set) = self.toggle_state(field)?;
                    let flip = if set.contains("__v") { format!("let __v = !({checked}); {set}") } else { set.clone() };
                    let flip = match field.disabled() {
                        Some(Some(x)) => format!("if !saolaTruthy({}) {{ {flip} }}", self.cx.expr(x)?),
                        _ => flip,
                    };
                    if !set.is_empty() && field.disabled() != Some(None) {
                        mods.push(".contentShape(Rectangle())".into());
                        mods.push(format!(".onTapGesture {{ {flip} }}"));
                    }
                    self.label_name = self.label_text(e)?;
                }
                if look.is_none() {
                    match tag {
                        "code" | "pre" | "kbd" | "samp" => mods.insert(0, ".font(.system(.body, design: .monospaced))".into()),
                        "th" => mods.insert(0, ".bold()".into()),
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
                    if e.attrs.iter().any(|a| a.name == "role") && self.attr(e, "role")?.as_deref() == Some("\"alert\"") {
                        mods.push(".foregroundStyle(.red)".into());
                    }
                }
                if tag.starts_with('h') && tag.len() == 2 {
                    mods.push(".accessibilityAddTraits(.isHeader)".into());
                }
                match text {
                    Some(t) => vec![format!("{p}Text({})", literal_text(&t))],
                    // chữ trộn thẻ con (`<label>Tên <input></label>`, `<h2><a>…</a></h2>`): xếp con theo dòng/cột, kiểu chữ của thẻ cha truyền xuống con
                    None if !kt() && self.joins_as_text(e)? => {
                        // một thẻ con duy nhất có nền (chip mã, huy hiệu): gộp thành `Text` sẽ mất hộp, giữ làm view
                        let mut significant = e.children.iter().filter(|c| !matches!(c, Node::Text(t) if t.trim().is_empty()));
                        let chip = match (significant.next(), significant.next()) {
                            (Some(Node::Element(_)), None) => Some(self.nodes(&e.children, ind + 1)?).filter(|v| v.iter().any(|l| l.contains(".background("))),
                            _ => None,
                        };
                        match chip {
                            Some(inner) => [vec![format!("{p}HStack(spacing: 0) {{")], inner, vec![format!("{p}}}")]].concat(),
                            None => {
                                // the tags inside are styled as descendants of this element (`.legal a { … }`)
                                let saved = self.stack.len();
                                if let Some(n) = &node {
                                    self.stack.push(StyleNode { info: n.info.clone(), comp: n.comp.clone() });
                                }
                                let text = self.rich_text(&e.children, None);
                                self.stack.truncate(saved);
                                vec![format!("{p}{}", text?)]
                            }
                        }
                    }
                    None => {
                        // CSS đặt flex/grid thì theo CSS; không thì nhãn xếp cột, thẻ chữ khác xếp hàng
                        let head = match &look {
                            Some(l) if l.flow != Flow::Block => stack_head(l),
                            _ if matches!(tag, "label" | "legend") => "VStack(alignment: .leading, spacing: 4)".into(),
                            Some(l) if self.has_block_child(e)? => stack_head(l),
                            _ => "HStack(spacing: 4)".into(),
                        };
                        let inner = self.children_of(e, node.as_ref(), look.as_ref(), ind + 1)?;
                        let mut v = vec![format!("{p}{head} {{")];
                        v.extend(inner);
                        v.push(format!("{p}}}"));
                        v
                    }
                }
            }
            // hình vẽ vector: chưa có ánh xạ SwiftUI, bỏ qua và báo (icon sprite `<use href="#i-…">`, biểu đồ…)
            "meta" | "link" => vec![format!("{p}EmptyView()")],
            "hr" => vec![format!("{p}Divider()")],
            "br" => vec![format!("{p}Text(\"\")")],
            // nhóm lựa chọn của <select>: Picker phẳng, nên chỉ gom các <option> con
            "optgroup" => {
                let mut v = vec![format!("{p}Group {{")];
                v.extend(self.nodes(&e.children, ind + 1)?);
                v.push(format!("{p}}}"));
                v
            }
            "dialog" | "audio" | "datalist" | "iframe" => {
                self.cx.notes.borrow_mut().push(format!("<{tag}> bị bỏ qua trên native: chưa có ánh xạ SwiftUI"));
                vec![format!("{p}EmptyView()")]
            }
            "svg" => {
                let stroke = node.as_ref().and_then(|n| sty.and_then(|st| st.stroke_width(n))).unwrap_or(2.0);
                match self.icon_id(e)? {
                    Some(id) => vec![format!("{p}SaolaIcon({id}, strokeWidth: {stroke})")],
                    None => vec![format!("{p}EmptyView()")],
                }
            }
            // ảnh trên máy (đường dẫn do `App.Native` trả về)
            "img" => {
                let Some(src) = self.attr(e, "src")? else { return unsupported("<img> cần src") };
                if let Some(alt) = self.attr(e, "alt")? {
                    mods.push(format!(".accessibilityLabel(Text({alt}))"));
                }
                vec![format!("{p}SaolaImage({src})")]
            }
            other => return unsupported(format!("thẻ <{other}> chưa có ánh xạ SwiftUI")),
        };
        if project_css && tag == "button" {
            unreachable!("nhánh button có CSS đã trả về");
        }
        // `aria-label` của khối chứa là tên của khối; thiếu `.contain` thì SwiftUI đặt nhãn đó đè lên từng phần tử con
        if let Some(i) = mods.iter().position(|m| m.starts_with(".accessibilityLabel("))
            && lines.len() > 1
            && !matches!(tag, "button" | "a" | "input" | "select" | "textarea" | "img")
            && e.children.iter().any(speaks)
        {
            mods.insert(i, ".accessibilityElement(children: .contain)".into());
        }
        // thứ tự: kiểu chữ → hộp → margin → modifier hành vi
        let mut all = style_mods(&look, true, true, true);
        if let Some(l) = look.as_ref().filter(|_| !floats.is_empty()) {
            // con `position: absolute`: phủ lên nền và viền của hộp, nằm trong phần cắt và độ mờ; kiểu chữ của hộp vẫn truyền xuống
            let mut over = vec![".overlay {".to_string(), "    ZStack {".into()];
            over.extend(floats.iter().map(|x| format!("        {}", x.strip_prefix(&pad(ind + 1)).unwrap_or(x))));
            over.push("    }".into());
            over.extend(l.text.iter().map(|m| format!("        {m}")));
            over.push("}".into());
            let at = l.boxed.iter().position(|m| [".clip", ".compositingGroup", ".shadow", ".opacity"].iter().any(|k| m.starts_with(k))).unwrap_or(l.boxed.len());
            let at = l.text.len() + at;
            all.splice(at..at, over);
        }
        if let Some(i) = mods.iter().position(|m| m.starts_with(".saolaScrollX(")) {
            all.insert(0, mods.remove(i));
        }
        all.extend(mods);
        all.extend(hug_row_text(look.as_ref(), &lines).map(String::from));
        // hộp chứa phần tử sticky là giới hạn của nó, như khối chứa của CSS (tên gần nhất thắng)
        if lines.iter().any(|l| l.contains(".saolaSticky(")) {
            all.push(".saolaStickyBounds()".into());
        }
        for m in all {
            lines.push(format!("{p}    {m}"));
        }
        if let Some(f) = look.as_ref().and_then(|l| l.fixed.as_ref()) {
            lines.push(format!("{p}.{f}"));
        }
        Ok(wrap_hidden(lines, &look.as_ref().and_then(|l| l.hidden.clone()), ind))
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
    fn native_imports_resolve_components_and_erase_only_types() {
        let src = "@import type { Row } from './types'\n@use __component__ + 'todo-item' as TodoItem\n<template>\n<TodoItem/>\n</template>";
        let code = swift(src).unwrap().code;
        assert!(code.contains("ComponentsTodoItem("), "{code}");
        assert!(err(&src.replace("type ", "")).contains("./types"));
    }

    #[test]
    fn library_components_call_native_implementations() {
        crate::view::uilib::test_library();
        let src = "@use saolaui::layout::{Stack, Row}\n@use saolaui::Button as Btn\n@use saolaui::Icon\n@state n: number = 0\n<template>\n<Stack gap=\"md\">\n<Row marginTop=\"lg\" width=\"fill\" :hidden=\"n > 3\">\n<Btn variant=\"tonal\" type=\"submit\" @click(setN(n + 1))>Tăng</Btn>\n<Icon name=\"star\" size=\"20\" />\n</Row>\n</Stack>\n</template>";
        let parts = SourceSplitter::default().split(src).unwrap();
        let sw = swift(src).unwrap();
        let kt = compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &[]).unwrap();
        for want in ["SUIStack(gap: \"md\") {", "SUIRow(layout: SUILayoutProps(marginTop: \"lg\", width: \"fill\", hidden: ", "SUIButton(variant: \"tonal\", type: \"submit\", onClick: { ", "SUIIcon(name: \"star\", size: 20"] {
            assert!(sw.code.contains(want), "Swift thiếu `{want}`:\n{}", sw.code);
        }
        for want in ["SUIStack(gap = \"md\") {", "SUIRow(layout = SUILayoutProps.create(marginTop = \"lg\", width = \"fill\", hidden = ", "SUIButton(variant = \"tonal\", type = \"submit\", onClick = { ", "SUIIcon(name = \"star\", size = 20"] {
            assert!(kt.code.contains(want), "Kotlin thiếu `{want}`:\n{}", kt.code);
        }
        assert!(!sw.code.contains("SaolaUiActionsButton") && !sw.code.contains("suiLayoutStyle"), "{}", sw.code);
        assert!(sw.code.contains("import SaolaNative\nimport SaolaUI\n") && kt.code.contains("import dev.saola.ui.*"), "{}\n{}", sw.code, kt.code);
    }

    #[test]
    fn library_event_dollar_event_is_the_payload() {
        // `@change(setX($event))` trên component thư viện: `$event` là dữ liệu sự kiện (Bool/Double), không phải sự kiện DOM
        crate::view::uilib::test_library();
        let src = "@use saolaui::{ Switch, Slider }\n@state on: boolean = false\n@state level: number = 0\n<template>\n<Switch :checked=\"on\" @change(setOn($event)) />\n<Slider :value=\"level\" @change(setLevel($event)) />\n</template>";
        let parts = SourceSplitter::default().split(src).unwrap();
        let sw = swift(src).unwrap().code;
        assert!(sw.contains("onChange: { event in on = event }") && sw.contains("onChange: { event in level = event }") && !sw.contains("JSBridge"), "{sw}");
        let kt = compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &[]).unwrap().code;
        assert!(kt.contains("onChange = { event -> m.on = event }") && kt.contains("onChange = { event -> m.level = event }"), "{kt}");
    }

    #[test]
    fn leading_and_trailing_slots_lay_out_as_rows() {
        crate::view::uilib::test_library();
        let src = "@use saolaui::{ TopAppBar, Menu }\n<template>\n<div class=\"main\"><TopAppBar title=\"T\"><template #slot=\"trailing\"><a class=\"l\" href=\"https://a.b\"><b>x</b><i>y</i></a><div class=\"m\"><Menu label=\"M\"></Menu></div></template></TopAppBar></div>\n</template>";
        let css = ".main { display: flex; flex-direction: column } .l { display: inline-flex; justify-content: center }";
        let kt = compile_compose_css(&SourceSplitter::default().split(src).unwrap(), "Home", "home.sao", "ai.example", None, &[css]).unwrap().code;
        let slot = &kt[kt.find("trailing = {").expect(&kt)..];
        // «x y» nở hết hàng thì `Menu` đứng sau không còn chỗ
        assert!(!slot.contains("Spacer(") && !slot.contains("fillMaxWidth()"), "{kt}");
        let sw = styled(src, css).code;
        let (from, to) = (sw.find("trailing: {").expect(&sw), sw.find("}) { EmptyView() }").expect(&sw));
        assert!(!sw[from..to].contains("Spacer(") && !sw[from..to].contains("maxWidth: .infinity"), "{sw}");
    }

    #[test]
    fn children_forwarded_into_another_component_still_count() {
        // component bọc component khác: `@children` chỉ nằm trong nội dung của thẻ component
        crate::view::uilib::test_library();
        let src = "@use saolaui::Surface\n<template>\n<Surface padding=\"md\">@children</Surface>\n</template>";
        let parts = SourceSplitter::default().split(src).unwrap();
        let sw = swift(src).unwrap().code;
        assert!(sw.contains("<Children: View>: View") && sw.contains("children"), "{sw}");
        let kt = compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &[]).unwrap().code;
        assert!(kt.contains("children: @Composable () -> Unit") && kt.contains("children()"), "{kt}");
        let names = crate::view::FileNames { view_path: "home", component: "Home", factory: "Home", format: Default::default() };
        let js = crate::view::compile_file(&parts, "a/", crate::view::Whitespace::Php, false, &names).unwrap();
        assert!(js.contains("let {__ONE_CHILDREN_CONTENT__ = ''"), "{js}");
    }

    #[test]
    fn library_named_slots_become_closures() {
        crate::view::uilib::test_library();
        let src = "@use saolaui::{ Surface, Text }\n<template>\n<Surface padding=\"md\">\n<Text #slot=\"header\">Đầu</Text>\n  Thân  \n</Surface>\n</template>";
        let parts = SourceSplitter::default().split(src).unwrap();
        let sw = swift(src).unwrap();
        let kt = compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &[]).unwrap();
        assert!(sw.code.contains("SUISurface(padding: \"md\", header: {") && sw.code.contains("Text(\"Thân\")"), "{}", sw.code);
        assert!(kt.code.contains("SUISurface(padding = \"md\", header = {"), "{}", kt.code);
        // slot không có trong spec: lỗi có tên
        let bad = "@use saolaui::Surface\n<template>\n<Surface><p #slot=\"media\">x</p></Surface>\n</template>";
        assert!(swift(bad).is_err());
        // viết footer trước header: vẫn ra đúng thứ tự tham số của spec (Swift bắt buộc)
        let rev = "@use saolaui::{ Surface, Text }\n<template>\n<Surface><Text #slot=\"footer\">F</Text><Text #slot=\"header\">H</Text></Surface>\n</template>";
        let code = swift(rev).unwrap().code;
        assert!(code.find("header: {").unwrap() < code.find("footer: {").unwrap(), "{code}");
        // không có slot `default`: không sinh closure cuối (Swift sẽ gán nó vào `trailing`), nội dung trực tiếp là lỗi
        let li = "@use saolaui::{ ListItem, Icon }\n<template>\n<ListItem headline=\"A\"><Icon #slot=\"trailing\" name=\"star\" /></ListItem>\n</template>";
        let code = swift(li).unwrap().code;
        assert!(code.contains("SUIListItem(headline: \"A\", trailing: {") && !code.contains("}) {"), "{code}");
        assert!(swift("@use saolaui::ListItem\n<template>\n<ListItem headline=\"A\">x</ListItem>\n</template>").is_err());
        // sự kiện mang chuỗi: `@send` thành closure một tham số
        let cp = "@use saolaui::Composer\n@state last: string = ''\n<template>\n<Composer placeholder=\"Hỏi\" @send((t) => setLast(t)) />\n</template>";
        let code = swift(cp).unwrap().code;
        assert!(code.contains("SUIComposer(placeholder: \"Hỏi\", onSend: { t in"), "{code}");
        // tên hàm trần: có dữ liệu thì truyền `event`, không có thì gọi không tham số
        let bare = "@use saolaui::{ Composer, Scaffold }\n<script setup lang=\"ts\">\n@state(last: string = '')\nfunction got(t: string) { setLast(t); }\nfunction close() { setLast(''); }\n</script>\n<template>\n<Scaffold @drawerClose(close)><Composer @send(got) /></Scaffold>\n</template>";
        let code = swift(bare).unwrap().code;
        assert!(code.contains("scrollable: false"), "Scaffold chiếm cả màn hình: {code}");
        let sv = swift("@use saolaui::ScrollView\n<template>\n<ScrollView anchor=\"bottom\" fill=\"true\"><p>x</p></ScrollView>\n</template>").unwrap().code;
        assert!(sv.contains("SUIScrollView(anchor: \"bottom\", layout: SUILayoutProps(fill: true))"), "{sv}");
        assert!(!swift(cp).unwrap().code.contains("scrollable"), "không có Scaffold thì vỏ trang cuộn như cũ");
        let kt = compile_compose_css(&SourceSplitter::default().split(bare).unwrap(), "Home", "home.sao", "ai.example", None, &[]).unwrap().code;
        assert!(kt.contains("SaolaShell(") && kt.contains("scrollable = false"), "{kt}");
        assert!(code.contains("onDrawerClose: { _ = close() }") && code.contains("onSend: { event in _ = got(event) }"), "{code}");
    }

    #[test]
    fn site_reads_app_site_on_compose_too() {
        let src = "<template>\n<p>{{ __site.locale }}</p>\n</template>";
        let kt = compile_compose_css(&SourceSplitter::default().split(src).unwrap(), "Home", "home.sao", "ai.example", None, &[]).unwrap().code;
        assert!(kt.contains("SaolaApp.site()"), "{kt}");
        // same block/text tags as SwiftUI: a view that builds for iOS builds for Android
        let doc = "<template>\n<figure><figcaption>a</figcaption><blockquote><p>b</p></blockquote><table><tr><th>c</th><td>d <b>e</b></td></tr></table><pre>e</pre><hr></figure>\n</template>";
        assert!(compile_compose_css(&SourceSplitter::default().split(doc).unwrap(), "Home", "home.sao", "ai.example", None, &[]).is_ok());
    }

    #[test]
    fn spread_and_concat_build_new_array() {
        let src = "<script setup lang=\"ts\">\n@state(items: any[] = [])\nfunction add(x: string) { setItems([...items, { t: x }]); }\nfunction two(x: string) { setItems(items.concat([x], [x])); }\nfunction front(x: string) { setItems([x, ...items]); }\n</script>\n<template><p>{{ items.length }}</p></template>";
        let sw = swift(src).unwrap().code;
        assert!(sw.contains("saolaConcat(self.items, SaolaValue.array([SaolaValue.object([\"t\": SaolaValue(x)])]))"), "{sw}");
        assert!(sw.contains("saolaConcat(self.items, SaolaValue.array([SaolaValue(x)]), SaolaValue.array([SaolaValue(x)]))"), "{sw}");
        assert!(sw.contains("saolaConcat(SaolaValue.array([SaolaValue(x)]), self.items)"), "{sw}");
        let kt = compile_compose_css(&SourceSplitter::default().split(src).unwrap(), "Home", "home.sao", "ai.example", None, &[]).unwrap().code;
        assert!(kt.contains("saolaConcat(this.items, SaolaValue.Arr(listOf("), "{kt}");
    }

    #[test]
    fn library_text_with_strong_em_is_one_paragraph() {
        crate::view::uilib::test_library();
        let src = "@use saolaui::{ Text, Strong, Em }\n@state n: number = 0\n<template>\n<Text variant=\"bodyLarge\">Body: <Strong>đậm</Strong> và <Em>nghiêng</Em>.</Text>\n<Text>Chỉ {{ n }} chữ</Text>\n<Strong>Đậm riêng</Strong>\n</template>";
        let parts = SourceSplitter::default().split(src).unwrap();
        let sw = swift(src).unwrap().code;
        assert!(sw.contains(r#"SUIText(spans: [.plain("Body: "), .strong("đậm"), .plain(" và "), .em("nghiêng"), .plain(".")], variant: "bodyLarge")"#), "{sw}");
        assert!(sw.contains(r#"SUIText("Chỉ \(saolaText(n)) chữ")"#) && sw.contains(r#"SUIStrong("Đậm riêng")"#), "{sw}");
        let kt = compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &[]).unwrap().code;
        assert!(kt.contains(r#"SUIText(spans = listOf(SUITextSpan.Plain("Body: "), SUITextSpan.Strong("đậm"), SUITextSpan.Plain(" và "), SUITextSpan.Em("nghiêng"), SUITextSpan.Plain(".")), variant = "bodyLarge")"#), "{kt}");
        assert!(kt.contains(r#"SUIStrong(text = "Đậm riêng")"#), "{kt}");
        // Theme: `seed` đi đầu, đúng thứ tự tham số của `SUITheme` (Swift bắt buộc thứ tự)
        let th = "@use saolaui::{ Theme, Text }\n<template>\n<Theme seed=\"#0f766e\" mode=\"light\"><Text>x</Text></Theme>\n</template>";
        assert!(swift(th).unwrap().code.contains(r##"SUITheme(seed: "#0f766e", mode: "light")"##));
        let kt = compile_compose_css(&SourceSplitter::default().split(th).unwrap(), "Home", "home.sao", "ai.example", None, &[]).unwrap().code;
        assert!(kt.contains(r##"SUITheme(seed = "#0f766e", mode = "light")"##), "{kt}");
        // phần tử khác trong <Text>: lỗi có tên, không âm thầm xếp chồng
        assert!(swift("@use saolaui::Text\n<template>\n<Text>a <b>b</b></Text>\n</template>").is_err());
    }

    #[test]
    fn native_links_use_the_named_router_on_both_platforms() {
        let src = r#"<template>
<a href="{{ route('home') }}">Home</a>
</template>"#;
        let parts = SourceSplitter::default().split(src).unwrap();
        let kotlin = compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &[]).unwrap();
        for out in [swift(src).unwrap(), kotlin] {
            assert!(out.code.contains(r#"SaolaRouter.navigate("home")"#), "{}", out.code);
        }
        // đường dẫn literal/từ dữ liệu: mở ngoài app (http…) hoặc điều hướng theo đường dẫn
        let external = swift(&src.replace("{{ route('home') }}", "https://example.org")).unwrap();
        assert!(external.code.contains(r#"SaolaRouter.open("https://example.org")"#), "{}", external.code);
        // `download`: chỉ route api được runtime tải về, chỗ khác phải cảnh báo
        let file = |href: &str| swift(&format!("<template>\n<a href=\"{href}\" download>Tải</a>\n</template>")).unwrap();
        let warned = |href: &str| file(href).warnings.iter().any(|w| w.contains("<a download>"));
        assert!(!warned("{{ href('api.files.download', {id: 1}) }}") && !warned("{{ href('api.files.export') + '?format=json' }}"));
        assert!(warned("https://example.org/a.pdf") && warned("{{ href('web.brochure') }}"));
    }

    #[test]
    fn mixed_text_preserves_inline_code() {
        let src = "<template>\n<p>Run <code>cargo</code></p>\n</template>";
        let parts = SourceSplitter::default().split(src).unwrap();
        let kotlin = compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &[]).unwrap();
        for (out, font) in [(swift(src).unwrap(), ".monospaced"), (kotlin, "FontFamily.Monospace")] {
            assert!(out.code.contains("Run") && out.code.contains("cargo") && out.code.contains(font), "{}", out.code);
        }
    }

    #[test]
    fn named_route_matches_href() {
        let src = "<template>\n<p>{{ route('home') }}</p>\n</template>";
        assert_eq!(swift(src).unwrap(), swift(&src.replace("route(", "href(")).unwrap());
    }

    #[test]
    fn the_app_opens_on_the_context_root() {
        let routes = serde_json::json!([{ "name": "m.auth", "path": "/m/login" }, { "name": "m.device", "path": "/m/device" }, { "name": "m.todos", "path": "/m" }]);
        assert_eq!(initial_route(routes.as_array().unwrap()), Some("m.todos"));
    }

    #[test]
    fn a_picture_on_the_device_is_shown() {
        let code = swift("<script setup>\n@state(photo: string = '')\n</script>\n<template>\n<img src=\"{{ photo }}\" alt=\"Ảnh\" />\n</template>").unwrap().code;
        assert!(code.contains("SaolaImage("), "{code}");
    }

    #[test]
    fn device_features_go_through_one_call() {
        let sao = "<script setup>\n@state(note: string = '')\nasync function ping() { const r = await App.Native.notify('a', 'b', 5); setNote(r.error); }\n</script>\n<template>\n<button @click(ping())>A</button>\n</template>";
        let code = swift(sao).unwrap().code;
        assert!(code.contains("try await SaolaNative.call(\"notify\", [SaolaValue.string(\"a\")") || code.contains("try await SaolaNative.call(\"notify\", ["), "{code}");
    }

    #[test]
    fn a_state_border_of_the_same_width_still_follows_the_radius() {
        let sao = "<script setup>\n@state(on: boolean = true)\n</script>\n<template>\n<button aria-pressed=\"{{ on ? 'true' : 'false' }}\">A</button>\n</template>\n<style>button { border: 1px solid #ccc; border-radius: 999px } button[aria-pressed=\"true\"] { border: 1px solid #000 }</style>";
        let code = swift(sao).unwrap().code;
        assert!(code.contains("strokeBorder(") && !code.contains("overlay(alignment: .top)"), "{code}");
    }

    #[test]
    fn app_http_is_the_same_service_as_get_http_service() {
        let old = include_str!("../../tests/fixtures/native_todo.sao");
        let new = old.replace("App.API.getHttpService()", "App.Http");
        assert_ne!(old, new);
        assert_eq!(swift(&new).unwrap().code, swift(old).unwrap().code);
        // callback khai kiểu khác `any`: nói rõ, không sinh mã sai
        let typed = "<script setup>\nfunction show(n: number) {}\nfunction mounted() { App.Http.listen(App.Router.href('api.s'), show); }\n</script>\n<template><p>a</p></template>";
        let why = match swift(typed) { Err(e) => format!("{e:?}"), Ok(out) => format!("{:?}", out.warnings) };
        assert!(why.contains("listen"), "{why}");
    }

    #[test]
    fn a_background_that_is_clear_only_in_one_state_is_kept() {
        let sao = "<script setup>\n@state(on: boolean = true)\n</script>\n<template>\n<button aria-selected=\"{{ on ? 'true' : 'false' }}\">A</button>\n</template>\n<style>button { background-color: transparent } button[aria-selected=\"true\"] { background-color: #fff }</style>";
        let code = swift(sao).unwrap().code;
        assert!(code.contains(".background("), "{code}");
    }

    #[test]
    fn emails_stay_plain_text_and_centered_columns_stay_centered() {
        let sao = "<template>\n<div class=\"c\"><p>gửi a@b.test</p></div>\n</template>\n<style>.c { display: flex; flex-direction: column; align-items: center }</style>";
        let code = swift(sao).unwrap().code;
        assert!(code.contains("Text(verbatim: \"gửi a@b.test\")"), "{code}");
        assert!(code.contains("alignment: .center)"), "{code}");
    }

    #[test]
    fn email_placeholders_are_not_turned_into_links() {
        let sao = "<script setup>\n@state(mail: string = '')\n</script>\n<template>\n<input type=\"email\" placeholder=\"a@b.test\" @bind(mail) />\n</template>";
        for style in ["", "<style>input::placeholder { color: gray }</style>"] {
            let code = swift(&format!("{sao}\n{style}")).unwrap().code;
            assert!(code.contains("prompt: Text(verbatim: \"a@b.test\")"), "{code}");
        }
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
                        "SaolaTextInput($title) { __text in TextField(\"Ví dụ: Đọc tài liệu Saola\", text: __text) }",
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
                        "@State private var __live = SaolaLive()",
            "__live.listen(SaolaRoutes.href(\"api.todos.stream\")) { __v in show(__v) }",
            ".onAppear { __live.start() }",
            ".onDisappear { __live.stop() }",
"func toggle(_ item: SaolaValue) async throws {",
        ] {
            assert!(c.contains(want), "thiếu `{want}` trong:\n{c}");
        }
        assert_eq!(out.warnings.len(), 1, "layout web được thay bằng NativeShell: {:?}", out.warnings);
    }

    #[test]
    fn email_input_sets_email_keyboard_and_disables_autocapitalize() {
        let src = "<template>\n<input type=\"email\" placeholder=\"a@b.c\" @bind(email) />\n</template>\n<script setup lang=\"ts\">\n@state(email: string = '')\n</script>";
        let c = swift(src).unwrap().code;
        assert!(c.contains(".keyboardType(.emailAddress)"), "{c}");
        assert!(c.contains(".textInputAutocapitalization(.never)"), "{c}");
        assert!(c.contains(".autocorrectionDisabled()"), "{c}");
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
    fn widgets_without_a_native_equivalent_are_dropped_with_a_warning_not_silently() {
        let out = swift("<script setup lang=\"ts\">\n    declare function go(): void;\n</script>\n<template>\n<div @keydown(go()) @click(go())><svg><use href=\"#i\"/></svg><span>x</span></div>\n</template>").unwrap();
        assert!(out.code.contains(".onTapGesture { _ = go() }"), "{}", out.code);
        assert!(out.code.contains("EmptyView()"));
        assert!(out.warnings.iter().any(|w| w.contains("@keydown")), "{:?}", out.warnings);
        assert!(out.warnings.iter().any(|w| w.contains("<svg>")), "{:?}", out.warnings);
    }

    #[test]
    fn controlled_inputs_and_selects_run_their_handlers_with_a_dom_like_event() {
        let src = "<script setup lang=\"ts\">\n    @state(q: string = '')\n    function pick(v: string) { setQ(v) }\n</script>\n<template>\n<input value=\"{{ q }}\" @input(pick(event.target.value))>\n<select value=\"{{ q }}\" @change(pick(event.target.value))><option value=\"a\">A</option></select>\n</template>";
        let out = swift(src).unwrap();
        assert!(out.code.contains("SaolaTextInput(Binding(get:") && out.code.contains("{ __text in TextField(\"\", text: __text) }"), "{}", out.code);
        assert!(out.code.contains("JSBridge.event(value: __v)"));
        assert!(out.code.contains("Picker(\"\", selection: Binding(get:") && out.code.contains(".tag(\"a\")"));
    }

    #[test]
    fn callbacks_flow_from_child_to_parent_through_listeners_and_function_props() {
        // cha: listener `@edit(pick(event))` + setter làm prop
        let parent = "@use __component__ + 'card' as Card\n<script setup lang=\"ts\">\n    @state(q: string = '')\n    declare function pick(v: any): void;\n</script>\n<template>\n<Card @edit(pick(event)) :onChange=\"setQ\" />\n</template>";
        let out = swift(parent).unwrap();
        assert!(out.code.contains("__on: [\"edit\": SaolaFn { __a in let event: SaolaValue = __a.count > 0 ? __a[0] : .null; _ = pick(event); return .null }]"), "{}", out.code);
        assert!(out.code.contains("onChange: SaolaValue.function(SaolaFn { __a in q = saolaText((__a.first ?? .null)); return .null })"), "{}", out.code);
        // con: `$view.emit` trong handler + gọi prop hàm
        let child = "@vars { onChange: any = null }\n<template>\n<button @click($view.emit('edit', 1))>a</button><button @click(onChange('x'))>b</button>\n</template>";
        let out = swift(child).unwrap();
        assert!(out.code.contains("let __on: [String: SaolaFn]") && out.code.contains("__on: [String: SaolaFn] = [:]"), "{}", out.code);
        assert!(out.code.contains("(__on[\"edit\"]?.call([SaolaValue(1.0)]) ?? .null)") || out.code.contains("__on[\"edit\"]?.call("), "{}", out.code);
        assert!(out.code.contains("saolaCall(onChange, [SaolaValue(\"x\")])"), "{}", out.code);
    }

    #[test]
    fn web_only_services_and_elements_are_dropped_with_a_warning_and_the_rest_maps() {
        let src = "<script setup lang=\"ts\">\n    @state(q: string = '')\n</script>\n<template>\n<button @click(App.Web.setSideCollapsed(true))>x</button>\n<a href=\"{{ App.Router.getURL('web.home') }}\">h</a>\n<dialog>d</dialog><audio></audio>\n<span #if=\"__auth__\">{{ __auth__.name }}</span>\n<select value=\"{{ q }}\" @change(setQ(event.target.value))><option value=\"a\">@if(q === 'a')A@else B@endif</option></select>\n</template>";
        let out = swift(src).unwrap();
        for w in ["App.Web.setSideCollapsed", "<dialog>", "<audio>"] {
            assert!(out.warnings.iter().any(|x| x.contains(w)), "{w}: {:?}", out.warnings);
        }
        assert!(out.code.contains("SaolaAuth.user()"), "{}", out.code);
        assert!(out.code.contains("Group {") && out.code.contains(".tag(\"a\")"), "{}", out.code);
    }

    #[test]
    fn component_props_are_coerced_to_the_childs_declared_types_and_unknown_ones_dropped() {
        let child = SourceSplitter::default().split("@vars { title: string = '', n: number = 0 }\n<template>\n<p>{{ title }}</p>\n</template>").unwrap();
        let (_, decls, _) = native_parts(&child).unwrap();
        register_component_props("ComponentsCard", &decls);
        let parent = "@use __component__ + 'card' as Card\n@vars { row: any = {} }\n<template>\n<Card :title=\"row['t']\" :n=\"3\" :extra=\"true\" />\n</template>";
        let out = swift(parent).unwrap();
        assert!(out.code.contains("ComponentsCard(title: saolaText(row[\"t\"]), n: 3)"), "{}", out.code);
        assert!(out.warnings.iter().any(|w| w.contains("extra")), "{:?}", out.warnings);
    }

    #[test]
    fn a_library_class_on_a_plain_tag_is_warned_unless_the_project_styles_it() {
        let parts = SourceSplitter::default().split("<template>\n<a class=\"sui-menu__item sui-menu__item--danger\" href=\"https://a.vn\">Xuất</a>\n</template>").unwrap();
        let warned = |css: &str| {
            [compile_swiftui_css(&parts, "D", "d.sao", None, &[css]).unwrap(), compile_compose_css(&parts, "D", "d.sao", "ai.example", None, &[css]).unwrap()]
                .map(|o| o.warnings.iter().any(|w| w.contains("sui-menu__item")))
        };
        assert_eq!(warned("p { margin: 0 }"), [true, true]);
        assert_eq!(warned(".x .sui-menu__item { padding: 4px }"), [false, false]);
    }

    #[test]
    fn a_button_label_with_a_conditional_is_wrapped_so_modifiers_can_follow() {
        let css = "button { padding: 4px }";
        let parts = SourceSplitter::default().split("@vars { n: number = 0 }\n<template>\n<button type=\"button\" @click(n)><span>a</span><span #if=\"n\">b</span></button>\n</template>").unwrap();
        let out = compile_swiftui_css(&parts, "D", "d.sao", None, &[css]).unwrap();
        assert!(out.code.contains("Group {") && out.code.contains(".contentShape(Rectangle())"), "{}", out.code);
    }

    #[test]
    fn logical_or_and_return_an_operand_when_the_right_side_is_not_boolean() {
        let out = swift("@vars { vm: any = {} }\n<template>\n<p>{{ (vm['a'] || []).length }}</p><p #if=\"vm['a'] || vm['b']\">{{ vm['c'] && 'x' }}</p>\n</template>").unwrap();
        assert!(out.code.contains("saolaLength((saolaLogicalOr(vm[\"a\"], SaolaValue.array([]))))"), "{}", out.code);
        assert!(out.code.contains("saolaLogicalAnd(vm[\"c\"], SaolaValue(\"x\"))"), "{}", out.code);
        assert!(out.code.contains("saolaTruthy(saolaLogicalOr(vm[\"a\"], vm[\"b\"]))"), "{}", out.code);
    }

    #[test]
    fn undefined_and_uri_helpers_lower_for_swiftui() {
        let out = swift("@vars { q: string = '' }\n<template>\n<a href=\"{{ '/x?q=' + encodeURIComponent(q) }}\">{{ q ?? undefined }}</a>\n</template>").unwrap();
        assert!(out.code.contains("saolaEncodeURIComponent(q)"), "{}", out.code);
    }

    #[test]
    fn layout_state_becomes_page_state_when_the_layout_is_flattened() {
        let layout = SourceSplitter::default().split("@state open: boolean = false\n<template>\n<nav><button @click(setOpen(true))>m</button></nav>\n<footer>\n@useBlock('content')\n</footer>\n</template>").unwrap();
        let (lparts, decls, _) = native_parts(&layout).unwrap();
        register_layout_vars("layouts.shell", &decls);
        let lview = parse_view(&lparts.blade).unwrap();
        let load = |n: &str| (n == "layouts.shell").then(|| lview.clone());
        let page = "<template>\n@extends('layouts.shell')\n@block('content')\n<p>x</p>\n@endblock\n</template>";
        let out = compile_swiftui(&SourceSplitter::default().split(page).unwrap(), "P", "p.sao", Some(&load)).unwrap();
        assert!(out.code.contains("@State var open: Bool"), "{}", out.code);
        assert!(out.code.contains("open = true"), "{}", out.code);
    }

    #[test]
    fn unsupported_markup_names_the_construct() {
        assert!(err("<template>\n<canvas></canvas>\n</template>").contains("<canvas>"));
        assert!(err("<template>\n<input @toggle(pick())>\n</template>").contains("@toggle"));
        // listener là callback hợp lệ; lỗi nằm ở hàm `pick` chưa khai báo
        let e = err("<template>\n@include('a.b', {on$edit: (e) => pick()})\n</template>");
        assert!(e.contains("pick"), "{e}");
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

    #[test]
    fn strings_compare_as_strings_and_dynamic_add_is_decided_at_run_time() {
        let src = "@state rows: any[] = []\n@state on: boolean = false\n@state out: string = ''\n<script setup lang=\"ts\">\nfunction f(a: string, b: string) {\n    setOn(a < b);\n    setOut(rows[0]['x'] + rows[1]['x']);\n}\n</script>\n<template><p>x</p></template>";
        let parts = SourceSplitter::default().split(src).unwrap();
        let android = super::compose::compile_compose_css(&parts, "D", "d.sao", "dev.x", None, &[]).unwrap().code;
        assert!(android.contains("(a < b)") && android.contains("saolaAdd("), "{android}");
        let joined = "@state out: string = ''\n<script setup lang=\"ts\">\nfunction f() { setOut(out.concat('z', 1)); }\n</script>\n<template><p>x</p></template>";
        assert!(styled(joined, "").code.contains("saolaText(1.0)"), "{}", styled(joined, "").code);
        assert!(styled(src, "").code.contains("saolaAdd("));
    }

    #[test]
    fn local_types_are_explicit_and_counters_are_integers_only_when_safe() {
        let src = "@state out: any = null\n<script setup lang=\"ts\">\nfunction f() {\n    let empty = [];\n    let none = null;\n    let sum = 0;\n    let half = 0;\n    let at = 0;\n    empty = empty.concat(1);\n    none = empty;\n    sum += 1.5;\n    half++; half = half / 2;\n    at += 2;\n    setOut(none);\n}\n</script>\n<template><p>x</p></template>";
        let parts = SourceSplitter::default().split(src).unwrap();
        let android = super::compose::compile_compose_css(&parts, "D", "d.sao", "dev.x", None, &[]).unwrap().code;
        for line in ["var empty: SaolaValue", "var none: SaolaValue", "var sum: Double = 0", "var half: Double = 0", "var at: Long = 0", "at += 2"] {
            assert!(android.contains(line), "{line}: {android}");
        }
    }

    #[test]
    fn a_link_with_a_click_handler_still_follows_unless_prevented() {
        let src = "@state n: number = 0\n<script setup lang=\"ts\">\nfunction tap() { setN(n + 1); }\n</script>\n<template><a href=\"{{ href('web.a') }}\" @click(tap())>x</a><a href=\"/b\" @click.prevent(tap())>y</a></template>";
        let ios = styled(src, "").code;
        assert_eq!(ios.matches("JSBridge.link({ __e in").count(), 1, "{ios}");
        assert!(ios.contains("follow: { SaolaRouter.navigate(\"web.a\")"), "{ios}");
        let parts = SourceSplitter::default().split(src).unwrap();
        let android = super::compose::compile_compose_css(&parts, "D", "d.sao", "dev.x", None, &[]).unwrap().code;
        assert_eq!(android.matches("SaolaRouter.navigate(\"web.a\")").count(), 1, "{android}");
        assert!(!android.contains("SaolaRouter.open(\"/b\")"), "{android}");
    }

    #[test]
    fn loops_lower_on_android_and_ios() {
        let src = "@state total: number = 0\n<script setup lang=\"ts\">\nfunction go() {\n    let sum: number = 0;\n    for (let i = 0; i < 3; i++) { sum += i; }\n    let n: number = 0;\n    while (n < 5) { n++; if (n == 2) { continue; } if (n == 4) { break; } }\n    setTotal(sum + n);\n}\n</script>\n<template><button @click(go())>{{ total }}</button></template>";
        let ios = styled(src, "").code;
        let parts = SourceSplitter::default().split(src).unwrap();
        let android = super::compose::compile_compose_css(&parts, "D", "d.sao", "dev.x", None, &[]).unwrap().code;
        assert!(ios.contains("var i: Int = 0") && ios.contains("i += 1") && ios.contains("var sum: Double = 0"), "{ios}");
        assert!(android.contains("var i: Long = 0") && android.contains("i += 1") && android.contains("i.toDouble()"), "{android}");
        assert!(ios.contains("while ") && ios.contains("break") && ios.contains("continue"), "{ios}");
        assert!(android.contains("while (") && android.contains("break") && android.contains("continue"), "{android}");
        let skipped = "<script setup lang=\"ts\">\nfunction f() { for (let i = 0; i < 3; i++) { continue; } }\n</script>\n<template><p>x</p></template>";
        assert!(err(skipped).contains("continue"));
    }

    #[test]
    fn standard_string_and_math_methods_lower_on_android_and_ios() {
        let src = "@state out: string = ''\n@state rows: any[] = []\n<script setup lang=\"ts\">\nfunction go() {\n    const parts = out.split(',');\n    const n = Math.max(1, Math.round(2.4));\n    if (out.startsWith('a') && out.endsWith('b')) { setOut(rows.join('-') + out.replaceAll('a', 'b') + n + parts.length); }\n}\n</script>\n<template><button @click(go())>{{ out }}</button></template>";
        let ios = styled(src, "").code;
        let parts = SourceSplitter::default().split(src).unwrap();
        let android = super::compose::compile_compose_css(&parts, "D", "d.sao", "dev.x", None, &[]).unwrap().code;
        for code in [ios, android] {
            for helper in ["explode", "max", "floor", "str_starts_with", "str_ends_with", "implode", "str_replace"] {
                assert!(code.contains(&format!("SaolaHelper.call(\"{helper}\"")), "{helper}: {code}");
            }
        }
    }

    #[test]
    fn disabled_box_shadow_none_turns_the_shadow_off() {
        let out = styled(
            "@state busy: boolean = false\n<template><button class=\"c\" disabled=\"{{ busy }}\">a</button></template>",
            ".c { background: #f60; box-shadow: 0 4px 12px #f606 } .c:disabled { box-shadow: none }",
        )
        .code;
        assert!(out.contains("? Color.sao(0, 0, 0, 0) : Color.sao(255, 102, 0"), "{out}");
    }

    fn styled(src: &str, css: &str) -> SwiftOutput {
        compile_swiftui_css(&SourceSplitter::default().split(src).unwrap(), "DemoScreen", "demo.sao", None, &[css]).unwrap()
    }

    /// Thẻ HTML dùng họ phông CSS nêu khi thư viện UI đóng gói họ đó; dãn dòng trừ đúng chiều cao dòng của phông (1,265 với Be Vietnam Pro).
    #[test]
    fn plain_tags_use_the_packed_font_and_its_line_height() {
        crate::view::uilib::test_library();
        let src = "<template>\n<h1>To</h1>\n<p class=\"n\">Nhỏ <small>hơn</small> và <b>đậm</b> <code>mã</code></p>\n<p class=\"s\">Máy</p>\n</template>";
        let css = ":root { font-family: 'Be Vietnam Pro', sans-serif } body { font-size: 16px; line-height: 1.6 } h1 { font-size: 20px; font-weight: 600 } .n { font-size: 10px } .s { font-family: system-ui }";
        let sw = styled(src, css);
        for want in [
            ".font(.bundled(\"BeVietnamPro-Regular\", size: 20, weight: .semibold))\n",
            ".lineSpacing(6.7)",
            // `<small>`, `<code>` trong đoạn chữ không rơi về cỡ và phông hệ thống
            ".font(.bundled(\"BeVietnamPro-Regular\", size: 8.3))",
            ".font(.system(size: 10, design: .monospaced))",
            "Text(verbatim: \"đậm\")).bold()",
            ".font(.system(size: 16))",
        ] {
            assert!(sw.code.contains(want), "thiếu `{want}`:\n{}", sw.code);
        }
        let parts = SourceSplitter::default().split(src).unwrap();
        let kt = compile_compose_css(&parts, "Demo", "demo.sao", "app.gen", None, &[css]).unwrap();
        for want in ["fontSize = 20.0.sp, fontWeight = FontWeight.SemiBold, fontFamily = saolaFont(\"Be Vietnam Pro\"), letterSpacing = 0.0.sp, lineHeight = 32.0.sp", "fontSize = 10.0.sp, fontFamily = FontFamily.Monospace", "fontFamily = FontFamily.Default"] {
            assert!(kt.code.contains(want), "thiếu `{want}`:\n{}", kt.code);
        }
        assert!(!sw.warnings.iter().chain(&kt.warnings).any(|w| w.contains("font-family")), "{:?} {:?}", sw.warnings, kt.warnings);

        let missing = styled("<template><p>a</p></template>", "p { font-family: Inter, 'Be Vietnam Pro' }");
        assert!(missing.code.contains(".bundled(") && missing.warnings.iter().any(|w| w.contains("`inter` không có trong app") && w.contains("`Be Vietnam Pro`")), "{:?}", missing.warnings);
    }

    #[test]
    fn min_with_a_percentage_caps_a_full_width_box() {
        let page = "<template><div class=\"m\"><p>a</p></div></template>";
        let out = styled(page, ".m { width: min(480px, 100%) }").code;
        assert!(out.contains("maxWidth: 480") || out.contains("maxWidth: CGFloat(480"), "{out}");
        assert!(!out.contains("width: 100,"), "{out}");
        let out = styled(page, ".m { max-width: min(620px, 100%) }").code;
        assert!(out.contains("maxWidth: 620"), "{out}");
    }

    #[test]
    fn max_width_of_a_hugging_box_is_only_a_ceiling() {
        // bong bóng chat: ôm chữ, sát phải; không giãn hết trần
        let page = "<template><div class=\"r\"><div class=\"b\">Chào</div></div></template>";
        let row = ".r { display: flex; justify-content: flex-end } ";
        let out = styled(page, &format!("{row}.b {{ max-width: min(620px, 100%); background: #eee }}")).code;
        assert!(out.contains(".saolaMaxWidth(620)") && !out.contains("maxWidth: 620"), "{out}");
        assert!(out.find(".saolaMaxWidth(620)") < out.find(".background("), "{out}");
        // chia phần còn lại của hàng thì vẫn giãn tới trần
        let out = styled(page, &format!("{row}.b {{ flex: 1; max-width: 620px }}")).code;
        assert!(out.contains("maxWidth: 620") && !out.contains("saolaMaxWidth"), "{out}");
    }

    #[test]
    fn a_label_on_a_container_does_not_replace_its_childrens() {
        let contain = ".accessibilityElement(children: .contain)";
        let label = "<template><section aria-label=\"Hội thoại\">BODY</section></template>";
        let out = swift(&label.replace("BODY", "<p>Chào</p><button aria-label=\"Chép\"><svg></svg></button>")).unwrap().code;
        assert_eq!(out.matches(contain).count(), 1, "{out}");
        assert!(out.find(contain) < out.find("Text(\"Hội thoại\")"), "{out}");
        // chỉ có biểu tượng: nhãn vẫn phải nằm trên chính nó
        let out = swift(&label.replace("BODY", "<span><svg></svg></span>")).unwrap().code;
        assert!(out.contains("Hội thoại") && !out.contains(contain), "{out}");
    }

    #[test]
    fn a_button_without_type_submits_its_form() {
        let out = swift("<script setup lang=\"ts\">\n    function save(): void {}\n</script>\n<template>\n<form @submit(save())><button>Gửi</button><button type=\"button\">Huỷ</button></form>\n</template>").unwrap();
        assert_eq!(out.code.matches("Button(action: { save() })").count() + out.code.matches("Button(action: { _ = save() })").count(), 1, "{}", out.code);
    }

    #[test]
    fn a_conditional_column_flex_stays_a_column() {
        let page = "<template><article class=\"{{ 1 > 2 ? 'user' : 'bot' }}\"><div class=\"body\"><p>a</p><p>b</p></div></article></template>";
        let out = styled(page, ".user .body { display: flex; flex-direction: column }").code;
        assert!(!out.contains("HStack"), "{out}");
    }

    #[test]
    fn data_native_markdown_renders_the_raw_echo_as_markdown() {
        let out = styled("<template><div class=\"markdown\" data-native-markdown>{!! 'a' !!}</div></template>", ".markdown { font-size: 15px }");
        assert!(out.code.contains("SaolaMarkdown(saolaText("), "{}", out.code);
        assert!(!out.warnings.iter().any(|w| w.contains("{!!")), "{:?}", out.warnings);
    }

    #[test]
    fn a_growing_overflow_box_scrolls() {
        let page = "<template><div class=\"col\"><div class=\"list\" data-native-scroll=\"bottom\"><p>a</p><p>b</p></div></div></template>";
        let css = ".col { display: flex; flex-direction: column } .list { flex: 1; overflow-y: auto }";
        let out = styled(page, css).code;
        assert!(out.contains("ScrollView {") && out.contains(".defaultScrollAnchor(.bottom)"), "{out}");
        assert!(!styled(page, ".list { overflow-y: auto }").code.contains("ScrollView {"));
    }

    #[test]
    fn a_layout_style_applies_to_the_page_that_extends_it() {
        let lparts = SourceSplitter::default().split("<template>\n<div class=\"screen\">\n@useBlock('content')\n</div>\n</template>\n<style>.screen { display: flex; padding: 24px }</style>").unwrap();
        let load = |n: &str| {
            register_layout_script(n, &lparts);
            parse_view(&lparts.blade).ok()
        };
        let page = "<template>\n@extends('layouts.styled')\n@block('content')\n<p>a</p><p>b</p>\n@endblock\n</template>";
        let out = compile_swiftui(&SourceSplitter::default().split(page).unwrap(), "P", "p.sao", Some(&load)).unwrap();
        assert!(out.code.contains("HStack") && out.code.contains("top: 24"), "{}", out.code);
    }

    #[test]
    fn a_grid_with_place_items_center_centres_its_child() {
        let out = styled("<template><span class=\"box\"><i>a</i></span></template>", ".box { display: grid; place-items: center; width: 44px; height: 44px }").code;
        assert!(out.contains("alignment: .center") && !out.contains("maxHeight: 44, alignment: .topLeading"), "{out}");
    }

    #[test]
    fn library_text_in_a_row_hugs_its_content() {
        let page = "@use saolaui::Text\n<template><a class=\"brand\" href=\"/\"><i>x</i><Text>Name</Text></a></template>";
        let out = styled(page, ".brand { display: flex; justify-content: center }").code;
        assert!(out.contains("suiTextHug, true"), "{out}");
    }

    #[test]
    fn a_percentage_cap_does_not_stretch_a_centred_child() {
        let page = "<template><div class=\"c\"><span class=\"l\">a</span></div></template>";
        let css = ".c { display: flex; flex-direction: column; align-items: center } .l { max-width: 100%; white-space: nowrap; overflow: hidden }";
        let out = styled(page, css).code;
        assert!(!out.contains("maxWidth: .infinity, alignment: .leading"), "{out}");
    }

    #[test]
    fn a_gradient_background_is_drawn_and_a_mustache_disabled_disables() {
        let out = styled(
            "@state busy = true\n<template><button class=\"c\" disabled=\"{{ busy }}\">a</button></template>",
            ".c { background: linear-gradient(135deg, #ff6e4a 0%, #e11d48 100%) } .c:disabled { background: #eee }",
        )
        .code;
        assert!(out.contains("LinearGradient(stops:"), "{out}");
        assert!(out.contains(".disabled(saolaTruthy("), "{out}");
    }

    #[test]
    fn a_box_shadow_is_cast_by_the_box_not_its_children() {
        let out = styled("<template><div class=\"c\"><p>a</p></div></template>", ".c { background: #fff; box-shadow: 0 4px 16px #0002 }").code;
        assert!(out.contains(".compositingGroup()"), "{out}");
    }

    #[test]
    fn a_full_viewport_min_height_uses_the_real_one() {
        let out = styled("<template><div class=\"s\"><p>a</p></div></template>", ".s { display: flex; flex-direction: column; justify-content: center; min-height: 100dvh }").code;
        assert!(out.contains("minHeight: SaolaViewport.height"), "{out}");
    }

    const LIST: &str = "<script setup lang=\"ts\">\n    @vars(items: any[] = [])\n</script>\n<template>\n<ul><li #foreach=\"items as item\" #key=\"item.id\"><span>{{ item.title }}</span></li></ul>\n</template>";

    #[test]
    fn css_without_project_stylesheet_keeps_the_default_mapping() {
        let out = swift(LIST).unwrap().code;
        assert!(!out.contains("padded:") && !out.contains(".frame("), "{out}");
    }

    #[test]
    fn css_colors_follow_the_color_scheme() {
        let out = styled(LIST, ":root { --c: #112233 } @media (prefers-color-scheme: dark) { :root { --c: #ffffff } } span { color: var(--c) }").code;
        assert!(out.contains(".foregroundStyle(Color.sao(light: Color.sao(17, 34, 51), dark: Color.sao(255, 255, 255)))"), "{out}");
    }

    #[test]
    fn css_sibling_rule_in_foreach_depends_on_the_row_index() {
        let out = styled(LIST, "li + li { border-top: 1px solid red } ul:empty { display: none }").code;
        assert!(out.contains("height: (row.index > 0 ? 1 : 0)"), "{out}");
        assert!(out.contains("if !(saolaItems(items).isEmpty) {"), ":empty thành điều kiện: {out}");
    }

    #[test]
    fn css_flex_row_gap_and_box_model() {
        let out = styled("<template>\n<div class=\"r\"><p>a</p><p>b</p></div>\n</template>", ".r { display: flex; gap: .5rem; padding: 4px 8px; background: #fff; border-radius: 10px } p { margin: 0 }").code;
        assert!(out.contains("HStack(alignment: .center, spacing: 8)") || out.contains("HStack(alignment: .center, spacing: 8.0)"), "{out}");
        assert!(out.contains(".padding(EdgeInsets(top: 4, leading: 8, bottom: 4, trailing: 8))"), "{out}");
        assert!(out.contains(".background(Color.sao(255, 255, 255), in: RoundedRectangle(cornerRadius: 10))"), "{out}");
    }

    #[test]
    fn css_absolute_is_laid_over_its_positioned_parent() {
        let page = "@state open: boolean = true\n<template>\n<section class=\"m\"><button #if=\"open\" class=\"x\">X</button><h2>a</h2><p>b</p></section>\n</template>";
        let css = ".m { position: relative; padding: 8px; font-size: 20px; background: #fff; overflow: hidden; border-radius: 9px } .x { position: absolute; top: 16px; right: 12px }";
        let o = styled(page, css);
        let at = |w: &str| o.code.find(w).unwrap_or_else(|| panic!("thiếu `{w}`:\n{}", o.code));
        // ra khỏi luồng: nội dung, đệm, nền của hộp rồi mới tới lớp phủ, và lớp phủ vẫn bị `overflow: hidden` cắt
        assert!(at("Text(\"b\")") < at(".padding(EdgeInsets(top: 8") && at(".background(") < at(".overlay {") && at(".overlay {") < at("Text(\"X\")") && at("Text(\"X\")") < at(".clipShape("), "{}", o.code);
        assert!(at("if saolaTruthy(open)") > at(".overlay {") || at("if open") > at(".overlay {"), "{}", o.code);
        assert!(o.code.contains(".padding(EdgeInsets(top: 16, leading: 0, bottom: 0, trailing: 12)).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)"), "{}", o.code);
        // kiểu chữ của hộp vẫn truyền xuống phần tử nằm trong lớp phủ
        assert_eq!(o.code.matches("size: 20").count(), 2, "{}", o.code);
        assert!(!o.warnings.iter().any(|w| w.contains("position")), "{:?}", o.warnings);
        // có cả hai mép đối nhau thì giãn, và nền phải giãn theo
        let o = styled(page, ".m { position: relative } .x { position: absolute; inset: 4px; background: #000 }").code;
        assert!(o.find("maxHeight: .infinity").expect(&o) < o.find(".background(").expect(&o) && o.contains("bottom: 4, trailing: 4)"), "{o}");
    }

    #[test]
    fn css_absolute_that_cannot_be_anchored_stays_in_flow_and_warns() {
        let page = "<template>\n<section class=\"m\"><button class=\"x\">X</button><p>b</p></section>\n</template>";
        for css in [".x { position: absolute; top: 16px }", ".m { position: relative } .x { position: absolute; top: 50% }", ".m { position: relative } .x { position: absolute }"] {
            let o = styled(page, css);
            assert!(!o.code.contains(".overlay {") && o.warnings.iter().any(|w| w.contains("position:absolute")), "{css}: {:?}\n{}", o.warnings, o.code);
        }
        // `relative` chỉ làm mốc thì im lặng, có dời chỗ thì báo
        let warns = |css: &str| styled(page, css).warnings.iter().any(|w| w.contains("`position`"));
        assert!(!warns(".x { position: relative }") && warns(".x { position: relative; top: 3px }"));
    }

    #[test]
    fn label_around_a_field_follows_its_css() {
        let page = "@state ok: boolean = false\n<template>\n<label class=\"c\"><input type=\"checkbox\" @bind(ok)><span>đồng ý</span></label>\n</template>";
        let o = styled(page, "label { display: flex; flex-direction: column } .c { flex-direction: row !important; align-items: flex-start; gap: 10px } .c input { margin-top: 2px }").code;
        assert!(o.contains("HStack(alignment: .top, spacing: 10) {"), "{o}");
        // selector theo cha khớp cả bên trong nhãn
        assert!(o.contains(".padding(EdgeInsets(top: 2, leading: 0, bottom: 0, trailing: 0))"), "{o}");
        // CSS không đặt cách xếp: giữ cột nhãn trên ô dưới
        assert!(styled(page, ".c { color: red }").code.contains("VStack(alignment: .leading, spacing: 4) {"));
    }

    #[test]
    fn label_text_toggles_and_names_its_checkbox() {
        let page = |label: &str| format!("@state ok: boolean = false\n@props {{ rows: any = null }}\n<template>\n<form>{label}</form>\n</template>");
        let o = styled(&page("<label><input type=\"checkbox\" @bind(ok)><span><b>Tôi</b> đồng ý {{ rows.ten }}</span></label>"), "label { display: flex }").code;
        assert!(o.contains(".onTapGesture { let __v = !(ok); ok = __v }"), "{o}");
        // tên ô là chữ của nhãn, đứng trên chính ô tích chứ không trên cả hàng
        let toggle = &o[o.find("Toggle(").expect(&o)..o.find("Text(").expect(&o)];
        assert!(o.contains(".accessibilityLabel(Text(\"Tôi đồng ý \\(saolaText(rows[\"ten\"]))\"))") || o.contains(".accessibilityLabel(Text(\"Tôi đồng ý \\(saolaText(rows.ten))\"))"), "{o}");
        assert!(toggle.contains("SaolaCheckboxStyle"), "{toggle}");
        // ô bị khoá thì chạm vào chữ cũng không đổi; `aria-label` của ô thắng chữ của nhãn
        let o = styled(&page("<label><input type=\"checkbox\" aria-label=\"Tất cả\" checked=\"{{ rows.on }}\" disabled=\"{{ rows.khoa }}\" @change(setOk(!ok))>Chọn</label>"), "label { display: flex }").code;
        assert!(o.contains(".onTapGesture { if !saolaTruthy(") && o.contains("Text(\"Tất cả\")") && !o.contains(".accessibilityLabel(Text(\"Chọn\"))"), "{o}");
        // nhãn của ô chữ và nhãn không bọc ô: như cũ
        let o = styled(&page("<label>Tên <input name=\"a\"></label><label>Chỉ chữ</label>"), "label { display: flex }").code;
        assert!(!o.contains("onTapGesture"), "{o}");
        // chữ ở hai thẻ cạnh nhau không đọc dính vào nhau
        let o = styled(&page("<label><input type=\"checkbox\" @bind(ok)><span><b>Tệp</b><small>Đã đọc</small></span> </label>"), "label { display: flex }").code;
        assert!(o.contains(".accessibilityLabel(Text(\"Tệp Đã đọc\"))"), "{o}");
        let o = styled(&page("<label><input type=\"checkbox\" @bind(ok)><span>{{ rows.ten }}</span></label>"), "label { display: flex }").code;
        assert!(o.contains(".accessibilityLabel(Text(\"\\(saolaText("), "{o}");
        // chưa nối được thì phải báo
        let out = styled(&page("<label>Chọn @if(ok)<input type=\"checkbox\" @bind(ok)>@endif</label>"), "label { display: flex }");
        assert!(!out.code.contains("onTapGesture") && out.warnings.iter().any(|n| n.contains("<label>")), "{:?}", out.warnings);
    }

    #[test]
    fn css_fixed_is_anchored_and_offscreen_transform_hides() {
        let page = "<template>\n<div class=\"d\"><p>a</p></div>\n</template>";
        let out = styled(page, ".d { position: fixed; bottom: max(10px, env(safe-area-inset-bottom)); left: 12px; right: 12px }").code;
        assert!(out.contains(".saolaFixed(alignment: Alignment(horizontal: .leading, vertical: .bottom), top: 0, leading: 12, bottom: 10, trailing: 12, fillWidth: true, fillHeight: false)"), "{out}");
        let out = styled(page, ".d { inset: 0 auto 0 72px; position: fixed }").code;
        assert!(out.contains("leading: 72") && out.contains("fillHeight: true") && out.contains("fillWidth: false"), "{out}");
        // neo cả trên lẫn dưới: khung phải giãn trước khi tô nền
        let out = styled(page, ".d { position: fixed; inset: 0; background: #000 }").code;
        assert!(out.find("maxHeight: .infinity").expect(&out) < out.find(".background(").expect(&out), "{out}");
        let out = styled(page, ".d { transform: translateX(calc(-100% - 72px)) }").code;
        assert!(out.contains("if !(true) {"), "{out}");
        let open = "<script setup lang=\"ts\">\n    @vars(on: boolean = false)\n</script>\n<template>\n<div class=\"d {{ on ? 'open' : '' }}\"><p>a</p></div>\n</template>";
        let out = styled(open, ".d { transform: translateY(105dvh) } .d.open { transform: none }").code;
        assert!(out.contains("if !(") && !out.contains("if !(true) {"), "{out}");
    }

    #[test]
    fn css_px_translate_moves_the_element() {
        let page = "<template>\n<div class=\"d\"><p>a</p></div>\n</template>";
        let out = styled(page, ".d { transform: translateY(-12px) }");
        assert!(out.code.contains(".offset(x: 0, y: -12)") && out.warnings.is_empty(), "{} {:?}", out.code, out.warnings);
        assert!(styled(page, ".d { transform: translate(4px, 0) }").code.contains(".offset(x: 4, y: 0)"));
        // chưa vẽ được thì phải nói
        let out = styled(page, ".d { transform: rotate(180deg) }");
        assert!(!out.code.contains(".offset(") && out.warnings.iter().any(|w| w.contains("transform")), "{:?}", out.warnings);
        assert!(styled(page, ".d { margin-top: -8px }").code.contains("EdgeInsets(top: -8"));
    }

    #[test]
    fn svg_use_becomes_icon_from_project_symbols() {
        set_icon_symbols(["<svg><symbol id=\"i-menu\" viewBox=\"0 0 24 24\"><path d=\"M4 6h16\"></path></symbol></svg>"].into_iter());
        let page = "<template>\n<button><svg class=\"i\"><use href=\"#i-menu\"></use></svg></button>\n</template>";
        let out = styled(page, ".i { width: 18px; height: 18px; fill: none; stroke: currentColor; stroke-width: 1.9 }").code;
        assert!(out.contains("SaolaIcon(\"i-menu\", strokeWidth: 1.9)"), "{out}");
        let routes = routes_swift(r#"{"app":{"routes":[{"name":"app.a","path":"/","component":"app.a"}],"href":{"links":{},"primary":""}}}"#, "app", "x").unwrap();
        assert!(routes.contains("SaolaIcons.register([") && routes.contains("\"i-menu\": (\"0 0 24 24\", \"<path d=\\\"M4 6h16\\\"></path>\")"), "{routes}");
    }

    #[test]
    fn inline_and_dynamic_svg_become_icons() {
        set_icon_symbols(std::iter::empty());
        let page = "<template>\n<button><svg class=\"i\" viewBox=\"0 0 24 24\"><path d=\"m6 9 6 6 6-6\"></path></svg></button>\n</template>";
        let out = styled(page, ".i { width: 12px; height: 12px }").code;
        assert!(out.contains("SaolaIcon(\"inline-") && out.contains("maxWidth: 12"), "{out}");
        let page = "@state mode: string = 'chat'\n<template>\n<svg class=\"i\"><use href=\"{{ mode === 'quick' ? '#i-globe' : '#i-chat' }}\"></use></svg>\n</template>";
        let out = styled(page, ".i { width: 12px; height: 12px }").code;
        assert!(out.contains("SaolaIcon(String((") && out.contains("drop(while: { $0 == \"#\" })"), "{out}");
    }

    #[test]
    fn contenteditable_with_native_model_becomes_a_text_area() {
        let page = "@state prompt: string = ''\n<template>\n<div class=\"box\" contenteditable=\"true\" role=\"textbox\" data-native-model=\"prompt\" data-placeholder=\"Hỏi gì\"></div>\n</template>";
        let out = swift(page).unwrap();
        assert!(out.code.contains("SaolaTextInput($prompt) { __text in SaolaTextArea(") && out.code.contains("Hỏi gì"), "{}", out.code);
        let page = "<template>\n<div contenteditable=\"true\"></div>\n</template>";
        let out = swift(page).unwrap();
        assert!(out.warnings.iter().any(|w| w.contains("data-native-model")), "{:?}", out.warnings);
    }

    #[test]
    fn a_native_composer_is_styled_as_the_tag_the_view_wrote() {
        let src = "@state prompt: string = ''\n<template>\n<div class=\"composer\"><div class=\"rich\" contenteditable=\"true\" data-native-model=\"prompt\" data-placeholder=\"Hỏi gì\"></div></div>\n</template>";
        let css = ".composer textarea { padding: 4px 6px; } .composer textarea::placeholder { color: #ff0000; } .rich { padding: 13px 16px; } .rich:empty::before { content: attr(data-placeholder); color: #112233; }";
        let parts = SourceSplitter::default().split(src).unwrap();
        let ios = compile_swiftui_css(&parts, "Demo", "demo.sao", None, &[css]).unwrap().code;
        assert!(ios.contains("EdgeInsets(top: 13, leading: 16, bottom: 13, trailing: 16)") && !ios.contains("leading: 6"), "{ios}");
        assert!(ios.contains(".foregroundStyle(Color.sao(17, 34, 51))") && !ios.contains("255, 0, 0"), "{ios}");
        let android = compose::compile_compose_css(&parts, "Demo", "demo.sao", "app.gen", None, &[css]).unwrap().code;
        assert!(android.contains("start = 16.0.dp") && !android.contains("start = 6.0.dp") && android.contains("placeholderColor = sao(17, 34, 51)"), "{android}");
    }

    #[test]
    fn file_input_is_dropped_with_a_warning() {
        let out = swift("<template>\n<div><input type=\"file\" hidden></div>\n</template>").unwrap();
        assert!(!out.code.contains("TextField(") && out.warnings.iter().any(|w| w.contains("type=\"file\"")), "{}", out.code);
    }

    #[test]
    fn safe_area_env_and_variable_font_weight() {
        let page = "<template>\n<p class=\"t\">x</p>\n</template>";
        let out = styled(page, ".t { padding-bottom: calc(68px + max(10px, env(safe-area-inset-bottom))); font-weight: 550 }");
        assert!(out.code.contains("78") && out.code.contains(".semibold") || out.code.contains(".medium"), "{}", out.code);
        assert!(!out.warnings.iter().any(|w| w.contains("env(") || w.contains("550")), "{:?}", out.warnings);
    }

    #[test]
    fn display_contents_and_order_flatten_into_parent_row() {
        let page = "<template>\n<div class=\"row\"><p class=\"input\">nhập</p><div class=\"bar\"><b class=\"add\">cộng</b><b #if=\"true\">gửi</b></div></div>\n</template>";
        let css = ".row { display: flex; flex-direction: row } .bar { display: contents } .bar > .add { order: 0 } .input { order: 1 } .bar > :not(:first-child) { order: 2 }";
        let out = styled(page, css).code;
        let (a, i, g) = (out.find("\"cộng\"").unwrap(), out.find("\"nhập\"").unwrap(), out.find("\"gửi\"").unwrap());
        assert!(a < i && i < g, "thứ tự [cộng] [nhập] [gửi]: {out}");
        assert_eq!(out.matches("HStack").count(), 1, "thanh `contents` không thành ngăn xếp riêng: {out}");
    }

    #[test]
    fn button_with_icon_and_label_stacks_by_its_flex() {
        set_icon_symbols(["<svg><symbol id=\"i-chat\" viewBox=\"0 0 24 24\"><path d=\"M4 6h16\"></path></symbol></svg>"].into_iter());
        let page = "<template>\n<nav class=\"bar\"><button class=\"tab\"><svg class=\"i\"><use href=\"#i-chat\"></use></svg><span>Chat</span></button></nav>\n</template>";
        let out = styled(page, ".bar { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)) } .tab { display: flex; flex-direction: column; align-items: center; gap: 3px }").code;
        let label = &out[out.find("Button(action:").unwrap()..];
        assert!(label.contains("VStack(alignment: .center, spacing: 3)") && !label[..label.find("SaolaIcon").unwrap()].contains("Group {"), "{out}");
    }

    #[test]
    fn min_width_wins_over_width_like_css() {
        let page = "<template>\n<p class=\"a\">VI</p>\n</template>";
        let out = styled(page, ".a { width: 32px; min-width: 48px }").code;
        assert!(out.contains("minWidth: 48, maxWidth: 48"), "{out}");
        let out = styled(page, ".a { max-width: 20px; min-width: 48px }").code;
        assert!(out.contains("minWidth: 48, maxWidth: 48"), "{out}");
    }

    #[test]
    fn flex_row_justify_aligns_fixed_frame() {
        let page = "<template>\n<span class=\"a\">1</span>\n</template>";
        let out = styled(page, ".a { display: flex; align-items: center; justify-content: center; width: 32px; height: 32px }").code;
        assert!(out.contains("minWidth: 32, maxWidth: 32, minHeight: 32, maxHeight: 32, alignment: .center"), "{out}");
        let out = styled(page, ".a { display: flex; justify-content: flex-end; width: 32px; height: 32px }").code;
        assert!(out.contains("alignment: .trailing"), "{out}");
    }

    #[test]
    fn flex_col_and_block_align_to_top_leading() {
        let page = "<template>\n<div class=\"col\"><p>1</p></div>\n</template>";
        let out = styled(page, ".col { display: flex; flex-direction: column; width: 268px }").code;
        assert!(out.contains("alignment: .topLeading"), "{out}");
        let row = styled("<template>\n<span class=\"a\">1</span>\n</template>", ".a { display: flex; align-items: center; justify-content: center; width: 32px; height: 32px }").code;
        assert!(row.contains("alignment: .center"), "{row}");
    }

    #[test]
    fn max_height_caps_without_stretching() {
        let page = "<template>\n<p class=\"a\">x</p><div class=\"b\"><p>y</p></div>\n</template>";
        let out = styled(page, ".a { min-height: 40px; max-height: 250px } .b { max-height: 250px; overflow-y: auto }").code;
        assert_eq!(out.matches(".fixedSize(horizontal: false, vertical: true)").count(), 3, "cả hộp cuộn lẫn đoạn văn bên trong cao theo nội dung: {out}");
    }

    /// `88dvh` là phần của màn còn thấy: bàn phím mở thì hộp thấp lại và phần thân cuộn, thay vì tràn khỏi màn.
    #[test]
    fn viewport_max_height_fits_the_visible_screen() {
        let page = "<template>\n<div class=\"a\"><div class=\"b\"><p>y</p></div></div>\n</template>";
        let css = |max: &str| format!(".a {{ max-height: {max}; display: flex; flex-direction: column }} .b {{ flex: 1; overflow-y: auto }}");
        for max in ["min(88dvh, 860px)", "calc(100vh - 24px)"] {
            let out = styled(page, &css(max)).code;
            let frame = out.find("maxHeight: 7").or(out.find("maxHeight: 8")).expect(&out);
            assert!(out[frame..].lines().nth(1).unwrap().trim() == ".saolaFitHeight()", "{out}");
        }
        assert!(!styled(page, &css("250px")).code.contains("saolaFitHeight"));
    }

    #[test]
    fn return_in_a_textarea_does_not_submit_the_form() {
        let out = swift("@state a: string = ''\n@state b: string = ''\n<template>\n<form @submit(send())><textarea @bind(a)></textarea><textarea name=\"n\"></textarea><input @bind(b)><input name=\"m\"></form>\n</template>\n<script setup>\nfunction send() { a = ''; }\n</script>").unwrap().code;
        assert_eq!(out.matches("{ __text in SaolaTextArea(").count(), 2, "{out}");
        assert_eq!(out.matches(".onSubmit {").count(), 2, "chỉ hai ô một dòng: {out}");
    }

    /// Ô chat: Enter của bàn phím rời gửi form; thiếu form thì báo chứ không im lặng.
    #[test]
    fn data_native_enter_submits_the_form() {
        let page = |open: &str, close: &str| format!("@state a: string = ''\n<template>\n{open}<div contenteditable=\"true\" data-native-model=\"a\" data-native-enter=\"submit\"></div>{close}\n</template>\n<script setup>\nfunction send() {{ a = ''; }}\n</script>");
        let out = swift(&page("<form @submit(send())>", "</form>")).unwrap();
        assert!(out.code.contains("SaolaTextInput($a, onEnter: {") && !out.code.contains(".onSubmit"), "{}", out.code);
        let out = swift(&page("", "")).unwrap();
        assert!(!out.code.contains("onEnter") && out.warnings.iter().any(|w| w.contains("data-native-enter")), "{:?}", out.warnings);
    }

    #[test]
    fn sticky_sticks_inside_its_parent() {
        let page = "<template>\n<div class=\"row\"><div class=\"side\"><p>a</p></div><p>b</p></div>\n</template>";
        let out = styled(page, ".row { display: flex } .side { position: sticky; top: 8px }").code;
        let stick = out.find(".saolaSticky(top: 8)").expect(&out);
        assert!(out[stick..].contains(".saolaStickyBounds()"), "{out}");
    }

    #[test]
    fn fixed_width_row_overflows_instead_of_squeezing() {
        let page = "<template>\n<button class=\"lang\"><b>icon</b><span>vi</span></button>\n</template>";
        let out = styled(page, ".lang { display: inline-flex; gap: 5px; width: 32px; min-width: 48px; padding: 0 6px; box-sizing: border-box }").code;
        let fix = out.find(".fixedSize(horizontal: true, vertical: false)").expect(&out);
        assert!(fix < out.find(".padding(").unwrap() && fix < out.find(".frame(").unwrap(), "{out}");
        let out = styled(page, ".lang { display: inline-flex; width: 32px; overflow: hidden }").code;
        assert!(!out.contains(".fixedSize(horizontal: true"), "{out}");
    }

    #[test]
    fn table_columns_line_up() {
        let page = "<template>\n<table><thead><tr><th>a</th></tr></thead><tbody><tr><td>b</td></tr></tbody></table>\n</template>";
        let out = styled(page, ".x { color: red }").code;
        assert!(out.contains("SaolaTable() {") && out.matches("SaolaTableRow {").count() == 2, "{out}");
        assert!(out.contains(".fixedSize(horizontal: false, vertical: true)") && out.contains("maxHeight: .infinity"), "ô lấp đầy cột và hàng: {out}");
    }

    #[test]
    fn block_children_of_a_cell_stack() {
        let page = "<template>\n<table><tr><th class=\"c\"><span class=\"n\">A</span><span class=\"s\">B</span></th></tr></table>\n</template>";
        let stacked = styled(page, ".c { padding: 4px } .n { display: block; color: red } .s { display: block }").code;
        assert!(stacked.contains("VStack(alignment: .leading, spacing: 0) {") && !stacked.contains("HStack(spacing: 4)"), "{stacked}");
        // không phải khối: vẫn nằm trên một dòng
        let inline = styled(page, ".c { padding: 4px } .n { display: inline-flex } .s { display: inline-flex }").code;
        assert!(inline.contains("(Text(verbatim: \"A\")) + (Text(verbatim: \"B\"))"), "{inline}");
    }

    #[test]
    fn a_table_with_a_min_width_scrolls_sideways() {
        let page = "<template>\n<div class=\"wrap\"><table class=\"t\"><tr><td>a</td></tr></table></div>\n</template>";
        let both = |css: &str| {
            let parts = SourceSplitter::default().split(page).unwrap();
            (styled(page, css).code, compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &[css]).unwrap().code)
        };
        let (sw, kt) = both(".wrap { overflow-x: auto } .t { width: 100%; min-width: 960px }");
        assert!(sw.contains(".saolaScrollX(min: 960)"), "{sw}");
        assert!(kt.contains(".saolaScrollX(min = 960.0.dp)"), "{kt}");
        for css in [".wrap { overflow-x: auto } .t { width: 100% }", ".t { width: 100%; min-width: 960px }"] {
            let (sw, kt) = both(css);
            assert!(!sw.contains("saolaScrollX") && !kt.contains("saolaScrollX"), "{css}");
        }
    }

    #[test]
    fn a_growing_child_leaves_no_room_for_justify_content() {
        let page = "<template>\n<div class=\"row\"><div class=\"copy\"><p>a</p></div><b>b</b></div>\n</template>";
        for dir in ["row", "column"] {
            let css = |copy: &str| format!(".row {{ display: flex; flex-direction: {dir}; justify-content: space-between }} .copy {{ {copy} }}");
            for (copy, spacers) in [("flex: 1", 0), ("color: red", 1)] {
                let css = css(copy);
                let kt = compile_compose_css(&SourceSplitter::default().split(page).unwrap(), "Home", "home.sao", "ai.example", None, &[&css]).unwrap().code;
                assert_eq!(kt.matches("Spacer(").count(), spacers, "{dir} {copy}: {kt}");
                let sw = styled(page, &css).code;
                assert_eq!(sw.matches("Spacer(").count(), spacers, "{dir} {copy}: {sw}");
            }
        }
    }

    #[test]
    fn a_percentage_width_is_a_share_of_the_parent() {
        let page = "<template>\n<div class=\"track\"><div class=\"fill\"></div></div>\n</template>";
        let css = |track: &str, fill: &str| format!(".track {{ height: 10px; {track} }} .fill {{ height: 10px; background-color: red; {fill} }}");
        let kt = |css: &str| compile_compose_css(&SourceSplitter::default().split(page).unwrap(), "Home", "home.sao", "ai.example", None, &[css]).unwrap();
        let bar = css("", "width: 47%; min-width: 10px");
        let sw = styled(page, &bar).code;
        assert!(sw.contains(".saolaWidth(0.47, min: 10)") && sw.find(".background(") < sw.find(".saolaWidth("), "{sw}");
        assert!(kt(&bar).code.contains(".widthIn(min = 10.0.dp).fillMaxWidth(0.47f)"), "{}", kt(&bar).code);
        let row = css("display: flex", "width: 47%");
        assert!(!styled(page, &row).code.contains("saolaWidth"));
        assert!(kt(&row).warnings.iter().any(|w| w.contains('%')), "không dịch được thì phải cảnh báo");
    }

    #[test]
    fn overflowing_preformatted_box_scrolls_sideways() {
        let page = "<template>\n<div class=\"pre\"><p class=\"t\">a long line</p></div>\n</template>";
        let css = ".pre { overflow: auto } .t { white-space: pre }";
        assert!(styled(page, css).code.contains(".saolaScrollX()"));
        assert!(!styled(page, ".pre { overflow: auto }").code.contains(".saolaScrollX()"), "chữ xuống dòng được thì không cuộn");
    }

    #[test]
    fn vertical_scroller_does_not_scroll_sideways() {
        // hộp chọn tệp của lamson: thân hộp cuộn dọc, trong có nút biểu tượng bề ngang cố định và nút chữ `nowrap`
        let page = "<template>\n<div class=\"modal\"><div class=\"body\"><p>note</p><button class=\"icon\"><b>x</b></button><button class=\"small\">Restore</button></div></div>\n</template>";
        let css = |over: &str| format!(".modal {{ display: flex; flex-direction: column }} .body {{ flex: 1 1 auto; min-height: 0; {over} }} .icon {{ display: grid; width: 28px }} .small {{ white-space: nowrap }}");
        for over in ["overflow-y: auto", "overflow-x: hidden; overflow-y: auto", "overflow-y: auto; overflow-x: hidden", "overflow: hidden auto"] {
            let out = styled(page, &css(over)).code;
            assert!(out.contains("ScrollView {") && !out.contains(".saolaScrollX()"), "{over}: {out}");
            assert!(out.contains(".fixedSize(horizontal: true"), "trang thử phải có con không co được: {out}");
        }
        for over in ["overflow-x: auto", "overflow: auto"] {
            assert!(styled(page, &css(over)).code.contains(".saolaScrollX()"), "{over}");
        }
    }

    #[test]
    fn lone_chip_in_a_cell_keeps_its_box() {
        let out = styled("<template>\n<table><tr><td><span class=\"chip\">{{ 'a' }}</span></td></tr></table>\n</template>", ".chip { background-color: red; padding: 2px }").code;
        assert!(out.contains("HStack(spacing: 0) {") && out.matches(".background(").count() == 1, "{out}");
    }

    #[test]
    fn compose_paragraph_with_inline_tags_is_one_text() {
        let parts = SourceSplitter::default().split("<template>\n<div><p>A <b>bold</b> word.</p></div>\n</template>").unwrap();
        let kt = compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &["p { margin: 0 }"]).unwrap().code;
        assert!(kt.contains("buildAnnotatedString {") && kt.contains("FontWeight.Bold") && kt.contains("append(\"A \")"), "{kt}");
    }

    #[test]
    fn scroll_box_never_widens_the_page() {
        let page = "<template>\n<div class=\"code\"><span>long</span></div>\n</template>";
        let out = styled(page, ".code { display: flex; flex-direction: column; overflow: auto }").code;
        assert!(out.contains("minWidth: 0, maxWidth: .infinity"), "{out}");
    }

    #[test]
    fn vertical_scroll_boxes_on_both_platforms() {
        let page = "<template>\n<div class=\"col\"><main data-native-scroll-if=\"!false\"><p>a</p></main><div class=\"list\" data-native-scroll=\"bottom\"><p>b</p></div></div>\n</template>";
        let css = ".col { display: flex; flex-direction: column } .list { flex: 1; overflow-y: auto }";
        assert!(styled(page, css).code.contains(".saolaScrollY(when: "));
        let parts = SourceSplitter::default().split(page).unwrap();
        let kt = compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &[css]).unwrap().code;
        assert!(kt.contains(".saolaScrollY(enabled = ") && kt.contains(".saolaScrollY(bottom = true)"), "{kt}");
    }

    #[test]
    fn a_full_height_overflow_box_scrolls_inside_its_height() {
        let page = "<template>\n<div class=\"side\"><p>a</p><p>b</p></div>\n</template>";
        let both = |css: &str| {
            let parts = SourceSplitter::default().split(page).unwrap();
            (styled(page, css).code, compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &[css]).unwrap().code)
        };
        let (ios, android) = both(".side { overflow-y: auto; height: 100% }");
        assert!(ios.contains("ScrollView {") && ios.contains("maxHeight: .infinity"), "{ios}");
        assert!(android.contains("Modifier.fillMaxHeight().saolaScrollY(bottom = false)"), "{android}");
        // không có chiều cao định sẵn thì hộp cao theo nội dung, trang ngoài cuộn
        let (ios, android) = both(".side { overflow-y: auto }");
        assert!(!ios.contains("ScrollView {") && !android.contains(".saolaScrollY("), "{ios}{android}");
    }

    #[test]
    fn blockified_inline_tags_stay_on_their_own_lines() {
        let page = "<template>\n<span class=\"c\"><strong>Ten</strong><small>Mo ta</small></span>\n</template>";
        assert!(styled(page, ".c { color: red }").code.contains(") + "), "còn inline thì gộp một Text");
        let out = styled(page, ".c strong, .c small { display: -webkit-box }").code;
        assert!(!out.contains(") + ") && out.contains("VStack"), "{out}");
        // hộp flex/grid tự tách con: tên tệp ở trên, trạng thái ở dưới, tên dài cắt "…" chứ không xuống dòng
        let out = styled(page, ".c { display: flex; flex-direction: column } .c strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap }").code;
        assert!(!out.contains(") + ") && out.contains("VStack(alignment: .leading, spacing: 0)") && out.contains(".lineLimit(1)"), "{out}");
        let out = styled(page, ".c { display: inline-flex; gap: 6px }").code;
        assert!(!out.contains(") + ") && out.contains("HStack(") && out.contains("spacing: 6"), "{out}");
        for tag in ["label", "h2", "td"] {
            let page = page.replace("span", tag);
            assert!(!styled(&page, ".c { display: flex; flex-direction: column }").code.contains(") + "), "<{tag}>");
        }
    }

    #[test]
    fn nowrap_without_ellipsis_never_truncates() {
        let page = "<template>\n<p class=\"a\">Chat</p><p class=\"b\">Chat</p>\n</template>";
        let out = styled(page, ".a { white-space: nowrap } .b { white-space: nowrap; overflow: hidden; text-overflow: ellipsis }").code;
        assert_eq!(out.matches(".fixedSize(horizontal: true, vertical: false)").count(), 1, "{out}");
    }

    #[test]
    fn css_grid_columns_become_lazyvgrid() {
        let page = "<template>\n<div class=\"g\"><p>a</p><p>b</p></div>\n</template>";
        let out = styled(page, ".g { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 2px }").code;
        assert!(out.contains("LazyVGrid(columns: [GridItem(.flexible(), spacing: 2, alignment: .top), GridItem(.flexible(), spacing: 2, alignment: .top), GridItem(.flexible(), spacing: 2, alignment: .top), GridItem(.flexible(), spacing: 2, alignment: .top)], alignment: .center, spacing: 2)"), "{out}");
        let out = styled(page, ".g { display: grid; grid-template-columns: 80px 1fr }").code;
        assert!(out.contains("GridItem(.fixed(80)") && out.contains("GridItem(.flexible()"), "{out}");
    }

    #[test]
    fn compose_min_width_zero_lets_flex_child_shrink() {
        let parts = SourceSplitter::default().split("<template>\n<div class=\"r\"><div class=\"m\"><p>a</p></div></div>\n</template>").unwrap();
        let css = [".r { display: flex } .m { flex: 1; min-width: 0 }"];
        let kt = compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &css).unwrap().code;
        assert!(kt.contains(".saolaFlex(1.0f, shrinks = true)"), "{kt}");
    }

    #[test]
    fn compose_nowrap_never_breaks_words() {
        let parts = SourceSplitter::default().split("<template>\n<div><span class=\"t\">a b</span></div>\n</template>").unwrap();
        let css = [".t { white-space: pre }"];
        let kt = compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &css).unwrap().code;
        assert!(kt.contains("maxLines = 1, softWrap = false"), "{kt}");
    }

    #[test]
    fn compose_grid_keeps_row_gap_when_stacked() {
        let parts = SourceSplitter::default().split("<template>\n<div class=\"g\"><p>a</p><p>b</p></div>\n</template>").unwrap();
        let css = [".g { display: grid; grid-template-columns: repeat(1, minmax(0, 1fr)); gap: 36px }"];
        let kt = compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &css).unwrap().code;
        assert!(kt.contains("Arrangement.spacedBy(36.0.dp)"), "{kt}");
    }

    #[test]
    fn css_flex_wrap_becomes_wrap_row() {
        // hàng tiêu đề màn Thiết bị: HStack không xuống dòng nên bị bóp ở màn hẹp
        let page = "<template>\n<div class=\"bar\"><h1>Thiết bị</h1><button type=\"button\">A</button></div>\n</template>";
        let out = styled(page, ".bar { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px }");
        assert!(out.code.contains("SaolaWrapRow(spacing: 12, rowSpacing: 8, alignment: .center)"), "{}", out.code);
        assert!(!out.warnings.join("|").contains("flex-wrap"), "{:?}", out.warnings);
        let plain = styled(page, ".bar { display: flex; gap: 12px }").code;
        assert!(plain.contains("HStack(") && !plain.contains("SaolaWrapRow"), "{plain}");
    }

    #[test]
    fn raw_html_echo_is_warned_not_silent() {
        let src = "<script setup lang=\"ts\">\n    @vars(html: string = '')\n</script>\n<template>\n<div>{!! html !!}</div>\n<p>{{ html }}</p>\n</template>";
        let out = swift(src).unwrap();
        assert_eq!(out.warnings.iter().filter(|w| w.contains("HTML thô")).count(), 1, "{:?}", out.warnings);
        let escaped = swift("<script setup lang=\"ts\">\n    @vars(html: string = '')\n</script>\n<template>\n<p>{{ html }}</p>\n</template>").unwrap();
        assert!(!escaped.warnings.iter().any(|w| w.contains("HTML thô")), "{:?}", escaped.warnings);
    }

    #[test]
    fn conditional_fixed_keeps_its_condition() {
        // nền hộp thoại: `fixed` chỉ khi không nhúng trong trang; bỏ điều kiện thì hộp nằm trong luồng, khuất dưới đáy màn
        let page = "@props { inline: boolean = false }\n<template>\n<div class=\"{{ inline ? 'pane' : 'backdrop' }}\"><p>a</p></div>\n</template>";
        let css = ".pane { padding: 4px } .backdrop { position: fixed; inset: 0; display: flex; justify-content: center; background: rgba(0, 0, 0, .4) }";
        let out = styled(page, css).code;
        assert!(out.contains("fillWidth: true, fillHeight: true, enabled: "), "{out}");
        assert!(out.contains("? .infinity : nil, alignment: .center)") && !out.contains("Spacer("), "{out}");
    }

    #[test]
    fn css_unsupported_things_are_warned_not_silent() {
        let w = styled(LIST, "span { position: absolute; background: url(x.png) } li:hover { color: red }").warnings.join("|");
        assert!(w.contains("position") && w.contains("background-image") && w.contains(":hover"), "{w}");
    }

    #[test]
    fn conditional_flex_alignment_is_warned_not_dropped_silently() {
        let page = "<script setup lang=\"ts\">\n    @vars(u: boolean = false)\n</script>\n<template><div class=\"msg {{ u ? 'me' : 'bot' }}\"><div class=\"body\"><p>a</p></div></div></template>";
        let css = ".me .body { display: flex; flex-direction: column; align-items: flex-end } .body { display: flex; flex-direction: column }";
        let w = styled(page, css).warnings.join("|");
        assert!(w.contains("align-items theo điều kiện"), "{w}");
    }

    #[test]
    fn selector_list_with_dynamic_ancestor_still_applies_plain_member() {
        let page = "<script setup lang=\"ts\">\n    @vars(u: boolean = false)\n</script>\n<template><div class=\"app {{ u ? 'is-conversation' : 'is-welcome' }}\"><section class=\"region\"><p>a</p></section></div></template>";
        let css = ".region { padding: 8px 24px 12px } @media (max-width: 900px) { .region, .is-welcome .region { padding: 6px 12px 10px } }";
        let code = styled(page, css).code;
        assert!(code.contains("leading: (saolaTruthy(!(u)) ? 12 : 12)"), "{code}");
    }

    #[test]
    fn computed_and_let_become_read_only_properties() {
        let out = swift("<script setup lang=\"ts\">\n    @vars(n: number = 2)\n    @computed(double: number = n * 2)\n    @let(label: string = 'x')\n</script>\n<template>\n<p>{{ double }}{{ label }}</p>\n</template>").unwrap().code;
        assert!(out.contains("var double: Double { (n * 2) }") || out.contains("var double: Double {"), "{out}");
        assert!(out.contains("var label: String { \"x\" }"), "{out}");
    }

    #[test]
    fn switch_becomes_an_if_chain_on_equality() {
        let out = swift("<script setup lang=\"ts\">\n    @vars(k: string = 'a')\n</script>\n<template>\n<div #switch=\"k\"><p #case=\"'a'\">A</p><p #case=\"'b'\">B</p><p #default>C</p></div>\n</template>").unwrap().code;
        assert!(out.contains("if saolaTruthy(") && out.contains("} else if saolaTruthy(") && out.contains("} else {"), "{out}");
    }

    #[test]
    fn counting_loop_uses_a_range_helper() {
        let out = swift("<template>\n<ul><li #for=\"i = 0; i < 3; i++\">{{ i }}</li></ul>\n</template>").unwrap().code;
        assert!(out.contains("saolaRange(0, 3)") && out.contains("let i = Double(iIndex)"), "{out}");
        let le = swift("<template>\n<ul><li #for=\"i = 1; i <= 3; i++\">{{ i }}</li></ul>\n</template>").unwrap().code;
        assert!(le.contains("inclusive: true"), "{le}");
    }

    #[test]
    fn include_calls_the_child_struct_and_children_make_it_generic() {
        let page = swift("<script setup lang=\"ts\">\n    @vars(n: number = 1)\n</script>\n<template>\n@include('components.todo-item', {item: n})\n</template>").unwrap().code;
        assert!(page.contains("ComponentsTodoItem(item: "), "{page}");
        let child = swift("<template>\n<div><span>a</span>@children</div>\n</template>").unwrap().code;
        assert!(child.contains("struct DemoScreen<Children: View>: View") && child.contains("@ViewBuilder children: () -> Children") && child.contains("self.children = children()"), "{child}");
        assert_eq!(view_struct_name("_views.nav-bar"), "ViewsNavBar");
    }

    #[test]
    fn a_wrapper_left_empty_on_this_platform_still_builds() {
        let child = swift("<template>\n<div>@children</div>\n</template>").unwrap().code;
        assert!(child.contains("@ViewBuilder children: () -> Children = { EmptyView() }"), "{child}");
    }

    #[test]
    fn a_name_swiftui_keeps_for_itself_is_reported() {
        for decl in ["@state body: string = ''", "@props { body: string = '' }", "@computed body: string = 'a'"] {
            let e = err(&format!("{decl}\n<template>\n<p>{{{{ body }}}}</p>\n</template>"));
            assert!(e.contains("`body`"), "{decl}: {e}");
        }
    }

    #[test]
    fn routes_table_comes_from_dist_runtime() {
        let json = r#"{"web":{"routes":[{"name":"web.todos","path":"/","component":"web.todo"},{"name":"web.about","path":"/about","component":"web.pages.about-us"}],
            "href":{"links":{"api.todos.index":["api","/api/todos"],"api.todos.update":["api","/api/todos/{id}"]},"primary":"http://127.0.0.1:8000"}}}"#;
        let out = routes_swift(json, "web", "x.json").unwrap();
        assert!(out.contains("static let initial = \"web.todos\""), "{out}");
        assert!(out.contains("\"api.todos.update\": (context: \"api\", path: \"/api/todos/{id}\")"), "{out}");
        assert!(out.contains("case \"web.todos\": return AnyView(SaolaPageData(route: route) { d in Todo.page(d) })") && out.contains("PagesAboutUs.page(d)"), "{out}");
        assert!(out.contains("apiURL: String = \"http://127.0.0.1:8000\""), "{out}");
        assert!(routes_swift(json, "admin", "x").unwrap_err().contains("admin"));
    }

    #[test]
    fn inline_tags_in_a_paragraph_join_into_one_text() {
        let code = swift("@props spans: any[] = []\n<template>\n<p>A <b>bold</b> word.</p>\n<span>@foreach(spans as s)<code #if=\"s.k === 'c'\">{{ s.x }}</code><span #else>{{ s.x }}</span>@endforeach</span>\n</template>").unwrap().code;
        assert!(code.contains("(Text(verbatim: \"A \") + (Text(verbatim: \"bold\")).bold() + Text(verbatim: \" word.\"))"), "{code}");
        let logo = swift("<template>\n<span class=\"horns\"><span class=\"horn\"></span><span class=\"horn\"></span></span>\n</template>").unwrap().code;
        assert!(!logo.contains("Text(verbatim"), "empty decorative spans stay boxes: {logo}");
        assert!(code.contains("saolaRows(spans).reduce(Text(verbatim: \"\"))") && !code.contains("ForEach("), "{code}");
    }

    #[test]
    fn styled_table_row_lays_cells_side_by_side() {
        let out = styled("<template>\n<table><tr class=\"r\"><td class=\"c\">a</td><td class=\"c\">b</td></tr></table>\n</template>", ".r { padding: 4px } .c { color: red }");
        assert!(out.code.contains("SaolaTableRow"), "{}", out.code);
    }

    #[test]
    fn page_builds_the_view_from_server_data() {
        let code = swift("@props title: string = 'x'\n@props rows: any[] = []\n<template>\n<p>{{ title }}</p>\n</template>").unwrap().code;
        assert!(code.contains("static func page(_ d: SaolaValue) -> Self {"), "{code}");
        assert!(code.contains("title: d.title == .null ? \"x\" : saolaText(d.title)"), "{code}");
    }

    #[test]
    fn mounted_runs_as_the_screen_task() {
        let out = swift("<script setup lang=\"ts\">\n    @state(n: number = 0)\n    async function mounted() { setN(1); }\n</script>\n<template>\n<p>x</p>\n</template>").unwrap().code;
        assert!(out.contains("        .task { _ = try? await mounted() }"), "{out}");
    }

    #[test]
    fn use_auth_unmounted_and_global_reactivity_follow_native_idioms() {
        let src = r#"<script setup lang="ts">
    @useAuth
    async function mounted() {
        await App.Auth.restore();
    }
    function unmounted() {
        App.Logger.info('bye');
    }
    async function doLogin() {
        await App.Auth.signIn('a@b.c', 'secret');
        App.Router.replace('/home');
    }
</script>
<template>
    <p>{{ __auth__.name }} — {{ App.Router.currentRoute().name }}</p>
    <button @click(doLogin())>Login</button>
</template>"#;
        let parts = SourceSplitter::default().split(src).unwrap();
        let sw = compile_swiftui(&parts, "LoginScreen", "login.sao", None).unwrap().code;
        for want in [
            "var __auth__: SaolaValue { SaolaAuth.user() }",
            "@ObservedObject private var __app = SaolaAppState.shared",
            ".task { _ = try? await mounted() }",
            ".onDisappear { unmounted() }",
            "try await SaolaAuth.restore()",
            "try await SaolaAuth.signIn(email: \"a@b.c\", password: \"secret\")",
            "SaolaRouter.replace(\"/home\")",
            "SaolaRouter.currentRouteValue()",
        ] {
            assert!(sw.contains(want), "Swift thiếu `{want}` trong:\n{sw}");
        }
        assert!(!sw.contains("$controller"), "{sw}");

        let kt = compile_compose_css(&parts, "LoginScreen", "login.sao", "dev.saola.generated", None, &[]).unwrap().code;
        for want in [
            "val __auth__: SaolaValue get() = SaolaAuth.user()",
            "LaunchedEffect(Unit) { m.mounted() }",
            "DisposableEffect(Unit) { onDispose { m.unmounted() } }",
            "SaolaAuth.restore()",
            "SaolaAuth.signIn(\"a@b.c\", \"secret\")",
            "SaolaRouter.replace(\"/home\")",
            "SaolaRouter.currentRouteValue()",
        ] {
            assert!(kt.contains(want), "Kotlin thiếu `{want}` trong:\n{kt}");
        }
    }

    #[test]
    fn app_services_and_helpers_lower_for_both_swift_and_compose() {
        let src = r#"<script setup lang="ts">
    @vars(price: number = 1234.5)
    @vars(items: any[] = [])
    async function save() {
        App.Logger.info('saving', price);
        App.Store.set('draft', price, 5);
        App.Storage.set('last', price, 60);
        App.Event.emit('saved', price);
        await App.Http.post('/api/save', { total: price });
        await App.Http.upload('/api/files', 'file', 'a.pdf', { folder: 'x' });
        const sys = await App.API.getSystemConfig();
        if (App.Auth.check()) {
            App.Router.navigate('web.done');
        }
        App.Helper.site_url('/ok');
    }
</script>
<template>
    <p>{{ trans('Welcome', { name: 'An' }) }} — {{ number_format(price, 2) }} ({{ count(items) }})</p>
    <p>{{ App.shared('flash.msg', 'none') }} / {{ App.site('theme.name') }}</p>
    <button @click(save())>Save</button>
</template>"#;
        let parts = SourceSplitter::default().split(src).unwrap();
        let sw = compile_swiftui(&parts, "ShopScreen", "shop.sao", None).unwrap().code;
        for want in [
            "SaolaHelper.call(\"trans\", [SaolaValue(\"Welcome\"), SaolaValue.object([\"name\": SaolaValue(\"An\")])])",
            "SaolaHelper.call(\"number_format\", [SaolaValue(price), SaolaValue(2)])",
            "SaolaHelper.call(\"count\", [items])",
            "SaolaApp.shared(\"flash.msg\", fallback: SaolaValue(\"none\"))",
            "SaolaApp.site(\"theme.name\")",
            "SaolaApp.logger.info([SaolaValue(\"saving\"), SaolaValue(self.price)])",
            "SaolaApp.http.upload(\"/api/files\", \"file\", \"a.pdf\", ",
            "SaolaApp.store.set(\"draft\", SaolaValue(self.price), ttl: 5)",
            "SaolaApp.storage.set(\"last\", SaolaValue(self.price), ttl: 60)",
            "SaolaApp.event.emit(\"saved\", [SaolaValue(self.price)])",
            "try await SaolaApp.http.post(\"/api/save\"",
            "try await SaolaApp.api.getSystemConfig()",
            "if SaolaAuth.check() {",
            "SaolaRouter.navigate(\"web.done\")",
            "SaolaHelper.call(\"site_url\", [SaolaValue(\"/ok\")])",
        ] {
            assert!(sw.contains(want), "Swift thiếu `{want}` trong:\n{sw}");
        }

        let kt = compile_compose_css(&parts, "ShopScreen", "shop.sao", "dev.saola.generated", None, &[]).unwrap().code;
        for want in [
            "SaolaHelper.call(\"trans\", listOf(SaolaValue(\"Welcome\"), SaolaValue.Obj(mapOf(\"name\" to SaolaValue(\"An\")))))",
            "SaolaHelper.call(\"number_format\", listOf(SaolaValue(price), SaolaValue(2.0)))",
            "SaolaHelper.call(\"count\", listOf(items))",
            "SaolaApp.shared(\"flash.msg\", SaolaValue(\"none\"))",
            "SaolaApp.site(\"theme.name\")",
            "SaolaApp.logger.info(listOf(SaolaValue(\"saving\"), SaolaValue(this.price)))",
            "SaolaApp.store.set(\"draft\", SaolaValue(this.price), 5.0)",
            "SaolaApp.storage.set(\"last\", SaolaValue(this.price), 60.0)",
            "SaolaApp.event.emit(\"saved\", listOf(SaolaValue(this.price)))",
            "SaolaApp.http.post(\"/api/save\"",
            "SaolaApp.api.getSystemConfig()",
            "if (SaolaAuth.check()) {",
            "SaolaRouter.navigate(\"web.done\")",
            "SaolaHelper.call(\"site_url\", listOf(SaolaValue(\"/ok\")))",
        ] {
            assert!(kt.contains(want), "Kotlin thiếu `{want}` trong:\n{kt}");
        }
    }

    #[test]
    fn inline_anchor_becomes_clickable_saola_link_text() {
        let src = r#"<template>
    <p>Prepare packages in <a href="{{ href('docs.show', { slug: 'build-release' }) }}">Build &amp; Release</a> or <a href="https://github.com/saolabs">GitHub</a>.</p>
</template>"#;
        let parts = SourceSplitter::default().split(src).unwrap();
        let out = compile_swiftui(&parts, "LinksScreen", "links.sao", None).unwrap();
        assert!(out.warnings.iter().all(|n| !n.contains("chưa bấm được")), "không nên cảnh báo khi <a> có href + text: {:?}", out.warnings);
        assert!(out.code.contains("saolaLinkText(\"Build & Release\", href:"), "Swift thiếu saolaLinkText trong:\n{}", out.code);
        assert!(out.code.contains("saolaLinkText(\"GitHub\", href: \"https://github.com/saolabs\")"), "Swift thiếu link ngoài trong:\n{}", out.code);
    }

    #[test]
    fn inline_anchor_takes_its_colour_and_decoration_from_css() {
        let src = r#"<template>
    <p class="legal"><a href="https://a.test">Terms</a> · <a class="plain" href="https://b.test">Privacy</a></p>
</template>"#;
        let css = ".legal a { color: inherit; text-decoration: none; } .legal { color: #112233; }";
        let parts = SourceSplitter::default().split(src).unwrap();
        let out = compile_swiftui_css(&parts, "LegalScreen", "legal.sao", None, &[css]).unwrap();
        assert!(out.code.contains("saolaLinkText(\"Terms\", href: \"https://a.test\", color: Color.sao("), "màu của <a> phải theo CSS:\n{}", out.code);
        assert!(out.code.contains(", underline: false)"), "text-decoration: none phải bỏ gạch chân:\n{}", out.code);
        // CSS silent about the link: the platform's own look stays
        let plain = compile_swiftui_css(&parts, "LegalScreen", "legal.sao", None, &[".legal { color: #112233; }"]).unwrap();
        assert!(plain.code.contains("saolaLinkText(\"Terms\", href: \"https://a.test\")"), "{}", plain.code);
    }

    #[test]
    fn an_anchor_holding_inline_tags_is_still_a_link() {
        let src = r#"<template>
    <p class="note">AI may be wrong. <a href="https://a.test"><u>Privacy</u> <b>policy</b></a></p>
</template>"#;
        let parts = SourceSplitter::default().split(src).unwrap();
        let out = compile_swiftui_css(&parts, "NoteScreen", "note.sao", None, &["a { color: inherit; text-decoration: none; } .note { color: #112233; }"]).unwrap();
        assert!(out.code.contains("(saolaLinkText(\"Privacy\", href: \"https://a.test\", color: Color.sao(17, 34, 51), underline: false)).underline()"), "{}", out.code);
        assert!(out.code.contains("(saolaLinkText(\"policy\", href: \"https://a.test\", color: Color.sao(17, 34, 51), underline: false)).bold()"), "{}", out.code);
        assert!(!out.code.contains("accentColor") && !out.warnings.iter().any(|n| n.contains("chưa bấm được")), "{:?}\n{}", out.warnings, out.code);
    }

    #[test]
    fn max_height_box_aligns_top_leading_instead_of_clipping_top() {
        let src = r#"<template>
    <aside class="side"><p>Top item</p></aside>
</template>"#;
        let css = ".side { width: 260px; max-height: 400px; overflow: auto; }";
        let parts = SourceSplitter::default().split(src).unwrap();
        let out = compile_swiftui_css(&parts, "SideScreen", "side.sao", None, &[css]).unwrap();
        assert!(out.code.contains("alignment: .topLeading"), "max-height phải căn .topLeading để không cắt phần đầu:\n{}", out.code);
    }
}
