//! Quét chuỗi có tôn trọng ngoặc và nháy. Port của `Support/Balanced.php`.
//!
//! HAI BIẾN THỂ, KHÔNG THAY THẾ CHO NHAU ĐƯỢC (khác nhau ở input méo, vd `(a]`):
//!
//! | Biến thể               | Đếm ngoặc | Escape | Trim |
//! |------------------------|-----------|--------|------|
//! | `split_top_level`      | 3 bộ đếm  | không  | không|
//! | `split_top_level_loose`| 1 bộ đếm  | không  | không|
//! | `split_top_level_stripped` | 1 bộ đếm | CÓ  | CÓ   |
//!
//! Làm việc theo BYTE như PHP. Mọi ký tự được tìm đều là ASCII nên các điểm cắt
//! luôn rơi đúng biên ký tự UTF-8 (tiếng Việt vẫn an toàn).

/// `trim()` của PHP: bỏ ` \t\n\r\0\x0B` hai đầu.
fn php_trim(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'))
}

fn slice(b: &[u8], from: usize, to: usize) -> String {
    String::from_utf8(b[from..to].to_vec()).expect("điểm cắt ở biên ASCII")
}

/// Nội dung trong cặp ngoặc tròn mở tại `open_pos`; `None` nếu không phải `(` hoặc thiếu ngoặc đóng.
pub fn extract_parens(s: &str, open_pos: usize) -> Option<String> {
    let b = s.as_bytes();
    if b.get(open_pos) != Some(&b'(') {
        return None;
    }
    let mut depth = 1;
    let mut i = open_pos + 1;
    while i < b.len() && depth > 0 {
        match b[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    (depth == 0).then(|| slice(b, open_pos + 1, i - 1))
}

/// Như `extract_parens` nhưng dung thứ ngoặc không cân bằng và biết nháy: trả
/// `(nội dung, vị trí ngay sau ngoặc đóng)`.
pub fn extract_parens_at(text: &str, start: usize) -> (Option<String>, usize) {
    let b = text.as_bytes();
    if start >= b.len() || b[start] != b'(' {
        return (None, start);
    }
    let content_start = start + 1;
    let mut depth = 0;
    let mut quote = 0u8;
    let mut i = start;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == b'\\' {
                i += 1;
            } else if c == quote {
                quote = 0;
            }
            i += 1;
            continue;
        }
        if matches!(c, b'"' | b'\'' | b'`') {
            quote = c;
            i += 1;
            continue;
        }
        if c == b'(' {
            depth += 1;
        } else if c == b')' {
            depth -= 1;
            if depth == 0 {
                return (Some(slice(b, content_start, i)), i + 1);
            }
        }
        i += 1;
    }
    (Some(slice(b, content_start.min(b.len()), b.len())), b.len())
}

/// Tách theo `delimiter` ở mức ngoài cùng: đếm cả ba loại ngoặc bằng MỘT bộ đếm,
/// hiểu escape trong nháy đơn/kép, trim từng phần, bỏ phần cuối nếu rỗng.
pub fn split_top_level_stripped(text: &str, delimiter: &str) -> Vec<String> {
    let b = text.as_bytes();
    let delim = (delimiter.len() == 1).then(|| delimiter.as_bytes()[0]);
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0i32, 0usize);
    let (mut in_single, mut in_double, mut escape) = (false, false, false);

    for i in 0..b.len() {
        let ch = b[i];
        if escape {
            escape = false;
            continue;
        }
        if ch == b'\\' && (in_single || in_double) {
            escape = true;
            continue;
        }
        if in_single {
            if ch == b'\'' {
                in_single = false;
            }
            continue;
        }
        if in_double {
            if ch == b'"' {
                in_double = false;
            }
            continue;
        }
        match ch {
            b'\'' => in_single = true,
            b'"' => in_double = true,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            c if Some(c) == delim && depth == 0 => {
                parts.push(php_trim(&slice(b, start, i)).to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = slice(b, start.min(b.len()), b.len());
    let tail = php_trim(&tail);
    if !tail.is_empty() {
        parts.push(tail.to_string());
    }
    parts
}

pub fn split_top_level(s: &str, delimiter: &str) -> Vec<String> {
    split(s, delimiter, true)
}
pub fn split_top_level_loose(s: &str, delimiter: &str) -> Vec<String> {
    split(s, delimiter, false)
}
/// Vị trí byte của `=` gán ở mức ngoài cùng (bỏ qua `==`, `=>`, `!=`, `<=`, `>=`).
pub fn find_assignment(s: &str) -> Option<usize> {
    find_equals(s, true)
}
pub fn find_assignment_loose(s: &str) -> Option<usize> {
    find_equals(s, false)
}

fn prev_char(b: &[u8], i: usize) -> u8 {
    if i > 0 { b[i - 1] } else { 0 }
}

/// Trả `(paren, bracket, brace)` sau khi thấy `ch`. Bản gộp dồn mọi loại vào `paren`.
fn track(ch: u8, (mut paren, mut bracket, mut brace): (i32, i32, i32), separate: bool) -> (i32, i32, i32) {
    if !separate {
        match ch {
            b'(' | b'[' | b'{' => paren += 1,
            b')' | b']' | b'}' => paren -= 1,
            _ => {}
        }
        return (paren, bracket, brace);
    }
    match ch {
        b'(' => paren += 1,
        b')' => paren -= 1,
        b'[' => bracket += 1,
        b']' => bracket -= 1,
        b'{' => brace += 1,
        b'}' => brace -= 1,
        _ => {}
    }
    (paren, bracket, brace)
}

fn at_top((paren, bracket, brace): (i32, i32, i32), separate: bool) -> bool {
    if separate { paren == 0 && bracket == 0 && brace == 0 } else { paren == 0 }
}

fn split(s: &str, delimiter: &str, separate: bool) -> Vec<String> {
    let b = s.as_bytes();
    let delim = (delimiter.len() == 1).then(|| delimiter.as_bytes()[0]);
    let mut parts = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    let mut depths = (0, 0, 0);
    let mut in_string = false;
    let mut string_char = 0u8;

    for i in 0..b.len() {
        let ch = b[i];
        if in_string {
            current.push(ch);
            if ch == string_char && prev_char(b, i) != b'\\' {
                in_string = false;
            }
            continue;
        }
        if matches!(ch, b'\'' | b'"' | b'`') {
            in_string = true;
            string_char = ch;
            current.push(ch);
            continue;
        }
        depths = track(ch, depths, separate);
        if Some(ch) == delim && at_top(depths, separate) {
            parts.push(String::from_utf8(std::mem::take(&mut current)).expect("biên ASCII"));
        } else {
            current.push(ch);
        }
    }
    // Phần cuối chỉ thêm khi KHÔNG rỗng sau trim; các phần trước luôn được thêm
    // (bất đối xứng này có từ bản JS, giữ nguyên).
    let tail = String::from_utf8(current).expect("biên ASCII");
    if !php_trim(&tail).is_empty() {
        parts.push(tail);
    }
    parts
}

fn find_equals(s: &str, separate: bool) -> Option<usize> {
    let b = s.as_bytes();
    let mut depths = (0, 0, 0);
    let mut in_string = false;
    let mut string_char = 0u8;

    for i in 0..b.len() {
        let ch = b[i];
        if in_string {
            if ch == string_char && prev_char(b, i) != b'\\' {
                in_string = false;
            }
            continue;
        }
        if matches!(ch, b'\'' | b'"' | b'`') {
            in_string = true;
            string_char = ch;
            continue;
        }
        depths = track(ch, depths, separate);
        if ch != b'=' || !at_top(depths, separate) {
            continue;
        }
        let prev = prev_char(b, i);
        let next = b.get(i + 1).copied().unwrap_or(0);
        if next == b'=' || next == b'>' {
            continue; // ==, ===, =>
        }
        if matches!(prev, b'!' | b'<' | b'>') {
            continue; // !=, <=, >=
        }
        return Some(i);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_keeps_empty_middle_but_drops_blank_tail() {
        assert_eq!(split_top_level("a, b,", ","), vec!["a", " b"]);
        assert_eq!(split_top_level("a,,b", ","), vec!["a", "", "b"]);
    }

    #[test]
    fn variants_differ_on_mismatched_brackets() {
        // `(a]`: bản gộp coi là cân bằng, bản tách thì không.
        assert_eq!(split_top_level_loose("(a],b", ","), vec!["(a]", "b"]);
        assert_eq!(split_top_level("(a],b", ","), vec!["(a],b"]);
    }

    #[test]
    fn assignment_skips_comparison_and_arrow() {
        // Hành vi gốc (PHP/JS): `==` chỉ bỏ qua dấu `=` ĐẦU, dấu thứ hai vẫn được tính. Giữ nguyên.
        assert_eq!(find_assignment("a == b"), Some(3));
        assert_eq!(find_assignment("a => b"), None);
        assert_eq!(find_assignment("a != b"), None);
        assert_eq!(find_assignment("a = b"), Some(2));
        assert_eq!(find_assignment("f(a = 1)"), None);
    }

    #[test]
    fn extract_parens_at_is_quote_aware_and_tolerant() {
        assert_eq!(extract_parens_at("(a, ')')", 0), (Some("a, ')'".into()), 8));
        assert_eq!(extract_parens_at("(a", 0), (Some("a".into()), 2));
        assert_eq!(extract_parens_at("x", 0), (None, 0));
    }

    #[test]
    fn works_on_multibyte_text() {
        assert_eq!(split_top_level("tên, 'đ,ó'", ","), vec!["tên", " 'đ,ó'"]);
    }
}
