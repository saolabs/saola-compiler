//! Luật khai báo (docs/SAO_DECLARATION_STANDARD): một tên chỉ khai báo một lần (khai báo, hàm của script), và không đè tên
//! compiler giữ cho mã sinh ra (`__…`, `App`, `useState`…). Vi phạm làm view hỏng ở runtime hoặc ở bước build JS, nên bắt ngay lúc biên dịch.
use super::script::parse_scripts;
use super::shell::{decl_kind, entries};
use crate::source::SourceParts;
use crate::support::extract_parens;
use std::collections::HashSet;

/// Tên toplevel mà khung view sinh ra; khai báo trùng làm `const` bị khai hai lần.
const RESERVED: [&str; 6] = ["App", "useState", "updateRealState", "lockUpdateRealState", "updateStateByKey", "undefined"];

fn reserved(name: &str) -> bool {
    name.starts_with("__") || RESERVED.contains(&name)
}

/// Tên mà một khai báo thêm vào view: `@state a`, `@const [a, setA] = …`, `@computed c`, `@asset logo`.
fn declared_names(d: &str) -> Vec<String> {
    let kind = decl_kind(d);
    if !matches!(kind, "vars" | "props" | "state" | "states" | "useState" | "computed" | "let" | "const" | "asset" | "assets") {
        return Vec::new();
    }
    let Some(inner) = d.find('(').and_then(|o| extract_parens(d, o)) else { return Vec::new() };
    let body = inner.trim();
    if body.starts_with('[') {
        let Some(lhs) = body.split('=').next().and_then(|l| l.trim().strip_prefix('[')).and_then(|l| l.trim_end().strip_suffix(']')) else { return Vec::new() };
        return lhs.split(',').map(|n| n.trim().trim_start_matches('$').to_string()).filter(|n| !n.is_empty()).collect();
    }
    entries(body, kind).map(|e| e.into_iter().map(|(n, _, _)| n).collect()).unwrap_or_default()
}

/// Mỗi phần tử là một câu lỗi; rỗng khi sạch. Khai báo hỏng cú pháp để các bước sau báo lỗi, không báo hai lần.
pub fn lint(parts: &SourceParts) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for d in &parts.declarations {
        for name in declared_names(d) {
            if reserved(&name) {
                out.push(format!("`{name}` là tên dành riêng của compiler (mọi tên bắt đầu bằng `__`, và App, useState, updateRealState…); đổi tên khai báo"));
            }
            if !seen.insert(name.clone()) {
                out.push(format!("`{name}` được khai báo nhiều lần; một tên chỉ khai báo ở một nơi"));
            }
        }
    }
    if let Ok(script) = parse_scripts(&parts.cleaned_content) {
        let mut fns: Vec<_> = script.method_names().into_iter().filter(|f| seen.contains(f)).collect();
        fns.sort();
        for f in fns {
            out.push(format!("`{f}` vừa là khai báo vừa là hàm trong script; đổi một trong hai"));
        }
    }
    out
}

pub fn report(found: &[String]) -> Option<String> {
    (!found.is_empty()).then(|| format!("khai báo của view không hợp lệ:\n{}", found.iter().map(|f| format!("  {f}")).collect::<Vec<_>>().join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SourceSplitter;

    fn found(src: &str) -> Vec<String> {
        lint(&SourceSplitter::default().split(src).unwrap())
    }

    #[test]
    fn clean_view_has_no_findings() {
        assert!(found("@state n: number = 0\n@props { name: string = 'x' }\n@const [a, setA] = useState(0);\n<div>{{ n }}</div>").is_empty());
    }

    #[test]
    fn duplicate_across_declarations() {
        let f = found("@state n: number = 0\n@vars { n: number = 1 }\n<div></div>");
        assert!(f.iter().any(|m| m.contains("`n`") && m.contains("nhiều lần")), "{f:?}");
    }

    #[test]
    fn pair_names_count_as_declared() {
        let f = found("@const [a, setA] = useState(0);\n@state setA: number = 1\n<div></div>");
        assert!(f.iter().any(|m| m.contains("`setA`")), "{f:?}");
    }

    #[test]
    fn reserved_names() {
        assert!(!found("@state __STATE__: number = 0\n<div></div>").is_empty());
        assert!(!found("@state App: number = 0\n<div></div>").is_empty());
        assert!(found("@state view: number = 0\n<div></div>").is_empty());
    }

    #[test]
    fn declaration_clashing_with_script_function() {
        let f = found("<script setup>\n@state(count: number = 0)\nfunction count() {}\n</script>\n<div></div>");
        assert!(f.iter().any(|m| m.contains("`count`") && m.contains("hàm")), "{f:?}");
    }
}
