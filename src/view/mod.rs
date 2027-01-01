//! IR view: cây view của một tệp `.sao` (phần tử, text, echo, rẽ nhánh…) và emitter `js`.
//! Xem `docs/SAOLA_IR_SPEC_2026-12-02.md` §6 và §16.
//!
//! LÁT CẮT ĐẦU: phần tử HTML (kể cả void), text, `{{ }}`/`{!! !!}`, `class` tĩnh, `@event(…)`,
//! `@if/@elseif/@else/@endif`. Mọi thứ ngoài tập này trả `ViewError::Unsupported` (không bao giờ
//! biên dịch sai trong im lặng).
//!
//! Khoảng trắng đang theo quy tắc THEO DÒNG của compiler PHP (dòng nội dung → nguyên dòng + `\n`; dòng
//! directive → chỉ thụt lề; dòng trống → `\n`). Quy tắc đó sinh ra để khớp khoảng trắng của Blade lúc SSR;
//! khi SSR chuyển sang sidecar Node cần cân nhắc lại chính sách này (§16).

mod ast;
mod computed_reads;
mod condense;
mod css;
mod emit_js;
mod emit_jinja;
mod fonts;
mod handler;
mod html;
mod imports;
pub use imports::lint as component_lint;
pub mod uilib;

/// Số nguyên in không có phần thập phân (`18` thay vì `18.0`) cho literal sinh từ giá trị tĩnh.
pub(crate) fn uilib_num(n: f64) -> String {
    if n.fract() == 0.0 { format!("{}", n as i64) } else { format!("{n}") }
}
mod memo;
mod jinja;
pub mod layout;
pub mod native_build;
pub mod style;
pub mod desktop;
pub mod swift;
pub mod swift_style;
pub mod ts;
pub mod jsmod;
mod parser;
mod scoped;
mod script;
mod shell;
pub mod decl_lint;
pub mod script_lint;
pub mod url_lint;

pub use ast::*;
pub use condense::{condense, CondenseReport};
pub use css::CssFacts;
pub use html::to_html;
pub use emit_js::{extends_lines, layout_expr, prerender_static_body, render_body, render_body_with};
pub use script::{parse_scripts, ScriptData, ScriptFragments};
pub use shell::{Decl, FileNames, VarDecl, ViewFormat};
use shell::state_junk_words;
pub use parser::{parse_view, ViewError};

use crate::preprocessor::{SymbolCollector, SymbolTable};
use crate::source::SourceParts;
use crate::support::blade_comment;

/// Từ các phần đã tách của một tệp `.sao` tới thân `render()`. Nơi DUY NHẤT quyết định tệp có nằm trong
/// phạm vi lát cắt hay không: thứ gì làm đổi đầu ra của PHP mà emitter chưa tái hiện thì phải bị từ chối ở đây
/// (cổng `view-render` đã bắt được ba trường hợp biên dịch sai trong im lặng trước khi có bước này).
pub fn compile_render(parts: &SourceParts, asset_prefix: &str) -> Result<String, ViewError> {
    compile_render_with(parts, asset_prefix, Whitespace::Php)
}

/// Như `compile_render_with` nhưng giữ hành vi cũ của PHP cho tham số descriptor dạng truy cập (chỉ để đo độ khớp với PHP).
pub fn compile_render_legacy(parts: &SourceParts, asset_prefix: &str, ws: Whitespace) -> Result<String, ViewError> {
    compile_render_opts(parts, asset_prefix, ws, true)
}

/// Chính sách khoảng trắng của đầu ra.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Whitespace {
    /// Theo quy tắc theo dòng của PHP (khớp từng byte với oracle).
    Php,
    /// Chuẩn hoá kiểu HTML (`condense.rs`) có tính tới CSS của dự án: bỏ nút text trình duyệt không hiển thị.
    Html(CssFacts),
}

pub fn compile_render_with(parts: &SourceParts, asset_prefix: &str, ws: Whitespace) -> Result<String, ViewError> {
    compile_render_opts(parts, asset_prefix, ws, false)
}

/// Kết quả biên dịch một view: thân `render()`, ba mảnh từ `<script setup>` và siêu dữ liệu cấu hình.
#[derive(Debug, PartialEq, Eq)]
pub struct ViewOutput {
    pub render: String,
    pub script: ScriptFragments,
    pub meta: ViewMeta,
}

/// Cấu hình của view (phần PHP ghép vào `__VIEW_CONFIG__` và `setup({…})`) cùng hàm `prerender()`.
#[derive(Debug, PartialEq, Eq)]
pub struct ViewMeta {
    pub has_await: bool,
    pub has_prerender: bool,
    /// Văn bản hàm `prerender`, từ `function() {` tới `}`; thụt lề do khung tệp quyết định nên không so ở đây.
    pub prerender: String,
    pub has_super_view: bool,
    /// Giá trị của `superView:` trong `setup({…})` (`null` khi không kế thừa).
    pub super_view: String,
    pub uses_vars: bool,
    /// Section/block theo thứ tự nguồn, đã gộp trùng tên (`TemplateAnalyzer::analyzeSectionsInfo`).
    pub sections: Vec<SectionInfo>,
    /// Có ít nhất một `@block`/`@section` (kể cả trùng tên).
    pub has_sections: bool,
    pub render_long_sections: Vec<String>,
    pub prerender_sections: Vec<String>,
    /// Giá trị `@cache(...)` (`true`, `false` hoặc `{ ttl: N }`), in nguyên văn thành `cache:` cuối cấu hình.
    pub cache: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionInfo {
    pub name: String,
    /// `long`: nội dung HTML (block, section nhiều dòng); `short`: giá trị chuỗi.
    pub long: bool,
    /// Có dùng biến `@vars`/state (khớp theo từ, sau khi bỏ chuỗi nháy).
    pub use_vars: bool,
    /// `use_vars` và view có `@await`: client hiện khung chờ cho section này.
    pub preloader: bool,
}

impl ViewMeta {
    /// Các dòng của `__VIEW_CONFIG__` như PHP in ra, đã bỏ thụt lề (dùng so với PHP).
    pub fn config_lines(&self) -> Vec<String> {
        let b = |v: bool| if v { "true" } else { "false" };
        let list = |v: &[String]| format!("[{}]", v.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(","));
        let mut out = vec![format!("hasSuperView: {},", b(self.has_super_view)), "viewType: 'view',".into()];
        if self.sections.is_empty() {
            out.push("sections: {},".into());
        } else {
            out.push("sections: {".into());
            for (i, s) in self.sections.iter().enumerate() {
                out.push(format!("\"{}\":{{", s.name));
                out.push(format!("\"type\":\"{}\",", if s.long { "long" } else { "short" }));
                out.push(format!("\"preloader\":{},", b(s.preloader)));
                out.push(format!("\"useVars\":{},", b(s.use_vars)));
                out.push("\"script\":{}".into());
                out.push(if i + 1 < self.sections.len() { "},".into() } else { "}".into() });
            }
            out.push("},".into());
        }
        out.extend([
            "wrapperConfig: { enable: false, tag: null, subscribe: true, attributes: {} },".to_string(),
            format!("hasAwaitData: {},", b(self.has_await)),
            "hasFetchData: false,".into(),
            format!("usesVars: {},", b(self.uses_vars)),
            format!("hasSections: {},", b(self.has_sections)),
            format!("hasSectionPreload: {},", b(self.sections.iter().any(|s| s.preloader))),
            format!("hasPrerender: {},", b(self.has_prerender)),
            format!("renderLongSections: {},", list(&self.render_long_sections)),
            "renderSections: [],".into(),
            format!("prerenderSections: {}{}", list(&self.prerender_sections), if self.cache.is_some() { "," } else { "" }),
        ]);
        if let Some(c) = &self.cache {
            out.push(format!("cache: {c}"));
        }
        out
    }
}

/// Trong chuỗi cũ của PHP khoá của dữ liệu `@include(đường_dẫn, {khoá: giá_trị})` được đặt trong nháy (`{"tab": …}`), nên không khớp tên biến;
/// bỏ tên khoá trần để quét `useVars` giống vậy.
fn quote_include_keys(src: &str) -> String {
    let head = crate::rx!(r"(?-u)@include\s*\(");
    let key = crate::rx!(r"(?-u)([{,]\s*)[A-Za-z_$][\w$]*(\s*:)");
    let mut out = String::new();
    let mut at = 0;
    while let Some(m) = head.find(&src.as_bytes()[at..]) {
        let open = at + m.end() - 1;
        let (inner, close) = crate::support::extract_parens_at(src, open);
        out.push_str(&src[at..open]);
        match inner {
            Some(_) => {
                let span = &src[open..close.min(src.len())];
                out.push_str(&crate::support::php::to_string(&key.replace_all(span.as_bytes(), &b"$1$2"[..])));
                at = close.min(src.len());
            }
            None => {
                out.push_str(&src[open..]);
                at = src.len();
            }
        }
    }
    out.push_str(&src[at..]);
    out
}

/// `TemplateAnalyzer::analyzeSectionsInfo`: một mục cho mỗi tên (mục có `useVars` thay mục không có), theo thứ tự xuất hiện đầu tiên.
/// PHP quét chuỗi JS “cũ” của từng section; ở đây quét văn bản nguồn của section (bỏ chuỗi nháy), cùng quy tắc từ-nguyên.
fn section_infos(view: &View, var_names: &[String], has_await: bool) -> Vec<SectionInfo> {
    let quoted = crate::rx!(r#"(?-u)'[^']*'|"[^"]*""#);
    let mut out: Vec<SectionInfo> = Vec::new();
    for n in &view.children {
        let (name, long, src) = match n {
            Node::Block { name, src, registered: true, .. } | Node::LongSection { name, src, registered: true, .. } => (name, true, src),
            Node::Block { .. } | Node::LongSection { .. } => continue,
            Node::Section { name, src, .. } => (name, src.contains('`'), src),
            _ => continue,
        };
        // Biểu thức trong `{{ }}`, `{!! !!}` và thuộc tính `#if="…"` nằm NGOÀI nháy trong chuỗi cũ của PHP (vd `render: () => csrfToken`),
        // dù trong nguồn chúng nằm giữa cặp nháy của thuộc tính: tách ra quét như mã; phần còn lại bỏ chuỗi nháy.
        let src = &quote_include_keys(src);
        let code = crate::rx!(r#"(?-u)(?s)\{\{(.*?)\}\}|\{!!(.*?)!!\}|\s#(?:if|elseif|foreach|key|for|while)="([^"]*)""#);
        let mut exprs: Vec<u8> = Vec::new();
        for c in code.captures_iter(src.as_bytes()) {
            let e = c.get(1).or_else(|| c.get(2)).or_else(|| c.get(3)).map(|m| m.as_bytes()).unwrap_or_default();
            exprs.push(b'\n');
            exprs.extend(quoted.replace_all(e, &b""[..]).iter());
        }
        let rest = code.replace_all(src.as_bytes(), &b" "[..]).into_owned();
        let mut stripped = quoted.replace_all(&rest, &b""[..]).into_owned();
        stripped.extend(exprs);
        let use_vars = var_names.iter().any(|v| {
            let q = regex::escape(v.trim_start_matches('$'));
            regex::bytes::Regex::new(&format!(r"(?-u)\b{q}\b")).expect("regex hợp lệ").is_match(&stripped)
        });
        let info = SectionInfo { name: name.clone(), long, use_vars, preloader: use_vars && has_await };
        match out.iter_mut().find(|s| &s.name == name) {
            None => out.push(info),
            Some(prev) if info.use_vars && !prev.use_vars => *prev = info,
            Some(_) => {}
        }
    }
    out
}

/// `MainCompiler::calculatePrerenderNeed`: view có `@await` chỉ cần `prerender()` khi template DÙNG một biến `@vars/@props` (khớp theo từ trong
/// toàn bộ mã, kể cả chữ thường trong văn xuôi), hoặc khai báo state/let/const nhắc tới tên đó, hoặc một section dùng biến.
/// Không dùng biến nào thì không có gì để “chờ dữ liệu”, nên `prerender()` trả `null`.
fn needs_prerender(has_await: bool, table: &SymbolTable, template: &str, declarations: &[String], section_uses_vars: bool) -> bool {
    use crate::preprocessor::SymbolType;
    if !has_await {
        return false;
    }
    let names: Vec<&String> = table.root_entries().filter(|(_, s)| s.ty == SymbolType::Var).map(|(n, _)| n).collect();
    let decl_re = crate::rx!(r"(?-u)(?i)@(?:vars|useState|state|states|let|const|props|computed)\s*\([^)]*\)");
    let scan = decl_re.replace_all(template.as_bytes(), &b""[..]).into_owned();
    let uses = names.iter().any(|n| {
        let q = regex::escape(n.trim_start_matches('$'));
        let word = regex::bytes::Regex::new(&format!(r"(?-u)\b{q}\b")).expect("regex hợp lệ");
        word.is_match(&scan) // PHP có thêm nhánh `\$tên`; thừa vì `\b` đã khớp sau dấu `$`
    });
    let state_like: Vec<&String> = declarations
        .iter()
        .filter(|d| {
            let k = d.trim_start_matches('@').split(|c: char| c == '(' || c.is_whitespace()).next().unwrap_or("");
            matches!(k, "state" | "states" | "useState" | "let" | "const")
        })
        .collect();
    let declares = names.iter().any(|n| state_like.iter().any(|d| d.contains(n.trim_start_matches('$'))));
    uses || declares || section_uses_vars
}

/// `FunctionGenerators::generatePrerenderFunction` cho view không có `@extends`/section: `null` khi không `@await`,
/// ngược lại khung “đang tải” (id luôn `pr-div-1`, port nguyên văn từ PHP).
fn prerender_function(has_prerender: bool) -> String {
    if !has_prerender {
        return "function() {\n    return null;\n}".into();
    }
    [
        "function() {",
        "            let parentElement = this.parentElement;",
        "            let parentReactive = null;",
        "            return this.wrapper((parentElement) => [",
        "                this.html('pr-div-1', 'div', parentElement, { classes: [{ type: 'static', value: 'data-preloader' }], attributes: [{ name: 'ref', value: __VIEW_ID__ }, { name: 'data-view-name', value: __VIEW_PATH__ }] }, (parentElement) => [",
        "                    this.text(this.__text ? this.__text('loading') : 'Loading...')",
        "                ])",
        "            ]);",
        "            }",
    ]
    .join("\n")
}

/// Bỏ các dòng chỉ có `@await` (cờ, không sinh nút nào) và trả cờ. `@await` trong chú thích hay giữa dòng không bị đụng.
const CHILDREN_VAR: &str = "__ONE_CHILDREN_CONTENT__";

/// Tên các `@slot('tên')`/`@hasSlot('tên')` của view (trừ `default`), theo thứ tự gặp: mỗi tên là một dữ liệu ngầm `__SLOT_tên__`.
fn slot_names(template: &str) -> Vec<String> {
    let re = crate::rx!(r#"(?-u)@(?:slot|hasSlot)\s*\(\s*(?:'(\w+)'|"(\w+)")\s*\)"#);
    let mut out: Vec<String> = Vec::new();
    for c in re.captures_iter(template.as_bytes()) {
        let n = String::from_utf8_lossy(c.get(1).or_else(|| c.get(2)).unwrap().as_bytes()).into_owned();
        if n != "default" && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// View có `@children` (nhận nội dung con từ nơi dùng), kể cả khi nó chuyển tiếp nội dung đó vào một component khác (`<Theme>@children</Theme>`).
fn contains_children(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::Children => true,
        Node::Element(e) => contains_children(&e.children),
        Node::If(b) => b.branches.iter().any(|(_, c)| contains_children(c)),
        Node::Foreach(f) => contains_children(&f.children),
        Node::Include(i) => contains_children(&i.children),
        Node::Block { children, .. } | Node::LongSection { children, .. } => contains_children(children),
        _ => false,
    })
}

fn strip_await(blade: &str) -> (String, bool) {
    let mut found = false;
    let kept: Vec<&str> = blade
        .split('\n')
        .filter(|l| {
            let is = l.trim() == "@await";
            found |= is;
            !is
        })
        .collect();
    (kept.join("\n"), found)
}

/// `@cache(...)` do bộ tách đặt ở đầu blade: bóc ra làm cấu hình (PHP `parseCache`: chỉ nhận `true`, `false`, `{ ttl: <số> }`).
/// `@viewtype('page')` / `@viewtype 'page'` / `@viewtype PAGE`: chỉ là gợi ý cho người và agent (loại view do cách dùng quyết định:
/// được `@extends` là layout, handler gọi thẳng là page, `@include`/thẻ là component, mặc định component), nên chỉ kiểm giá trị rồi bỏ dòng.
fn strip_viewtype(blade: &str) -> Result<String, ViewError> {
    const KINDS: [&str; 5] = ["page", "layout", "component", "view", "template"];
    const CONST_KINDS: [&str; 5] = ["PAGE", "LAYOUT", "COMPONENT", "VIEW", "TEMPLATE"];
    let mut kept = Vec::new();
    for l in blade.split('\n') {
        let t = l.trim();
        let tb = t.as_bytes();
        let is_dir = tb.len() > 9 && tb[..9].eq_ignore_ascii_case(b"@viewtype") && !tb[9].is_ascii_alphanumeric() && tb[9] != b'_';
        if !is_dir {
            kept.push(l);
            continue;
        }
        let rest = t[9..].trim(); // an toàn: 9 byte đầu là ASCII "@viewtype"
        let inner = rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')).unwrap_or(rest).trim();
        let is_quoted = (inner.starts_with('\'') && inner.ends_with('\'') && inner.len() >= 2)
            || (inner.starts_with('"') && inner.ends_with('"') && inner.len() >= 2);
        let ok = if is_quoted {
            let v = inner[1..inner.len() - 1].trim().to_ascii_lowercase();
            KINDS.contains(&v.as_str())
        } else {
            CONST_KINDS.contains(&inner)
        };
        if !ok {
            return Err(ViewError::Structure(format!(
                "@viewtype chỉ nhận chuỗi ('page', 'layout', 'component') hoặc hằng in hoa (PAGE, LAYOUT, COMPONENT), nhận được: {rest}"
            )));
        }
    }
    Ok(kept.join("\n"))
}

fn strip_cache(blade: &str) -> Result<(String, Option<String>), ViewError> {
    let mut cache = None;
    let mut kept = Vec::new();
    for l in blade.split('\n') {
        let t = l.trim();
        if let Some(inner) = t.strip_prefix("@cache").map(str::trim_start).and_then(|r| r.strip_prefix('(')).and_then(|r| r.strip_suffix(')')) {
            let v = inner.trim();
            let ok = matches!(v, "true" | "false") || crate::rx!(r"(?-u)\A\{\s*ttl\s*:\s*\d+\s*\}\z").is_match(v.as_bytes());
            if !ok {
                return Err(ViewError::Structure(format!("@cache chỉ nhận true, false hoặc {{ ttl: <số mili giây> }}, nhận được: {v}")));
            }
            cache.get_or_insert_with(|| v.to_string());
            continue;
        }
        kept.push(l);
    }
    Ok((kept.join("\n"), cache))
}

/// Như `compile_render` nhưng trả cả các mảnh script (import, thân constructor, `setUserDefinedConfig`) và cấu hình.
pub fn compile_view(parts: &SourceParts, asset_prefix: &str, ws: Whitespace, legacy_access_params: bool) -> Result<ViewOutput, ViewError> {
    let c = compile_all(parts, asset_prefix, ws, legacy_access_params)?;
    // PHP chọn hàm đưa vào `setUserDefinedConfig` bằng cách soi render + prerender (+ cấu hình setup)
    let script = c.script.fragments(&format!("{}\n{}", c.render, c.meta.prerender));
    Ok(ViewOutput { render: c.render, script, meta: c.meta })
}

/// Tệp JS đầy đủ của view (khung + khai báo + `render()`); xem `shell.rs` về phạm vi.
pub fn compile_file(parts: &SourceParts, asset_prefix: &str, ws: Whitespace, legacy_access_params: bool, names: &FileNames) -> Result<String, ViewError> {
    if parts.wrapper_type.as_deref().is_some_and(|t| !t.eq_ignore_ascii_case("template")) {
        return Err(ViewError::Unsupported("khung tệp: thẻ bọc <blade>/wrapper".into()));
    }
    let parts = &*with_imports(with_auth(parts)?)?;
    let ts = is_ts(parts);
    let c = compile_all(parts, asset_prefix, ws, legacy_access_params)?;
    // giá trị khai báo đi qua cùng bộ hạ biểu thức như `render()` (ngữ cảnh không phải handler)
    let lower_src = |src: &str| -> Result<String, ViewError> {
        let e = crate::expr::parse_expr(src.trim()).map_err(|error| ViewError::Expr { source: src.to_string(), error })?;
        let no_methods = std::collections::HashSet::new();
        let cx = crate::expr::LowerCtx { symbols: &c.table, user_methods: &no_methods, event: false, asset_prefix };
        // PHP dịch object literal trong giá trị khai báo thành JSON: khoá có nháy kép
        Ok(crate::expr::print_with_json_keys(&quote_object_keys(crate::expr::lower(&e, &cx))))
    };
    let mut decls = shell::parse_decls(&parts.declarations, &lower_src, &|n| c.table.get(n).map(|s| s.reads.clone()).unwrap_or_default())?;
    let implicit = c.has_children.then(|| CHILDREN_VAR.to_string()).into_iter().chain(c.slots.iter().map(|s| parser::slot_var(s)));
    for name in implicit {
        let child = VarDecl { name, ty: None, default: Some("''".into()) };
        match decls.iter_mut().rev().find_map(|d| if let Decl::Data(v) = d { Some(v) } else { None }) {
            Some(group) => group.push(child),
            None => decls.push(Decl::Data(vec![child])),
        }
    }
    let script = c.script.fragments(&format!("{}\n{}", c.render, c.meta.prerender));
    let out = shell::compose(names, &decls, &c.meta, &script, &c.render, ts, &c.script.scripts, &c.script.styles);
    reject_imported_calls(&out)?; // giá trị khai báo: `@computed x = f(vm)`
    Ok(out)
}

/// Template hay khai báo gọi hàm lấy từ `import`: biểu thức chỉ thấy hàm của script và `App.Helper`, nên mã sinh ra sẽ gọi một helper
/// không tồn tại và view dừng giữa chừng lúc chạy; `@click(f())` thì client tìm method `f` của view, không thấy và bỏ qua.
/// Lời gọi nằm sâu trong handler (`@click(client()?.save(f(x)))`) là mã JS thường nên vẫn chạy.
fn reject_imported_calls(js: &str) -> Result<(), ViewError> {
    let names: std::collections::BTreeSet<&str> = js
        .split(crate::expr::lower_js::IMPORTED_CALL)
        .skip(1)
        .map(|r| &r[..r.find(|c: char| !c.is_alphanumeric() && c != '_' && c != '$').unwrap_or(r.len())])
        .collect();
    let Some(first) = names.first() else { return Ok(()) };
    let list = names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
    Err(ViewError::Structure(format!(
        "template hoặc khai báo gọi hàm import {list}; ở đó chỉ gọi được hàm của view và helper. Bọc trong một hàm của <script setup> rồi gọi hàm đó, ví dụ `function tênKhác(…) {{ return {first}(…); }}`"
    )))
}

fn compile_render_opts(parts: &SourceParts, asset_prefix: &str, ws: Whitespace, legacy_access_params: bool) -> Result<String, ViewError> {
    compile_all(parts, asset_prefix, ws, legacy_access_params).map(|c| c.render)
}

struct Compiled {
    /// bảng ký hiệu đã dựng (state/setter/computed/biến dữ liệu), dùng để dịch giá trị khai báo cho khung tệp
    table: SymbolTable,
    render: String,
    script: ScriptData,
    meta: ViewMeta,
    /// view có `@children`: PHP khai thêm biến dữ liệu ngầm `__ONE_CHILDREN_CONTENT__` (kiểu any, mặc định `''`)
    has_children: bool,
    /// `@slot('tên')`/`@hasSlot('tên')`: mỗi tên một dữ liệu ngầm `__SLOT_tên__` (mặc định `''`)
    slots: Vec<String>,
}

/// `<link rel="stylesheet" href="…">` tĩnh nằm trong `<template>` (kể cả trong `@if`) là tài nguyên của view: đưa lên cấu hình `styles`/`resources`
/// như `<link>` đứng ngoài template, và bỏ khỏi `render()`. Link có `{{`/`@` trong thuộc tính thì giữ nguyên (sẽ bị từ chối ở bước sau).
fn hoist_stylesheet_links(parts: std::borrow::Cow<'_, SourceParts>) -> std::borrow::Cow<'_, SourceParts> {
    let re = crate::rx!(r#"(?-u)(?i)<link\b[^>{}@]*\brel\s*=\s*["']?stylesheet["']?[^>{}@]*>"#);
    if !re.is_match(parts.blade.as_bytes()) {
        return parts;
    }
    let mut p = parts.into_owned();
    let mut found = String::new();
    for m in re.find_iter(p.blade.as_bytes()) {
        found.push('\n');
        found.push_str(&p.blade[m.start()..m.end()]);
    }
    p.blade = String::from_utf8_lossy(&re.replace_all(p.blade.as_bytes(), &b""[..])).into_owned();
    p.blade_with_ssr = String::from_utf8_lossy(&re.replace_all(p.blade_with_ssr.as_bytes(), &b""[..])).into_owned();
    p.cleaned_content.push_str(&found);
    std::borrow::Cow::Owned(p)
}

fn rx_asset_in_template() -> &'static regex::bytes::Regex {
    crate::rx!(r#"(?-u)(?i)<(?:style|script)\b|<link\b[^>]*\brel\s*=\s*["']?[^"'>]*stylesheet"#)
}

/// `@useAuth` = state ngầm `__auth__ = auth().user()` (đặt đúng chỗ khai báo) cộng một `<script setup>` đăng ký theo dõi đăng nhập đứng
/// TRƯỚC mã tác giả (PHP `TypedDeclarations` + `SaolaCompiler`). Cờ `reserved`: tên `__auth__` là của framework, khai báo khác dùng nó bị từ chối.
fn with_auth(parts: &SourceParts) -> Result<std::borrow::Cow<'_, SourceParts>, ViewError> {
    let is_auth = |d: &String| crate::rx!(r"(?-u)(?i)\A@useauth(?:[ \t]*\(\s*\))?\z").is_match(d.as_bytes());
    let count = parts.declarations.iter().filter(|d| is_auth(d)).count();
    if count == 0 {
        return Ok(std::borrow::Cow::Borrowed(parts));
    }
    if count > 1 {
        return Err(ViewError::Structure("@useAuth khai báo hai lần".into()));
    }
    if parts.declarations.iter().any(|d| !is_auth(d) && d.contains("__auth__")) {
        return Err(ViewError::Unsupported("khai báo dùng tên `__auth__` cùng @useAuth (PHP: tên dành riêng của framework)".into()));
    }
    let mut p = parts.clone();
    for d in p.declarations.iter_mut().filter(|d| is_auth(d)) {
        *d = "@state(__auth__ = auth().user())".to_string();
    }
    p.cleaned_content = format!("<script setup>\n$controller.scope.defer(App.Auth.subscribe(() => set__auth__(App.Auth.user())));\n</script>\n{}", p.cleaned_content);
    Ok(std::borrow::Cow::Owned(p))
}

/// `href('…')`, `go('…')`, `text('…')`, `trans('…')` trần trong `<script setup>` → `App.Router.href('…')`… như trong template, cho mọi đích.
/// Chạy trước `with_imports`: tên do `@import({ go } from '…')` đưa vào còn nằm trong khai báo.
fn with_shortcuts(parts: std::borrow::Cow<'_, SourceParts>) -> Result<std::borrow::Cow<'_, SourceParts>, ViewError> {
    // `<script>` không đọc được: bước biên dịch chính báo lỗi
    let Ok(data) = parse_scripts(&parts.cleaned_content) else { return Ok(parts) };
    let script = data.setup_content.join("\n\n");
    let mut names: std::collections::HashSet<&str> = crate::expr::shortcuts::names().filter(|n| computed_reads::mentions(&script, n)).collect();
    if names.is_empty() {
        return Ok(parts);
    }
    let table = build_table(&parts)?;
    let mut own: Vec<String> = jsmod::script_shape(&script).map(|s| s.names.into_iter().map(|(n, _)| n).collect()).unwrap_or_default();
    own.extend(script::imported_names(&script));
    own.extend(parts.declarations.iter().filter_map(|d| imports::js_import_decl(d)).flat_map(|(line, _)| script::imported_names(&line)));
    names.retain(|n| table.get(n).is_none() && !own.iter().any(|o| o == n));
    let mut content = parts.cleaned_content.clone();
    for block in &data.setup_content {
        let new = computed_reads::calls(block, &names)?;
        if new != *block {
            content = content.replacen(block.as_str(), &new, 1);
        }
    }
    if content == parts.cleaned_content {
        return Ok(parts);
    }
    let mut p = parts.into_owned();
    p.cleaned_content = content;
    Ok(std::borrow::Cow::Owned(p))
}

/// `@import(…)` ra khỏi khai báo; thẻ component trong template (và bản SSR) thành `@include`/`@importInclude`.
fn with_imports(parts: std::borrow::Cow<'_, SourceParts>) -> Result<std::borrow::Cow<'_, SourceParts>, ViewError> {
    // `@import(… from '…')` là import JS/TS: thành dòng `import` thật trong một `<script setup>` đặt đầu tệp (như `with_auth`)
    let (js, views): (Vec<String>, Vec<String>) = parts.declarations.iter().cloned().partition(|d| imports::js_import_decl(d).is_some());
    let (imports, rest) = imports::Imports::collect(&views)?;
    if js.is_empty() && imports.0.is_empty() && rest.len() == parts.declarations.len() {
        return Ok(parts);
    }
    let mut p = parts.into_owned();
    if !js.is_empty() {
        let lines: Vec<String> = js.iter().filter_map(|d| imports::js_import_decl(d).map(|(l, _)| l)).collect();
        p.cleaned_content = format!("<script setup>\n{}\n</script>\n{}", lines.join("\n"), p.cleaned_content);
    }
    p.declarations = rest;
    p.blade = imports.resolve(&p.blade)?;
    p.blade_with_ssr = imports.resolve(&p.blade_with_ssr)?;
    Ok(std::borrow::Cow::Owned(p))
}

/// Bảng ký hiệu của view: state/setter (kể cả `useState` đặt tên tuỳ ý), biến dữ liệu, computed. Dùng chung cho đích JS và SSR.
fn build_table(parts: &SourceParts) -> Result<SymbolTable, ViewError> {
    let full = [parts.declarations.join("\n"), parts.blade.clone(), parts.blade_with_ssr.clone()].join("\n");
    let mut table: SymbolTable = SymbolCollector::default().collect(&full).clone();
    // `[a, b] = useState(…)`: a là state, b là setter của a, tên do người dùng đặt. Bộ phân loại của PHP (và `SymbolCollector`, bản
    // port trung thực) chỉ nhận setter đặt theo `^set[A-Z]`, còn lại coi là state và viết lại lời gọi `b(x)` thành `setB(x)` (hàm không tồn tại).
    for d in &parts.declarations {
        if let Some((state, setter)) = usestate_pair(d)? {
            let mut st = crate::preprocessor::Symbol::new(crate::preprocessor::SymbolType::State, if d.starts_with("@let") { "@let" } else { "@const" });
            st.pattern = Some("destructured".into());
            table.add(&state, st);
            let mut se = crate::preprocessor::Symbol::new(crate::preprocessor::SymbolType::Setter, if d.starts_with("@let") { "@let" } else { "@const" });
            se.state_of = Some(state.clone());
            se.pattern = Some("destructured".into());
            table.add(&setter, se);
        }
    }
    // `@vars/@props` là biến nhận từ object dữ liệu truyền vào, CÓ KIỂU HAY KHÔNG đều như nhau: không phải state, không có setter.
    // (PHP: `TypedDeclarations` biến dạng có kiểu thành state kèm setter — không nhất quán với dạng không kiểu; không sao chép.)
    for name in typed_var_names(&parts.declarations)? {
        table.add(&name, crate::preprocessor::Symbol::new(crate::preprocessor::SymbolType::Var, "@vars"));
    }
    for name in computed_names(&parts.declarations)? {
        table.add(&name, crate::preprocessor::Symbol::new(crate::preprocessor::SymbolType::Computed, "@computed"));
    }
    Ok(table)
}

fn compile_all(parts: &SourceParts, asset_prefix: &str, ws: Whitespace, legacy_access_params: bool) -> Result<Compiled, ViewError> {
    let parts = &*hoist_stylesheet_links(with_imports(with_shortcuts(with_auth(parts)?)?)?);
    check_scope(parts)?;
    let mut script_data = parse_scripts(&parts.cleaned_content)?;
    let setup = script_data.setup_content.join("\n\n");
    // hàm script đọc trần `@computed` → `get$tên()` (runtime không có tên trần)
    let computed = computed_names(&parts.declarations)?;
    for c in &mut script_data.setup_content {
        *c = computed_reads::rewrite(c, &computed)?;
    }
    // `<link rel=stylesheet>`/`<style>`/`<script>` nằm TRONG `<template>`: PHP gom vào cấu hình rồi bỏ khỏi `render()`; chưa làm
    if rx_asset_in_template().is_match(&blade_comment::blank(parts.blade.as_bytes())) {
        return Err(ViewError::Unsupported("<link rel=stylesheet>/<style>/<script> nằm trong <template> (PHP gom vào cấu hình)".into()));
    }
    let mut table = build_table(parts)?;
    // Setup functions close over the view constructor, including calls in bound component props.
    let mut reads = {
        use crate::preprocessor::SymbolType::{Computed, State, Var};
        let reactive = table.root_entries().filter(|(_, s)| matches!(s.ty, State | Var | Computed)).map(|(n, _)| n.as_str()).collect();
        computed_reads::function_reads(&setup, &reactive)
    };
    for name in &script_data.setup_functions {
        if table.get(name).is_none() {
            let mut f = crate::preprocessor::Symbol::new(crate::preprocessor::SymbolType::Func, "<script setup>");
            f.reads = reads.remove(name).into_iter().flatten().collect();
            table.add(name, f);
        }
    }
    for name in script::imported_names(&script_data.setup_content.join("\n\n")) {
        if table.get(&name).is_none() {
            table.add(&name, crate::preprocessor::Symbol::new(crate::preprocessor::SymbolType::Import, "import"));
        }
    }
    let (blade, cache) = strip_cache(&strip_viewtype(&parts.blade)?)?;
    let (blade, has_await) = strip_await(&blade);
    let mut view = parse_view(&blade)?;
    let has_children = contains_children(&view.children) || blade.contains("@hasSlot('default')") || blade.contains("@slot('default')");
    if has_children {
        table.add(CHILDREN_VAR, crate::preprocessor::Symbol::new(crate::preprocessor::SymbolType::Var, "@children"));
    }
    let slots = slot_names(&blade);
    for s in &slots {
        table.add(&parser::slot_var(s), crate::preprocessor::Symbol::new(crate::preprocessor::SymbolType::Var, "@slot"));
    }
    if let Whitespace::Html(facts) = &ws {
        condense(&mut view, facts);
    }
    let ts = is_ts(parts);
    let mut var_names: Vec<String> = table
        .root_entries()
        .filter(|(_, s)| matches!(s.ty, crate::preprocessor::SymbolType::Var | crate::preprocessor::SymbolType::State | crate::preprocessor::SymbolType::Setter | crate::preprocessor::SymbolType::Computed))
        .map(|(n, _)| n.clone())
        .collect();
    var_names.extend(state_junk_words(&parts.declarations));
    var_names.sort();
    var_names.dedup();
    let sections = section_infos(&view, &var_names, has_await);
    let has_prerender = needs_prerender(has_await, &table, &blade, &parts.declarations, sections.iter().any(|s| s.use_vars));
    let has_extends = view.extends.is_some();
    // Với `@await`, section tĩnh (không dùng biến) chuyển từ `render()` sang `prerender()`: trang hiện nội dung ngay khi chờ dữ liệu.
    let pre: std::collections::HashSet<String> = if has_prerender && has_await { sections.iter().filter(|s| !s.use_vars).map(|s| s.name.clone()).collect() } else { Default::default() };
    // Tên method của view chỉ dùng cho arrow viết tay của listener `on$…` (PHP phân giải `this.view.<method>(…)` ở đó);
    // ở nhánh biểu thức → arrow nó để `go(1)` trần (đúng lúc chạy vì hàm nằm trong phạm vi constructor). Fixture view/53 khoá điều này.
    // `@section('meta:…')` phụ thuộc biến ở view độc lập `@await`: khi điều hướng SPA nó chỉ được đăng ký sau khi dữ liệu về, lúc runtime đã
    // gắn section của trang xong (view @extends thì có mountSectionsAcrossChain) — tiêu đề sẽ không đổi. Báo lỗi thay vì phát mã hỏng im lặng.
    if !has_extends && has_prerender && has_await {
        if let Some(s) = sections.iter().find(|s| s.use_vars && s.name.starts_with("meta:")) {
            return Err(ViewError::Unsupported(format!("@section('{}') dùng biến trong view @await không @extends: dùng giá trị tĩnh hoặc @extends một layout", s.name)));
        }
    }
    let render = render_body_with(&view, &table, asset_prefix, ts, legacy_access_params, script_data.method_names(), &pre, &script_data.scope_class)?;
    let prerender = if !has_prerender {
        prerender_function(false)
    } else if has_extends && !pre.is_empty() {
        let body = prerender_static_body(&view, &table, asset_prefix, ts, legacy_access_params, &pre, &script_data.scope_class)?;
        let lines: Vec<String> = body.split('\n').map(|l| if l.trim().is_empty() { String::new() } else { format!("    {l}") }).collect();
        format!("function() {{\n{}\n}}", lines.join("\n"))
    } else if let Some([a, b]) = extends_lines(&view, &table, asset_prefix, ts, &script_data.scope_class) {
        format!("function() {{\n    {a}\n    {b}\n}}")
    } else {
        let heads = emit_js::head_section_lines(&view, &table, asset_prefix, ts, &script_data.scope_class, &pre);
        let lines: String = heads.iter().map(|l| format!("            {l}\n")).collect();
        prerender_function(true).replacen("            return this.wrapper(", &format!("{lines}            return this.wrapper("), 1)
    };
    reject_imported_calls(&format!("{render}\n{prerender}"))?;
    let super_view = match view.extends.as_ref().map(|e| &e.layout) {
        None => "null".to_string(),
        Some(Layout::Literal(v)) => format!("'{v}'"),
        Some(l) => layout_expr(l),
    };
    let long = |s: &SectionInfo| s.long && !(has_prerender && has_await && !s.use_vars);
    let meta = ViewMeta {
        has_await,
        has_prerender,
        prerender,
        has_super_view: has_extends,
        super_view,
        uses_vars: table.root_entries().any(|(_, s)| s.ty == crate::preprocessor::SymbolType::Var),
        has_sections: !sections.is_empty(),
        render_long_sections: sections.iter().filter(|s| long(s)).map(|s| s.name.clone()).collect(),
        // section đi qua `prerender()` khi trang `@await` có `prerender`: tất cả (tĩnh thì vẽ sẵn, động thì hiện khung chờ)
        prerender_sections: if has_prerender { sections.iter().filter(|s| has_await || s.preloader).map(|s| s.name.clone()).collect() } else { Vec::new() },
        cache,
        sections,
    };
    Ok(Compiled { table, render, script: script_data, meta, has_children, slots })
}

/// Tên khai báo bởi `@computed(tên[: kiểu] = biểu_thức)`. Phần biểu thức (giá trị được bộ nhớ đệm trong runtime) không đi vào `render()`.
fn computed_names(declarations: &[String]) -> Result<Vec<String>, ViewError> {
    use crate::support::extract_parens;
    let mut names = Vec::new();
    for d in declarations {
        let kind = d.trim_start_matches('@').split(|c: char| c == '(' || c.is_whitespace()).next().unwrap_or("");
        if kind != "computed" {
            continue;
        }
        let inner = d.find('(').and_then(|o| extract_parens(d, o)).ok_or_else(|| ViewError::Structure(format!("khai báo `{d}` chưa đóng ngoặc")))?;
        for entry in split_decl_entries(inner.trim()) {
            let name: String = entry.trim().trim_start_matches('$').chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            if name.is_empty() || !entry.contains('=') {
                return Err(ViewError::Unsupported(format!("`@computed({entry})`: cần dạng `tên[: kiểu] = biểu_thức`")));
            }
            names.push(name);
        }
    }
    Ok(names)
}

/// Đặt khoá định danh của mọi object literal thành chuỗi (`{a: 1}` → `{"a": 1}`).
fn quote_object_keys(e: crate::expr::Expr) -> crate::expr::Expr {
    use crate::expr::{Expr, ObjectEntry, ObjectKey};
    let q = |x: Box<Expr>| Box::new(quote_object_keys(*x));
    match e {
        Expr::Object(entries) => Expr::Object(
            entries
                .into_iter()
                .map(|en| match en {
                    ObjectEntry::Pair(ObjectKey::Ident(k), v) => ObjectEntry::Pair(ObjectKey::Str(k), quote_object_keys(v)),
                    ObjectEntry::Pair(k, v) => ObjectEntry::Pair(k, quote_object_keys(v)),
                    ObjectEntry::Flag(f) => ObjectEntry::Flag(quote_object_keys(f)),
                })
                .collect(),
        ),
        Expr::Array(xs) => Expr::Array(xs.into_iter().map(quote_object_keys).collect()),
        Expr::Paren(x) => Expr::Paren(q(x)),
        Expr::Unary { op, expr } => Expr::Unary { op, expr: q(expr) },
        Expr::Binary { op, left, right } => Expr::Binary { op, left: q(left), right: q(right) },
        Expr::Logical { op, left, right } => Expr::Logical { op, left: q(left), right: q(right) },
        Expr::Ternary { cond, then, otherwise } => Expr::Ternary { cond: q(cond), then: q(then), otherwise: q(otherwise) },
        Expr::Call { callee, args, optional } => Expr::Call { callee: q(callee), args: args.into_iter().map(quote_object_keys).collect(), optional },
        Expr::Member { obj, name, optional } => Expr::Member { obj: q(obj), name, optional },
        Expr::Index { obj, key, optional } => Expr::Index { obj: q(obj), key: q(key), optional },
        other => other,
    }
}

/// Khai báo có kiểu (`@vars(a: string = 'x')`, `@states(n: number = 0)`) đưa cả đầu ra sang TypeScript;
/// dạng đối tượng `{ n: 0 }` thì không.
/// Tách theo dấu phẩy ở cấp ngoài cùng, tính cả `<…>` của kiểu generic (`Record<string, any>`) và nháy.
pub(super) fn split_decl_entries(body: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth, mut quote) = (Vec::new(), String::new(), 0i32, '\0');
    let mut prev = ' ';
    for c in body.chars() {
        if quote != '\0' {
            cur.push(c);
            if c == quote {
                quote = '\0';
            }
            prev = c;
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = c,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            // `<` mở generic chỉ khi đứng ngay sau định danh; `=>`/`>=` không làm đổi độ sâu
            '<' if prev.is_alphanumeric() || prev == '_' => depth += 1,
            '>' if depth > 0 && prev != '=' => depth -= 1,
            _ => {}
        }
        if c == ',' && depth == 0 {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
        prev = c;
    }
    out.push(cur);
    out
}

/// Tên các biến khai báo có kiểu trong `@vars/@props`: dạng `a: T [= v], b: U` hoặc dạng cũ `{ a = 1, b = '' }: { a: T; b: U }`.
/// Dạng PHP không nhận đúng (`b?: T`, phá cấu trúc) bị từ chối.
fn typed_var_names(declarations: &[String]) -> Result<Vec<String>, ViewError> {
    use crate::support::extract_parens;
    let mut names = Vec::new();
    let word = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$');
    for d in declarations {
        let kind = d.trim_start_matches('@').split(|c: char| c == '(' || c.is_whitespace()).next().unwrap_or("");
        if !matches!(kind, "vars" | "props") || !is_typescript(std::slice::from_ref(d)) {
            continue;
        }
        let inner = d.find('(').and_then(|o| extract_parens(d, o)).ok_or_else(|| ViewError::Structure(format!("khai báo `{d}` chưa đóng ngoặc")))?;
        let body = inner.trim();
        // dạng cũ: lấy các khoá của object đầu tiên
        let entries: Vec<String> = if body.starts_with('{') {
            let close = {
                let (mut depth, mut quote) = (0i32, '\0');
                let mut end = None;
                for (i, c) in body.char_indices() {
                    if quote != '\0' {
                        if c == quote {
                            quote = '\0';
                        }
                        continue;
                    }
                    match c {
                        '\'' | '"' | '`' => quote = c,
                        '{' | '[' | '(' => depth += 1,
                        '}' | ']' | ')' => {
                            depth -= 1;
                            if depth == 0 {
                                end = Some(i);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                end
            };
            let close = close.ok_or_else(|| ViewError::Structure(format!("khai báo `{d}` chưa đóng ngoặc nhọn")))?;
            split_decl_entries(&body[1..close])
        } else {
            split_decl_entries(body)
        };
        for entry in entries {
            let entry = entry.trim();
            if entry.is_empty() {
                continue;
            }
            let head = entry.split(['=', ':']).next().unwrap_or("").trim();
            if !word(head) {
                return Err(ViewError::Unsupported(format!("khai báo có kiểu `{}` (optional `?:` hoặc phá cấu trúc: PHP không nhận đúng)", entry.chars().take(40).collect::<String>())));
            }
            names.push(head.to_string());
        }
    }
    Ok(names)
}

/// `{ … }: Kiểu` hoặc `[ … ]: Kiểu`: sau cặp ngoặc đầu tiên còn có chú thích kiểu.
fn object_then_type_annotation(body: &str) -> bool {
    let b = body.as_bytes();
    let (mut depth, mut quote) = (0i32, 0u8);
    for (i, &c) in b.iter().enumerate() {
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
            continue;
        }
        match c {
            b'\'' | b'"' | b'`' => quote = c,
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => {
                depth -= 1;
                if depth == 0 {
                    return body[i + 1..].trim_start().starts_with(':');
                }
            }
            _ => {}
        }
    }
    false
}

/// Có khai báo kiểu (`@state/@vars/@props` có kiểu) → view sinh ra là TypeScript (`lang: "ts"` của lệnh `compile`).
/// Đầu ra TS: có annotation trong khai báo, hoặc có `import type` (kể cả do `@import(type {…} from '…')` sinh ra).
fn is_ts(parts: &SourceParts) -> bool {
    is_typescript(&parts.declarations) || crate::rx!(r"(?-u)(?m)^import\s+type\b").is_match(parts.cleaned_content.as_bytes())
}

pub fn is_typescript(declarations: &[String]) -> bool {
    use crate::support::{extract_parens, find_assignment, split_top_level};
    declarations.iter().any(|d| {
        let name = d.trim_start_matches('@').split(|c: char| c == '(' || c.is_whitespace()).next().unwrap_or("");
        if !matches!(name, "state" | "states" | "vars" | "props") {
            return false;
        }
        let Some(open) = d.find('(') else { return false };
        let Some(inner) = extract_parens(d, open) else { return false };
        let body = inner.trim();
        if body.starts_with('{') || body.starts_with('[') {
            // dạng cũ `@states({ a: 1 }: { a: string })`: sau cặp ngoặc đầu có `:` kiểu
            return object_then_type_annotation(body);
        }
        split_top_level(body, ",").iter().any(|part| {
            let colon = part.find(':');
            let eq = find_assignment(part);
            matches!((colon, eq), (Some(c), Some(e)) if c < e) || matches!((colon, eq), (Some(_), None))
        })
    })
}

/// Phần tử của `[a, b] = useState(…)`: phần tử đầu là state, phần tử thứ hai LUÔN là setter của nó, cả hai do người dùng đặt tên
/// (không bắt buộc quy ước `setX`). `None` nếu không phải khai báo kiểu này.
fn usestate_pair(decl: &str) -> Result<Option<(String, String)>, ViewError> {
    use crate::support::{extract_parens, find_assignment};
    let kind = decl.trim_start_matches('@').split(|c: char| c == '(' || c.is_whitespace()).next().unwrap_or("");
    if !matches!(kind, "let" | "const") {
        return Ok(None);
    }
    let inner = decl.find('(').and_then(|o| extract_parens(decl, o)).ok_or_else(|| ViewError::Structure(format!("khai báo `{decl}` chưa đóng ngoặc")))?;
    let Some(eq) = find_assignment(&inner) else { return Ok(None) };
    let (lhs, rhs) = (inner[..eq].trim(), inner[eq + 1..].trim());
    if !(lhs.starts_with('[') && rhs.contains("useState")) {
        return Ok(None);
    }
    let names: Vec<String> = lhs.trim_start_matches('[').trim_end_matches(']').split(',').map(|n| n.trim().trim_start_matches('$').to_string()).collect();
    let word = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_');
    if names.len() != 2 || !names.iter().all(|n| word(n)) {
        return Err(ViewError::Unsupported(format!("`{lhs} = useState(…)` phải có đúng hai tên: [state, setter]")));
    }
    Ok(Some((names[0].clone(), names[1].clone())))
}

fn check_scope(parts: &SourceParts) -> Result<(), ViewError> {
    let no = |what: &str| Err(ViewError::Unsupported(what.to_string()));
    for d in &parts.declarations {
        let name = d.trim_start_matches('@').split(|c: char| c == '(' || c.is_whitespace()).next().unwrap_or("");
        if !matches!(name, "state" | "states" | "useState" | "vars" | "props" | "let" | "const" | "computed" | "asset") {
            return no(&format!("khai báo @{name} (đổi cách đọc biến, vd @computed → get$x())"));
        }
        usestate_pair(d)?; // kiểm cấu trúc sớm; việc đăng ký ký hiệu làm ở `compile_render`
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SourceSplitter;

    fn compile(src: &str) -> Result<String, ViewError> {
        compile_render(&SourceSplitter::default().split(src).unwrap(), "assets/")
    }

    fn unsupported(src: &str) -> String {
        match compile(src) {
            Err(ViewError::Unsupported(s)) => s,
            other => panic!("cần Unsupported, được {other:?}"),
        }
    }

    #[test]
    fn hash_if_chain_ending_mid_line_adds_no_space() {
        let view = "@props(k: string = 'b')\n<template>\n<p>A <b #if=\"k === 'b'\">x</b><i #else>y</i>.</p>\n</template>";
        let ssr = compile_ssr(&SourceSplitter::default().split(view).unwrap(), Whitespace::Php).unwrap();
        let mut env = minijinja::Environment::new();
        env.add_template("v", &ssr).unwrap();
        let html = env.get_template("v").unwrap().render(minijinja::context! { __VIEW_ID__ => "v" }).unwrap();
        // as a browser shows it: tags out, whitespace runs collapsed
        let text = regex::Regex::new(r"<[^>]*>").unwrap().replace_all(&html, "");
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(text, "A x.", "{html}");
    }

    /// Trang mở ra đã có chữ trong ô, không đợi client; mật khẩu thì không bao giờ nằm trong HTML.
    #[test]
    fn bound_input_has_its_text_in_server_html_except_secrets() {
        let src = "@props { a: string = 'x\"y', kind: string = 'password' }\n@state on: boolean = true\n<template>\n<input name=\"t\" @bind(a)><input name=\"p\" type=\"password\" @bind(a)><input name=\"d\" type=\"{{ kind }}\" @bind(a)><input name=\"c\" type=\"checkbox\" @bind(on)>\n</template>";
        let code = compile_ssr(&SourceSplitter::default().split(src).unwrap(), Whitespace::Php).unwrap();
        let mut env = minijinja::Environment::new();
        env.add_template("v.html", &code).unwrap();
        let t = env.get_template("v.html").unwrap();
        let html = |kind: &str| t.render(minijinja::context! { __VIEW_ID__ => "v", kind => kind }).unwrap();
        let secret = html("password");
        assert_eq!(secret.matches("value=").count(), 1, "{secret}");
        assert!(secret.contains("name=\"t\" value=\"x&quot;y\"") || secret.contains("name=\"t\" value=\"x&#34;y\""), "{secret}");
        assert_eq!(html("email").matches("value=").count(), 2, "{}", html("email"));
        // tên chưa khai báo: ô trống, không làm hỏng cả trang
        let ssr = compile_ssr(&SourceSplitter::default().split("<template>\n<input @bind(missing)>\n</template>").unwrap(), Whitespace::Php).unwrap();
        let mut strict = minijinja::Environment::new();
        strict.set_undefined_behavior(minijinja::UndefinedBehavior::Strict);
        let out = strict.render_str(&ssr, minijinja::context! { __VIEW_ID__ => "v" }).unwrap();
        assert!(!out.contains("value="), "{out}");
    }

    #[test]
    fn prop_named_like_jinja_global_falls_back_when_absent() {
        // laravel-rust có hàm toàn cục `error()`: prop `error` vắng mặt từng in ra chính hàm đó
        let view = "@props(error: string = '', count: number = 2, old: any)\n<template>\n<p>[{{ error }}|{{ count }}|{{ old }}]</p>\n</template>";
        let ssr = compile_ssr(&SourceSplitter::default().split(view).unwrap(), Whitespace::Php).unwrap();
        let mut env = minijinja::Environment::new();
        env.add_function("error", |_: &str| String::from("lỗi"));
        env.add_function("count", |_: minijinja::Value| 0);
        env.add_function("old", |_: &str| String::from("cũ"));
        env.add_function("truthy", |v: minijinja::Value| v.is_true());
        env.add_template("v", &ssr).unwrap();
        let t = env.get_template("v").unwrap();
        let strip = |s: String| s.split("<!--").map(|p| p.split_once("-->").map_or(p, |(_, r)| r)).collect::<String>();
        let out = strip(t.render(minijinja::context! { __VIEW_ID__ => "v" }).unwrap());
        assert!(out.contains("[|2|]"), "{out}");
        let out = strip(t.render(minijinja::context! { __VIEW_ID__ => "v", error => "Sai", count => 5, old => vec![1] }).unwrap());
        assert!(out.contains("[Sai|5|[1]]"), "{out}");
    }

    #[test]
    fn named_slots_fill_and_render_on_web() {
        // nơi dùng: `#slot` trên phần tử HTML và trên `<template>`, cùng nội dung mặc định
        let page = "@use('cards.card' as Card)\n<template>\n<Card>\n<h2 #slot=\"header\">Tiêu đề</h2>\nThân\n<template #slot=\"footer\"><a>1</a><a>2</a></template>\n</Card>\n</template>";
        let js = compile(page).unwrap();
        assert!(js.contains("__ONE_CHILDREN_CONTENT__: (parentElement) => [") && js.contains("__SLOT_header__: (parentElement) => [") && js.contains("__SLOT_footer__: (parentElement) => ["), "{js}");
        let ssr = compile_ssr(&SourceSplitter::default().split(page).unwrap(), Whitespace::Php).unwrap();
        assert!(ssr.contains("__SLOT_header__=") && ssr.contains("__SLOT_footer__=") && ssr.contains("__ONE_CHILDREN_CONTENT__="), "{ssr}");
        // component: `@slot` + `@hasSlot`
        let card = "<template>\n<div>@if(@hasSlot('header'))<header>@slot('header')</header>@endif<main>@children</main><footer>@slot(\"footer\")</footer></div>\n</template>";
        let js = compile(card).unwrap();
        assert!(js.contains("if (__SLOT_header__)") && js.contains("this.__children(__SLOT_header__, parentElement)") && js.contains("this.__children(__SLOT_footer__, parentElement)"), "{js}");
        let ssr = compile_ssr(&SourceSplitter::default().split(card).unwrap(), Whitespace::Php).unwrap();
        assert!(ssr.contains("{% if truthy(__SLOT_header__) %}") && ssr.contains("{{ __SLOT_footer__ | default('') | safe }}"), "{ssr}");
        // `#slot` ngoài thẻ component là lỗi, không lặng lẽ bỏ
        assert!(compile("<template>\n<div><p #slot=\"x\">a</p></div>\n</template>").is_err());
    }

    #[test]
    fn library_component_content_has_no_trailing_break() {
        // `<Em>nghiêng</Em>.`: dòng mới do tiền xử lý chèn trước `@endImportInclude` không được thành dấu cách trong <em>
        crate::view::uilib::test_library();
        let page = "@use saolaui::Em\n<template>\n<p>và <Em>nghiêng</Em>.</p>\n</template>";
        let js = compile(page).unwrap();
        assert!(js.contains("this.text('nghiêng')\n") && !js.contains("this.text('nghiêng'),"), "{js}");
        let ssr = compile_ssr(&SourceSplitter::default().split(page).unwrap(), Whitespace::Php).unwrap();
        assert!(ssr.contains("%}nghiêng{% endset %}"), "{ssr}");
        // view của thư viện: không thêm dòng mới sau phần tử gốc; view dự án vẫn như PHP
        let em = "<template><em class=\"sui-em\">@children</em></template>";
        let split = |t: &str| SourceSplitter::default().split(t).unwrap();
        crate::view::uilib::mark_source(None, Some("saolaui.foundation.Em"));
        let lib_ssr = compile_ssr(&split(em), Whitespace::Php).unwrap();
        crate::view::uilib::mark_source(None, Some("web.modules.home"));
        let app_ssr = compile_ssr(&split(em), Whitespace::Php).unwrap();
        assert!(lib_ssr.contains("</em><!--") && app_ssr.contains("</em>\n<!--"), "{lib_ssr}\n{app_ssr}");
    }

    #[test]
    fn static_number_and_boolean_props_keep_their_type() {
        // dạng chữ: `size * 0.4` làm SSR hỏng cả trang, `maxLines == 1` luôn sai ở SSR, `'false'` là đúng ở JS
        crate::view::uilib::test_library();
        let page = "@use saolaui::{Avatar, Text}\n<template>\n<div><Avatar name=\"A\" size=\"42\" /><Text maxLines=\"1\" ellipsis=\"false\">x</Text></div>\n</template>";
        let js = compile(page).unwrap();
        let ssr = compile_ssr(&SourceSplitter::default().split(page).unwrap(), Whitespace::Php).unwrap();
        assert!(ssr.contains("size=42,") && ssr.contains("maxLines=1, ellipsis=false"), "{ssr}");
        assert!(!js.contains("'42'") && !js.contains("'false'") && js.contains("42"), "{js}");
    }

    #[test]
    fn ssr_closes_self_closing_non_void_elements() {
        // `<path/>` không có `</path>` thì trình duyệt lồng path sau vào path trước, SVG chỉ vẽ nét đầu
        let view = "<template>\n<svg viewBox=\"0 0 24 24\">@foreach(ds as d)<path :d=\"d\" />@endforeach<circle r=\"1\"/><br/></svg>\n</template>";
        let ssr = compile_ssr(&SourceSplitter::default().split(view).unwrap(), Whitespace::Php).unwrap();
        assert!(ssr.contains("{% endif %}></path>") && ssr.contains("></circle>") && !ssr.contains("</br>"), "{ssr}");
    }

    #[test]
    fn ssr_scope_class_reaches_every_element_of_a_page_with_a_layout() {
        // CSS chỉ khớp khi HTML của server mang đúng class mà bản JS ghép vào selector
        let view = "<template>\n@extends('layouts.app')\n@block('content')\n<section class=\"panel\"><p #foreach=\"rows as r\">{{ r }}</p><input name=\"q\"></section>\n@endblock\n@section('aside')\n<b>x</b>\n@endsection\n</template>\n<style scoped>.panel{color:red}</style>";
        let js = compile(view).unwrap();
        let ssr = compile_ssr(&SourceSplitter::default().split(view).unwrap(), Whitespace::Php).unwrap();
        let from = js.find("value: \"s").unwrap() + 8;
        let scope = &js[from..from + js[from..].find('"').unwrap()];
        assert!(ssr.contains(&format!("scontent-1 {scope} panel\"")), "{scope}\n{ssr}");
        assert_eq!(ssr.matches(&format!(" {scope}")).count(), ssr.matches(" class=\"").count(), "{scope}\n{ssr}");
    }

    #[test]
    fn setup_function_in_component_binding_is_not_a_global_helper() {
        let out = compile(r#"<script setup lang="ts">
function aiClient(): unknown { return null; }
</script>
<template>
@include('components.panel', {client: aiClient()})
</template>"#).unwrap();
        assert!(out.contains("aiClient()") && !out.contains("Helper.aiClient"), "{out}");
    }

    /// `{{ ham() }}` phải vẽ lại khi state mà hàm đọc đổi, như khi viết thẳng biểu thức (app native vẽ lại cả màn nên vốn đã đúng).
    #[test]
    fn template_calls_react_to_the_state_their_function_reads() {
        let out = compile(r#"@state rows: any[] = []
@state kind: string = 'all'
@state busy: boolean = false
@computed first: any = visible()[0]
<script setup lang="ts">
    function visible(): any[] { return pick(kind) }
    function pick(k: string): any[] { return rows.filter((r: any) => r.kind === k) }
    function plain(x: any): string { return x.title }
    function save(): void { setBusy(true); if (busy) return }
</script>
<template>
<section #if="visible().length">
@foreach(visible() as p)
<p>{{ plain(p) }}</p>
@endforeach
</section>
<b>{{ visible().length }}</b>
<button @click(save())>x</button>
</template>"#).unwrap();
        assert_eq!(out.matches(r#"["kind", "rows"]"#).count(), 3, "{out}");
        assert!(!out.contains("\"busy\""), "{out}");
    }

    #[test]
    fn foreach_item_first_syntax_equals_legacy_as() {
        let new = compile("@states({ a: [] })\n<template>\n@foreach(i in a)\n<p>{{ i }}</p>\n@endforeach\n@foreach(j of a)\n<p>{{ j }}</p>\n@endforeach\n</template>").unwrap();
        let old = compile("@states({ a: [] })\n<template>\n@foreach(a as i)\n<p>{{ i }}</p>\n@endforeach\n@foreach(a as j)\n<p>{{ j }}</p>\n@endforeach\n</template>").unwrap();
        assert_eq!(new, old);
        assert!(compile("@states({ a: [] })\n<template>\n@foreach((k, v) in a)\n<p>x</p>\n@endforeach\n</template>").is_err());
    }

    #[test]
    fn static_view_matches_php_shape() {
        let out = compile("<template>\n<p class=\"a\">x</p>\n</template>").unwrap();
        assert!(out.starts_with("            let parentElement = this.parentElement;"), "{out}");
        assert!(out.contains("const __sc1 = { classes: [{ type: 'static', value: \"a\" }] };"));
        assert!(out.ends_with("            ]);"));
    }

    #[test]
    fn echo_with_state_becomes_output_without_state_becomes_text() {
        let out = compile("@states({ n: 1 })\n<template>\n<p>{{ n }} {{ 'a' }}</p>\n</template>").unwrap();
        assert!(out.contains("this.output(`e1o1`, parentElement, true, [\"n\"], (parentElement) => n)"));
        assert!(out.contains("this.text(String('a' ?? ''))"));
    }

    /// `a || '' ?? ''` là lỗi cú pháp JS (không được trộn `??` với `||`/`&&` không ngoặc): toán hạng cấp ngoài cùng là `||`/`&&` phải được bọc.
    #[test]
    fn echo_logical_operand_is_parenthesized_before_nullish_fallback() {
        let out = compile("@props({ p: {} })\n<template>\n<p>{{ 'x' }}</p>\n<textarea>{{ p['a'] || '' }}</textarea>\n</template>").unwrap();
        assert!(out.contains("String((p['a'] || '') ?? '')"), "{out}");
        let out = compile("<template>\n<textarea>{{ 'a' || 'b' }}</textarea>\n</template>").unwrap();
        assert!(out.contains("String(('a' || 'b') ?? '')"), "{out}");
    }

    #[test]
    fn attributes_are_emitted_in_the_php_shape() {
        let out = compile("@states({ u: '/x' })\n<template><a href=\"/s\" hidden title=\"n {{ u }}\" data-u=\"{{ u }}\">x</a></template>").unwrap();
        assert!(out.contains("attrs: { \"href\": { type: 'static', value: \"/s\" }, \"hidden\": { type: 'static', value: true }, \"title\": { type: 'binding', value: `n ${u}`, factory: () => `n ${u}`, stateKeys: [\"u\"] }, \"data-u\": { type: 'binding', value: u,"), "{out}");
    }

    #[test]
    fn typed_vars_behave_exactly_like_untyped_data_variables() {
        // cùng đầu ra (trừ phần ép kiểu TS của tham số) và cùng ngữ nghĩa: biến dữ liệu, KHÔNG có setter
        let typed = compile("@vars(t: string, n: number = 1)\n<template><p>{{ t }} {{ n }}</p></template>").unwrap();
        let untyped = compile("@vars(t, n = 1)\n<template><p>{{ t }} {{ n }}</p></template>").unwrap();
        assert_eq!(typed.replace(": any", ""), untyped);
        // không có `setN` của state: `setN(…)` là lời gọi method `setN` của view (descriptor), kể cả khi biến có kiểu hay không
        for decl in ["@vars(n: number = 1)", "@vars(n = 1)"] {
            let out = compile(&format!("{decl}\n<template><b @click(setN(n + 1))>x</b></template>")).unwrap();
            assert!(out.contains("{\"handler\":\"setN\",\"params\":["), "{decl}: {out}");
        }
    }

    #[test]
    fn access_params_are_lazy_by_default_and_legacy_mode_matches_php() {
        let src = "<template><button @click(pick(row.id, items[0], 'k'))>x</button></template>";
        let parts = SourceSplitter::default().split(src).unwrap();
        let lazy = compile_render(&parts, "a/").unwrap();
        assert!(lazy.contains("{\"handler\":\"pick\",\"params\":[() => row.id,() => items[0],'k']}"), "{lazy}");
        let legacy = compile_render_legacy(&parts, "a/", Whitespace::Php).unwrap();
        assert!(legacy.contains("{\"handler\":\"pick\",\"params\":[row.id,items[0],'k']}"), "{legacy}");
    }

    #[test]
    fn typed_declarations_switch_to_typescript_arrows() {
        let out = compile("@states(n: number = 0)\n<template>\n<p>{{ n }}</p>\n</template>").unwrap();
        assert!(out.contains("(parentElement: any) =>"), "{out}");
    }

    #[test]
    fn usestate_second_element_is_the_setter_whatever_its_name() {
        let out = compile("@const([v, changeV] = useState(0))\n<template><b @click(changeV(v + 1))>{{ v }}</b></template>").unwrap();
        assert!(out.contains("(event) => changeV(v + 1)"), "{out}");
        assert!(out.contains("[\"v\"]"));
        assert!(unsupported("@const([a, b, c] = useState(0))\n<template><p>x</p></template>").contains("hai tên"));
    }

    #[test]
    fn script_reads_of_computed_call_the_getter() {
        // trước đây thân hàm giữ `shown` trần, trong khi runtime chỉ có `get$shown` → ReferenceError lúc chạy
        let head = "@state rows: any[] = []\n@computed shown: any[] = rows.filter(r => r.x)\n<template><p @click(total())>x</p></template>\n<script setup>\nfunction total() { return shown.length }\nfunction other(shown: number) { return shown * 2 }\n</script>";
        let inside = "<template><p @click(total())>x</p></template>\n<script setup>\n@state(rows: any[] = [])\n@computed(shown: any[] = rows.filter(r => r.x))\nfunction total() { return shown.length }\nfunction other(shown: number) { return shown * 2 }\n</script>";
        for src in [head, inside] {
            let out = compile_view(&SourceSplitter::default().split(src).unwrap(), "assets/", Whitespace::Php, false).unwrap();
            assert!(out.script.body.contains("function total() { return get$shown().length }"), "{}", out.script.body);
            assert!(out.script.body.contains("function other(shown: number) { return shown * 2 }"), "{}", out.script.body);
        }
    }

    #[test]
    fn out_of_scope_features_are_rejected_not_miscompiled() {
        // `@computed` đã hỗ trợ: đọc qua `get$b()` và tính như state ở `stateKeys`
        let out = compile("@states({ a: 1 })\n@computed(b = a * 2)\n<template><p>{{ b }}</p></template>").unwrap();
        assert!(out.contains("[\"b\"], (parentElement) => get$b()"), "{out}");
        assert!(unsupported("@states({ a: 1 })\n@computed(b)\n<template><p>x</p></template>").contains("@computed"));
        // `<style scoped>` đã hỗ trợ: mọi phần tử mang class scope
        let out = compile("<template><p>x</p></template>\n<style scoped>p{}</style>").unwrap();
        assert!(out.contains("classes: [{ type: 'static', value: \"s"), "{out}");
        // `<script>` thường nay thành `scripts[]` của cấu hình (khung tệp); `render()` không đổi
        assert!(compile("<script>let a = 1;</script>\n<template><p>x</p></template>").is_ok());
        assert!(compile("<script setup>\nfunction f(){}\n</script>\n<template><p>x</p></template>").is_ok());
        assert!(unsupported("<template>\n@for(i in x)\n@endfor\n</template>").contains("@for"));
        assert!(unsupported("<template><Foo /></template>").contains("component"));
        assert!(compile("<template><p style=\"color:red\">x</p></template>").is_ok());
        assert!(unsupported("@states({ a: 1 })\n<template><p @style({'color': 'red'})>x</p></template>").contains("style"));
        assert!(unsupported("<template><input type=text></template>").contains("không có nháy"));
        assert!(unsupported("<template><a href=\"/a\" href=\"/b\">x</a></template>").contains("lặp"));
        assert_eq!(compile("@states({ x: 1 })\n<template><p :title=\"x\">x</p></template>").unwrap(), compile("@states({ x: 1 })\n<template><p title=\"{{ x }}\">x</p></template>").unwrap());
        assert!(compile("@states({ n: 0 })\n<template><input @input(setN(pick(1)))></template>").unwrap().contains("(event) => setN(pick(1))"));
        // nhiều lệnh `;` trong một handler: lỗi biểu thức (PHP phát JS hỏng)
        assert!(matches!(compile("<template><button @click(pick(); other())>x</button></template>"), Err(ViewError::Expr { .. })));
        assert!(compile("<template><button @click(pick([1,2]))></button></template>").unwrap().contains("() => [1, 2]"));
        assert!(compile("<template><button @click(pick(value(event)))>x</button></template>").unwrap().contains("(event) => value(event)"));
        assert!(unsupported("<template><p>&zzunknown;</p></template>").contains("entity"));
        // directive nằm giữa dòng KHÔNG được biến thành chữ thường (lỗ hổng biên dịch sai trong im lặng do phép so khối thật phát hiện)
        // lệnh nội dòng sau `>` được PHP tách thành dòng riêng (cổng `view-render` khoá cách tách)
        assert!(compile("<template><div>@include('x')</div></template>").is_ok());
        // chữ đứng trước lệnh (`hello @if(a)…`): PHP cũng tách (cổng `view-render` khoá cách tách); lệnh nằm trong thẻ đang mở thì vẫn bị từ chối
        assert!(compile("@vars(a = 1)\n<template><p>hello @if(a)<i>y</i>@endif tail</p></template>").is_ok());
        assert!(compile("@states({ a: [] })\n<template><ul>@foreach(a as i)<li>{{ i }}</li>@endforeach</ul></template>").is_ok());
        // `@` hợp lệ trong văn xuôi (email, nhắc tên) vẫn là chữ thường
        assert!(compile("<template><p>liên hệ a@b.com hoặc @saolabs</p></template>").is_ok());
        assert!(unsupported("@props(a: string = 'x', b?: number)\n<template><p>{{ a }}</p></template>").contains("optional"));
        assert!(compile("@vars(o: Record<string, any> = {})\n<template><p>x</p></template>").is_ok());
    }

    #[test]
    fn structure_errors_are_reported() {
        assert!(matches!(compile("<template>\n@if(a)\n<p>x</p>\n</template>"), Err(ViewError::Structure(_))));
        assert!(matches!(compile("<template>\n@endif\n</template>"), Err(ViewError::Structure(_))));
        assert!(compile("<template><p>{{ a == b }}</p></template>").unwrap().contains("a == b"));
    }

    #[test]
    fn whitespace_follows_the_php_line_rules() {
        // dòng nội dung → nguyên dòng + "\n"; dòng directive → chỉ thụt lề
        let out = compile("<template>\n<div>\n  @if(a)\n  <b>x</b>\n  @endif\n</div>\n</template>").unwrap();
        assert!(out.contains("this.text('  ')"));
        assert!(out.contains("this.text('\\n')"));
    }
}

/// Dựng view đã (hoặc chưa) chuẩn hoá thành HTML tĩnh để kiểm bố cục. Cùng đường đi và kiểm phạm vi với `compile_render_with`.
pub fn view_html(parts: &SourceParts, ws: Whitespace, branch: usize) -> Result<String, ViewError> {
    let parts = &*with_imports(std::borrow::Cow::Borrowed(parts))?;
    check_scope(parts)?;
    let (blade, _has_await) = strip_await(&strip_viewtype(&parts.blade)?);
    let mut view = parse_view(&blade)?;
    if let Whitespace::Html(facts) = &ws {
        condense(&mut view, facts);
    }
    Ok(to_html(&view, branch))
}

#[cfg(test)]
mod cache_tests {
    use super::strip_cache;

    #[test]
    fn cache_values_follow_php() {
        assert_eq!(super::strip_viewtype("@viewtype('page')\n@viewtype \"layout\"\n@viewType COMPONENT\n<p/>").unwrap(), "<p/>");
        assert!(super::strip_viewtype("@viewtype page\n<p/>").is_err());
        assert!(super::strip_viewtype("@viewtype(page)\n<p/>").is_err());
        assert!(super::strip_viewtype("@viewtype(banana)\n<p/>").is_err());
        assert_eq!(super::strip_viewtype("Đây là chữ\n<p/>").unwrap(), "Đây là chữ\n<p/>");
        assert_eq!(super::strip_viewtype("@viewtypes\n<p/>").unwrap(), "@viewtypes\n<p/>");
        assert_eq!(strip_cache("@cache(false)\n<p/>").unwrap(), ("<p/>".to_string(), Some("false".to_string())));
        assert_eq!(strip_cache("@cache({ ttl: 5 })\nx").unwrap().1.as_deref(), Some("{ ttl: 5 }"));
        assert!(strip_cache("@cache(maybe)\nx").is_err());
        assert!(strip_cache("@cache({ ttl: abc })\nx").is_err());
        assert_eq!(strip_cache("x\ny").unwrap().1, None);
    }
}

/// HTML Jinja (đích SSR) của view: thân template, chưa có vỏ trang. Cùng IR, cùng id với `compile_render`.
pub fn compile_ssr(parts: &SourceParts, ws: Whitespace) -> Result<String, ViewError> {
    compile_ssr_for(parts, ws, None)
}

/// HTML Jinja (đích SSR) kèm đường dẫn / tên view (`web.layouts.site`, `layouts/site.sao`, `web.modules.home.index`)
/// để tự bọc layout gốc và trang không `@extends` vào shell hệ thống `__system__ ~ 'app'` mà không cần viết `@pageStart`/`@pageEnd`.
pub fn compile_ssr_for(parts: &SourceParts, ws: Whitespace, view_path: Option<&str>) -> Result<String, ViewError> {
    let parts = &*hoist_stylesheet_links(with_imports(with_auth(parts)?)?);
    check_scope(parts)?;
    let script_data = parse_scripts(&parts.cleaned_content)?;
    let table = build_table(parts)?;
    // hàm của view: `function` ở cấp ngoài của `<script setup>` và `@let/@const(f = (x) => …)` — chỉ chạy ở client
    let mut fns = script_data.method_names();
    fns.extend(table.root_entries().filter(|(_, s)| s.ty == crate::preprocessor::SymbolType::Func).map(|(n, _)| n.clone()));
    fns.extend(imported_names(&script::split_setup_script(&script_data.setup_content.join("\n\n")).0));
    emit_jinja::set_user_fns(fns);
    let (blade, _cache) = strip_cache(&parts.blade)?;
    let (blade, _has_await) = strip_await(&blade);
    let mut view = parse_view(&blade)?;
    if let Whitespace::Html(facts) = &ws {
        condense(&mut view, facts);
    }
    let lower = |src: &str| -> Result<String, ViewError> {
        let e = crate::expr::parse_expr(src.trim()).map_err(|error| ViewError::Expr { source: src.to_string(), error })?;
        emit_jinja::jinja(&e)
    };
    let decls = shell::parse_decls(&parts.declarations, &lower, &|_| Vec::new())?;
    let head = emit_jinja::prelude(&decls, &lower)?;
    let body = emit_jinja::render(&view, &table, &script_data.scope_class)?;
    // Layout gốc (`layouts/*`) và trang không kế thừa layout (`modules/**` không có `@extends`) tự bọc vào view hệ thống
    // (`{% extends __system__ ~ 'app' %}{% block page %}…{% endblock %}`), vẫn giữ nhận diện `@pageStart … @pageEnd` cũ để tương thích.
    let has_extends = body.contains("{% extends");
    let extends_system = !has_extends && (has_page_wrapper(&parts.blade) || is_root_shell_view(view_path));
    let assets = if extends_system || has_extends { head_asset_block(&parts.cleaned_content, &script_data.styles) } else { String::new() };
    let head_blocks = emit_jinja::head_sections(&view)?;
    if extends_system {
        return Ok(format!("{head}{{% extends (__system__ ~ 'app') %}}{{% block page %}}{body}{{% endblock %}}{head_blocks}{assets}"));
    }
    if !head_blocks.is_empty() {
        return Err(ViewError::Unsupported("@section('meta:…') chỉ có nghĩa ở layout/trang gốc hoặc view có @extends".into()));
    }
    Ok(format!("{head}{body}{assets}"))
}

/// View là layout gốc (`layouts/*`) hoặc trang gốc (`modules/**`): mọi view trong `components/` / `partials/` hay thư viện UI là mảnh HTML trần.
fn is_root_shell_view(view_path: Option<&str>) -> bool {
    if uilib::in_library_view() {
        return false;
    }
    let Some(raw) = view_path else {
        return false;
    };
    let trimmed = raw.trim();
    let no_ext = trimmed.strip_suffix(".sao").or_else(|| trimmed.strip_suffix(".SAO")).unwrap_or(trimmed);
    let segments: Vec<String> = no_ext
        .split(|c| c == '/' || c == '\\' || c == '.')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .collect();
    if segments.len() < 2 {
        return false;
    }
    let parents = &segments[..segments.len() - 1];
    let is_root_dir = parents.iter().any(|s| s == "layouts" || s == "modules");
    let is_fragment_dir = parents.iter().any(|s| s == "components" || s == "partials");
    is_root_dir && !is_fragment_dir
}

/// `<link rel="stylesheet" href="…">` tĩnh của view (đứng ngoài `<template>`, hoặc đã được đưa ra ngoài) là tài nguyên `<head>`: bản PHP đăng ký
/// `@addCssLink` rồi `begin.blade` in trong `<head>`. Ở Jinja, view cha (hệ thống) khai block `head_assets`; mỗi view CON nối thêm link của mình bằng
/// `{{ super() }}` nên link của layout và của trang cộng dồn theo thứ tự cha → con. Chỉ phát cho template có cha (có `{% extends`).
///
/// `<style>` của view đứng sau các link (cùng specificity thì style thắng) và mang `data-sao-style`: `AssetManager` của client nhận lại thẻ có đúng
/// nội dung và thuộc tính đó khi hydrate, nên CSS phải in nguyên văn như `styles[]` trong bản JS.
fn head_asset_block(cleaned: &str, styles: &[script::StyleAsset]) -> String {
    let tag = regex::Regex::new(r#"(?is)<link\b[^>]*>"#).unwrap();
    let rel = regex::Regex::new(r#"(?i)\brel\s*=\s*["']?stylesheet["']?"#).unwrap();
    let href = regex::Regex::new(r#"(?i)\bhref\s*=\s*["']([^"'{}@]+)["']"#).unwrap();
    let mut links = String::new();
    for t in tag.find_iter(cleaned) {
        if !rel.is_match(t.as_str()) {
            continue;
        }
        if let Some(h) = href.captures(t.as_str()) {
            links.push_str(&format!("<link rel=\"stylesheet\" href=\"{}\">", h[1].replace('&', "&amp;")));
        }
    }
    for s in styles {
        if let script::StyleAsset::Code { content, attrs } = s {
            links.push_str("<style data-sao-style");
            let named = [("id", &attrs.id), ("class", &attrs.class_name)].into_iter().filter(|(_, v)| !v.is_empty()).map(|(n, v)| (n, Some(v)));
            for (name, value) in named.chain(attrs.attributes.iter().map(|(n, v)| (n.as_str(), v.as_ref()))) {
                links.push_str(&match value {
                    Some(v) => format!(" {name}=\"{}\"", emit_jinja::escape_literal(&v.replace('&', "&amp;"))),
                    None => format!(" {name}"),
                });
            }
            links.push_str(&format!(">{}</style>", emit_jinja::escape_literal(content)));
        }
    }
    if links.is_empty() { String::new() } else { format!("{{% block head_assets %}}{{{{ super() }}}}{links}{{% endblock %}}") }
}

/// Template có `@pageStart` (và `@pageEnd`) — ngoài chuỗi/ghi chú, không phân biệt hoa thường như `remove_page_directives`.
fn has_page_wrapper(blade: &str) -> bool {
    regex::Regex::new(r"(?i)@pageStart\b").unwrap().is_match(blade)
}

/// Tên được `import` trong `<script setup>` (`import { a, b as c } from …`, `import d from …`, `import * as e from …`): giá trị của module client, không có ở Jinja.
fn imported_names(imports: &str) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let re = regex::Regex::new(r#"(?s)\bimport\s+(?:type\s+)?([^;'"]*?)\s+from\s"#).unwrap();
    for c in re.captures_iter(imports) {
        let clause = &c[1];
        let (braced, rest) = match (clause.find('{'), clause.find('}')) {
            (Some(a), Some(b)) if b > a => (&clause[a + 1..b], format!("{}{}", &clause[..a], &clause[b + 1..])),
            _ => ("", clause.to_string()),
        };
        for part in braced.split(',') {
            let name = part.split(" as ").last().unwrap_or("").trim();
            if !name.is_empty() {
                out.insert(name.trim_start_matches("type ").to_string());
            }
        }
        for part in rest.split(',') {
            let name = part.trim().trim_start_matches("* as ").trim();
            if !name.is_empty() {
                out.insert(name.to_string());
            }
        }
    }
    out
}

#[cfg(test)]
mod ssr_shell_tests {
    use super::{compile_ssr_for, Whitespace};
    use crate::source::SourceSplitter;

    fn render_ssr(src: &str, view_path: Option<&str>) -> String {
        let parts = SourceSplitter::default().split(src).unwrap();
        compile_ssr_for(&parts, Whitespace::Php, view_path).unwrap()
    }

    #[test]
    fn root_layouts_and_standalone_pages_wrap_in_system_shell_automatically() {
        let shell_prefix = "{% extends (__system__ ~ 'app') %}{% block page %}";

        let layout_src = "<template><div>@useBlock('content')</div></template>";
        assert!(render_ssr(layout_src, Some("web.layouts.site")).starts_with(shell_prefix));
        assert!(render_ssr(layout_src, Some("layouts/site.sao")).starts_with(shell_prefix));

        let standalone_page = "<template><main>Hello</main></template>";
        assert!(render_ssr(standalone_page, Some("web.modules.home.index")).starts_with(shell_prefix));
        assert!(render_ssr(standalone_page, Some("modules/home/index.sao")).starts_with(shell_prefix));

        let child_page = "<template>@extends(__layout__ + 'site')\n@block('content')<p>Hi</p>@endblock</template>";
        let child_out = render_ssr(child_page, Some("web.modules.home.index"));
        assert!(!child_out.contains("__system__ ~ 'app'"));
        assert!(child_out.contains("{% extends"));

        let component_src = "<template><div>Card</div></template>";
        assert!(!render_ssr(component_src, Some("web.components.card")).contains("__system__"));
        assert!(!render_ssr(component_src, Some("web.modules.todos.components.item")).contains("__system__"));

        let legacy_src = "<template>\n@pageStart\n<div>Legacy</div>\n@pageEnd\n</template>";
        assert!(render_ssr(legacy_src, None).starts_with(shell_prefix));
    }

    #[test]
    fn nested_foreach_uses_distinct_loop_identity_params() {
        use super::{compile_file, FileNames, ViewFormat};
        let src = "@props { lines: any[] = [] }\n<template><div #foreach=\"lines as line\"><span #foreach=\"line as tk\">{{ tk.x }}</span></div></template>";
        let parts = SourceSplitter::default().split(src).unwrap();
        let names = FileNames { view_path: "components.code-block", component: "View", factory: "Factory", format: ViewFormat::Class };
        let out = compile_file(&parts, "/assets/", Whitespace::Php, false, &names).unwrap();
        assert!(out.contains("__loopIdentity: any)"), "{out}");
        assert!(out.contains("__loopIdentity2: any)"), "{out}");
        assert!(out.contains("${__loopIdentity}-${__loopIdentity2}"), "{out}");
        assert!(!out.contains("${__loopIdentity}-${__loopIdentity}"), "{out}");
    }
}

#[cfg(test)]
mod imported_call_tests {
    use super::*;

    fn file(src: &str) -> Result<String, String> {
        let parts = crate::source::SourceSplitter::default().split(src).unwrap();
        let names = FileNames { view_path: "web.x", component: "X", factory: "X", format: ViewFormat::Class };
        compile_file(&parts, "/assets/", Whitespace::Php, false, &names).map_err(|e| e.to_string())
    }

    const IMPORT: &str = "@import({ money, go as open } from '@web/lib/format')\n@state n: number = 1\n";

    #[test]
    fn calls_in_the_template_are_refused_by_name() {
        for t in [
            "<p>{{ money(n) }}</p>",
            "<p #if=\"money(n)\">x</p>",
            "<p #foreach=\"money(n) as x\">{{ x }}</p>",
            "<p title=\"{{ n + money(n) }}\">x</p>",
            "<p @class({ on: money(n) })>x</p>",
            "<p @click(money(n))>x</p>",
            "<p @click(money)>x</p>",
        ] {
            let e = file(&format!("{IMPORT}<template>{t}</template>")).unwrap_err();
            assert!(e.contains("`money`") && !e.contains("__SAO"), "{t}: {e}");
        }
        let e = file(&format!("{IMPORT}<template><p>{{{{ open(1) }}}}{{{{ money(1) }}}}</p></template>")).unwrap_err();
        assert!(e.contains("`money`, `open`"), "{e}");
    }

    #[test]
    fn calls_in_declarations_and_old_style_imports_are_refused() {
        let e = file(&format!("{IMPORT}@computed total: string = money(n)\n<template><p>{{{{ total }}}}</p></template>")).unwrap_err();
        assert!(e.contains("`money`"), "{e}");
        let e = file("<script setup lang=\"ts\">\nimport money from './money';\n</script>\n<template><p>{{ money(1) }}</p></template>").unwrap_err();
        assert!(e.contains("`money`"), "{e}");
    }

    #[test]
    fn wrappers_nested_handler_calls_and_built_in_helpers_still_compile() {
        let out = file(&format!("{IMPORT}<script setup lang=\"ts\">\nfunction label(v: number): string {{\n    return money(v);\n}}\n</script>\n<template><p @click(label(n)) @input(App.Http.post(open(n)))>{{{{ label(n) }}}}</p></template>")).unwrap();
        assert!(out.contains("App.Http.post(open(n))") && out.contains("label(n)"), "{out}");
        // `text()` của template luôn là helper, kể cả khi view import một tên trùng cho script; import kiểu không phải hàm
        assert!(file("@import({ text } from './x')\n<template><p>{{ text('a') }}</p></template>").is_ok());
        assert!(file("@import(type { Row } from './x')\n<template><p>{{ Row(1) }}</p></template>").is_ok());
    }

    #[test]
    fn imported_names_of_every_form() {
        let n = script::imported_names("import a, { b, c as d, type T } from 'x';\nimport * as ns from \"y\";\nimport type { U } from 'z';\nimport './css';\nimport {\n  e,\n  f\n} from 'w';");
        assert_eq!(n, ["a", "b", "d", "ns", "e", "f"]);
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;
    use crate::source::SourceSplitter;

    const VIEW: &str = "@state url: string = ''\n<script setup lang=\"ts\">\nasync function load() {\n    const r = await App.Http.get(href('api.todos.show', { id: 1 }));\n    setUrl(r.data.url);\n    go('web.todos');\n}\n</script>\n<template><button @click(load())>{{ url }}</button><button @click(go('web.todos', { page: 2 }))>x</button></template>";

    /// (tên đích, mã sinh ra)
    fn every_client(src: &str) -> Vec<(&'static str, String)> {
        let parts = SourceSplitter::default().split(src).unwrap();
        let names = FileNames { view_path: "web.demo", component: "Demo", factory: "DemoFactory", format: ViewFormat::default() };
        vec![
            ("web", compile_file(&parts, "a/", Whitespace::Php, false, &names).unwrap()),
            ("swiftui", swift::compile_swiftui(&parts, "Demo", "demo.sao", None).unwrap().code),
            ("compose", swift::compile_compose_css(&parts, "Demo", "demo.sao", "app", None, &[]).unwrap().code),
        ]
    }

    #[test]
    fn bare_names_compile_like_the_app_calls_on_every_client() {
        let long = VIEW.replace("href(", "App.Router.href(").replace("go(", "App.Router.go(");
        for ((target, bare), (_, app)) in every_client(VIEW).into_iter().zip(every_client(&long)) {
            assert_eq!(bare, app, "{target}");
            assert!(bare.contains("web.todos") && bare.contains("api.todos.show"), "{target}: {bare}");
        }
        // desktop chưa nhận `App.Http` trong script: chỉ so phần điều hướng
        let desktop = |s: &str| desktop::compile_desktop(&SourceSplitter::default().split(s).unwrap(), "demo.sao", None, &[]).unwrap().code;
        let view = "@state url: string = ''\n<script setup lang=\"ts\">\nfunction open() {\n    setUrl(href('web.todos'));\n    go('web.todos');\n}\n</script>\n<template><button @click(open())>{{ url }}</button></template>";
        assert_eq!(desktop(view), desktop(&view.replace("href(", "App.Router.href(").replace("go(", "App.Router.go(")));
        let text = "<script setup lang=\"ts\">\nfunction label(): string { return text('a.b') + trans('a.c'); }\n</script>\n<template><p title=\"{{ label() }}\">{{ text('a.b') }}</p></template>";
        let parts = |s: &str| SourceSplitter::default().split(s).unwrap();
        let swift = swift::compile_swiftui(&parts(text), "Demo", "demo.sao", None).unwrap().code;
        assert_eq!(swift, swift::compile_swiftui(&parts(&text.replace(" text(", " App.Helper.text(").replace("trans(", "App.Helper.trans(")), "Demo", "demo.sao", None).unwrap().code);
        assert!(compile_view(&parts(text), "a/", Whitespace::Php, false).unwrap().script.body.contains("return App.Helper.text('a.b') + App.Helper.trans('a.c');"));
    }

    #[test]
    fn names_the_view_declares_win() {
        let body = |src: &str| {
            let out = compile_view(&SourceSplitter::default().split(src).unwrap(), "a/", Whitespace::Php, false).unwrap();
            (out.script.body, out.render)
        };
        let (script, render) = body("<script setup lang=\"ts\">\nfunction go(step: number) { App.Router.go('web.' + step); }\nfunction next() { go(2); }\n</script>\n<template><button @click(go(1))>x</button></template>");
        assert!(script.contains("function next() { go(2); }") && render.contains("{\"handler\":\"go\""), "{script}\n{render}");
        // state, prop, `@const` và hàm nhập từ tệp khác, kể cả khi khai ngoài <script>
        for head in ["@state text: string = ''", "@props { text: any = null }", "@const text = (k) => k", "@import({ text } from './t')"] {
            let (script, _) = body(&format!("{head}\n<script setup lang=\"ts\">\nfunction f() {{ return text('a'); }}\n</script>\n<template><p>x</p></template>"));
            assert!(script.contains("return text('a');"), "{head}: {script}");
        }
        // khai ở khối script khác của cùng view
        let (script, _) = body("<script setup>\nconst go = (n) => n;\n</script>\n<script setup>\nfunction f() { return go(1); }\n</script>\n<template><p>x</p></template>");
        assert!(script.contains("return go(1);"), "{script}");
    }
}
