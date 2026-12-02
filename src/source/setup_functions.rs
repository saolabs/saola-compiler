//! Tên hàm khai báo ở cấp ngoài cùng của `<script setup>`. Port của `Source/SetupFunctions.php`; làm việc theo byte.

use crate::rx;
use crate::support::php;

#[derive(Default)]
pub struct SetupFunctions;

impl SetupFunctions {
    /// Tên hàm `function f` / `async function f` / `function* f` ở độ sâu `{}` bằng 0, đầu câu lệnh, theo thứ tự xuất hiện, không trùng.
    pub fn names(&self, source: &str) -> Vec<String> {
        let masked = mask_non_code(source.as_bytes());
        let re = rx!(r"(?-u)\b(?:async\s+)?function\s*\*?\s*([A-Za-z_$][\w$]*)\b");
        let (mut names, mut depth, mut cursor): (Vec<String>, i32, usize) = (Vec::new(), 0, 0);
        for caps in re.captures_iter(&masked) {
            let offset = caps.get(0).unwrap().start();
            while cursor < offset {
                match masked[cursor] {
                    b'{' => depth += 1,
                    b'}' => depth = (depth - 1).max(0),
                    _ => {}
                }
                cursor += 1;
            }
            if depth != 0 || !starts_statement(&masked, offset) {
                continue;
            }
            let name = php::to_string(caps.get(1).unwrap().as_bytes());
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }
}

fn starts_statement(s: &[u8], offset: usize) -> bool {
    let mut i = offset as isize - 1;
    let mut saw_newline = false;
    while i >= 0 && php::is_space(s[i as usize]) {
        if s[i as usize] == b'\n' || s[i as usize] == b'\r' {
            saw_newline = true;
        }
        i -= 1;
    }
    if i < 0 || s[i as usize] == b';' || s[i as usize] == b'}' {
        return true;
    }
    if !saw_newline || b"=([,.?:+-*/%&|!<>".contains(&s[i as usize]) {
        return false;
    }
    let end = i as usize + 1;
    while i >= 0 && (s[i as usize].is_ascii_alphanumeric() || s[i as usize] == b'_' || s[i as usize] == b'$') {
        i -= 1;
    }
    let previous = &s[(i + 1) as usize..end];
    !matches!(previous, b"default" | b"declare" | b"return" | b"throw" | b"yield" | b"await")
}

/// Làm trắng chú thích và literal, giữ nguyên offset và dấu xuống dòng.
fn mask_non_code(source: &[u8]) -> Vec<u8> {
    let mut masked = source.to_vec();
    let n = source.len();
    let mut can_regex = true;
    let mut i = 0usize;
    let blank = |m: &mut Vec<u8>, a: usize, b: usize| {
        for k in a..b {
            if m[k] != b'\n' && m[k] != b'\r' {
                m[k] = b' ';
            }
        }
    };
    let find = |from: usize, pat: &[u8]| -> Option<usize> { source[from.min(n)..].windows(pat.len()).position(|w| w == pat).map(|p| p + from) };
    while i < n {
        let start = i;
        let pair = php::substr(source, i, 2);
        if pair == b"//" || pair == b"/*" {
            let line = pair == b"//";
            i = match find(i + 2, if line { b"\n" } else { b"*/" }) {
                None => n,
                Some(e) => e + if line { 0 } else { 2 },
            };
            blank(&mut masked, start, i);
            continue;
        }
        let c = source[i];
        if matches!(c, b'\'' | b'"' | b'`') {
            i += 1;
            while i < n {
                if source[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if source[i] == c {
                    i += 1;
                    break;
                }
                i += 1;
            }
            let end = i.min(n);
            blank(&mut masked, start, end);
            can_regex = false;
            continue;
        }
        if c == b'/' && can_regex {
            let (mut in_class, mut closed) = (false, false);
            i += 1;
            while i < n && source[i] != b'\n' {
                match source[i] {
                    b'\\' => {
                        i += 2;
                        continue;
                    }
                    b'[' => in_class = true,
                    b']' => in_class = false,
                    b'/' if !in_class => {
                        i += 1;
                        while i < n && source[i].is_ascii_alphabetic() {
                            i += 1;
                        }
                        closed = true;
                        break;
                    }
                    _ => {}
                }
                i += 1;
            }
            if closed {
                blank(&mut masked, start, i);
                can_regex = false;
                continue;
            }
            i = start;
        }
        if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
            let mut j = i;
            while j < n && (source[j].is_ascii_alphanumeric() || source[j] == b'_' || source[j] == b'$') {
                j += 1;
            }
            can_regex = matches!(&source[i..j], b"return" | b"throw" | b"case" | b"delete" | b"void" | b"typeof" | b"yield" | b"await" | b"in" | b"of");
            i = j;
            continue;
        }
        if !php::is_space(c) {
            can_regex = b"=(:,[!&|?;{+-*%~<>".contains(&c);
        }
        i += 1;
    }
    masked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<String> {
        SetupFunctions.names(s)
    }

    #[test]
    fn top_level_declarations_only() {
        assert_eq!(names("function a() {}\nasync function b(x) { function inner() {} }\nconst c = function d() {}"), ["a", "b"]);
    }

    #[test]
    fn strings_comments_and_regex_are_ignored() {
        assert_eq!(names("const s = 'function x() {}'; // function y() {}\n/* function z() {} */\nfunction real() {}"), ["real"]);
        assert_eq!(names("const r = /function q\\(/;\nfunction w() {}"), ["w"]);
    }

    #[test]
    fn expression_position_is_not_a_declaration() {
        assert_eq!(names("export default function () {}\nreturn function f() {}"), Vec::<String>::new());
        assert_eq!(names("let g = (\n function h() {}\n)"), Vec::<String>::new());
    }

    #[test]
    fn duplicates_collapse_and_generators_work() {
        assert_eq!(names("function a() {}\nfunction a() {}\nfunction* g() {}"), ["a", "g"]);
    }
}
