//! Thẻ component: `@import(đường_dẫn [as tên])` khai báo bảng THẺ → ĐƯỜNG DẪN, rồi `<tên …/>` thành `@include(đường_dẫn, {…})`
//! và `<tên …>nội dung</tên>` thành `@importInclude(đường_dẫn, {…})` … `@endImportInclude`.
//! Port của `Template/ImportParser`, `Template/ImportTagResolver`, `Preprocessor/ImportAliases` (PHP); chạy ở mức văn bản trước bộ phân tích view.

use super::ViewError;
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
#[derive(Default, Clone, Debug)]
pub struct Imports(pub Vec<(String, String)>);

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
        Ok((imports, rest))
    }

    fn parse(&mut self, inner: &str) -> R<()> {
        // import JS/TS (`… from 'x'`) không phải khai báo thẻ: `with_imports` đã tách trước khi tới đây
        debug_assert!(js_import(inner).is_none());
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

    /// Thẻ component trong `template` thành include. Không có import ⇒ giữ nguyên.
    pub fn resolve(&self, template: &str) -> R<String> {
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
            code = resolve_paired(&code, tag, path)?;
        }
        Ok(code)
    }

    fn resolve_self_closing(&self, code: &str) -> R<String> {
        let (mut out, mut i) = (String::with_capacity(code.len()), 0);
        while i < code.len() {
            let rest = &code[i..];
            let hit = if rest.starts_with('<') { self.0.iter().find_map(|(t, p)| open_tag(code, i, t).filter(|o| o.self_close).map(|o| (o, p))) } else { None };
            match hit {
                Some((o, path)) => {
                    out.push_str(&build_include(path, &parse_attributes(o.attrs)?, None)?);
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

fn resolve_paired(code: &str, tag: &str, path: &str) -> R<String> {
    let mut code = code.to_string();
    for _ in 0..100 {
        let Some((start, open)) = find_open(&code, tag, 0, false) else { break };
        let Some((close, close_end)) = find_close(&code, tag, open.end) else { break };
        let children = code[open.end..close].trim().to_string();
        let attrs = parse_attributes(open.attrs)?;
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
}
