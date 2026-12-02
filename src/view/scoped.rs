//! `<style scoped>` ở tầng biên dịch: class scope ổn định suy từ nội dung CSS và viết lại selector. Port của `Style/ScopedStyle.php`.
//!
//! Mọi phần tử của view mang thêm class scope (đứng ĐẦU danh sách class), selector CSS ghép thẳng vào class đó (kiểu `data-v-` của Vue).

const SKIP_AT_RULES: [&str; 5] = ["keyframes", "font-face", "import", "charset", "namespace"];
const NESTED_AT_RULES: [&str; 5] = ["media", "supports", "container", "layer", "scope"];

/// `ScopedStyle::classFor`: `'s'` + hex của djb2 (`hash * 33 ^ codepoint`, 32 bit) trên các khối scoped nối bằng `\n`; rỗng nếu không có khối nào.
pub fn class_for(blocks: &[String]) -> String {
    if blocks.is_empty() {
        return String::new();
    }
    let mut hash: u32 = 5381;
    for ch in blocks.join("\n").chars() {
        hash = hash.wrapping_mul(33) ^ (ch as u32);
    }
    format!("s{hash:x}")
}

/// `ScopedStyle::apply`.
pub fn apply(css: &str, scope_class: &str) -> String {
    if scope_class.is_empty() || css.is_empty() {
        return css.to_string();
    }
    scope_block(css, &format!(".{scope_class}"))
}

fn scope_block(css: &str, suffix: &str) -> String {
    let (mut out, mut i) = (String::new(), 0usize);
    while i < css.len() {
        let Some(brace) = css[i..].find('{').map(|p| p + i) else {
            out.push_str(&css[i..]);
            return out;
        };
        let Some(body_end) = match_brace(css, brace) else {
            out.push_str(&css[i..]);
            return out;
        };
        let prelude = &css[i..brace];
        let body = &css[brace + 1..body_end];
        let stripped = prelude.trim();
        let at_name = if stripped.starts_with('@') {
            let re = crate::rx!(r"(?-u)@([a-zA-Z-]+)");
            re.captures(stripped.as_bytes()).map(|c| String::from_utf8_lossy(c.get(1).unwrap().as_bytes()).to_ascii_lowercase().replace("-webkit-", "").replace("-moz-", "")).unwrap_or_default()
        } else {
            String::new()
        };
        let skip = SKIP_AT_RULES.contains(&at_name.as_str()) || (!at_name.is_empty() && SKIP_AT_RULES.iter().any(|r| at_name.ends_with(r)));
        if skip {
            out.push_str(&format!("{prelude}{{{body}}}"));
        } else if NESTED_AT_RULES.contains(&at_name.as_str()) {
            out.push_str(&format!("{prelude}{{{}}}", scope_block(body, suffix)));
        } else if !at_name.is_empty() {
            out.push_str(&format!("{prelude}{{{body}}}"));
        } else {
            out.push_str(&format!("{}{{{body}}}", scope_selector_list(prelude, suffix)));
        }
        i = body_end + 1;
    }
    out
}

fn match_brace(css: &str, open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (i, c) in css.bytes().enumerate().skip(open) {
        if c == b'{' {
            depth += 1;
        } else if c == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn scope_selector_list(prelude: &str, suffix: &str) -> String {
    let body = prelude.trim();
    if body.is_empty() {
        return prelude.to_string();
    }
    let lead = &prelude[..prelude.len() - prelude.trim_start().len()];
    let parts: Vec<String> = split_selectors(body).iter().map(|s| scope_one(s, suffix)).collect();
    format!("{lead}{} ", parts.join(", "))
}

fn split_selectors(sel: &str) -> Vec<String> {
    let (mut parts, mut buf, mut depth) = (Vec::new(), String::new(), 0i32);
    for ch in sel.chars() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut buf));
                continue;
            }
            _ => {}
        }
        buf.push(ch);
    }
    parts.push(buf);
    parts.into_iter().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
}

/// Ghép suffix vào compound CUỐI, chèn trước pseudo đầu tiên của compound đó.
fn scope_one(sel: &str, suffix: &str) -> String {
    let sel = sel.trim();
    if sel.is_empty() {
        return sel.to_string();
    }
    let (mut depth, mut cut) = (0i32, 0usize);
    for (i, ch) in sel.char_indices() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            c if depth == 0 && (c.is_ascii_whitespace() || c == '>' || c == '+' || c == '~') => cut = i + c.len_utf8(),
            _ => {}
        }
    }
    let (head, last) = sel.split_at(cut);
    if last.is_empty() {
        return format!("{sel}{suffix}");
    }
    // `:` không đứng sau `\`
    let lb = last.as_bytes();
    let at = (0..lb.len()).find(|&k| lb[k] == b':' && (k == 0 || lb[k - 1] != b'\\'));
    match at {
        Some(k) => format!("{head}{}{suffix}{}", &last[..k], &last[k..]),
        None => format!("{head}{last}{suffix}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors_get_the_scope_on_the_last_compound() {
        let c = "sx";
        assert_eq!(apply(".a .b { x: 1 }", c), ".a .b.sx { x: 1 }");
        assert_eq!(apply(".a, .b { x: 1 }", c), ".a.sx, .b.sx { x: 1 }");
        assert_eq!(apply(".a:hover { x: 1 }", c), ".a.sx:hover { x: 1 }");
        assert_eq!(apply(".a > p::before{x:1}", c), ".a > p.sx::before {x:1}");
        assert_eq!(apply("@media (max-width: 1px) { .a { x: 1 } }", c), "@media (max-width: 1px) { .a.sx { x: 1 } }");
        assert_eq!(apply("@keyframes k { from { a: 1 } to { a: 2 } }", c), "@keyframes k { from { a: 1 } to { a: 2 } }");
        assert_eq!(apply(".a { }", ""), ".a { }");
    }

    #[test]
    fn class_hash_is_djb2_over_codepoints() {
        assert_eq!(class_for(&[]), "");
        assert_eq!(class_for(&[String::new()]), "s1505");
        assert_eq!(class_for(&[".box { color: red; }".into()]), class_for(&[".box { color: red; }".into()]));
        assert_ne!(class_for(&["a".into()]), class_for(&["b".into()]));
        // codepoint, không phải byte
        assert_ne!(class_for(&["Chào".into()]), class_for(&["Chao".into()]));
    }
}
