//! Phần riêng của đích Kotlin: khung `object` của module và lớp đổi từ vựng cho thân mã do bộ phát chung sinh ra.
//! Khác biệt về cấu trúc (hàm, vòng lặp, `try`, toán tử ba ngôi…) đã rẽ nhánh ngay lúc phát; ở đây chỉ còn từ vựng.
use std::collections::HashSet;

#[allow(clippy::too_many_arguments)]
pub(super) fn module(
    package: &str,
    file: &str,
    ident: &str,
    names: &[String],
    aliases: &[(String, String)],
    exports: &[(String, String)],
    deps: &[String],
    body: &[String],
    tail: &[String],
    mutated: &HashSet<String>,
) -> String {
    let mut code = format!("object {ident} {{\n");
    for n in names {
        code.push_str(&format!("    var g_{n}: JSVal = .undefined\n"));
    }
    for (n, target) in aliases {
        code.push_str(&format!("    val g_{n}: JSVal get() = {target}\n"));
    }
    let pairs: Vec<String> = exports.iter().map(|(name, value)| format!("{name} to {value}")).collect();
    code.push_str("    var __state = 0\n");
    code.push_str(&format!("    /// Export của module dưới dạng object (cho `import * as ns` và `export *`).\n    val namespace: JSVal get() = JS2.obj([{}])\n\n", pairs.join(", ")));
    code.push_str("    fun load() {\n        if (__state != 0) return\n        __state = 1\n        try {\n        let this: JSVal = .undefined\n");
    for d in deps {
        code.push_str(&format!("        {d}.load()\n"));
    }
    for line in body {
        code.push_str(line);
        code.push('\n');
    }
    for t in tail {
        code.push_str(&format!("        {t}\n"));
    }
    code.push_str("        } finally { __state = 2 }\n    }\n\n");
    // chuỗi trong `ex` là Kotlin thật (nội suy `$`), nên ghép sau lớp đổi từ vựng
    let mut code = lexical(&declarations(&code, mutated));
    code.push_str("    /// Export `n` (nạp module ở lần đầu; lỗi nạp được ghi log, trả `undefined`).\n    fun ex(n: String): JSVal {\n        if (__state == 0) {\n            try { load() } catch (e: Throwable) { SaolaApp.logger.error(\"native: nạp module lỗi: ${e.message}\") }\n        }\n        return JS2.getOr(namespace, n)\n    }\n}\n");
    format!("// Sinh bởi rust-saoc (dịch TS → Kotlin) từ {file}. Đừng sửa: sửa tệp TS nguồn.\n@file:Suppress(\"ALL\")\n\npackage {package}\n\nimport dev.saola.saolanative.*\n\n{code}")
}

/// `@@DECL@@tên@@` → `var` khi tên bị gán ở đâu đó, không thì `let` (đổi thành `val` ở lớp từ vựng).
fn declarations(code: &str, mutated: &HashSet<String>) -> String {
    let mut out = String::with_capacity(code.len());
    let mut rest = code;
    while let Some(pos) = rest.find("@@DECL@@") {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos + 8..];
        let end = tail.find("@@").unwrap_or(tail.len());
        out.push_str(if mutated.contains(&tail[..end]) { "var" } else { "let" });
        rest = &tail[(end + 2).min(tail.len())..];
    }
    out.push_str(rest);
    out
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Đổi từ vựng kiểu Swift sang Kotlin, bỏ qua nội dung chuỗi.
pub(super) fn lexical(code: &str) -> String {
    let c: Vec<char> = code.chars().collect();
    let mut out = String::with_capacity(code.len());
    // `[` mở danh sách (true → đóng bằng `)`) hay chỉ số (false)
    let mut brackets: Vec<bool> = Vec::new();
    let mut i = 0;
    let word_at = |from: usize| -> String { c[from..].iter().take_while(|x| is_ident(**x)).collect() };
    while i < c.len() {
        let ch = c[i];
        let prev = if i == 0 { ' ' } else { c[i - 1] };
        let attached = is_ident(prev) || prev == ')' || prev == ']';
        if ch == '"' {
            i = string_literal(&c, i, &mut out);
        } else if ch == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' {
                out.push(c[i]);
                i += 1;
            }
        } else if is_ident(ch) && !is_ident(prev) {
            let word = word_at(i);
            i += word.chars().count();
            let spaced = c.get(i) == Some(&' ');
            match word.as_str() {
                // `try {` là cú pháp Kotlin thật; `try x` / `await x` là tiền tố Swift
                "try" | "await" if spaced && prev != '.' && c.get(i + 1) != Some(&'{') => i += 1,
                "let" if spaced => out.push_str("val"),
                "this" => out.push_str("self_"),
                "nil" => out.push_str("null"),
                "andA" if prev == '.' => out.push_str("and"),
                "orA" if prev == '.' => out.push_str("or"),
                "nullishA" if prev == '.' => out.push_str("nullish"),
                // `_ = biểu_thức` → chỉ biểu thức
                "_" if c[i..].starts_with(&[' ', '=', ' ']) => i += 3,
                _ => out.push_str(&word),
            }
        } else if ch == '.' && (!attached || out.ends_with("JSVal")) {
            let word = word_at(i + 1);
            let replacement = match word.as_str() {
                "undefined" => Some("Undefined"),
                "null" => Some("Null"),
                "num" | "str" | "bool" | "obj" => Some(word.as_str()),
                _ => None,
            };
            match replacement {
                Some(r) => {
                    if !out.ends_with("JSVal") {
                        out.push_str("JSVal");
                    }
                    out.push('.');
                    out.push_str(r);
                    i += 1 + word.chars().count();
                }
                None => {
                    out.push('.');
                    i += 1;
                }
            }
        } else if ch == '[' {
            if c[i + 1..].starts_with(&['J', 'S', 'V', 'a', 'l', ']']) {
                out.push_str("List<JSVal>");
                i += 7;
            } else {
                brackets.push(!attached);
                out.push_str(if attached { "[" } else { "listOf(" });
                i += 1;
            }
        } else if ch == ']' {
            out.push(if brackets.pop() == Some(true) { ')' } else { ']' });
            i += 1;
        } else {
            out.push(ch);
            i += 1;
        }
    }
    out
}

/// Chép một chuỗi `"…"` bắt đầu ở `c[start]`, đổi escape kiểu Swift sang Kotlin; trả vị trí ngay sau dấu đóng.
fn string_literal(c: &[char], start: usize, out: &mut String) -> usize {
    out.push('"');
    let mut i = start + 1;
    while i < c.len() {
        match c[i] {
            '"' => {
                out.push('"');
                return i + 1;
            }
            '$' => out.push_str("\\$"),
            '\\' if c.get(i + 1) == Some(&'0') => {
                out.push_str("\\u0000");
                i += 1;
            }
            '\\' if c.get(i + 1) == Some(&'u') && c.get(i + 2) == Some(&'{') => {
                let hex: String = c[i + 3..].iter().take_while(|x| **x != '}').collect();
                out.push_str(&format!("\\u{:0>4}", hex));
                i += 3 + hex.len();
            }
            '\\' => {
                out.push('\\');
                if let Some(next) = c.get(i + 1) {
                    out.push(*next);
                }
                i += 1;
            }
            other => out.push(other),
        }
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::lexical;

    #[test]
    fn lexical_rewrites_code_but_never_string_contents() {
        let got = lexical("let a: [JSVal] = try JS2.iterate(.str(\"try let [x] $y \\u{7f}\"))\n_ = try await JS2.await(e.props[\"k\"])\nJS2.arr([.num(1), .undefined] + [this])");
        assert_eq!(got, "val a: List<JSVal> = JS2.iterate(JSVal.str(\"try let [x] \\$y \\u007f\"))\nJS2.await(e.props[\"k\"])\nJS2.arr(listOf(JSVal.num(1), JSVal.Undefined) + listOf(self_))");
    }
}
