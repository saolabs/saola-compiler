//! Khai báo KHÔNG ngoặc ở đầu dòng, ngoài `<script>`/`<template>`: `@state n: number = 0`, `@props { a: string = 'x' }`,
//! `@use __base__ + 'x' as X`, `@const [a, b] = useState(0), c = 0;`. Viết lại thành dạng `@tên(…)` có sẵn trước khi tách tệp,
//! nên mọi bước sau (khai báo, kiểu, import) không đổi. Số dòng giữ nguyên.

use crate::source::setup::{advance_token, skip_literal};
use crate::support::php;

const NAMES: [&str; 13] = ["var", "vars", "state", "states", "prop", "props", "const", "let", "computed", "asset", "assets", "use", "import"];
/// Chỉ các directive dạng bảng được bỏ ngoặc nhọn ngoài cùng khi phần tử có `tên: Kiểu = giá_trị`.
const TABLE: [&str; 4] = ["prop", "props", "states", "vars"];

/// `scan`: nguồn đã làm trắng chú thích/script/style/verbatim (cùng độ dài); `covered`: đoạn nằm trong thẻ bọc (`<template>`…).
pub fn expand(src: &str, scan: &[u8], covered: &dyn Fn(usize, usize) -> bool) -> String {
    let b = src.as_bytes();
    let n = b.len();
    let mut out: Vec<u8> = Vec::with_capacity(n + 16);
    let (mut copied, mut pos) = (0usize, 0usize);
    while pos < n {
        let mut at = pos;
        while at < n && (b[at] == b' ' || b[at] == b'\t') {
            at += 1;
        }
        let next_line = |from: usize| b[from..].iter().position(|&c| c == b'\n').map_or(n, |p| from + p + 1);
        // `@var(…)` / `@prop(…)` (số ít, có ngoặc) là bí danh của `@vars(…)` / `@props(…)`: chỉ đổi tên
        if scan.get(at) == Some(&b'@') && !covered(at, at + 1) {
            if let Some((len, replacement)) = singular_paren_alias(scan, at) {
                out.extend_from_slice(&b[copied..at]);
                out.extend_from_slice(replacement);
                copied = at + len;
                pos = next_line(at);
                continue;
            }
        }
        let Some((name, mut s)) = (if scan.get(at) == Some(&b'@') && !covered(at, at + 1) { head(scan, at) } else { None }) else {
            pos = next_line(at.max(pos));
            continue;
        };
        // thân: từ `s` tới `;` ở độ sâu 0 hoặc hết dòng logic
        while s < n && (b[s] == b' ' || b[s] == b'\t') {
            s += 1;
        }
        let (mut j, mut depth, mut can_regex, mut body_end, mut semi) = (s, 0i32, true, s, None);
        while j < n {
            let c = b[j];
            if c == b'\n' {
                if depth == 0 && !(body_end > s && b",=+-*/%&|?:<".contains(&b[body_end - 1])) {
                    break;
                }
                j += 1;
                continue;
            }
            if php::is_space(c) {
                j += 1;
                continue;
            }
            let comment = matches!(php::substr(b, j, 2), b"//" | b"/*");
            if skip_literal(b, &mut j, &mut can_regex) {
                if !comment {
                    body_end = j;
                }
                continue;
            }
            if c == b';' && depth == 0 {
                semi = Some(j);
                break;
            }
            if b"([{".contains(&c) {
                depth += 1;
            } else if b")]}".contains(&c) {
                depth -= 1;
            }
            advance_token(b, &mut j, &mut can_regex);
            body_end = j;
        }
        if body_end == s || depth != 0 {
            pos = next_line(at.max(pos));
            continue; // thân rỗng hoặc ngoặc lệch: để nguyên cho bước sau báo lỗi như trước
        }
        let body = std::str::from_utf8(&b[s..body_end]).unwrap_or("");
        let body = if TABLE.contains(&name) { unbrace(body) } else { body.to_string() };
        out.extend_from_slice(&b[copied..at]);
        let name = match name {
            "var" => "vars",
            "prop" => "props",
            _ => name,
        }; // `@var`/`@prop` là bí danh của `@vars`/`@props`
        out.extend_from_slice(format!("@{name}({body})").as_bytes());
        match semi {
            Some(sj) => {
                out.extend_from_slice(&b[body_end..sj]);
                copied = sj + 1;
                pos = next_line(sj);
            }
            None => {
                copied = body_end;
                pos = next_line(j.min(n.saturating_sub(1)).max(body_end));
            }
        }
    }
    out.extend_from_slice(&b[copied..]);
    String::from_utf8(out).unwrap_or_else(|_| src.to_string())
}

/// `@var(` hoặc `@prop(` (không phải `@vars(`/`@props(`) tại `at`.
fn singular_paren_alias(scan: &[u8], at: usize) -> Option<(usize, &'static [u8])> {
    let (len, replacement): (usize, &'static [u8]) = if scan[at..].starts_with(b"@var") {
        (4, b"@vars")
    } else if scan[at..].starts_with(b"@prop") {
        (5, b"@props")
    } else {
        return None;
    };
    if !scan.get(at + len).is_some_and(|c| !c.is_ascii_alphanumeric() && *c != b'_') {
        return None;
    }
    let mut k = at + len;
    while k < scan.len() && (scan[k] == b' ' || scan[k] == b'\t') {
        k += 1;
    }
    if scan.get(k) == Some(&b'(') {
        Some((len, replacement))
    } else {
        None
    }
}

/// `@extends __layout__ + 'app'` ở đầu dòng (trong template) thành `@extends(__layout__ + 'app')`. Thân là biểu thức tới cuối dòng
/// (bỏ `;` cuối); dạng có ngoặc, dòng trong `@verbatim` và chữ khác không đổi. Số dòng giữ nguyên.
pub fn expand_extends(blade: &str) -> String {
    if !blade.as_bytes().windows(8).any(|w| w.eq_ignore_ascii_case(b"@extends")) {
        return blade.to_string();
    }
    let mut verbatim = false;
    let lines: Vec<String> = blade
        .split('\n')
        .map(|l| {
            let t = l.trim_start();
            let tb = t.as_bytes();
            if tb.len() >= 9 && tb[..9].eq_ignore_ascii_case(b"@verbatim") {
                verbatim = true;
            }
            let was = verbatim;
            if t.contains("@endverbatim") {
                verbatim = false;
            }
            if was || tb.len() < 10 || !tb[..8].eq_ignore_ascii_case(b"@extends") || !matches!(tb[8], b' ' | b'\t') {
                return l.to_string();
            }
            let body = t[8..].trim();
            let body = body.trim_end_matches(';').trim_end();
            if body.is_empty() || body.starts_with('(') || body.contains("//") {
                return l.to_string();
            }
            let indent = &l[..l.len() - t.len()];
            format!("{indent}@extends({body}){}", if l.ends_with('\r') { "\r" } else { "" })
        })
        .collect();
    lines.join("\n")
}

/// `@tên` đầu dòng, chưa có `(`: trả `(tên, vị trí ngay sau tên)`.
fn head(scan: &[u8], at: usize) -> Option<(&'static str, usize)> {
    let mut e = at + 1;
    while e < scan.len() && (scan[e].is_ascii_alphanumeric() || scan[e] == b'_') {
        e += 1;
    }
    let word = std::str::from_utf8(&scan[at + 1..e]).ok()?;
    let name = *NAMES.iter().find(|n| **n == word)?;
    let mut k = e;
    while k < scan.len() && (scan[k] == b' ' || scan[k] == b'\t') {
        k += 1;
    }
    match scan.get(k) {
        None | Some(b'\n') | Some(b'\r') | Some(b'(') => None, // dạng cũ có ngoặc, hoặc không có thân
        Some(_) if k == e && !matches!(scan[e], b'{' | b'[') => None,
        _ => Some((name, e)),
    }
}

/// `{ a: string = 'x', n: number = 0 }` → `a: string = 'x', n: number = 0` khi có phần tử gán `=`; đối tượng `{ a: 0 }` giữ nguyên.
fn unbrace(body: &str) -> String {
    let t = body.trim();
    if !(t.starts_with('{') && t.ends_with('}')) || closing(t.as_bytes()) != Some(t.len() - 1) {
        return body.to_string();
    }
    let inner = &t[1..t.len() - 1];
    let assigned = crate::support::split_top_level(inner, ",").iter().any(|e| has_assign(e));
    if !assigned {
        return body.to_string();
    }
    // giữ nguyên xuống dòng (số dòng không đổi); chỉ bỏ dấu phẩy cuối
    let keep = inner.trim_end();
    let tail = &inner[keep.len()..];
    format!("{}{tail}", keep.strip_suffix(',').unwrap_or(keep))
}

/// Vị trí `}` đóng cặp với `{` đầu chuỗi.
fn closing(s: &[u8]) -> Option<usize> {
    let (mut i, mut depth, mut can_regex) = (0usize, 0i32, true);
    while i < s.len() {
        if skip_literal(s, &mut i, &mut can_regex) {
            continue;
        }
        if b"([{".contains(&s[i]) {
            depth += 1;
        } else if b")]}".contains(&s[i]) {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        advance_token(s, &mut i, &mut can_regex);
    }
    None
}

/// Có `=` gán (không phải `==`, `=>`, `<=`, `>=`, `!=`) ở độ sâu 0, ngoài chuỗi.
fn has_assign(e: &str) -> bool {
    let s = e.as_bytes();
    let (mut i, mut depth, mut can_regex) = (0usize, 0i32, true);
    while i < s.len() {
        if skip_literal(s, &mut i, &mut can_regex) {
            continue;
        }
        let c = s[i];
        if b"([{".contains(&c) {
            depth += 1;
        } else if b")]}".contains(&c) {
            depth -= 1;
        } else if c == b'=' && depth == 0 {
            let prev = if i > 0 { s[i - 1] } else { b' ' };
            let next = s.get(i + 1).copied().unwrap_or(b' ');
            if next != b'=' && next != b'>' && !b"=!<>".contains(&prev) {
                return true;
            }
        }
        advance_token(s, &mut i, &mut can_regex);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &str) -> String {
        expand(src, src.as_bytes(), &|_, _| false)
    }

    #[test]
    fn single_line_forms() {
        assert_eq!(run("@var todoData: any[] = []\n"), "@vars(todoData: any[] = [])\n");
        assert_eq!(run("@var(todoData: any[] = [])\n@vars(a = 1)\n"), "@vars(todoData: any[] = [])\n@vars(a = 1)\n");
        assert_eq!(run("@prop title: string = 'x'\n"), "@props(title: string = 'x')\n");
        assert_eq!(run("@prop(title: string = 'x')\n@props(a = 1)\n"), "@props(title: string = 'x')\n@props(a = 1)\n");
        assert_eq!(run("@state title : string = 'Việc'\n"), "@state(title : string = 'Việc')\n");
        assert_eq!(run("@asset logo = 'logo.png'\n"), "@asset(logo = 'logo.png')\n");
        assert_eq!(run("@use __base__ + 'test-demo' as TestDemo\n"), "@use(__base__ + 'test-demo' as TestDemo)\n");
        assert_eq!(run("@use saolaui::Button\n"), "@use(saolaui::Button)\n");
        assert_eq!(run("@use saolaui::layout::{Stack, Row} as {S, R}\n<template></template>"), "@use(saolaui::layout::{Stack, Row} as {S, R})\n<template></template>");
        assert_eq!(run("@use saolaui::layout::{Stack as S, Row}\n"), "@use(saolaui::layout::{Stack as S, Row})\n");
        assert_eq!(run("@import { money } from '@web/lib/format'\n"), "@import({ money } from '@web/lib/format')\n");
    }

    #[test]
    fn semicolon_multi_declarator_and_comment() {
        assert_eq!(run("@const [a, b] = useState(0), c = 0, d = 'x';\n"), "@const([a, b] = useState(0), c = 0, d = 'x')\n");
        assert_eq!(run("@state n: number = 1 // ghi chú\n"), "@state(n: number = 1) // ghi chú\n");
    }

    #[test]
    fn brace_blocks_keep_line_count() {
        let got = run("@props {\n    name: string = 'abc',\n    id: number = 0\n}\n@vars { rows: any[] = [], n: number = 1 }\n@states{\n    a: number = 0,\n}\nx\n");
        assert_eq!(got, "@props(\n    name: string = 'abc',\n    id: number = 0\n)\n@vars( rows: any[] = [], n: number = 1 )\n@states(\n    a: number = 0\n)\nx\n");
        assert_eq!(got.matches('\n').count(), 9);
    }

    #[test]
    fn extends_without_parens() {
        assert_eq!(expand_extends("    @extends __layout__ + 'app'\n@block('c')x@endblock"), "    @extends(__layout__ + 'app')\n@block('c')x@endblock");
        assert_eq!(expand_extends("@extends 'web.layouts.base';\n"), "@extends('web.layouts.base')\n");
        for same in ["@extends(__layout__ + 'a')", "@extends (x)", "@extends", "@verbatim\n@extends x\n@endverbatim", "texto @extends x"] {
            assert_eq!(expand_extends(same), same);
        }
    }

    #[test]
    fn untouched_forms() {
        for s in ["@state(n = 0)\n", "@state (n = 0)\n", "@props({ a: 0 })\n", "@vars\n", "@useState(x)\n", "<p>@state</p>\n", "@props { a: 0 }\n"] {
            let r = run(s);
            if s == "@props { a: 0 }\n" {
                assert_eq!(r, "@props({ a: 0 })\n");
            } else {
                assert_eq!(r, s, "{s}");
            }
        }
    }
}
