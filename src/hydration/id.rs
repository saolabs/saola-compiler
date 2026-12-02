//! Mã hoá hydrate id. Port của `compiler/src/Hydration/HydrateId.php`.
//!
//! BẤT BIẾN: hàm THUẦN của `base_id`. Không thêm bộ đếm, cache hay trạng thái
//! phụ thuộc thứ tự gọi: SSR và CSR chỉ sinh cùng id nhờ tính thuần này.

use super::IdMode;
use regex::Regex;
use std::sync::OnceLock;

/// Thứ tự có ý nghĩa: khớp theo đúng trình tự này. `\d` của PCRE (không cờ /u)
/// là ASCII, nên dùng `[0-9]` thay cho `\d` Unicode của regex crate.
fn kinds() -> &'static [(Regex, char)] {
    static K: OnceLock<Vec<(Regex, char)>> = OnceLock::new();
    K.get_or_init(|| {
        [
            (r"^rc-(?:if|switch)-([0-9]+)$", 'r'),
            (r"^(?:foreach|for|while)-([0-9]+)$", 'l'),
            (r"^case_([0-9]+)$", 'k'),
            (r"^output-([0-9]+)$", 'o'),
            (r"^component-([0-9]+)$", 'c'),
            (r"^yield-([0-9]+)$", 'y'),
            (r"^block-outlet-([0-9]+)$", 'b'),
        ]
        .into_iter()
        .map(|(p, c)| (Regex::new(p).unwrap(), c))
        .collect()
    })
}

fn terse_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"([erlkocyb])([0-9]+)").unwrap())
}

/// Đầu id của scope block: `s<tên>-`. PHP dùng /u nên `\w` là Unicode, giống regex crate.
fn terse_head() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^s\w+-").unwrap())
}

/// `ctype_digit`: không rỗng và toàn chữ số ASCII.
fn is_digit(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

pub fn hash(base_id: &str, mode: IdMode) -> String {
    match mode {
        IdMode::Raw => base_id.to_string(),
        IdMode::Terse => terse(base_id),
        IdMode::Compact => compact(base_id),
        IdMode::Md5 => format!("{:x}", md5::compute(base_id))[..8].to_string(),
    }
}

/// `div-1-h1-2` → `e1e2`; `rc-if-1-case_1-p-2` → `r1k1e2`.
pub fn compact(base_id: &str) -> String {
    let parts: Vec<&str> = base_id.split('-').collect();
    let count = parts.len();
    let mut out = String::new();
    let mut i = 0;

    while i < count {
        let mut matched = false;

        'kinds: for (re, code) in kinds() {
            // Thử segment dài dần rồi ngắn dần: `rc-if-1` là MỘT segment.
            for take in (1..=count - i).rev() {
                let segment = parts[i..i + take].join("-");
                if let Some(m) = re.captures(&segment) {
                    out.push(*code);
                    out.push_str(&m[1]);
                    i += take;
                    matched = true;
                    break 'kinds;
                }
            }
        }
        if matched {
            continue;
        }

        // block-<tên> → s<tên>-. Scope block luôn là GỐC của id nên chỉ nhận ở i == 0.
        if i == 0 && parts[0] == "block" && count > 1 {
            out.push('s');
            out.push_str(parts[1]);
            out.push('-');
            i = 2;
            continue;
        }

        // <tag>-<n> → e<n>
        if i + 1 < count && is_digit(parts[i + 1]) {
            out.push('e');
            out.push_str(parts[i + 1]);
            i += 2;
            continue;
        }

        out.push_str(parts[i]);
        i += 1;
    }
    out
}

/// compact + bỏ chữ `e` ở element một chữ số; chỉ số >= 10 đóng bằng `_`.
pub fn terse(base_id: &str) -> String {
    let compact = compact(base_id);
    let mut out = String::new();
    let mut offset = 0;

    if let Some(head) = terse_head().find(&compact) {
        out.push_str(head.as_str());
        offset = head.end();
    }

    for m in terse_re().captures_iter(&compact[offset..]) {
        let kind = &m[1];
        let number = &m[2];
        // Segment ĐẦU TIÊN giữ chữ cái: id còn làm class CSS, mà class mở đầu
        // bằng chữ số là selector không hợp lệ.
        if kind == "e" && number.len() == 1 && !out.is_empty() {
            out.push_str(number);
        } else if number.len() == 1 {
            out.push_str(kind);
            out.push_str(number);
        } else {
            out.push_str(kind);
            out.push_str(number);
            out.push('_');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_examples_from_php_docs() {
        assert_eq!(compact("div-1-h1-2"), "e1e2");
        assert_eq!(compact("rc-if-1-case_1-p-2"), "r1k1e2");
    }

    #[test]
    fn terse_keeps_first_letter_and_underscore_for_wide_numbers() {
        assert_eq!(terse("a-1"), "e1");
        assert_eq!(terse("a-1-h3-2"), "e12");
        assert_eq!(terse("a-1-i-3-output-1"), "e13o1");
        assert_eq!(terse("a-1-block-outlet-i-3-img-10"), "e13e10_");
    }
}
