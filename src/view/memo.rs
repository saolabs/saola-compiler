//! Mức "bỏ qua dòng không đổi" của một `@foreach` — tham số cuối của `__foreach`, hợp đồng với `ViewController.__foreach` (client).
//! Port nguyên văn của `JsEmitter::foreachMemoMode/foreachMemoScan/selfUpdatingSpans` (PHP): quét VĂN BẢN của mã thân vòng lặp đã sinh.
//!
//!   0  luôn chạy lại callback;
//!   1  thân chỉ phụ thuộc item + state → client giữ dòng khi item cùng reference và không state nào đổi;
//!   2  như 1 nhưng thân còn dùng vị trí (`loop`, index, key).
//!
//! DANH SÁCH TRẮNG: mọi định danh trần trong mã đã sinh phải là tham số vòng lặp, state, hoặc tên runtime đã biết; gặp thứ khác là về 0.

use crate::rx;
use std::collections::{BTreeSet, HashSet};

/// Tên mà thân vòng lặp được dùng mà vẫn coi là "thuần theo item + state". Khớp `JsEmitter::MEMO_SAFE`.
const MEMO_SAFE: &[&str] = &[
    "this", "true", "false", "null", "undefined", "typeof", "new", "return", "void", "in", "of", "instanceof", "parentElement", "parentReactive",
    "App", "__VIEW_ID__", "__loopIdentity", "String", "Number", "Boolean", "Math", "JSON", "Array", "Object", "parseInt", "parseFloat", "isNaN",
    "event", "any", "const", "if", "else", "switch", "case", "break", "default", "reactiveContents", "__base__", "__layout__", "__page__",
    "__component__", "__template__", "__module__", "__context__", "__partial__", "__system__", "__env", "__helper", "__site",
];

/// Hàm dựng cây của runtime mà thân vòng lặp được gọi qua `this.` mà vẫn coi là thuần. Khớp `JsEmitter::MEMO_RUNTIME`.
const MEMO_RUNTIME: &[&str] = &[
    "html", "text", "output", "reactive", "include", "wrapattr", "decodeTextContent", "__reactive", "__foreach", "__for", "__while", "__include",
    "__attr", "__subscribe", "__text", "__output", "__children", "__fused", "__classBinding", "__styleBinding", "__addEventConfig",
];

/// `0`, hoặc `1, ["a","b"]` / `2, [...]`.
pub fn foreach_memo_mode(children: &str, item_var: &str, has_key_var: bool, own_keys: &BTreeSet<String>, state_names: &HashSet<String>) -> String {
    match scan(children, item_var, has_key_var, own_keys, state_names) {
        None | Some((0, _)) => "0".to_string(),
        Some((mode, deps)) => {
            let list = deps.iter().map(|d| format!("\"{d}\"")).collect::<Vec<_>>().join(", ");
            format!("{mode}, [{list}]")
        }
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}
fn is_ident_part(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

/// `(mode, deps)` hoặc `None` nếu phải về 0.
fn scan(children: &str, item_var: &str, has_key_var: bool, own_keys: &BTreeSet<String>, state_names: &HashSet<String>) -> Option<(u8, Vec<String>)> {
    if own_keys.is_empty() {
        return None;
    }
    // chuỗi literal thành `""`
    let strings = rx!(r#"(?-u)(?s:"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*')"#);
    let code: Vec<u8> = strings.replace_all(children.as_bytes(), &b"\"\""[..]).into_owned();
    // template literal: chữ tĩnh không phải mã, chỉ giữ các biểu thức `${…}`; không tách sạch được thì coi như không an toàn
    let tpl = rx!(r"(?-u)(?s:`((?:[^`\\]|\\.)*)`)");
    let part = rx!(r"(?-u)(?s:\$\{((?:[^{}]|\{[^{}]*\})*)\})");
    let mut unsafe_ = false;
    let mut out = Vec::with_capacity(code.len());
    let mut last = 0;
    for m in tpl.captures_iter(&code) {
        let whole = m.get(0).unwrap();
        out.extend_from_slice(&code[last..whole.start()]);
        let inner = m.get(1).unwrap().as_bytes();
        let parts: Vec<&[u8]> = part.captures_iter(inner).map(|c| c.get(1).unwrap().as_bytes()).collect();
        let opens = inner.windows(2).filter(|w| *w == b"${").count();
        if parts.len() != opens {
            unsafe_ = true;
        }
        out.push(b'(');
        for (i, p) in parts.iter().enumerate() {
            if i > 0 {
                out.extend_from_slice(b") (");
            }
            out.extend_from_slice(p);
        }
        out.push(b')');
        last = whole.end();
    }
    out.extend_from_slice(&code[last..]);
    if unsafe_ {
        return None;
    }
    let code = out;

    // tên an toàn: tham số của mọi arrow bên trong + biến item
    let mut safe: HashSet<String> = HashSet::new();
    safe.insert(item_var.to_string());
    for m in rx!(r"(?-u)\(([^()]*)\)\s*=>").captures_iter(&code) {
        for p in m.get(1).unwrap().as_bytes().split(|&b| b == b',') {
            let p = String::from_utf8_lossy(p);
            safe.insert(p.split(':').next().unwrap_or("").trim().to_string());
        }
    }
    let mut mode: u8 = if has_key_var { 2 } else { 1 };
    let spans = self_updating_spans(&code);
    let mut span = 0usize;
    let mut seen: HashSet<String> = HashSet::new();
    let mut deps: Vec<String> = Vec::new();

    let n = code.len();
    let mut i = 0;
    while i < n {
        if !is_ident_start(code[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && is_ident_part(code[i]) {
            i += 1;
        }
        let name = String::from_utf8_lossy(&code[start..i]).to_string();
        let offset = start;

        // ký tự khác khoảng trắng gần nhất trong cửa sổ 8 byte phía trước
        let from = offset.saturating_sub(8);
        let window = &code[from..offset];
        let before: Vec<u8> = {
            let mut w = window.to_vec();
            while w.last().is_some_and(|b| b.is_ascii_whitespace()) {
                w.pop();
            }
            w
        };
        let prev = before.last().copied().unwrap_or(0);
        if prev == b'.' {
            // `x.thuocTinh` theo x. Riêng `this.<tên>`: chỉ hàm dựng cây của runtime là thuần
            let mut owner = before[..before.len() - 1].to_vec();
            while owner.last().is_some_and(|b| b.is_ascii_whitespace()) {
                owner.pop();
            }
            let ends_this = owner.ends_with(b"this") && !(owner.len() >= 5 && is_ident_part(owner[owner.len() - 5]));
            if ends_this && !MEMO_RUNTIME.contains(&name.as_str()) {
                return None;
            }
            continue;
        }
        // khoá object: `{ key: …` / `, key: …`
        let after: Vec<u8> = {
            let mut w = code[i..(i + 8).min(n)].to_vec();
            let skip = w.iter().take_while(|b| b.is_ascii_whitespace()).count();
            w.drain(..skip);
            w
        };
        if after.first() == Some(&b':') && (prev == b'{' || prev == b',') {
            continue;
        }
        // hằng config tĩnh đã hoist: __scN / __frN và biến định danh vòng lặp lồng nhau (__loopIdentity2…)
        if (name.starts_with("__sc") || name.starts_with("__fr")) && name[4..].chars().all(|c| c.is_ascii_digit()) && name.len() > 4 {
            continue;
        }
        if let Some(rest) = name.strip_prefix("__loopIdentity")
            && !rest.is_empty()
            && rest.chars().all(|c| c.is_ascii_digit())
        {
            continue;
        }
        if matches!(name.as_str(), "__loop" | "__loopKey" | "__loopIndex") {
            mode = 2;
            continue;
        }
        if own_keys.contains(&name) {
            return None;
        }
        if MEMO_SAFE.contains(&name.as_str()) {
            continue;
        }
        if state_names.contains(&name) {
            while span < spans.len() && spans[span].1 <= offset {
                span += 1;
            }
            let self_updating = span < spans.len() && spans[span].0 <= offset;
            if !self_updating && !seen.contains(&name) {
                seen.insert(name.clone());
                deps.push(name);
            }
            continue;
        }
        if safe.contains(&name) {
            continue;
        }
        return None;
    }
    deps.sort();
    Some((mode, deps))
}

/// Khoảng [đầu, cuối) của biểu thức trong mỗi `factory: () => EXPR, stateKeys: [khác rỗng]` (binding tự cập nhật nên không cần liệt kê).
fn self_updating_spans(code: &[u8]) -> Vec<(usize, usize)> {
    let needle = b"factory: () => ";
    let mut spans = Vec::new();
    let mut pos = 0;
    while let Some(at) = code[pos.min(code.len())..].windows(needle.len()).position(|w| w == needle).map(|p| p + pos) {
        let start = at + needle.len();
        pos = start;
        let mut depth = 0i32;
        let mut i = start;
        while i < code.len() {
            match code[i] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                b',' if depth == 0 => {
                    // chuỗi đã thay bằng `""` ở bước trước: `[""` = có ít nhất một khoá
                    if code[i..].starts_with(b", stateKeys: [\"\"") {
                        spans.push((start, i));
                    }
                    break;
                }
                _ => {}
            }
            i += 1;
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own(keys: &[&str]) -> BTreeSet<String> {
        keys.iter().map(|k| k.to_string()).collect()
    }
    fn states(names: &[&str]) -> HashSet<String> {
        names.iter().map(|k| k.to_string()).collect()
    }

    #[test]
    fn simple_body_is_mode_one_with_no_deps() {
        let body = "this.html(`e1l11-${__loopIdentity}`, \"li\", parentElement, {}, (parentElement) => [\n this.output(`o-${__loopIdentity}`, parentElement, true, [], (parentElement) => item)\n])";
        assert_eq!(foreach_memo_mode(body, "item", false, &own(&["items"]), &states(&["items", "n"])), "1, []");
    }

    #[test]
    fn state_read_outside_a_self_updating_binding_is_a_dependency() {
        let body = "this.output(`o`, parentElement, true, [\"n\"], (parentElement) => n + item)";
        assert_eq!(foreach_memo_mode(body, "item", false, &own(&["items"]), &states(&["items", "n"])), "1, [\"n\"]");
    }

    #[test]
    fn unknown_identifier_or_no_state_array_is_zero() {
        assert_eq!(foreach_memo_mode("x(unknownVar)", "item", false, &own(&["items"]), &states(&["items"])), "0");
        assert_eq!(foreach_memo_mode("x(item)", "item", false, &BTreeSet::new(), &states(&[])), "0");
        // state của chính danh sách trong thân → 0
        assert_eq!(foreach_memo_mode("x(items)", "item", false, &own(&["items"]), &states(&["items"])), "0");
    }

    #[test]
    fn loop_position_identifiers_make_it_mode_two() {
        assert_eq!(foreach_memo_mode("String(__loopIndex)", "item", false, &own(&["items"]), &states(&["items"])), "2, []");
    }
}
