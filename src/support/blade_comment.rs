//! Làm trắng comment Blade và vùng `@verbatim`, giữ nguyên độ dài (và xuống dòng).
//! Port của `Support/BladeComment.php`. Dùng để QUÉT trên bản trắng nhưng CẮT từ bản gốc.

use crate::rx;

/// `{{-- … --}}` và `@verbatim … @endverbatim`, không phân biệt hoa thường.
pub fn blank(content: &[u8]) -> Vec<u8> {
    if content.is_empty() {
        return Vec::new();
    }
    let re = rx!(r"(?-u)(?i:\{\{--(?s:.)*?--\}\}|@verbatim\b(?s:.)*?@endverbatim\b)");
    let mut out = Vec::with_capacity(content.len());
    let mut last = 0;
    for m in re.find_iter(content) {
        out.extend_from_slice(&content[last..m.start()]);
        // PHP: preg_replace('/[^\n]/', ' ') — giữ \n, mọi byte khác thành dấu cách
        out.extend(m.as_bytes().iter().map(|&b| if b == b'\n' { b'\n' } else { b' ' }));
        last = m.end();
    }
    out.extend_from_slice(&content[last..]);
    out
}
