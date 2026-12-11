//! Rút khai báo từ `<script setup>` (không coi mã JS là cú pháp template).
//! Port của `Source/SetupDeclarations.php`. Làm việc theo byte.

use crate::error::CompileError;
use crate::rx;
use crate::source::wrapper::WrapperScanner;
use crate::support::{blade_comment, php};

const NAMES: [&str; 14] = [
    "vars", "props", "state", "states", "let", "const", "computed", "asset", "assets", "useState",
    "importView", "import", "use", "middleware",
];

/// `{index, text}`: vị trí byte trong nguồn gốc và nội dung khai báo.
#[derive(Debug, Clone)]
pub struct SetupDeclaration {
    pub index: usize,
    pub text: String,
}

#[derive(Default)]
pub struct SetupDeclarations;

impl SetupDeclarations {
    /// Trả `(nguồn đã làm trắng phần khai báo, các khai báo tìm được)`.
    pub fn extract(&self, source: &str) -> Result<(String, Vec<SetupDeclaration>), CompileError> {
        let mut source: Vec<u8> = source.as_bytes().to_vec();
        let orig = source.clone();

        let scan = blade_comment::blank(&orig);
        let scan = replace_blank(&scan, rx!(r"(?-u)@verbatim\b(?s:.)*?@endverbatim\b"));
        let scan_str = php::to_string(&scan);
        let wrappers = WrapperScanner.scan(&scan_str);

        let script_re = rx!(r"(?-u)(?i)<script\b([^>]*)>((?s:.)*?)</script>");
        let setup_re = rx!(r"(?-u)(?i)(?:^|\s)setup(?:\s|=|\z)");
        let auth_re = rx!(r"(?-u)(?i)@useauth\b(?:[\t ]*\([^)]*\))?");
        let auth_exact = rx!(r"(?-u)(?i)\A@useauth(?:[\t ]*\(\s*\))?\z");
        let decl_re = rx!(r"(?-u)@([A-Za-z]+)\s*\(");

        let mut found = Vec::new();

        for caps in script_re.captures_iter(&scan) {
            let whole = caps.get(0).unwrap();
            let attrs = caps.get(1).unwrap();
            let inner = caps.get(2).unwrap();
            if !setup_re.is_match(attrs.as_bytes()) {
                continue;
            }
            let (start, whole_len) = (whole.start(), whole.len());
            if wrappers.iter().any(|w| w.covers(start, start + whole_len)) {
                continue;
            }
            let offset = inner.start();
            let body: Vec<u8> = php::substr(&source, offset, inner.len()).to_vec();

            let (mut depth, mut can_regex, mut statement_start) = (0i32, true, true);
            let mut i = 0usize;
            let n = body.len();
            while i < n {
                let c = body[i];
                if php::is_space(c) {
                    if c == b'\n' {
                        statement_start = true;
                    }
                    i += 1;
                    continue;
                }
                let comment = matches!(php::substr(&body, i, 2), b"//" | b"/*");
                if skip_literal(&body, &mut i, &mut can_regex) {
                    if !comment {
                        statement_start = false;
                    }
                    continue;
                }
                if c == b'@' {
                    if let Some(m) = auth_re.find_at(&body, i).filter(|m| m.start() == i) {
                        let line = php::line_of(&source, offset + i);
                        if depth != 0 || !statement_start {
                            return Err(CompileError::at("@useAuth must be a top-level setup declaration.", line));
                        }
                        if !auth_exact.is_match(m.as_bytes()) {
                            return Err(CompileError::at("@useAuth does not accept arguments.", line));
                        }
                        let mut end = i + m.len();
                        found.push(SetupDeclaration { index: offset + i, text: "@useAuth()".into() });
                        if body.get(end) == Some(&b';') {
                            end += 1;
                        }
                        let blanked = php::blank_keep_crlf(&body[i..end]);
                        source = php::substr_replace(&source, &blanked, offset + i, end - i);
                        i = end;
                        can_regex = true;
                        statement_start = true;
                        continue;
                    }
                    if let Some(caps) = decl_re.captures_at(&body, i).filter(|c| c.get(0).unwrap().start() == i) {
                        let name = std::str::from_utf8(caps.get(1).unwrap().as_bytes()).unwrap();
                        if NAMES.contains(&name) {
                            let m0 = caps.get(0).unwrap();
                            let line = php::line_of(&source, offset + i);
                            if depth != 0 || !statement_start {
                                return Err(CompileError::at(
                                    format!("@{name} must be a top-level setup declaration."),
                                    line,
                                ));
                            }
                            if name == "import" {
                                return Err(CompileError::at(
                                    "Use @use (or @importView) inside <script setup>; use a plain `import` for JS modules. @import is supported outside.",
                                    line,
                                ));
                            }
                            let open = i + m0.len() - 1;
                            let mut end = declaration_end(&body, open, line)?;
                            let mut text = php::to_string(&body[i..end]);
                            if name == "importView" {
                                text = format!("@import{}", &text["@importView".len()..]);
                            }
                            found.push(SetupDeclaration { index: offset + i, text });
                            if body.get(end) == Some(&b';') {
                                end += 1;
                            }
                            let blanked = php::blank_keep_crlf(&body[i..end]);
                            source = php::substr_replace(&source, &blanked, offset + i, end - i);
                            i = end;
                            can_regex = true;
                            statement_start = true;
                            continue;
                        }
                    }
                }
                if b"([{".contains(&c) {
                    depth += 1;
                } else if b")]}".contains(&c) {
                    depth -= 1;
                }
                statement_start = c == b';' || (c == b'}' && depth == 0);
                advance_token(&body, &mut i, &mut can_regex);
            }
        }
        Ok((php::to_string(&source), found))
    }
}

fn replace_blank(s: &[u8], re: &regex::bytes::Regex) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut last = 0;
    for m in re.find_iter(s) {
        out.extend_from_slice(&s[last..m.start()]);
        out.extend(php::blank_keep_crlf(m.as_bytes()));
        last = m.end();
    }
    out.extend_from_slice(&s[last..]);
    out
}

fn declaration_end(body: &[u8], start: usize, line: usize) -> Result<usize, CompileError> {
    let mut stack: Vec<u8> = Vec::new();
    let mut can_regex = true;
    let mut i = start;
    while i < body.len() {
        if skip_literal(body, &mut i, &mut can_regex) {
            continue;
        }
        let c = body[i];
        if b"([{".contains(&c) {
            stack.push(c);
        } else if b")]}".contains(&c) {
            let expected = match c {
                b')' => b'(',
                b']' => b'[',
                _ => b'{',
            };
            if stack.pop() != Some(expected) {
                return Err(CompileError::at("Unbalanced setup declaration.", line));
            }
            if stack.is_empty() {
                return Ok(i + 1);
            }
        }
        advance_token(body, &mut i, &mut can_regex);
    }
    Err(CompileError::at("Unclosed setup declaration.", line))
}

/// Bỏ qua comment, chuỗi, template literal lồng nhau và regex literal.
pub(crate) fn skip_literal(s: &[u8], i: &mut usize, can_regex: &mut bool) -> bool {
    let n = s.len();
    let c = s[*i];
    let pair = php::substr(s, *i, 2);
    if pair == b"//" || pair == b"/*" {
        let needle: &[u8] = if pair == b"//" { b"\n" } else { b"*/" };
        *i = match php::find(s, needle, *i + 2) {
            None => n,
            Some(end) => end + if pair == b"//" { 0 } else { 2 },
        };
        return true;
    }
    if c == b'"' || c == b'\'' || c == b'`' {
        let quote = c;
        *i += 1;
        while *i < n {
            if s[*i] == b'\\' {
                *i += 2;
                continue;
            }
            if s[*i] == quote {
                *i += 1;
                break;
            }
            if quote == b'`' && php::substr(s, *i, 2) == b"${" {
                *i += 2;
                skip_interpolation(s, i);
                *i -= 1;
            }
            *i += 1;
        }
        *can_regex = false;
        return true;
    }
    if c == b'/' && *can_regex {
        let mut in_class = false;
        let mut j = *i + 1;
        while j < n && s[j] != b'\n' {
            if s[j] == b'\\' {
                j += 2;
                continue;
            }
            if s[j] == b'[' {
                in_class = true;
            } else if s[j] == b']' {
                in_class = false;
            } else if s[j] == b'/' && !in_class {
                *i = j + 1;
                while *i < n && s[*i].is_ascii_alphabetic() {
                    *i += 1;
                }
                *can_regex = false;
                return true;
            }
            j += 1;
        }
    }
    false
}

fn skip_interpolation(s: &[u8], i: &mut usize) {
    let mut depth = 1;
    let mut can_regex = true;
    while *i < s.len() {
        if skip_literal(s, i, &mut can_regex) {
            continue;
        }
        if s[*i] == b'{' {
            depth += 1;
        }
        if s[*i] == b'}' {
            depth -= 1;
            if depth == 0 {
                *i += 1;
                return;
            }
        }
        advance_token(s, i, &mut can_regex);
    }
}

pub(crate) fn advance_token(s: &[u8], i: &mut usize, can_regex: &mut bool) {
    let is_start = |b: u8| b.is_ascii_alphabetic() || b == b'_' || b == b'$';
    if is_start(s[*i]) {
        let mut j = *i + 1;
        while j < s.len() && (s[j].is_ascii_alphanumeric() || s[j] == b'_' || s[j] == b'$') {
            j += 1;
        }
        let word = &s[*i..j];
        *can_regex = [
            &b"return"[..], b"throw", b"case", b"delete", b"void", b"typeof", b"yield", b"await", b"in", b"of",
        ]
        .contains(&word);
        *i = j;
    } else {
        if !php::is_space(s[*i]) {
            *can_regex = b"=(:,[!&|?;{+-*%~<>".contains(&s[*i]);
        }
        *i += 1;
    }
}
