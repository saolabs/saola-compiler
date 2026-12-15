//! Tìm thẻ bọc template ở CẤP NGOÀI CÙNG (`<sao:blade>`, `<template>`, `<blade>`).
//! Không dùng regex vì thẻ bọc lồng nhau được; quét theo vị trí và đếm độ sâu.
//! Port của `Source/WrapperScanner.php` + `WrapperTag.php`.

use crate::support::{blade_comment, php};

#[derive(Debug, Clone)]
pub struct WrapperTag {
    pub tag_name: &'static str,
    pub full_match: String,
    pub inner_content: String,
    pub start_pos: usize,
    pub end_pos: usize,
}

impl WrapperTag {
    pub fn is_inside(&self, other: &WrapperTag) -> bool {
        !std::ptr::eq(self, other) && self.start_pos > other.start_pos && self.end_pos < other.end_pos
    }
    pub fn covers(&self, start: usize, end: usize) -> bool {
        start >= self.start_pos && end <= self.end_pos
    }
}

#[derive(Default)]
pub struct WrapperScanner;

/// Thứ tự có ý nghĩa: sắp xếp sau đó ổn định nên hai thẻ trùng vị trí giữ thứ tự này.
const TAGS: [&str; 3] = ["sao:blade", "template", "blade"];

impl WrapperScanner {
    pub fn scan(&self, text: &str) -> Vec<WrapperTag> {
        // Quét trên bản làm trắng comment, cắt nội dung từ bản gốc.
        let scan = blade_comment::blank(text.as_bytes());
        let mut found = Vec::new();
        for tag in TAGS {
            found.extend(find_by_tag(&scan, tag, text.as_bytes()));
        }
        let mut level_zero: Vec<WrapperTag> = Vec::new();
        for w in &found {
            if !found.iter().any(|o| w.is_inside(o)) {
                level_zero.push(w.clone());
            }
        }
        level_zero.sort_by_key(|w| w.start_pos);
        level_zero
    }
}

fn find_by_tag(text: &[u8], tag: &'static str, original: &[u8]) -> Vec<WrapperTag> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(open_pos) = php::find(text, open.as_bytes(), pos) {
        let inner_start = open_pos + open.len();
        match find_matching_close(text, inner_start, open.as_bytes(), close.as_bytes()) {
            None => pos = inner_start,
            Some(close_pos) => {
                let end = close_pos + close.len();
                out.push(WrapperTag {
                    tag_name: tag,
                    full_match: php::to_string(&original[open_pos..end]),
                    inner_content: php::to_string(&original[inner_start..close_pos]),
                    start_pos: open_pos,
                    end_pos: end,
                });
                pos = end;
            }
        }
    }
    out
}

fn find_matching_close(text: &[u8], mut search: usize, open: &[u8], close: &[u8]) -> Option<usize> {
    let mut depth = 1;
    while search < text.len() && depth > 0 {
        let next_close = php::find(text, close, search)?;
        match find_nested_open(text, search, open) {
            Some(next_open) if next_open < next_close => {
                depth += 1;
                search = next_open + open.len() - 1;
            }
            _ => {
                depth -= 1;
                if depth == 0 {
                    return Some(next_close);
                }
                search = next_close + close.len();
            }
        }
    }
    None
}

/// Thẻ mở lồng bên trong: `<tag>` hoặc `<tag …>` (có thuộc tính, ví dụ `<template #slot="x">`), để `</tag>` của nó không bị tính là thẻ đóng ngoài cùng.
fn find_nested_open(text: &[u8], mut from: usize, open: &[u8]) -> Option<usize> {
    let head = &open[..open.len() - 1];
    while let Some(at) = php::find(text, head, from) {
        match text.get(at + head.len()) {
            Some(b'>') => return Some(at),
            Some(c) if c.is_ascii_whitespace() => return Some(at),
            _ => from = at + 1,
        }
    }
    None
}
