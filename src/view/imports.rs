//! Thẻ component: `@import(đường_dẫn [as tên])` khai báo bảng THẺ → ĐƯỜNG DẪN, rồi `<tên …/>` thành `@include(đường_dẫn, {…})`
//! và `<tên …>nội dung</tên>` thành `@importInclude(đường_dẫn, {…})` … `@endImportInclude`.
//! Port của `Template/ImportParser`, `Template/ImportTagResolver`, `Preprocessor/ImportAliases` (PHP); chạy ở mức văn bản trước bộ phân tích view.

use std::sync::Arc;

use super::uilib::{self, Component, PropTy};
use super::ViewError;
use crate::expr::{parse_expr, Expr, ObjectEntry, ObjectKey};
use crate::source::Platform;
use crate::support::{extract_parens_at, split_top_level_loose};

type R<T> = Result<T, ViewError>;

/// `@import(…)` có `from '…'` là import JS/TS; trả `(dòng import, là import kiểu)`. Không có `from` ⇒ khai báo thẻ view.
pub fn js_import(inner: &str) -> Option<(String, bool)> {
    let inner = inner.trim();
    if !crate::rx!(r#"(?-u)\bfrom\s+(?:'[^']*'|"[^"]*")\s*\z"#).is_match(inner.as_bytes()) {
        return None;
    }
    let is_type = crate::rx!(r"(?-u)\Atype\b").is_match(inner.as_bytes());
    Some((format!("import {inner};"), is_type))
}

/// Khai báo `@import(…)` ở cấp ngoài (cả chuỗi `@import(...)`) có phải import JS/TS không.
pub fn js_import_decl(d: &str) -> Option<(String, bool)> {
    let t = d.trim();
    if !(t.len() > 7 && t[..7].eq_ignore_ascii_case("@import") && t[7..].trim_start().starts_with('(')) {
        return None;
    }
    let (inner, _) = extract_parens_at(t, t.find('(')?);
    js_import(inner?.trim())
}

/// Bảng thẻ → biểu thức đường dẫn (nguyên văn), theo thứ tự khai báo; khai báo sau đè khai báo trước.
/// Phần thứ hai: thẻ đến từ thư viện component (`@use saolaui::…`), để kiểm prop theo spec.
#[derive(Default, Clone, Debug)]
pub struct Imports(pub Vec<(String, String)>, pub Vec<(String, Arc<Component>)>);

impl Imports {
    fn set(&mut self, tag: String, path: String) {
        match self.0.iter_mut().find(|(t, _)| *t == tag) {
            Some(e) => e.1 = path,
            None => self.0.push((tag, path)),
        }
    }

    /// Tách các khai báo `@import(…)` khỏi danh sách; trả bảng và phần khai báo còn lại.
    pub fn collect(declarations: &[String]) -> R<(Imports, Vec<String>)> {
        let (mut imports, mut rest) = (Imports::default(), Vec::new());
        for d in declarations {
            let t = d.trim();
            let is_import = (t.len() > 7 && t[..7].eq_ignore_ascii_case("@import") && t[7..].trim_start().starts_with('('))
                || (t.len() > 4 && t[..4].eq_ignore_ascii_case("@use") && t[4..].trim_start().starts_with('('));
            if !is_import {
                rest.push(d.clone());
                continue;
            }
            let open = t.find('(').expect("có ngoặc");
            let (inner, _) = extract_parens_at(t, open);
            let Some(inner) = inner else { return Err(ViewError::Structure("@import thiếu ngoặc đóng".into())) };
            imports.parse(inner.trim())?;
        }
        if let Some((tag, _)) = imports.0.iter().find(|(tag, _)| Platform::parse(tag).is_some()) {
            return Err(ViewError::Structure(format!("`{tag}` là thẻ nền tảng (`<{tag}> … </{tag}>` bao phần riêng của nền tảng đó); đặt tên khác cho component bằng `as`")));
        }
        Ok((imports, rest))
    }

    fn parse(&mut self, inner: &str) -> R<()> {
        // import JS/TS (`… from 'x'`) không phải khai báo thẻ: `with_imports` đã tách trước khi tới đây
        debug_assert!(js_import(inner).is_none());
        if is_library_use(inner) {
            return self.parse_library(inner);
        }
        if (inner.starts_with('{') && inner.ends_with('}')) || (inner.starts_with('[') && inner.ends_with(']')) {
            for entry in split_top_level_loose(&inner[1..inner.len() - 1], ",") {
                let entry = entry.trim();
                if entry.is_empty() {
                    continue;
                }
                let sep = entry.find(':').or_else(|| entry.find("=>"));
                let Some(at) = sep else { continue };
                let arrow = entry[at..].starts_with("=>");
                let name = entry[..at].trim().trim_matches(|c| c == '\'' || c == '"');
                let path = entry[at + if arrow { 2 } else { 1 }..].trim();
                if !name.is_empty() && !path.is_empty() {
                    self.set(name.to_string(), path.to_string());
                }
            }
            return Ok(());
        }
        if let Some(m) = crate::rx!(r"(?-u)\s+as\s+\$?([a-zA-Z_][a-zA-Z0-9_]*)\s*\z").captures(inner.as_bytes()) {
            let whole = m.get(0).unwrap();
            let name = String::from_utf8_lossy(m.get(1).unwrap().as_bytes()).into_owned();
            self.set(name, inner[..whole.start()].trim().to_string());
            return Ok(());
        }
        if let Some(name) = derive_name(inner) {
            self.set(name, inner.to_string());
        }
        Ok(())
    }

    /// `lib::a::b::Tên [as X]`, `lib::a::{A, B} [as {X, Y}]`, `lib::a::{A as X, B}` (kế hoạch saola-ui §3).
    fn parse_library(&mut self, inner: &str) -> R<()> {
        let bad = |m: String| Err(ViewError::Structure(format!("@use {inner}: {m}")));
        let inner = inner.trim();
        // `as …` cuối cùng nằm ngoài ngoặc nhọn
        let (path_part, alias) = match top_level_as(inner) {
            Some(at) => (inner[..at].trim(), Some(inner[at + 4..].trim())),
            None => (inner, None),
        };
        let (prefix, items, braced): (&str, Vec<&str>, bool) = if let Some(open) = path_part.find('{') {
            if !path_part.ends_with('}') {
                return bad("thiếu `}`".into());
            }
            let Some(prefix) = path_part[..open].trim_end().strip_suffix("::") else { return bad("`{…}` phải đứng sau `::`".into()) };
            (prefix, path_part[open + 1..path_part.len() - 1].split(',').map(str::trim).filter(|x| !x.is_empty()).collect(), true)
        } else {
            match path_part.rsplit_once("::") {
                Some((prefix, name)) => (prefix, vec![name.trim()], false),
                None => return bad("thiếu `::`".into()),
            }
        };
        if items.is_empty() {
            return bad("`{}` rỗng".into());
        }
        let segs: Vec<&str> = prefix.split("::").map(str::trim).collect();
        if segs.iter().any(|x| !is_ident(x)) {
            return bad(format!("`{prefix}` không phải đường thư viện (định danh nối bằng `::`)"));
        }
        let (lib, group) = (segs[0], segs[1..].join("::"));
        // tên gốc và tên dùng trong template
        let mut pairs: Vec<(String, String)> = Vec::new();
        for it in &items {
            match it.split_once(" as ") {
                Some((n, a)) => pairs.push((n.trim().into(), a.trim().into())),
                None => pairs.push((it.to_string(), it.to_string())),
            }
        }
        let inner_as = items.iter().any(|x| x.contains(" as "));
        if let Some(a) = alias {
            if inner_as {
                return bad("đã có `as` trong `{…}` thì không thêm `as` phía sau".into());
            }
            let names: Vec<&str> = match a.strip_prefix('{').and_then(|r| r.strip_suffix('}')) {
                Some(list) => list.split(',').map(str::trim).filter(|x| !x.is_empty()).collect(),
                None if !braced || pairs.len() == 1 => vec![a],
                None => return bad("nhiều component thì đổi tên bằng `as {…}`".into()),
            };
            if names.len() != pairs.len() {
                return bad(format!("{} component nhưng {} tên sau `as`", pairs.len(), names.len()));
            }
            for (p, n) in pairs.iter_mut().zip(names) {
                p.1 = n.to_string();
            }
        }
        for (name, tag) in pairs {
            if !is_ident(&name) || !is_ident(&tag) {
                return bad(format!("`{name}`/`{tag}` không phải tên hợp lệ"));
            }
            if !tag.starts_with(|c: char| c.is_ascii_uppercase()) {
                return bad(format!("tên thẻ `{tag}` phải viết PascalCase để khác thẻ HTML"));
            }
            if self.0.iter().any(|(t, _)| *t == tag) {
                return bad(format!("tên `{tag}` đã dùng cho một @use khác trong view"));
            }
            let path = if group.is_empty() { name.clone() } else { format!("{group}::{name}") };
            let comp = uilib::resolve(lib, &path).map_err(ViewError::Structure)?;
            self.0.push((tag.clone(), format!("'{}'", comp.view)));
            self.1.push((tag, comp));
        }
        Ok(())
    }

    fn lib_of(&self, tag: &str) -> Option<&Arc<Component>> {
        self.1.iter().find(|(t, _)| t == tag).map(|(_, c)| c)
    }

    /// Thẻ component trong `template` thành include. Không có import ⇒ giữ nguyên.
    pub fn resolve(&self, template: &str) -> R<String> {
        let wrapped = wrap_slots(template)?;
        let template = wrapped.as_str();
        if self.0.is_empty() {
            return Ok(template.to_string());
        }
        // `@verbatim … @endverbatim` là văn bản nguyên văn (PHP che nó bằng dấu giữ chỗ trước khi giải thẻ, rồi mới trả lại)
        let re = crate::rx!(r"(?-u)(?i)@verbatim(?s:.)*?@endverbatim");
        let (mut guarded, mut kept, mut last) = (String::with_capacity(template.len()), Vec::new(), 0);
        for m in re.find_iter(template.as_bytes()) {
            guarded.push_str(&template[last..m.start()]);
            guarded.push_str(&format!("__VERBATIM_KEEP_{}__", kept.len()));
            kept.push(&template[m.start()..m.end()]);
            last = m.end();
        }
        guarded.push_str(&template[last..]);
        let mut out = self.resolve_segment(&guarded)?;
        for (i, block) in kept.iter().enumerate() {
            out = out.replace(&format!("__VERBATIM_KEEP_{i}__"), block);
        }
        Ok(out)
    }

    fn resolve_segment(&self, template: &str) -> R<String> {
        let mut code = self.resolve_self_closing(template)?;
        for (tag, path) in &self.0 {
            code = resolve_paired(&code, tag, path, self.lib_of(tag).map(|c| &**c))?;
        }
        Ok(code)
    }

    fn resolve_self_closing(&self, code: &str) -> R<String> {
        let (mut out, mut i) = (String::with_capacity(code.len()), 0);
        while i < code.len() {
            let rest = &code[i..];
            let hit = if rest.starts_with('<') { self.0.iter().find_map(|(t, p)| open_tag(code, i, t).filter(|o| o.self_close).map(|o| (o, p, t))) } else { None };
            match hit {
                Some((o, path, tag)) => {
                    let mut attrs = parse_attributes(o.attrs)?;
                    if let Some(c) = self.lib_of(tag) {
                        attrs = library_attrs(c, tag, attrs, false)?;
                    }
                    out.push_str(&build_include(path, &attrs, None)?);
                    i = o.end;
                }
                None => {
                    let ch = rest.chars().next().unwrap();
                    out.push(ch);
                    i += ch.len_utf8();
                }
            }
        }
        Ok(out)
    }
}

/// `<X #slot="tên" …>…</X>` → `@fill('tên')` + phần tử (bỏ `#slot`) + `@endfill`; `<template #slot="tên">…</template>` chỉ giữ nội dung.
/// Chạy trước khi giải thẻ component, nên đặt được trên cả phần tử HTML lẫn thẻ component. Parser kiểm nó nằm ngay trong thẻ component.
pub fn wrap_slots(template: &str) -> R<String> {
    let attr = crate::rx!(r#"(?-u)\s#slot\s*=\s*(?:"(\w+)"|'(\w+)')"#);
    let mut code = template.to_string();
    for _ in 0..1000 {
        let Some(c) = attr.captures(code.as_bytes()) else { return Ok(code) };
        let m = c.get(0).unwrap();
        let name = String::from_utf8_lossy(c.get(1).or_else(|| c.get(2)).unwrap().as_bytes()).into_owned();
        let Some(at) = code[..m.start()].rfind('<') else { break };
        let tag: String = code[at + 1..].chars().take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_').collect();
        let Some(open) = open_tag(&code, at, &tag).filter(|o| o.end > m.end()) else {
            return Err(ViewError::Structure(format!("`#slot=\"{name}\"` không nằm trong thẻ mở")));
        };
        let (open_end, self_close) = (open.end, open.self_close);
        let (inner_end, end) = if self_close { (open_end, open_end) } else {
            find_close(&code, &tag, open_end).ok_or_else(|| ViewError::Structure(format!("<{tag} #slot=\"{name}\"> thiếu thẻ đóng")))?
        };
        let element = if tag == "template" {
            code[open_end..inner_end].to_string()
        } else {
            format!("{}{}{}", &code[at..m.start()], &code[m.end()..open_end], &code[open_end..end])
        };
        code = format!("{}\n@fill('{name}')\n{}\n@endfill\n{}", &code[..at], element.trim(), &code[end..]);
    }
    Err(ViewError::Structure("quá nhiều `#slot` lồng nhau".into()))
}

struct OpenTag<'a> {
    attrs: &'a str,
    end: usize,
    self_close: bool,
}

/// Thẻ mở `<tag …>` hoặc `<tag … />` bắt đầu tại `at`. Sau tên phải là khoảng trắng, `/` hoặc `>`; `>` chỉ kết thúc thẻ khi ngoài nháy và ngoài ngoặc.
fn open_tag<'a>(code: &'a str, at: usize, tag: &str) -> Option<OpenTag<'a>> {
    let b = code.as_bytes();
    let name_end = at + 1 + tag.len();
    if !code[at + 1..].starts_with(tag) {
        return None;
    }
    match b.get(name_end) {
        Some(c) if c.is_ascii_whitespace() || *c == b'/' || *c == b'>' => {}
        _ => return None,
    }
    let (mut i, mut quote, mut depth) = (name_end, None::<u8>, 0i32);
    while i < b.len() {
        let c = b[i];
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                b'\'' | b'"' => quote = Some(c),
                b'(' => depth += 1,
                b')' => depth -= 1,
                b'>' if depth <= 0 => {
                    let inside = code[name_end..i].trim_end();
                    let self_close = inside.ends_with('/');
                    let attrs = if self_close { &inside[..inside.len() - 1] } else { inside };
                    return Some(OpenTag { attrs, end: i + 1, self_close });
                }
                _ => {}
            },
        }
        i += 1;
    }
    None
}

fn resolve_paired(code: &str, tag: &str, path: &str, lib: Option<&Component>) -> R<String> {
    let mut code = code.to_string();
    for _ in 0..100 {
        let Some((start, open)) = find_open(&code, tag, 0, false) else { break };
        let Some((close, close_end)) = find_close(&code, tag, open.end) else { break };
        let children = code[open.end..close].trim().to_string();
        let mut attrs = parse_attributes(open.attrs)?;
        if let Some(c) = lib {
            attrs = library_attrs(c, tag, attrs, !children.is_empty())?;
        }
        let include = build_include(path, &attrs, (!children.is_empty()).then_some(children.as_str()))?;
        code = format!("{}{}{}", &code[..start], include, &code[close_end..]);
    }
    Ok(code)
}

/// Thẻ mở đầu tiên từ `from`; `any` = tính cả thẻ tự đóng.
fn find_open<'a>(code: &'a str, tag: &str, from: usize, any: bool) -> Option<(usize, OpenTag<'a>)> {
    let mut i = from;
    while let Some(p) = code[i..].find('<') {
        let at = i + p;
        if let Some(o) = open_tag(code, at, tag).filter(|o| any || !o.self_close) {
            return Some((at, o));
        }
        i = at + 1;
    }
    None
}

/// Vị trí `</tag>` khớp với thẻ mở vừa qua (đếm lồng cùng tên, thẻ tự đóng không làm tăng độ sâu).
fn find_close(code: &str, tag: &str, from: usize) -> Option<(usize, usize)> {
    let (mut depth, mut i) = (1, from);
    let close = format!("</{tag}");
    while let Some(p) = code[i..].find('<') {
        let at = i + p;
        if code[at..].starts_with(&close) {
            let after = &code[at + close.len()..];
            let trimmed = after.trim_start();
            if trimmed.starts_with('>') {
                depth -= 1;
                if depth == 0 {
                    return Some((at, at + close.len() + (after.len() - trimmed.len()) + 1));
                }
                i = at + close.len();
                continue;
            }
        }
        if let Some(o) = open_tag(code, at, tag) {
            if !o.self_close {
                depth += 1;
            }
            i = o.end;
            continue;
        }
        i = at + 1;
    }
    None
}

struct Attr {
    name: String,
    value: Option<String>,
    binding: bool,
    event: bool,
}

fn parse_attributes(source: &str) -> R<Vec<Attr>> {
    // chú thích `{{-- … --}}` giữa các thuộc tính không phải thuộc tính
    let cleaned = crate::rx!(r"(?-u)\{\{--(?s:.)*?--\}\}").replace_all(source.as_bytes(), &b""[..]).into_owned();
    let cleaned = String::from_utf8_lossy(&cleaned);
    let src = cleaned.trim();
    let b = src.as_bytes();
    let (mut attrs, mut pos) = (Vec::new(), 0);
    let ws = |c: u8| c == b' ' || c == b'\t' || c == b'\n' || c == b'\r';
    while pos < b.len() {
        while pos < b.len() && ws(b[pos]) {
            pos += 1;
        }
        if pos >= b.len() {
            break;
        }
        let (mut binding, mut event) = (false, false);
        let mut hash = false;
        if b[pos] == b'#' {
            // `#foreach`/`#key`/`#if` trên thẻ component là directive bọc quanh include (PHP biến chúng thành prop, sai)
            hash = true;
            pos += 1;
        } else if b[pos] == b':' {
            binding = true;
            pos += 1;
        } else if b[pos] == b'@' {
            event = true;
            pos += 1;
        }
        let start = pos;
        let name_ok = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'-' || (event && (c == b'.' || c == b':'));
        if pos >= b.len() || !(b[pos].is_ascii_alphabetic() || b[pos] == b'_') {
            pos += 1;
            continue;
        }
        while pos < b.len() && name_ok(b[pos]) {
            pos += 1;
        }
        let name = if hash { format!("#{}", &src[start..pos]) } else { src[start..pos].to_string() };
        while pos < b.len() && (b[pos] == b' ' || b[pos] == b'\t') {
            pos += 1;
        }
        if event && b.get(pos) == Some(&b'(') {
            // `@edit(biểu_thức)`
            let (inner, end) = extract_parens_at(src, pos);
            let Some(inner) = inner else { return Err(ViewError::Structure("sự kiện của thẻ component thiếu ngoặc đóng".into())) };
            attrs.push(Attr { name, value: Some(inner.trim().to_string()), binding, event });
            pos = end;
        } else if b.get(pos) == Some(&b'=') {
            pos += 1;
            while pos < b.len() && (b[pos] == b' ' || b[pos] == b'\t') {
                pos += 1;
            }
            if pos < b.len() && (b[pos] == b'"' || b[pos] == b'\'') {
                let (value, end) = quoted_value(src, pos);
                attrs.push(Attr { name, value: Some(value), binding, event });
                pos = end;
            } else {
                let end = src[pos..].find(|c: char| c.is_whitespace() || c == '>').map_or(src.len(), |e| pos + e);
                attrs.push(Attr { name, value: Some(src[pos..end].to_string()), binding, event });
                pos = end;
            }
        } else {
            attrs.push(Attr { name, value: None, binding, event });
        }
    }
    Ok(attrs)
}

/// Giá trị trong nháy: nháy đóng chỉ tính khi các ngoặc `[](){}` đã cân và không nằm trong chuỗi nháy khác.
fn quoted_value(text: &str, pos: usize) -> (String, usize) {
    let b = text.as_bytes();
    let q = b[pos];
    let (mut inner, mut depth) = (None::<u8>, 0i32);
    let mut i = pos + 1;
    while i < b.len() {
        let c = b[i];
        if let Some(iq) = inner {
            if c == iq && b[..i].iter().rev().take_while(|&&x| x == b'\\').count() % 2 == 0 {
                inner = None;
            }
        } else if c == q && depth == 0 {
            return (text[pos + 1..i].to_string(), i + 1);
        } else if c == b'\'' || c == b'"' {
            inner = Some(c);
        } else if matches!(c, b'[' | b'(' | b'{') {
            depth += 1;
        } else if matches!(c, b']' | b')' | b'}') {
            depth -= 1;
        }
        i += 1;
    }
    (text[pos + 1..].to_string(), b.len())
}

fn build_include(path: &str, all: &[Attr], children: Option<&str>) -> R<String> {
    let hash = |n: &str| all.iter().find(|a| a.name.strip_prefix('#') == Some(n)).and_then(|a| a.value.clone());
    if let Some(bad) = all.iter().find(|a| a.name.starts_with('#') && !matches!(&a.name[1..], "foreach" | "key" | "if")) {
        return Err(ViewError::Unsupported(format!("directive thuộc tính `{}` trên thẻ component", bad.name)));
    }
    let (foreach, key, cond) = (hash("foreach"), hash("key"), hash("if"));
    if (foreach.is_some() && cond.is_some()) || (key.is_some() && foreach.is_none()) {
        return Err(ViewError::Unsupported("`#foreach` cùng `#if`, hoặc `#key` không có `#foreach`, trên thẻ component".into()));
    }
    // `@on('tên:sự-kiện', handler)` là listener cho sự kiện có tên tuỳ ý
    let renamed: Vec<Attr> = all
        .iter()
        .filter(|a| !a.name.starts_with('#'))
        .map(|a| {
            let split = (a.event && a.name == "on").then(|| a.value.as_deref().and_then(|v| v.strip_prefix(['\'', '"']).and_then(|r| r.split_once(['\'', '"'])).and_then(|(n, rest)| rest.trim_start().strip_prefix(',').map(|h| (n.to_string(), h.trim().to_string()))))).flatten();
            match split {
                Some((n, h)) => Attr { name: n, value: Some(h), binding: false, event: true },
                None => Attr { name: a.name.clone(), value: a.value.clone(), binding: a.binding, event: a.event },
            }
        })
        .collect();
    let mut items = Vec::new();
    for a in &renamed {
        let is_static = !a.event && !a.binding && a.value.as_deref().is_some_and(|v| !(v.len() >= 2 && ((v.starts_with('\'') && v.ends_with('\'')) || (v.starts_with('"') && v.ends_with('"')))));
        let key = if a.event { format!("'on${}'", a.name) } else if is_static { format!("'\u{3}{}'", a.name) } else { format!("'{}'", a.name) };
        let value = match (&a.value, a.event, a.binding) {
            (None, true, _) => "null".to_string(),
            (None, _, _) => "true".to_string(),
            (Some(v), true, _) | (Some(v), _, true) => v.clone(),
            (Some(v), _, _) => {
                let quoted = v.len() >= 2 && ((v.starts_with('\'') && v.ends_with('\'')) || (v.starts_with('"') && v.ends_with('"')));
                if quoted {
                    v.clone()
                } else if v.contains(|c| matches!(c, '"' | '\\' | '$' | '\n' | '`')) || v.contains("{{") {
                    return Err(ViewError::Unsupported(format!("thuộc tính tĩnh `{}` của thẻ component chứa `{{{{`, `$`, `\\`, nháy hoặc xuống dòng", a.name)));
                } else {
                    format!("\"{v}\"")
                }
            }
        };
        items.push(format!("{key}: {value}"));
    }
    let data = if items.is_empty() { String::new() } else { format!(", {{ {} }}", items.join(", ")) };
    let core = match children {
        Some(c) => format!("@importInclude({path}{data})\n{c}\n@endImportInclude"),
        None => format!("@include({path}{data})"),
    };
    Ok(match (foreach, cond) {
        (Some(f), _) => format!("@foreach({f}){}{core}@endforeach", key.map_or(String::new(), |k| format!("@key({k})"))),
        (None, Some(c)) => format!("@if({c}){core}@endif"),
        _ => core,
    })
}

/// `saolaui::x::Y`: định danh nối `::`, không nháy, không `+` (đường dẫn view dự án luôn là biểu thức chuỗi).
fn is_library_use(inner: &str) -> bool {
    let t = inner.trim_start();
    !t.contains(['\'', '"', '+']) && t.split_once("::").is_some_and(|(lib, _)| is_ident(lib.trim()))
}

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '_') && c.all(|x| x.is_ascii_alphanumeric() || x == '_')
}

/// Vị trí ` as ` cuối cùng ở ngoài `{…}`.
fn top_level_as(s: &str) -> Option<usize> {
    let (b, mut depth, mut found) = (s.as_bytes(), 0i32, None);
    for i in 0..b.len() {
        match b[i] {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ if depth == 0 && s[i..].starts_with(" as ") => found = Some(i),
            _ => {}
        }
    }
    found
}

/// Kiểm và chuyển thuộc tính trên thẻ component thư viện theo spec: prop lạ, sự kiện lạ, giá trị enum sai, thiếu prop bắt buộc là lỗi
/// (trên mọi đích, vì bước này chạy chung). Prop bố cục ngoài (§6.3) giữ nguyên cho native và được tính sẵn thành `suiLayoutStyle`
/// cho bản web; `class`/`style` thành `suiClass`/`suiStyle` (chỉ có tác dụng trên web).
fn library_attrs(c: &Component, tag: &str, attrs: Vec<Attr>, has_children: bool) -> R<Vec<Attr>> {
    check_library_attrs(c, tag, attrs, has_children).map_err(|(_, m)| ViewError::Structure(m))
}

/// Lỗi của một thẻ: đường tới chỗ sai (`["colors", "dark", "sidebr"]`, rỗng = cả thẻ) và thông báo.
type AttrError = (Vec<String>, String);

fn check_library_attrs(c: &Component, tag: &str, attrs: Vec<Attr>, has_children: bool) -> Result<Vec<Attr>, AttrError> {
    let fail = |path: Vec<String>, m: String| Err((path, format!("<{tag}> ({}::{}): {m}", c.library, c.path)));
    let err = |at: &str, m: String| fail(vec![at.to_string()], m);
    if has_children && c.slots.is_empty() {
        return fail(Vec::new(), "không nhận nội dung con".into());
    }
    let lib = uilib::library(&c.library);
    let layout_names: Vec<String> = match (&lib, c.layout_props) {
        (Some(l), true) => l.layout_props.clone(),
        _ => Vec::new(),
    };
    let (mut out, mut css, mut seen) = (Vec::new(), Vec::<String>::new(), Vec::<String>::new());
    for a in attrs {
        if a.name.starts_with('#') {
            out.push(a);
            continue;
        }
        if a.event {
            let name = if a.name == "on" { a.value.as_deref().and_then(|v| v.trim_start_matches(['\'', '"']).split(['\'', '"']).next()).unwrap_or("").to_string() } else { a.name.clone() };
            if c.event(&name).is_none() {
                let have: Vec<_> = c.events.iter().map(|(n, _)| format!("@{n}")).collect();
                return err(&a.name, format!("không có sự kiện `@{name}`{}", if have.is_empty() { String::new() } else { format!(" (có: {})", have.join(", ")) }));
            }
            out.push(a);
            continue;
        }
        let is_static = !a.binding && a.value.is_some();
        match a.name.as_str() {
            "class" | "style" => {
                let name = if a.name == "class" { "suiClass" } else { "suiStyle" };
                out.push(Attr { name: name.into(), ..a });
                continue;
            }
            _ => {}
        }
        if let Some(p) = c.prop(&a.name) {
            if is_static && !p.values.is_empty() {
                let v = a.value.as_deref().unwrap();
                if !p.values.iter().any(|x| x == v) {
                    return err(&a.name, format!("`{}=\"{v}\"` không hợp lệ (nhận: {})", a.name, p.values.join(", ")));
                }
            }
            if is_static && p.ty == PropTy::Num && a.value.as_deref().unwrap().trim().parse::<f64>().is_err() {
                return err(&a.name, format!("`{}` là số: viết `:{}=\"…\"` hoặc một số", a.name, a.name));
            }
            if a.value.is_none() && p.ty != PropTy::Bool {
                return err(&a.name, format!("`{}` cần giá trị", a.name));
            }
            let object = a.value.as_deref().filter(|_| a.binding && p.keys.is_object()).and_then(|v| parse_expr(v).ok());
            if let Some((mut path, m)) = object.and_then(|v| unknown_key(&a.name, &v, &p.keys)) {
                path.insert(0, a.name.clone());
                return fail(path, m);
            }
            seen.push(a.name.clone());
            // `size="42"`, `ellipsis="false"`: đúng kiểu ngay từ đây. Để dạng chữ thì `'false'` thành đúng ở JS, còn `size * 0.4` làm SSR hỏng cả trang.
            let typed = match (is_static, p.ty) {
                (true, PropTy::Num) => a.value.as_deref().and_then(|v| v.trim().parse().ok()).map(super::uilib_num),
                (true, PropTy::Bool) => a.value.clone().filter(|v| v == "true" || v == "false"),
                _ => None,
            };
            out.push(if typed.is_some() { Attr { value: typed, binding: true, ..a } } else { a });
            continue;
        }
        if layout_names.contains(&a.name) {
            let lib = lib.as_ref().unwrap();
            if a.name == "hidden" {
                // ẩn theo dữ liệu chạy được trên web: chuyển thẳng thành `suiHidden`
                match (&a.value, a.binding) {
                    (None, _) => out.push(Attr { name: "suiHidden".into(), value: None, binding: false, event: false }),
                    (Some(v), true) => out.push(Attr { name: "suiHidden".into(), value: Some(v.clone()), binding: true, event: false }),
                    (Some(v), false) if v == "true" => out.push(Attr { name: "suiHidden".into(), value: None, binding: false, event: false }),
                    _ => {}
                }
                out.push(a);
                continue;
            }
            if a.binding {
                return err(&a.name, format!("prop bố cục `:{}` theo dữ liệu chưa hỗ trợ trên web; dùng giá trị tĩnh", a.name));
            }
            match layout_css(lib, &a.name, a.value.as_deref()) {
                Ok(Some(x)) => css.push(x),
                Ok(None) => {}
                Err(m) => return err(&a.name, m),
            }
            out.push(a);
            continue;
        }
        let mut have: Vec<&str> = c.props.iter().map(|p| p.name.as_str()).collect();
        if !layout_names.is_empty() {
            have.push("prop bố cục §6.3");
        }
        return err(&a.name, format!("không có prop `{}` (có: {})", a.name, have.join(", ")));
    }
    if let Some(p) = c.props.iter().find(|p| p.required && !seen.contains(&p.name)) {
        return fail(Vec::new(), format!("thiếu prop bắt buộc `{}`", p.name));
    }
    if !css.is_empty() {
        out.push(Attr { name: "suiLayoutStyle".into(), value: Some(format!(" {}", css.join(" "))), binding: false, event: false });
    }
    Ok(out)
}

/// Khoá đầu tiên không có trong `keys` của spec, trong object viết ngay trên thẻ. Object đi qua biến thì không xét được ở đây.
fn unknown_key(name: &str, value: &Expr, keys: &serde_json::Value) -> Option<AttrError> {
    let (Expr::Object(entries), Some(known)) = (value, keys.as_object()) else { return None };
    entries.iter().find_map(|entry| {
        let (key, value) = match entry {
            ObjectEntry::Pair(ObjectKey::Ident(k) | ObjectKey::Str(k), v) => (k, v),
            // `{ sidebar }`
            ObjectEntry::Flag(v @ Expr::Ident(k)) => (k, v),
            _ => return None,
        };
        let Some(inner) = known.get(key) else {
            let have: Vec<_> = known.keys().map(String::as_str).collect();
            return Some((vec![key.clone()], format!("`{name}` không có khoá `{key}` (có: {})", have.join(", "))));
        };
        let (mut path, m) = unknown_key(&format!("{name}.{key}"), value, inner)?;
        path.insert(0, key.clone());
        Some((path, m))
    })
}

/// Thẻ component thư viện viết sai so với spec, kèm vị trí byte trong tệp nguồn: cùng phép kiểm với lúc biên dịch, cho `rust-saoc lint`.
/// View không tách hay không nạp được khai báo thì bỏ qua, lỗi đó do lúc biên dịch báo.
pub fn lint(src: &str) -> Vec<(usize, String)> {
    let Ok(parts) = crate::source::SourceSplitter::default().split(src) else { return Vec::new() };
    let views: Vec<String> = parts.declarations.iter().filter(|d| js_import_decl(d).is_none()).cloned().collect();
    let Ok((imports, _)) = Imports::collect(&views) else { return Vec::new() };
    if imports.1.is_empty() {
        return Vec::new();
    }
    // thay bằng khoảng trắng cùng độ dài để vị trí không lệch
    let skip = crate::rx!(r"(?-u)(?is)\{\{--.*?--\}\}|<!--.*?-->|@verbatim.*?@endverbatim|<script\b.*?</script>|<style\b.*?</style>");
    let masked = skip.replace_all(src.as_bytes(), |m: &regex::bytes::Captures| vec![b' '; m[0].len()]).into_owned();
    let masked = String::from_utf8(masked).expect("chỉ thay nguyên cụm UTF-8");
    let mut out = Vec::new();
    for (at, _) in masked.match_indices('<') {
        for (tag, c) in &imports.1 {
            let Some(open) = open_tag(&masked, at, tag) else { continue };
            let Ok(attrs) = parse_attributes(open.attrs) else { continue };
            if let Err((path, message)) = check_library_attrs(c, tag, attrs, false) {
                let start = at + 1 + tag.len();
                out.push((locate(open.attrs, &path).map_or(at, |i| start + i), message));
            }
        }
    }
    out
}

/// Vị trí của tên cuối trong `path`, tìm lần lượt từng tên từ trái sang.
fn locate(text: &str, path: &[String]) -> Option<usize> {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
    let (mut from, mut found) = (0, None);
    for name in path {
        let at = from + text[from..].match_indices(name.as_str()).map(|(i, _)| i).find(|i| !word(text[..from + i].chars().next_back()) && !word(text[from + i + name.len()..].chars().next()))?;
        (from, found) = (at + name.len(), Some(at));
    }
    found
}

/// CSS của một prop bố cục ngoài có giá trị tĩnh (khớp `saola_ui::desktop::LayoutProps::apply`).
fn layout_css(lib: &uilib::Library, name: &str, value: Option<&str>) -> Result<Option<String>, String> {
    let v = value.unwrap_or("true").trim();
    let space = |x: &str| uilib::space_px(lib, x).map(|n| format!("{}px", trim_num(n))).ok_or_else(|| format!("`{name}=\"{x}\"`: không phải số px hay token khoảng cách ({})", lib.space.keys().cloned().collect::<Vec<_>>().join(", ")));
    let dim = |x: &str| -> Result<String, String> {
        Ok(match x {
            "fill" | "full" => "100%".into(),
            "hug" | "auto" => "auto".into(),
            _ if x.ends_with('%') => x.into(),
            _ => space(x)?,
        })
    };
    let num = |x: &str| x.parse::<f64>().map(trim_num).map_err(|_| format!("`{name}` phải là số, không phải `{x}`"));
    Ok(Some(match name {
        "margin" => format!("margin: {};", v.split_whitespace().map(space).collect::<Result<Vec<_>, _>>()?.join(" ")),
        "marginX" => format!("margin-inline: {};", space(v)?),
        "marginY" => format!("margin-block: {};", space(v)?),
        "marginTop" => format!("margin-top: {};", space(v)?),
        "marginBottom" => format!("margin-bottom: {};", space(v)?),
        "marginStart" => format!("margin-inline-start: {};", space(v)?),
        "marginEnd" => format!("margin-inline-end: {};", space(v)?),
        "width" | "height" => format!("{name}: {};", dim(v)?),
        "minWidth" => format!("min-width: {};", dim(v)?),
        "maxWidth" => format!("max-width: {};", dim(v)?),
        "minHeight" => format!("min-height: {};", dim(v)?),
        "maxHeight" => format!("max-height: {};", dim(v)?),
        "fill" if v == "false" => return Ok(None),
        "fill" => "width: 100%; flex-grow: 1;".into(),
        "grow" => format!("flex-grow: {};", num(v)?),
        "shrink" => format!("flex-shrink: {};", num(v)?),
        "alignSelf" => match v {
            "start" => "align-self: flex-start;".into(),
            "end" => "align-self: flex-end;".into(),
            "center" | "stretch" => format!("align-self: {v};"),
            _ => return Err(format!("`alignSelf=\"{v}\"` không hợp lệ (nhận: start, center, end, stretch)")),
        },
        "span" => format!("grid-column: span {};", num(v)?),
        "order" => format!("order: {};", num(v)?),
        other => return Err(format!("prop bố cục `{other}` chưa hỗ trợ (cần `Layer`, kế hoạch §6.2)")),
    }))
}

fn trim_num(n: f64) -> String {
    if n.fract() == 0.0 { format!("{}", n as i64) } else { format!("{n}") }
}

/// Tên thẻ suy từ biểu thức đường dẫn: literal cuối → đoạn sau dấu chấm cuối; `$__x__` → `x`; còn lại bỏ ký tự lạ.
fn derive_name(path: &str) -> Option<String> {
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    let lits: Vec<_> = crate::rx!(r#"(?-u)['"]([^'"]+)['"]"#).captures_iter(path.as_bytes()).collect();
    if let Some(last) = lits.last() {
        let s = String::from_utf8_lossy(last.get(1).unwrap().as_bytes()).into_owned();
        // chuẩn đường dẫn mới: `home/parts/mapcard` (hoặc kèm đuôi `.sao`); dạng chấm cũ `home.parts.mapcard` vẫn nhận
        let s = s.strip_suffix(".sao").unwrap_or(&s);
        let name = s.rsplit(['/', '.']).next().unwrap_or("").to_string();
        return (!name.is_empty()).then_some(name);
    }
    if let Some(m) = crate::rx!(r"(?-u)\A\$_*([a-zA-Z][a-zA-Z0-9_]*?)_*\z").captures(path.as_bytes()) {
        return Some(String::from_utf8_lossy(m.get(1).unwrap().as_bytes()).into_owned());
    }
    let clean: String = path.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    (!clean.is_empty()).then_some(clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn imports(decls: &[&str]) -> Imports {
        Imports::collect(&decls.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap().0
    }

    #[test]
    fn names_come_from_path_alias_or_object() {
        let i = imports(&["@import(__module__ + 'home.parts.mapcard')", "@import(__component__ + 'x.y' as zed)", "@import({ a: 'p.a', 'b': q })"]);
        let tags: Vec<_> = i.0.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(tags, ["mapcard", "zed", "a", "b"]);
    }

    #[test]
    fn tag_names_from_slash_and_dot_paths() {
        let i = imports(&["@import(__module__ + 'home/parts/mapcard')", "@import(__component__ + 'ui/code-block.sao')", "@import(__module__ + 'a.b.old')"]);
        let tags: Vec<_> = i.0.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(tags, ["mapcard", "code-block", "old"]);
    }

    #[test]
    fn self_closing_and_paired() {
        let i = imports(&["@import(__c__ + 'card')"]);
        assert_eq!(i.resolve("<card :a=\"x > 1\" t=\"hi\" ok />").unwrap(), "@include(__c__ + 'card', { 'a': x > 1, '\u{3}t': \"hi\", 'ok': true })");
        assert_eq!(i.resolve("<card @edit(go)><p>x</p></card>").unwrap(), "@importInclude(__c__ + 'card', { 'on$edit': go })\n<p>x</p>\n@endImportInclude");
        assert_eq!(i.resolve("<card><card/></card>").unwrap(), "@importInclude(__c__ + 'card')\n@include(__c__ + 'card')\n@endImportInclude");
        assert_eq!(i.resolve("<cardx/>").unwrap(), "<cardx/>");
    }

    #[test]
    fn use_is_a_view_import_like_import_as() {
        let i = imports(&["@use(__module__ + 'roster.item' as RosterItem)", "@use(__c__ + 'card')"]);
        let tags: Vec<_> = i.0.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(tags, ["RosterItem", "card"]);
        // `@useState`/`@useAuth` không phải `@use(`
        assert!(imports(&["@useState(x)", "@useAuth()"]).0.is_empty());
    }

    #[test]
    fn import_with_from_is_js_not_a_view() {
        assert_eq!(js_import_decl("@import({ money } from '@web/lib/format')"), Some(("import { money } from '@web/lib/format';".into(), false)));
        assert_eq!(js_import_decl("@import(type { Row } from \"./types\")"), Some(("import type { Row } from \"./types\";".into(), true)));
        assert_eq!(js_import_decl("@import(Chart from 'chart.js')").map(|x| x.0), Some("import Chart from 'chart.js';".into()));
        // dạng cũ nạp view: không có `from`
        assert_eq!(js_import_decl("@import(__module__ + 'roster.item' as RosterItem)"), None);
        assert_eq!(js_import_decl("@use({ a } from 'x')"), None);
    }

    fn lib(decls: &[&str]) -> Result<Imports, String> {
        super::uilib::test_library();
        Imports::collect(&decls.iter().map(|s| s.to_string()).collect::<Vec<_>>()).map(|x| x.0).map_err(|e| e.to_string())
    }

    #[test]
    fn library_use_every_form() {
        let tags = |i: Imports| i.0.iter().map(|(t, p)| format!("{t}={p}")).collect::<Vec<_>>();
        assert_eq!(tags(lib(&["@use(saolaui::Button)"]).unwrap()), ["Button='saolaui.actions.Button'"]);
        assert_eq!(tags(lib(&["@use(saolaui::actions::Button as Btn)"]).unwrap()), ["Btn='saolaui.actions.Button'"]);
        assert_eq!(tags(lib(&["@use(saolaui::layout::{Stack, Row})"]).unwrap()), ["Stack='saolaui.layout.Stack'", "Row='saolaui.layout.Row'"]);
        assert_eq!(tags(lib(&["@use(saolaui::layout::{Stack, Row} as {S, R})"]).unwrap()), ["S='saolaui.layout.Stack'", "R='saolaui.layout.Row'"]);
        assert_eq!(tags(lib(&["@use(saolaui::layout::{Stack as S, Row})"]).unwrap()), ["S='saolaui.layout.Stack'", "Row='saolaui.layout.Row'"]);
        assert_eq!(tags(lib(&["@use(saolaui::layout::{Stack} as S)"]).unwrap()), ["S='saolaui.layout.Stack'"]);
        // dự án vẫn dùng đường dẫn chuỗi như cũ
        assert_eq!(tags(lib(&["@use(__c__ + 'card' as Card)"]).unwrap()), ["Card=__c__ + 'card'"]);
    }

    #[test]
    fn library_use_errors() {
        let e = |d: &str| lib(&[d]).unwrap_err();
        assert!(e("@use(saolaui::layout::{Stack, Row} as {S})").contains("2 component nhưng 1"));
        assert!(e("@use(saolaui::layout::{Stack as S, Row} as {A, B})").contains("đã có `as`"));
        assert!(e("@use(saolaui::layout::{Stack, Row} as S)").contains("as {…}"));
        assert!(e("@use(saolaui::Button as btn)").contains("PascalCase"));
        assert!(e("@use(saolaui::layout::Stak)").contains("Stack"));
        assert!(e("@use(nolib::Button)").contains("--ui-lib"));
        assert!(lib(&["@use(saolaui::Button)", "@use(saolaui::Link as Button)"]).unwrap_err().contains("đã dùng"));
    }

    #[test]
    fn unknown_keys_of_an_object_prop_are_errors_with_their_position() {
        let root = std::env::temp_dir().join(format!("saoc-keys-{}", std::process::id()));
        std::fs::create_dir_all(root.join("spec")).unwrap();
        std::fs::write(
            root.join("spec/Theme.json"),
            r#"{"name":"Theme","layoutProps":false,"slots":{"default":{}},"props":{"mode":{"type":"enum","values":["light"],"default":"light"},"params":{"type":"object","default":{}},"colors":{"type":"object","default":{},"keys":{"surface":"color","sidebar":"color","dark":{"sidebar":"color"}}}}}"#,
        )
        .unwrap();
        std::fs::write(root.join("saola-ui.json"), r#"{"specVersion":1,"library":"keyslib","exports":{"Theme":"base::Theme"},"components":{"base::Theme":{"name":"Theme","group":"base","spec":"spec/Theme.json","targets":{}}}}"#).unwrap();
        uilib::register("keyslib", &root).unwrap();
        std::fs::remove_dir_all(&root).ok();
        let view = |attrs: &str| format!("@use keyslib::Theme\n<template>\n  <Theme {attrs}>x</Theme>\n</template>\n");
        // (cột trong dòng thứ ba, thông báo)
        let found = |attrs: &str| -> Vec<(usize, String)> {
            let src = view(attrs);
            lint(&src).into_iter().map(|(at, m)| (at - src.rfind("  <Theme").unwrap() + 1, m)).collect()
        };
        let compiles = |attrs: &str| crate::view::compile_render(&crate::source::SourceSplitter::default().split(&view(attrs)).unwrap(), "a/").map_err(|e| e.to_string());

        let typo = ":colors=\"{ surface: '#fff', sidebr: '#eee' }\"";
        let e = found(typo);
        assert_eq!((e.len(), e[0].0), (1, 11 + typo.find("sidebr").unwrap() - 1), "{e:?}");
        assert!(e[0].1.contains("`colors` không có khoá `sidebr` (có: surface, sidebar, dark)"), "{e:?}");
        assert!(compiles(typo).unwrap_err().contains("`colors` không có khoá `sidebr`"));
        // khoá lồng; `sidebar` và `mode` đứng trước không làm lệch vị trí
        let nested = "mode=\"light\" :colors=\"{ sidebar: '#fff', 'dark': { mode: '#000' } }\"";
        let e = found(nested);
        assert_eq!(e[0].0, 11 + nested.rfind("mode").unwrap() - 1, "{e:?}");
        assert!(e[0].1.contains("`colors.dark` không có khoá `mode` (có: sidebar)"), "{e:?}");
        assert!(found(":colors=\"{ sidebr }\"")[0].1.contains("`sidebr`"));
        // đúng khoá, prop không khai `keys`, và object đi qua biến: không báo
        for ok in [":colors=\"{ surface: '#fff', dark: { sidebar: a ? '#000' : '#111' } }\"", ":params=\"{ any: 1 }\"", ":colors=\"palette\"", ":colors=\"{}\""] {
            assert_eq!(found(ok), vec![], "{ok}");
        }
        // các lỗi thuộc tính khác của cùng phép kiểm; chú thích và @verbatim không tính
        assert!(found("mode=\"dim\"")[0].1.contains("không hợp lệ") && found("colour=\"x\"")[0].1.contains("không có prop `colour`"));
        for off in ["{{-- <Theme colour=\"x\"> é --}}", "<!-- <Theme colour=\"x\"> -->", "@verbatim <Theme colour=\"x\"> @endverbatim"] {
            assert_eq!(lint(&format!("@use keyslib::Theme\n<template>\n{off}\n</template>\n")), vec![], "{off}");
        }
    }

    #[test]
    fn library_tags_check_props_and_compute_web_layout() {
        let i = lib(&["@use(saolaui::Button)", "@use(saolaui::Icon)"]).unwrap();
        let out = i.resolve(r#"<Button variant="tonal" marginTop="md" width="fill" :hidden="busy" class="x" @click(save())>Lưu</Button>"#).unwrap();
        assert!(out.starts_with("@importInclude('saolaui.actions.Button', {"), "{out}");
        for want in ["'\u{3}variant': \"tonal\"", "'suiHidden': busy", "'\u{3}suiClass': \"x\"", "'on$click': save()", "'\u{3}suiLayoutStyle': \" margin-top: 16px; width: 100%;\"", "'\u{3}marginTop': \"md\""] {
            assert!(out.contains(want), "thiếu {want}: {out}");
        }
        let e = |t: &str| i.resolve(t).unwrap_err().to_string();
        assert!(e(r#"<Button variant="big">x</Button>"#).contains("filled, tonal"));
        assert!(e(r#"<Button colour="red">x</Button>"#).contains("không có prop `colour`"));
        assert!(e(r#"<Button @hover(x())>x</Button>"#).contains("@click"));
        assert!(e(r#"<Icon />"#).contains("thiếu prop bắt buộc `name`"));
        assert!(e(r#"<Icon name="x">a</Icon>"#).contains("không nhận nội dung con"));
        assert!(e(r#"<Button :margin="m">x</Button>"#).contains("chưa hỗ trợ trên web"));
        assert!(e(r#"<Button margin="huge">x</Button>"#).contains("token khoảng cách"));
    }

}
