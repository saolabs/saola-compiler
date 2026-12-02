//! Các phép PHP/PCRE mà compiler dựa vào, làm việc theo BYTE.
//!
//! PHP không dùng cờ `/u` nên `[^\n]` thay từng BYTE (một chữ "ê" thành hai dấu
//! cách). Giữ đúng điều đó để offset trên bản làm trắng khớp bản gốc.

/// Regex bytes biên dịch một lần mỗi chỗ gọi. Mẫu viết với `(?-u)` ở đầu để `\s \w \d \b`
/// là ASCII như PCRE không /u.
#[macro_export]
macro_rules! rx {
    ($p:expr) => {{
        static R: std::sync::OnceLock<regex::bytes::Regex> = std::sync::OnceLock::new();
        R.get_or_init(|| regex::bytes::Regex::new($p).expect("regex hợp lệ"))
    }};
}

/// ASCII whitespace theo `ctype_space` / `\s` của PCRE: ` \t\n\x0B\x0C\r`.
pub fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

/// Thay mọi byte KHÔNG nằm trong `keep` bằng dấu cách; giữ nguyên độ dài.
pub fn blank_except(s: &[u8], keep: &[u8]) -> Vec<u8> {
    s.iter().map(|b| if keep.contains(b) { *b } else { b' ' }).collect()
}

/// `preg_replace('/[^\r\n]/', ' ', $s)`
pub fn blank_keep_crlf(s: &[u8]) -> Vec<u8> {
    blank_except(s, b"\r\n")
}

pub fn substr(s: &[u8], from: usize, len: usize) -> &[u8] {
    let from = from.min(s.len());
    &s[from..(from + len).min(s.len())]
}

pub fn to_string(b: &[u8]) -> String {
    String::from_utf8(b.to_vec()).expect("điểm cắt ở biên ASCII nên là UTF-8 hợp lệ")
}

/// `substr_replace($s, $rep, $at, $len)`
pub fn substr_replace(s: &[u8], rep: &[u8], at: usize, len: usize) -> Vec<u8> {
    let at = at.min(s.len());
    let end = (at + len).min(s.len());
    let mut out = Vec::with_capacity(s.len() - (end - at) + rep.len());
    out.extend_from_slice(&s[..at]);
    out.extend_from_slice(rep);
    out.extend_from_slice(&s[end..]);
    out
}

/// `strpos($hay, $needle, $from)`
pub fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from > hay.len() || needle.is_empty() {
        return None;
    }
    hay[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

/// Thay lần xuất hiện ĐẦU TIÊN (`String.replace(chuỗi, …)` của JS, khác `str_replace`).
pub fn replace_first(hay: &str, needle: &str, rep: &str) -> String {
    if needle.is_empty() {
        return hay.to_string();
    }
    match hay.find(needle) {
        Some(p) => format!("{}{rep}{}", &hay[..p], &hay[p + needle.len()..]),
        None => hay.to_string(),
    }
}

/// `String.prototype.trim()` của JS (khoảng trắng Unicode + BOM).
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}')
}

/// Số `\n` trong `s[..upto]`, cộng 1: số dòng (1-based) của offset `upto`.
pub fn line_of(s: &[u8], upto: usize) -> usize {
    s[..upto.min(s.len())].iter().filter(|&&b| b == b'\n').count() + 1
}

/// `trim()` của PHP: bỏ ` \t\n\r\0\x0B` hai đầu (KHÔNG gồm `\f`).
pub fn trim(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'))
}

/// `substr($s, $from, -$cut)` của PHP 8 (rỗng khi cắt quá tay thay vì panic).
pub fn substr_cut(s: &str, from: usize, cut: usize) -> &str {
    let end = s.len().saturating_sub(cut);
    if from >= end { "" } else { &s[from..end] }
}

/// `ucfirst`: chỉ chữ cái ASCII đầu tiên.
pub fn ucfirst(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) if f.is_ascii_lowercase() => f.to_ascii_uppercase().to_string() + c.as_str(),
        _ => s.to_string(),
    }
}
