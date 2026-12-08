//! Luật URL (docs/URL_AND_ROUTE_RULES.md): view không bao giờ viết đường dẫn nội bộ; mọi liên kết, form, điều hướng đi qua
//! `href('<tên route>', params)`. Dòng có `sao-allow-url` được miễn (đường dẫn cố định có chủ đích, kèm lý do).
//! Dựa trên regex: bắt các dạng viết cứng phổ biến, không bắt mọi cách ghép chuỗi. Cùng luật với `builder/src/url-lint.js`.
use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlFinding {
    pub line: usize,
    pub why: &'static str,
    pub text: String,
}

fn rules() -> &'static [(Regex, &'static str)] {
    static RULES: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    RULES.get_or_init(|| {
        let r = |p: &str| Regex::new(p).unwrap();
        vec![
            // <a href="/x">, <form action='/x'>, <Tag href="/x">: một dấu `/` đầu, không phải `//`; `{{ href() }}` không khớp
            (r(r#"(?:^|[^.\w-])(?:href|action)\s*=\s*(?:"/(?:[^/"][^"]*)?"|'/(?:[^/'][^']*)?')"#), "đường dẫn viết cứng trong href/action"),
            // navigate('/x'), router.push("/x"), replace(`/x`)
            (r(r#"\b(?:navigate|push|replace)\(\s*["'`]/(?:[^/]|$)"#), "đường dẫn viết cứng trong navigate()"),
            // location.href = '/x', location.assign('/x')
            (r(r#"\blocation(?:\.href\s*=|\.assign\()\s*["'`]/(?:[^/]|$)"#), "đường dẫn viết cứng gán cho location"),
        ]
    })
}

pub fn lint_source(text: &str) -> Vec<UrlFinding> {
    let mut found = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.contains("sao-allow-url") {
            continue;
        }
        for (re, why) in rules() {
            if re.is_match(line) {
                found.push(UrlFinding { line: i + 1, why, text: line.trim().chars().take(120).collect() });
            }
        }
    }
    found
}

/// Thông báo lỗi cho danh sách phát hiện (rỗng nếu sạch).
pub fn report(found: &[UrlFinding]) -> Option<String> {
    if found.is_empty() {
        return None;
    }
    let list: Vec<String> = found.iter().map(|f| format!("  dòng {}: {}\n      {}", f.line, f.why, f.text)).collect();
    Some(format!("view không được viết đường dẫn nội bộ, dùng href('tên.route') (docs/URL_AND_ROUTE_RULES.md; miễn bằng `sao-allow-url`):\n{}", list.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> usize {
        lint_source(s).len()
    }

    #[test]
    fn flags_literal_paths() {
        assert_eq!(n(r#"<a href="/todos">x</a>"#), 1);
        assert_eq!(n(r#"<a href='/'>x</a>"#), 1);
        assert_eq!(n(r#"<form action="/login" method="post">"#), 1);
        assert_eq!(n("go(); navigate('/x')"), 1);
        assert_eq!(n("App.Router.navigate(`/x`)"), 1);
        assert_eq!(n("location.href = '/x'"), 1);
        assert_eq!(n("x\n<a href=\"/a\">\n<a href=\"/b\">"), 2);
    }

    #[test]
    fn allows_href_helper_external_and_marker() {
        assert_eq!(n(r#"<a href="{{ href('web.todos') }}">x</a>"#), 0);
        assert_eq!(n(r#"<a href="https://x.dev/a">x</a>"#), 0);
        assert_eq!(n(r#"<a href="//cdn.x/a">x</a>"#), 0);
        assert_eq!(n(r##"<a href="#top">x</a>"##), 0);
        assert_eq!(n(r#"<a data-href="/x">x</a>"#), 0);
        assert_eq!(n(r#"<a href="/files/a.pdf"> sao-allow-url: tải tệp cố định"#), 0);
    }
}
