//! Lexer biểu thức. Làm việc theo `char` (biểu thức có thể chứa tiếng Việt trong chuỗi và định danh).

use super::parser::{ParseError, ParseErrorKind};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Num(String),
    Str(String),
    /// Nguồn nguyên văn giữa hai dấu backtick; được tách phần ở parser.
    Template(String),
    Ident(String),
    Punct(&'static str),
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub pos: usize,
    pub end: usize,
    /// Có khoảng trắng ngay trước token (dùng nhận diện `'a' . b` kiểu PHP).
    pub space_before: bool,
}

const PUNCTS: &[&str] = &[
    "...", "===", "!==", "**", "?.", "??", "==", "!=", "<=", ">=", "&&", "||", "=>", "++", "--", "+=", "-=", "*=",
    "/=", "%=", "//", "+", "-", "*", "/", "%", "!", "?", ":", ",", ".", "(", ")", "[", "]", "{", "}", "<", ">", "=", ";",
    "&", "|", "^", "~", "@", "#",
];

fn is_ident_start(c: char) -> bool {
    c == '_' || c == '$' || c.is_alphabetic()
}
fn is_ident_part(c: char) -> bool {
    is_ident_start(c) || c.is_ascii_digit() || c.is_alphanumeric()
}

pub fn lex(src: &str) -> Result<Vec<Token>, ParseError> {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    let err = |kind, pos, msg: &str| ParseError { kind, pos, message: msg.to_string() };

    while i < src.len() {
        let c = src[i..].chars().next().unwrap();
        let start_ws = i;
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        let space_before = start_ws > 0 && src[..start_ws].chars().next_back().is_some_and(|p| p.is_whitespace());
        let start = i;

        if c == '\'' || c == '"' {
            let (s, end) = read_string(src, i, c).ok_or_else(|| err(ParseErrorKind::Unterminated, i, "chuỗi chưa đóng"))?;
            out.push(Token { tok: Tok::Str(s), pos: start, end, space_before });
            i = end;
            continue;
        }
        if c == '`' {
            let end = skip_template(src, i).ok_or_else(|| err(ParseErrorKind::Unterminated, i, "template literal chưa đóng"))?;
            out.push(Token { tok: Tok::Template(src[i + 1..end - 1].to_string()), pos: start, end, space_before });
            i = end;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && bytes.get(i + 1).is_some_and(|b| b.is_ascii_digit())) {
            let mut j = i;
            while j < src.len() && (bytes[j].is_ascii_digit() || bytes[j] == b'.') {
                // `1.toString` không có ở đây; dấu chấm thứ hai kết thúc số
                if bytes[j] == b'.' && src[i..j].contains('.') {
                    break;
                }
                j += 1;
            }
            if j < src.len() && (bytes[j] == b'e' || bytes[j] == b'E') {
                let mut k = j + 1;
                if k < src.len() && (bytes[k] == b'+' || bytes[k] == b'-') {
                    k += 1;
                }
                if k < src.len() && bytes[k].is_ascii_digit() {
                    while k < src.len() && bytes[k].is_ascii_digit() {
                        k += 1;
                    }
                    j = k;
                }
            }
            out.push(Token { tok: Tok::Num(src[i..j].to_string()), pos: start, end: j, space_before });
            i = j;
            continue;
        }
        if is_ident_start(c) {
            let mut j = i;
            for ch in src[i..].chars() {
                if is_ident_part(ch) {
                    j += ch.len_utf8();
                } else {
                    break;
                }
            }
            out.push(Token { tok: Tok::Ident(src[i..j].to_string()), pos: start, end: j, space_before });
            i = j;
            continue;
        }
        // `?.` không phải optional chaining khi theo sau là chữ số (`a?.5:1`)
        let rest = &src[i..];
        let punct = PUNCTS.iter().find(|p| rest.starts_with(**p) && !(**p == "?." && rest.as_bytes().get(2).is_some_and(|b| b.is_ascii_digit())));
        match punct {
            Some(p) => {
                out.push(Token { tok: Tok::Punct(p), pos: start, end: i + p.len(), space_before });
                i += p.len();
            }
            None => return Err(err(ParseErrorKind::Unexpected, i, &format!("ký tự lạ {c:?}"))),
        }
    }
    out.push(Token { tok: Tok::Eof, pos: src.len(), end: src.len(), space_before: false });
    Ok(out)
}

/// Đọc chuỗi nháy đơn/kép tại `i`; trả `(giá trị đã giải mã, vị trí sau dấu đóng)`.
fn read_string(src: &str, i: usize, quote: char) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut it = src[i + quote.len_utf8()..].char_indices();
    let base = i + quote.len_utf8();
    while let Some((off, ch)) = it.next() {
        if ch == quote {
            return Some((out, base + off + ch.len_utf8()));
        }
        if ch == '\\' {
            let (_, e) = it.next()?;
            match e {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'v' => out.push('\u{b}'),
                '0' => out.push('\0'),
                'u' => {
                    let rest = &src[base + off + 2..];
                    let hex: String = rest.chars().take(4).collect();
                    if hex.len() == 4 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                        if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                            out.push(c);
                            for _ in 0..4 {
                                it.next();
                            }
                            continue;
                        }
                    }
                    out.push('u');
                }
                other => out.push(other),
            }
        } else {
            out.push(ch);
        }
    }
    None
}

/// Từ dấu backtick mở tại `i` tới ngay sau dấu backtick đóng, bỏ qua `${ … }` lồng nhau (kể cả chuỗi và template lồng).
pub fn skip_template(src: &str, i: usize) -> Option<usize> {
    let b = src.as_bytes();
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'`' => return Some(j + 1),
            b'$' if b.get(j + 1) == Some(&b'{') => {
                j = skip_braces(src, j + 2)?;
            }
            _ => j += 1,
        }
    }
    None
}

/// Từ ngay sau `{` tới ngay sau `}` tương ứng.
pub fn skip_braces(src: &str, mut j: usize) -> Option<usize> {
    let b = src.as_bytes();
    let mut depth = 1;
    while j < b.len() {
        match b[j] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j + 1);
                }
            }
            b'\'' | b'"' => {
                let q = b[j];
                j += 1;
                while j < b.len() && b[j] != q {
                    if b[j] == b'\\' {
                        j += 1;
                    }
                    j += 1;
                }
            }
            b'`' => {
                j = skip_template(src, j)? - 1;
            }
            _ => {}
        }
        j += 1;
    }
    None
}
