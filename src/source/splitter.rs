//! Tách tệp `.sao`: khai báo / template / script / style. Port của `Source/SourceSplitter.php`
//! (từ `parseSaoFile` của builder JS). Bước đầu tiên của pipeline, chạy trước preprocessor.

use crate::error::CompileError;
use crate::rx;
use crate::source::platform::{self, Platform};
use crate::source::setup::{SetupDeclaration, SetupDeclarations};
use crate::source::wrapper::{WrapperScanner, WrapperTag};
use crate::support::{blade_comment, extract_parens, extract_parens_at, php};
use std::borrow::Cow;

/// Khai báo ở cấp ngoài cùng. Thứ tự khớp bản JS; đổi có thể đổi kết quả khi hai tên chồng lấn.
const DECLARATION_TYPES: [&str; 13] = [
    "useState", "const", "let", "var", "vars", "state", "props", "states", "computed", "import", "use", "asset", "assets",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceParts {
    pub declarations: Vec<String>,
    pub blade: String,
    pub blade_with_ssr: String,
    pub script: String,
    pub style: String,
    pub cleaned_content: String,
    pub wrapper_type: Option<String>,
}

#[derive(Default)]
pub struct SourceSplitter {
    wrappers: WrapperScanner,
    platform: Platform,
}

impl SourceSplitter {
    /// `default()` là bản cho web.
    pub fn on(platform: Platform) -> Self {
        Self { platform, ..Self::default() }
    }

    pub fn split(&self, source: &str) -> Result<SourceParts, CompileError> {
        match platform::select(source, self.platform)? {
            Cow::Borrowed(text) => self.split_selected(text),
            // số dòng của lỗi lấy từ bản che, cùng số dòng với tệp gốc
            Cow::Owned(text) => self.split_selected(&text).or_else(|e| self.split_selected(&platform::mask(source, self.platform)?).and(Err(e))),
        }
    }

    fn split_selected(&self, source: &str) -> Result<SourceParts, CompileError> {
        // Blade giữ nguyên bản gốc: hydrate processor cần thấy @ssr để bỏ qua id cho element chỉ có ở server.
        // khai báo không ngoặc ở đầu dòng (`@state n: number = 0`, `@props { a: string = 'x' }`) thành dạng `@tên(…)`; số dòng giữ nguyên
        let expanded = self.expand_bare_declarations(source);
        let source = expanded.as_str();
        let content_for_blade = source;

        // JS thì bỏ hẳn khối @ssr
        let ssr = rx!(r"(?-u)(?i)@(?:serverside|ssr|usessr)\b(?s:.)*?@end(?:serverside|ssr|usessr)\b");
        let content = php::to_string(&ssr.replace_all(source.as_bytes(), &b""[..]));

        let (content, setup) = SetupDeclarations.extract(&content)?;
        let wrappers = self.wrappers.scan(&content);
        let declarations = self.extract_declarations(&content, &wrappers, &setup)?;
        // TODO(declaration-layer): assertUniqueDeclarations cần DeclarationTracker/TypedDeclarations chưa port;
        // chỉ ảnh hưởng ca khai báo trùng giữa <script setup> và ngoài template (PHP ném CompileException).

        // @await/@fetch nêu trong chú thích không phải cờ thật: quét trên bản làm trắng.
        let flag_scan = blank_scripts_and_styles(&blade_comment::blank(content.as_bytes()));
        let has_await = rx!(r"(?-u)@await(?:\s|\z)").is_match(&flag_scan);

        // Phải lấy TRỌN `@fetch(...)`, không chỉ `@fetch(` (bản cũ chèn mảnh cụt làm view mất cây render JS).
        let mut fetch_prefix: Option<String> = None;
        if let Some(m) = rx!(r"(?-u)@fetch\s*\(").find(&flag_scan) {
            let paren_at = m.end() - 1;
            fetch_prefix = Some(match extract_parens(&content, paren_at) {
                None => php::to_string(m.as_bytes()),
                Some(inner) => slice_by(&content, m.start(), paren_at - m.start() + inner.len() + 2),
            });
        }
        // @cache(...): cấu hình PageCache của view; như @fetch, lấy TRỌN ngoặc.
        if let Some(m) = rx!(r"(?-u)@cache\s*\(").find(&flag_scan) {
            let paren_at = m.end() - 1;
            if let Some(inner) = extract_parens(&content, paren_at) {
                let cache = slice_by(&content, m.start(), paren_at - m.start() + inner.len() + 2);
                fetch_prefix = Some(match fetch_prefix {
                    None => cache,
                    Some(f) => format!("{f}\n{cache}"),
                });
            }
        }

        let mut content = content;
        let mut wrapper_type = None;
        let mut blade_from_wrapper = None;
        if !wrappers.is_empty() {
            // Nhiều thẻ cấp ngoài cùng: lấy thẻ ĐẦU
            wrapper_type = Some(wrappers[0].tag_name.to_string());
            blade_from_wrapper = Some(php::js_trim(&wrappers[0].inner_content).to_string());
            // Gỡ MỌI thẻ bọc để <script>/<style> nằm trong thẻ không bị bóc ở bước sau
            for w in &wrappers {
                content = php::replace_first(&content, &w.full_match, "");
            }
        }

        let blade = match blade_from_wrapper {
            Some(b) => b,
            None => strip_to_template(&content, &declarations),
        };
        let blade_with_ssr = if wrapper_type.is_none() {
            strip_to_template(content_for_blade, &declarations)
        } else {
            self.blade_with_ssr_from_wrapper(content_for_blade, &blade)
        };

        Ok(SourceParts {
            blade: prepend_flags(crate::source::bare::expand_extends(&blade), has_await, fetch_prefix.as_deref()),
            blade_with_ssr: prepend_flags(crate::source::bare::expand_extends(&blade_with_ssr), has_await, fetch_prefix.as_deref()),
            script: extract_tag_body(&content, "script"),
            style: extract_tag_body(&content, "style"),
            cleaned_content: content,
            wrapper_type,
            declarations,
        })
    }

    fn expand_bare_declarations(&self, source: &str) -> String {
        let scan = blank_scripts_and_styles(&blade_comment::blank(source.as_bytes()));
        let scan = {
            let re = rx!(r"(?-u)@verbatim\b(?s:.)*?@endverbatim\b");
            let mut out = Vec::with_capacity(scan.len());
            let mut last = 0;
            for m in re.find_iter(&scan) {
                out.extend_from_slice(&scan[last..m.start()]);
                out.extend(php::blank_keep_crlf(m.as_bytes()));
                last = m.end();
            }
            out.extend_from_slice(&scan[last..]);
            out
        };
        let wrappers = self.wrappers.scan(source);
        crate::source::bare::expand(source, &scan, &|s, e| wrappers.iter().any(|w| w.covers(s, e)))
    }

    /// Bóc khai báo ở cấp ngoài cùng, GIỮ thứ tự trong tệp. Khớp ngoặc theo cặp (không regex).
    fn extract_declarations(
        &self,
        content: &str,
        wrappers: &[WrapperTag],
        setup: &[SetupDeclaration],
    ) -> Result<Vec<String>, CompileError> {
        let mut found: Vec<(usize, String)> = setup.iter().map(|d| (d.index, d.text.clone())).collect();
        let length = content.len();

        // Ví dụ trong comment không phải khai báo thật: làm trắng giữ nguyên độ dài.
        let scan = blank_scripts_and_styles(&blade_comment::blank(content.as_bytes()));
        let scan = {
            let re = rx!(r"(?-u)@verbatim\b(?s:.)*?@endverbatim\b");
            let mut out = Vec::with_capacity(scan.len());
            let mut last = 0;
            for m in re.find_iter(&scan) {
                out.extend_from_slice(&scan[last..m.start()]);
                out.extend(php::blank_keep_crlf(m.as_bytes()));
                last = m.end();
            }
            out.extend_from_slice(&scan[last..]);
            out
        };
        let inside = |s: usize, e: usize| wrappers.iter().any(|w| w.covers(s, e));

        // @middleware (lookbehind `(?<!@)` làm tay vì regex bytes không có lookaround)
        for m in rx!(r"(?-u)@middleware\b").find_iter(&scan) {
            let start = m.start();
            if start > 0 && scan[start - 1] == b'@' {
                continue;
            }
            let line = php::line_of(content.as_bytes(), start);
            if inside(start, m.end()) {
                return Err(CompileError::at(
                    "@middleware must be declared outside the template or at top level in <script setup>.",
                    line,
                ));
            }
            // `\G\s*\(` tại m.end()
            let mut p = m.end();
            while p < scan.len() && php::is_space(scan[p]) {
                p += 1;
            }
            if scan.get(p) != Some(&b'(') {
                return Err(CompileError::at("@middleware requires arguments.", line));
            }
            let (inner, end) = extract_parens_at(content, p);
            if inner.is_none() {
                return Err(CompileError::at("Unclosed @middleware declaration.", line));
            }
            found.push((start, slice_by(content, start, end - start)));
        }

        // @useAuth
        let auth_exact = rx!(r"(?-u)(?i)\A@useauth(?:[\t ]*\(\s*\))?\z");
        for m in rx!(r"(?-u)(?i)@useauth\b(?:[\t ]*\([^)]*\))?").find_iter(&scan) {
            let start = m.start();
            if start > 0 && scan[start - 1] == b'@' {
                continue;
            }
            if inside(start, m.end()) {
                continue;
            }
            if !auth_exact.is_match(m.as_bytes()) {
                return Err(CompileError::new("@useAuth does not accept arguments."));
            }
            found.push((start, php::to_string(m.as_bytes())));
        }

        for ty in DECLARATION_TYPES {
            let re = regex::bytes::Regex::new(&format!(r"(?-u)@{ty}\s*\(")).unwrap();
            let mut offset = 0;
            while offset < length {
                let Some(m) = re.find(&scan[offset..]) else { break };
                let start = offset + m.start();
                let cursor = start + m.len();
                let (inner, cursor) = extract_parens_at(content, cursor - 1);
                if inner.is_some() && !inside(start, cursor) {
                    found.push((start, slice_by(content, start, cursor - start)));
                }
                offset = start + m.len();
            }
        }

        found.sort_by_key(|(i, _)| *i); // ổn định như usort của PHP 8
        Ok(found.into_iter().map(|(_, t)| t).collect())
    }

    /// Lấy lại nội dung thẻ bọc từ bản GỐC (còn nguyên khối @ssr); phải quét lại vì vị trí đã khác.
    fn blade_with_ssr_from_wrapper(&self, content_for_blade: &str, fallback: &str) -> String {
        let wrappers = self.wrappers.scan(content_for_blade);
        match wrappers.first() {
            None => fallback.to_string(),
            Some(w) => php::js_trim(&w.inner_content).to_string(),
        }
    }
}

fn slice_by(s: &str, from: usize, len: usize) -> String {
    php::to_string(php::substr(s.as_bytes(), from, len))
}

/// `<script …>…</script>` và `<style …>…</style>` thành dấu cách (giữ \r \n), khớp cặp thẻ không phân biệt hoa thường.
fn blank_scripts_and_styles(content: &[u8]) -> Vec<u8> {
    let open = rx!(r"(?-u)(?i)<(script|style)\b[^>]*>");
    let mut out = Vec::with_capacity(content.len());
    let mut pos = 0; // đã ghi tới đây
    let mut search = 0; // tìm thẻ mở tiếp theo từ đây
    while let Some(caps) = open.captures_at(content, search) {
        let m = caps.get(0).unwrap();
        let name = caps.get(1).unwrap().as_bytes().to_ascii_lowercase();
        let close = [b"</".as_slice(), &name, b">"].concat();
        let after = m.end();
        // `[\s\S]*?<\/\1>` — thẻ đóng gần nhất cùng tên (không phân biệt hoa thường, như /i)
        let found = content[after..]
            .windows(close.len())
            .position(|w| w.eq_ignore_ascii_case(&close))
            .map(|p| p + after + close.len());
        match found {
            Some(end) => {
                out.extend_from_slice(&content[pos..m.start()]);
                out.extend(php::blank_keep_crlf(&content[m.start()..end]));
                pos = end;
                search = end;
            }
            None => search = m.start() + 1, // regex thất bại tại đây, thử vị trí kế tiếp
        }
    }
    out.extend_from_slice(&content[pos..]);
    out
}

/// Không có thẻ bọc: template là phần còn lại sau khi gỡ script, style và khai báo.
fn strip_to_template(content: &str, declarations: &[String]) -> String {
    let mut c = strip_outside_comments(rx!(r"(?-u)(?i)<script(?s:.)*?</script>"), content);
    c = strip_outside_comments(rx!(r"(?-u)(?i)<style(?s:.)*?</style>"), &c);
    for d in declarations {
        c = php::replace_first(&c, d, "");
    }
    php::js_trim(&c).to_string()
}

/// Xoá mọi match NẰM NGOÀI comment, giữ comment. Xoá từ cuối về đầu để offset không dịch.
fn strip_outside_comments(re: &regex::bytes::Regex, content: &str) -> String {
    let blanked = blade_comment::blank(content.as_bytes());
    let matches: Vec<(usize, usize)> = re.find_iter(&blanked).map(|m| (m.start(), m.len())).collect();
    let mut bytes = content.as_bytes().to_vec();
    for (start, len) in matches.into_iter().rev() {
        bytes = php::substr_replace(&bytes, b"", start, len);
    }
    php::to_string(&bytes)
}

fn prepend_flags(mut blade: String, has_await: bool, fetch_prefix: Option<&str>) -> String {
    if has_await {
        blade = format!("@await\n{blade}");
    }
    if let Some(f) = fetch_prefix {
        blade = format!("{f}\n{blade}");
    }
    blade
}

/// Nội dung thẻ `<script>`/`<style>` ĐẦU TIÊN, đã trim.
fn extract_tag_body(content: &str, tag: &str) -> String {
    tag_bodies(content, tag, 1).pop().unwrap_or_default()
}

/// Mọi khối `<style>` cấp ngoài cùng, theo thứ tự. `SourceParts::style` chỉ giữ khối đầu (hợp đồng với compiler PHP).
pub(crate) fn styles(content: &str) -> String {
    tag_bodies(content, "style", usize::MAX).join("\n")
}

/// Khớp trên bản làm trắng, cắt từ bản GỐC.
fn tag_bodies(content: &str, tag: &str, limit: usize) -> Vec<String> {
    let re = regex::bytes::Regex::new(&format!(r"(?-u)(?i)<{tag}[^>]*>((?s:.)*?)</{tag}>")).unwrap();
    let blanked = blade_comment::blank(content.as_bytes());
    let bodies = re.captures_iter(&blanked).take(limit).map(|c| c.get(1).unwrap());
    bodies.map(|g| php::js_trim(&slice_by(content, g.start(), g.len())).to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(s: &str) -> SourceParts {
        SourceSplitter::default().split(s).unwrap()
    }

    #[test]
    fn wrapper_template_and_declarations() {
        let p = split("@vars(a: number = 1)\n<template>\n  <p>{{ a }}</p>\n</template>\n<style>p{}</style>");
        assert_eq!(p.wrapper_type.as_deref(), Some("template"));
        assert_eq!(p.blade, "<p>{{ a }}</p>");
        assert_eq!(p.declarations, vec!["@vars(a: number = 1)"]);
        assert_eq!(p.style, "p{}");
    }

    #[test]
    fn no_wrapper_strips_script_style_and_declarations() {
        let p = split("@state(x: number = 0)<div>x</div><script>let a;</script>");
        assert_eq!(p.wrapper_type, None);
        assert_eq!(p.blade, "<div>x</div>");
        assert_eq!(p.script, "let a;");
    }

    #[test]
    fn await_in_comment_is_not_a_flag() {
        assert_eq!(split("{{-- @await --}}<p>x</p>").blade, "{{-- @await --}}<p>x</p>");
        assert!(split("@await\n<p>x</p>").blade.starts_with("@await\n"));
    }

    #[test]
    fn vietnamese_text_keeps_byte_offsets() {
        let p = split("{{-- chú thích tiếng Việt --}}@vars(tên: string = 'đ')<template><p>ê</p></template>");
        assert_eq!(p.declarations, vec!["@vars(tên: string = 'đ')"]);
        assert_eq!(p.blade, "<p>ê</p>");
    }

    #[test]
    fn a_platform_build_sees_its_own_parts_and_errors_keep_their_line() {
        let source = "@props { a: number = 1 }\n@iosonly\n@state n: number = 0\n@endiosonly\n<script setup>\nfunction f() {}\n</script>\n<script ios setup>\nfunction g() {}\n</script>\n<template>\n<ios><p>i</p></ios><web><p>w</p></web>\n</template>";
        let ios = SourceSplitter::on(Platform::Ios).split(source).unwrap();
        assert_eq!((ios.blade.as_str(), ios.declarations.len()), ("<p>i</p>", 2));
        assert!(ios.cleaned_content.contains("function g()") && !ios.cleaned_content.contains(" ios"));
        let web = split(source);
        assert_eq!((web.blade.as_str(), web.declarations.len()), ("<p>w</p>", 1));
        assert!(!web.cleaned_content.contains("function g()"));
        // phần bị cắt không làm lệch dòng của lỗi
        let broken = "<ios>\n<p/>\n</ios>\n<script setup>\n@useAuth(1)\n</script>";
        assert_eq!(SourceSplitter::default().split(broken).unwrap_err().source_line, Some(5));
    }

    #[test]
    fn script_setup_declarations_are_extracted() {
        let p = split("<script setup>\n@vars(a: number = 1);\nconst x = 2;\n</script><template><i/></template>");
        assert_eq!(p.declarations, vec!["@vars(a: number = 1)"]);
    }
}
