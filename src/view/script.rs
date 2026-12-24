//! Thân `<script setup>`: tên method của view, phần import kéo lên đầu tệp, thân chép vào constructor, và danh sách
//! `setUserDefinedConfig`. Port của `Compiler/RegisterParser::parseScripts` (nhánh `setup`) cộng `MainCompiler::splitSetupScript`,
//! `usedSetupFunctions`, `indentBlock`, `reindentBase`. Làm việc theo byte như PHP.
//!
//! Chưa nhận: `<script>` thường (không `setup`) có nội dung hay `src`: PHP đưa chúng vào `scripts[]` của cấu hình.

use std::collections::HashSet;

use crate::rx;
use crate::source::SetupFunctions;
use crate::support::{blade_comment, php};
use crate::view::ViewError;

/// Method vòng đời mà PHP luôn đưa vào `setUserDefinedConfig` dù template không gọi tới.
pub(super) const LIFECYCLE: [&str; 22] = [
    "mounting", "mounted", "starting", "started", "pausing", "paused", "resuming", "resumed", "stopping", "stopped", "unmounting",
    "unmounted", "destroying", "destroyed", "onInit", "onMounted", "onUpdated", "onDestroy", "onActivated", "onDeactivated", "onPause",
    "onResume",
];

#[derive(Debug, Default, Clone)]
pub struct ScriptData {
    /// Thân của từng `<script setup>` (đã trim), theo thứ tự tệp.
    pub setup_content: Vec<String>,
    /// Hàm khai báo cấp ngoài cùng của mọi script setup.
    pub setup_functions: Vec<String>,
    /// Phần ruột của `export default { … }` (dạng cũ), gộp nhiều script bằng `,\n    `.
    pub object_body: Option<String>,
    /// `scripts[]` của cấu hình: `<script src>` và `<script>` thường có nội dung.
    pub scripts: Vec<ScriptAsset>,
    /// `styles[]` của cấu hình: `<style>` thường (có nội dung) rồi `<link rel="stylesheet">`.
    pub styles: Vec<StyleAsset>,
    /// Class scope của `<style scoped>` (rỗng nếu không có); mọi phần tử của view mang class này.
    pub scope_class: String,
}

/// Thuộc tính của thẻ `<script>`/`<style>`/`<link>` ngoài `src`, `href`, `rel`, `scoped`, `lang`: `id`, `class`, và phần còn lại theo thứ tự nguồn.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AssetAttrs {
    pub id: String,
    pub class_name: String,
    /// `None` = thuộc tính không giá trị (`defer`).
    pub attributes: Vec<(String, Option<String>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptAsset {
    Code { content: String, attrs: AssetAttrs },
    Src { src: String, attrs: AssetAttrs },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StyleAsset {
    Code { content: String, attrs: AssetAttrs },
    Href { href: String, attrs: AssetAttrs },
}

/// Ba mảnh PHP chèn vào khung tệp.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScriptFragments {
    /// Thay `[COMPONENT_IMPORTS]` (import, kiểu, `export` rời), rỗng nếu không có.
    pub imports: String,
    /// Thay `[COMPONENT_SCRIPT_CONTENTS]`: thân script đã thụt về cột 8.
    pub body: String,
    /// Phần ruột của `setUserDefinedConfig({ … })`, đã thụt về cột 12.
    pub user_defined: String,
}

impl ScriptData {
    /// Tên mà template được phép gọi như method của view: hàm cấp ngoài cùng và method của `export default { … }`.
    pub fn method_names(&self) -> HashSet<String> {
        let mut out: HashSet<String> = self.setup_functions.iter().cloned().collect();
        if let Some(obj) = &self.object_body {
            out.extend(object_method_names(obj));
        }
        out
    }

    /// `generated`: văn bản đã sinh của render (và prerender/cấu hình khi có) để biết hàm nào được template nhắc tới.
    pub fn fragments(&self, generated: &str) -> ScriptFragments {
        let (imports, contents) = split_setup_script(&self.setup_content.join("\n\n"));
        let mut user = Vec::new();
        if let Some(o) = &self.object_body {
            if !o.trim().is_empty() {
                user.push(o.trim().to_string());
            }
        }
        for name in &self.setup_functions {
            if LIFECYCLE.contains(&name.as_str()) || mentions_handler(generated, name) {
                user.push(name.clone());
            }
        }
        ScriptFragments {
            imports: if imports.trim().is_empty() { String::new() } else { imports },
            body: {
                let b = indent_block(&contents, 8);
                if b.trim().is_empty() { String::new() } else { b }
            },
            user_defined: reindent_base(&user.join(",\n"), 4, 12),
        }
    }
}

/// `"handler":"name"` hoặc `this.view.name` trong mã đã sinh.
fn mentions_handler(generated: &str, name: &str) -> bool {
    let n = regex::escape(name);
    let re = regex::Regex::new(&format!(r#"["']handler["']\s*:\s*["']{n}["']|\bthis\.view\.{n}\b"#)).expect("regex hợp lệ");
    re.is_match(generated)
}

/// Quét các thẻ `<script>`; chỉ nhận nhánh `setup`. `Err(Unsupported)` với `<script>` thường có nội dung hoặc `src`.
pub fn parse_scripts(content: &str) -> Result<ScriptData, ViewError> {
    let blanked = blade_comment::blank(content.as_bytes());
    let re = rx!(r"(?-u)(?i)<script\b([^>]*?)>((?s:.)*?)</script>");
    let setup_re = rx!(r"(?-u)(?i)(?:^|\s)setup(?:\s|=|\z)");
    let src_re = rx!(r#"(?-u)(?i)\bsrc\s*=\s*["']"#);
    let (mut data, mut seen, mut exports) = (ScriptData::default(), HashSet::<Vec<u8>>::new(), HashSet::<String>::new());
    let bytes = content.as_bytes();
    for m in re.captures_iter(&blanked) {
        let whole = m.get(0).unwrap();
        let attrs = m.get(1).unwrap();
        let inner = m.get(2).unwrap();
        let full = bytes[whole.start()..whole.end()].to_vec();
        if !seen.insert(full) {
            continue;
        }
        let attrs_text = &bytes[attrs.start()..attrs.end()];
        let is_setup = setup_re.is_match(attrs_text);
        if src_re.is_match(attrs_text) {
            let attrs_str = php::to_string(attrs_text);
            let src = asset_attr(&attrs_str, "src").ok_or_else(|| ViewError::Unsupported("<script src=…> không đọc được giá trị".into()))?;
            if src.contains("{{") {
                return Err(ViewError::Unsupported("<script src> có `{{ }}` (PHP dựng template literal)".into()));
            }
            data.scripts.push(ScriptAsset::Src { src, attrs: parse_asset_attrs(&attrs_str, &["src"]) });
            continue;
        }
        let script = php::to_string(&bytes[inner.start()..inner.end()]);
        let script = script.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B')).to_string();
        if script.is_empty() {
            continue;
        }
        if !is_setup {
            if find_export_object(&script).is_some() {
                return Err(ViewError::Unsupported("<script> thường có `export default {…}` (PHP gộp vào userDefined)".into()));
            }
            data.scripts.push(ScriptAsset::Code { content: script, attrs: parse_asset_attrs(&php::to_string(attrs_text), &[]) });
            continue;
        }
        if let Some(object) = find_export_object(&script) {
            if exports.insert(object.clone()) {
                if let Some(inner_obj) = object_inner(&object) {
                    data.object_body = Some(match data.object_body.take() {
                        None => inner_obj,
                        Some(prev) => format!("{prev},\n    {inner_obj}"),
                    });
                }
            }
        }
        data.setup_content.push(script.clone());
        for name in SetupFunctions.names(&script) {
            if !data.setup_functions.contains(&name) {
                data.setup_functions.push(name);
            }
        }
    }
    parse_styles(content, &mut data)?;
    let dup: Vec<String> = data.object_body.as_deref().map(object_method_names).unwrap_or_default().into_iter().filter(|n| data.setup_functions.contains(n)).collect();
    if let Some(name) = dup.first() {
        return Err(ViewError::Structure(format!("Duplicate setup method \"{name}\" in export object and top-level function.")));
    }
    Ok(data)
}

/// Giá trị của thuộc tính `name="…"` / `name='…'`.
fn asset_attr(attrs: &str, name: &str) -> Option<String> {
    let re = regex::bytes::Regex::new(&format!(r#"(?-u)(?i)\b{name}\s*=\s*(?:"([^"]*)"|'([^']*)')"#)).ok()?;
    let c = re.captures(attrs.as_bytes())?;
    c.get(1).or_else(|| c.get(2)).map(|m| php::to_string(m.as_bytes()))
}

/// `RegisterParser::parseAttributes`: regex `(\w+(?:-\w+)*)(?:=(["'])([^"']*?)\2|(?==|\s|$))` quét liên tiếp; `id` và `class` tách riêng,
/// thuộc tính không giá trị (hoặc giá trị không nháy, mà PHP hiểu thành thuộc tính rời) là `None`. `exclude` (chữ thường) bị bỏ.
fn parse_asset_attrs(attrs: &str, exclude: &[&str]) -> AssetAttrs {
    let name = rx!(r"(?-u)\w+(?:-\w+)*");
    let b = attrs.as_bytes();
    let mut out = AssetAttrs::default();
    let mut pos = 0usize;
    while let Some(m) = name.find_at(b, pos) {
        let nm = php::to_string(m.as_bytes()).to_ascii_lowercase();
        let end = m.end();
        let (value, next) = match (b.get(end), b.get(end + 1)) {
            (Some(b'='), Some(&q)) if q == b'"' || q == b'\'' => {
                // `[^"']*?` rồi đúng ký tự nháy mở: nội dung không được chứa nháy nào
                match b[end + 2..].iter().position(|&c| c == b'"' || c == b'\'') {
                    Some(k) if b[end + 2 + k] == q => (Some(php::to_string(&b[end + 2..end + 2 + k])), end + 2 + k + 1),
                    _ => {
                        pos = end;
                        continue;
                    }
                }
            }
            (None, _) | (Some(b'='), _) => (None, end),
            (Some(c), _) if php::is_space(*c) => (None, end),
            _ => {
                pos = end;
                continue;
            }
        };
        pos = next;
        if exclude.contains(&nm.as_str()) {
            continue;
        }
        let v = value.filter(|v| !v.is_empty());
        match nm.as_str() {
            "id" => out.id = v.unwrap_or_default(),
            "class" => out.class_name = v.unwrap_or_default(),
            _ => out.attributes.push((nm, v)),
        }
    }
    out
}

/// `RegisterParser::parseStyles`: `<style>` (nội dung không rỗng) rồi `<link rel="stylesheet" href>`. `scoped` và `lang` khác css chưa nhận.
fn parse_styles(content: &str, data: &mut ScriptData) -> Result<(), ViewError> {
    let scan = blade_comment::blank(content.as_bytes());
    let bytes = content.as_bytes();
    let style = rx!(r"(?-u)(?i)<style\b([^>]*?)>((?s:.)*?)</style>");
    let scoped_re = rx!(r"(?-u)(?i)\bscoped\b");
    // class scope suy từ MỌI khối scoped (kể cả rỗng, chưa trim), như `ScopedStyle::extract`
    let blocks: Vec<String> = style
        .captures_iter(&scan)
        .filter(|m| scoped_re.is_match(&bytes[m.get(1).unwrap().start()..m.get(1).unwrap().end()]))
        .map(|m| php::to_string(&bytes[m.get(2).unwrap().start()..m.get(2).unwrap().end()]))
        .collect();
    data.scope_class = super::scoped::class_for(&blocks);
    for m in style.captures_iter(&scan) {
        let (attrs, inner) = (m.get(1).unwrap(), m.get(2).unwrap());
        let css = php::to_string(&bytes[inner.start()..inner.end()]);
        let css = css.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B')).to_string();
        if css.is_empty() {
            continue;
        }
        let a = php::to_string(&bytes[attrs.start()..attrs.end()]);
        if let Some(lang) = asset_attr(&a, "lang") {
            let l = lang.trim().to_ascii_lowercase();
            if !l.is_empty() && l != "css" {
                return Err(ViewError::Unsupported(format!("<style lang=\"{lang}\">: PHP báo lỗi (chỉ nhận CSS thuần)")));
            }
        }
        let css = if scoped_re.is_match(a.as_bytes()) { super::scoped::apply(&css, &data.scope_class) } else { css };
        data.styles.push(StyleAsset::Code { content: css, attrs: parse_asset_attrs(&a, &["scoped", "lang"]) });
    }
    let link = rx!(r"(?-u)(?i)<link\b([^>]*)>");
    for m in link.captures_iter(bytes) {
        let a = php::to_string(m.get(1).unwrap().as_bytes());
        let Some(rel) = asset_attr(&a, "rel") else { continue };
        if !rel.to_ascii_lowercase().split_whitespace().any(|t| t == "stylesheet") {
            continue;
        }
        let Some(href) = asset_attr(&a, "href") else { continue };
        if href.contains("{{") {
            return Err(ViewError::Unsupported("<link href> có `{{ }}` (PHP dựng template literal)".into()));
        }
        data.styles.push(StyleAsset::Href { href, attrs: parse_asset_attrs(&a, &["href", "rel"]) });
    }
    Ok(())
}

/// `{ … }` đầu tiên sau `export` hoặc `export default`, đếm ngoặc thô như PHP (không biết chuỗi).
fn find_export_object(content: &str) -> Option<String> {
    let re = rx!(r"(?-u)export\s+(?:default\s*)?(\{)");
    let b = content.as_bytes();
    let start = re.captures(b)?.get(1)?.start();
    let mut depth = 1;
    for (i, &c) in b.iter().enumerate().skip(start + 1) {
        depth += i32::from(c == b'{') - i32::from(c == b'}');
        if depth == 0 {
            return Some(php::to_string(&b[start..=i]));
        }
    }
    None
}

fn object_inner(object: &str) -> Option<String> {
    let o = object.trim();
    if !(o.starts_with('{') && o.ends_with('}')) {
        return None;
    }
    let inner = o[1..o.len() - 1].trim();
    (!inner.is_empty()).then(|| inner.to_string())
}

/// Tên method mức trên cùng của `{ name() {…}, other: function {…}, third: (x) => … }`.
fn object_method_names(body: &str) -> Vec<String> {
    let method = rx!(r"(?-u)^(?:async\s+)?(?:\*\s*)?([a-zA-Z_$][\w$]*)\s*\(");
    let prop = rx!(r"(?-u)^([a-zA-Z_$][\w$]*)\s*:\s*(?:async\s*)?(?:function\b|\([^()]*\)\s*=>|[a-zA-Z_$][\w$]*\s*=>)");
    let mut out = Vec::new();
    for chunk in split_top_level_commas(body) {
        let t = chunk.trim();
        if let Some(c) = method.captures(t.as_bytes()).or_else(|| prop.captures(t.as_bytes())) {
            let n = php::to_string(c.get(1).unwrap().as_bytes());
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

/// Tách theo dấu phẩy ở cấp ngoài cùng `() [] {}`, bỏ qua chuỗi `' " \``.
fn split_top_level_commas(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth, mut quote) = (Vec::new(), String::new(), 0i32, '\0');
    let mut prev = '\0';
    for c in s.chars() {
        if quote != '\0' {
            cur.push(c);
            if c == quote && prev != '\\' {
                quote = '\0';
            }
        } else {
            match c {
                '\'' | '"' | '`' => {
                    quote = c;
                    cur.push(c);
                }
                '(' | '[' | '{' => {
                    depth += 1;
                    cur.push(c);
                }
                ')' | ']' | '}' => {
                    depth -= 1;
                    cur.push(c);
                }
                ',' if depth == 0 => out.push(std::mem::take(&mut cur)),
                _ => cur.push(c),
            }
        }
        prev = c;
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

/// Tên giá trị mà các dòng `import` của script đưa vào (mặc định, `{ a, b as c }`, `* as ns`); bỏ import kiểu.
pub fn imported_names(setup: &str) -> Vec<String> {
    let re = regex::Regex::new(r#"(?m)^[ \t]*import\s+([^;'"]+?)\s*\bfrom\s*['"]"#).expect("regex hợp lệ");
    let mut out = Vec::new();
    for c in re.captures_iter(setup) {
        let clause = c[1].trim();
        if clause.starts_with("type ") || clause.starts_with("type{") {
            continue;
        }
        for item in clause.split(['{', '}', ',']).map(str::trim).filter(|i| !i.is_empty() && !i.starts_with("type ")) {
            out.extend(item.split_whitespace().last().map(String::from));
        }
    }
    out
}

/// `MainCompiler::splitSetupScript`: `(imports, thân)`. Bỏ `export default {…}`; `import`, `export …`, `type/interface` thành import.
pub fn split_setup_script(setup: &str) -> (String, String) {
    if setup.trim().is_empty() {
        return (String::new(), String::new());
    }
    let owned = format!("{setup}\n\n");
    let lines: Vec<&str> = owned.split('\n').collect();
    let (mut imports, mut other): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    let count = |l: &str| l.matches('{').count() as i32 - l.matches('}').count() as i32;
    let (mut i, n) = (0usize, lines.len());
    while i < n {
        let line = lines[i];
        let s = line.trim();
        if s.starts_with("export default") {
            if line.contains('{') {
                let mut depth = count(line);
                i += 1;
                while i < n && depth > 0 {
                    depth += count(lines[i]);
                    i += 1;
                }
                continue;
            }
            i += 1;
            continue;
        }
        if s.starts_with("export interface ") || s.starts_with("interface ") || s.starts_with("export type ") || (s.starts_with("type ") && s.contains('=')) {
            imports.push(line);
            if line.contains('{') && !s.ends_with('}') {
                let mut depth = count(line);
                i += 1;
                while i < n && depth > 0 {
                    imports.push(lines[i]);
                    depth += count(lines[i]);
                    i += 1;
                }
                continue;
            }
            if !line.contains('{') {
                i += 1;
                continue;
            }
        } else if s.starts_with("import ") || (s.starts_with("export ") && !s.starts_with("export default")) {
            imports.push(line);
        } else if s.is_empty() {
            if !imports.is_empty() && other.is_empty() {
                imports.push(line);
            } else {
                other.push(line);
            }
        } else {
            other.push(line);
        }
        i += 1;
    }
    (imports.join("\n"), other.join("\n"))
}

fn ltrim(l: &str) -> &str {
    l.trim_start_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// `reindentBase`: dòng trống → rỗng; dòng khác → `to` dấu cách + phần thụt thừa (so với `from`) + nội dung.
pub fn reindent_base(text: &str, from: usize, to: usize) -> String {
    text.split('\n')
        .map(|l| {
            if l.trim().is_empty() {
                return String::new();
            }
            let leading = l.len() - ltrim(l).len();
            format!("{}{}", " ".repeat(to + leading.saturating_sub(from)), ltrim(l))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `indentBlock`: thụt về cột `to`, lấy dòng thụt ít nhất làm gốc.
pub fn indent_block(text: &str, to: usize) -> String {
    let min = text.split('\n').filter(|l| !l.trim().is_empty()).map(|l| l.len() - ltrim(l).len()).min().unwrap_or(0);
    reindent_base(text, min, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_hoist_and_body_keeps_order() {
        let (imp, body) = split_setup_script("import type {A} from 'x';\nimport b from 'y';\n\nconst e = f();\nfunction go() {}\n");
        assert_eq!(imp, "import type {A} from 'x';\nimport b from 'y';\n");
        assert_eq!(body.trim(), "const e = f();\nfunction go() {}");
    }

    #[test]
    fn export_default_object_is_dropped_from_body() {
        let (imp, body) = split_setup_script("export default {\n  mounted() {},\n  a() { return 1; }\n}\nconst k = 1;");
        assert_eq!(imp, "");
        assert_eq!(body.trim(), "const k = 1;");
    }

    #[test]
    fn interface_blocks_are_hoisted_whole() {
        let (imp, _) = split_setup_script("interface P {\n  a: string;\n}\nconst x = 1;");
        assert_eq!(imp, "interface P {\n  a: string;\n}");
    }

    #[test]
    fn user_defined_lists_lifecycle_and_referenced_functions_only() {
        let d = parse_scripts("<script setup>\nfunction mounted() {}\nfunction go(x) {}\nfunction unused() {}\n</script>").unwrap();
        let f = d.fragments(r#"{"handler":"go","params":[]}"#);
        assert_eq!(f.user_defined, "            mounted,\n            go");
    }

    #[test]
    fn legacy_export_object_and_duplicates() {
        let d = parse_scripts("<script setup>\nexport default {\n    mounted() {},\n    double(x) { return x * 2; }\n}\n</script>").unwrap();
        assert!(d.method_names().contains("double") && d.method_names().contains("mounted"));
        assert!(parse_scripts("<script setup>\nexport default { a() {} }\nfunction a() {}\n</script>").is_err());
    }

    #[test]
    fn plain_scripts_styles_and_links_become_assets() {
        let d = parse_scripts("<script>let a = 1;</script>").unwrap();
        assert_eq!(d.scripts, vec![ScriptAsset::Code { content: "let a = 1;".into(), attrs: AssetAttrs::default() }]);
        let d = parse_scripts("<script src=\"/a.js\" defer id=\"x\"></script>").unwrap();
        let ScriptAsset::Src { src, attrs } = &d.scripts[0] else { panic!("{d:?}") };
        assert_eq!((src.as_str(), attrs.id.as_str(), attrs.attributes.clone()), ("/a.js", "x", vec![("defer".to_string(), None)]));
        let d = parse_scripts("<style>.a{b:c}</style><link rel=\"stylesheet\" href=\"/x.css\"><link rel=\"icon\" href=\"/i.ico\">").unwrap();
        assert!(matches!(&d.styles[..], [StyleAsset::Code { .. }, StyleAsset::Href { href, .. }] if href == "/x.css"));
        let d = parse_scripts("<style scoped>.a{}</style><style>.b{}</style>").unwrap();
        assert!(d.scope_class.starts_with('s'));
        assert!(matches!(&d.styles[..], [StyleAsset::Code { content: a, .. }, StyleAsset::Code { content: b, .. }] if a.contains(&d.scope_class) && b == ".b{}"));
        assert!(parse_scripts("<style lang=\"scss\">.a{}</style>").is_err());
        assert!(parse_scripts("<script>export default { a() {} }</script>").is_err());
        assert!(parse_scripts("<script setup>\n</script>").unwrap().setup_content.is_empty());
    }

    #[test]
    fn commented_out_script_is_not_a_script() {
        assert!(parse_scripts("{{-- <script>let a = 1;</script> --}}<p>x</p>").unwrap().setup_content.is_empty());
    }
}
