//! Parser template theo DÒNG, tái hiện cách `Ast/Parser.php` xử lý khoảng trắng, nhưng đọc thẳng cú pháp
//! nguồn (biểu thức đi qua parser IR, không qua dạng PHP).

use super::ast::*;
use crate::expr::{parse_expr, parse_handler, Expr, ParseError};
use crate::rx;
use crate::support::{extract_parens_at, php};

#[derive(Debug, Clone, PartialEq)]
pub enum ViewError {
    /// Tính năng chưa hỗ trợ ở lát cắt này (tên tính năng + ngữ cảnh).
    Unsupported(String),
    Expr { source: String, error: ParseError },
    Structure(String),
}

impl std::fmt::Display for ViewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(s) => write!(f, "chưa hỗ trợ: {s}"),
            Self::Expr { source, error } => write!(f, "biểu thức `{source}`: {error}"),
            Self::Structure(s) => write!(f, "cấu trúc: {s}"),
        }
    }
}
impl std::error::Error for ViewError {}

type R<T> = Result<T, ViewError>;

const VOID_ELEMENTS: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

enum Frame {
    Root(Vec<Node>),
    Elem { tag: String, void: bool, attrs: Attrs, children: Vec<Node> },
    If(Vec<(Option<Expr>, Vec<Node>)>),
}

struct P {
    stack: Vec<Frame>,
}

pub fn parse_view(template: &str) -> R<View> {
    let mut p = P { stack: vec![Frame::Root(Vec::new())] };
    // Phần rìa (dòng trống đầu/cuối do cắt @states, <template>) không thuộc nội dung.
    let template = template.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r'));
    for line in template.split('\n') {
        let stripped = line.trim_matches(|c: char| c.is_whitespace());
        let indent_len = line.len() - line.trim_start().len();
        let indent = &line[..indent_len];
        if stripped.is_empty() {
            p.add_text(&format!("{line}\n"));
            continue;
        }
        if stripped.starts_with("{{--") && stripped.ends_with("--}}") {
            p.add_text(&format!("{indent}\n"));
            continue;
        }
        if stripped.starts_with('@') {
            if rx!(r"(?-u)(?i)\A@key\b").is_match(stripped.as_bytes()) {
                return Err(ViewError::Unsupported("@key".into()));
            }
            // thụt lề TRƯỚC khi chạy directive: directive đóng pop stack nên thụt lề vào cha còn mở.
            p.add_text(indent);
            p.directive(stripped)?;
            continue;
        }
        if stripped.contains("{{--") && !stripped.contains("--}}") {
            return Err(ViewError::Unsupported("comment {{-- --}} nhiều dòng".into()));
        }
        p.content_line(line)?;
        p.add_text("\n");
    }
    // đóng các phần tử còn mở (HTML lỏng lẻo)
    while p.stack.len() > 1 {
        match p.stack.last() {
            Some(Frame::If(_)) => return Err(ViewError::Structure("@if chưa có @endif".into())),
            _ => p.pop_frame(),
        }
    }
    match p.stack.pop() {
        Some(Frame::Root(children)) => Ok(View { children }),
        _ => unreachable!(),
    }
}

impl P {
    fn push_node(&mut self, node: Node) {
        match self.stack.last_mut().expect("có Root") {
            Frame::Root(c) => c.push(node),
            Frame::Elem { children, .. } => children.push(node),
            Frame::If(branches) => branches.last_mut().expect("có nhánh").1.push(node),
        }
    }

    fn add_text(&mut self, text: &str) {
        if !text.is_empty() {
            self.push_node(Node::Text(text.to_string()));
        }
    }

    /// Đóng khung trên cùng (phần tử) và gắn vào cha.
    fn pop_frame(&mut self) {
        match self.stack.pop() {
            Some(Frame::Elem { tag, void, attrs, children }) => {
                self.push_node(Node::Element(Element { tag, void, classes: attrs.classes, events: attrs.events, preserve: attrs.preserve, inline: attrs.inline, children }));
            }
            Some(Frame::If(branches)) => self.push_node(Node::If(IfBlock { branches })),
            Some(Frame::Root(c)) => self.stack.push(Frame::Root(c)),
            None => {}
        }
    }

    fn directive(&mut self, line: &str) -> R<()> {
        let b = line.as_bytes();
        let arg = |name: &str| -> R<String> {
            let rest = &line[name.len()..];
            let open = rest.find('(').ok_or_else(|| ViewError::Structure(format!("{name} thiếu ngoặc")))?;
            if !rest[..open].trim().is_empty() {
                return Err(ViewError::Unsupported(format!("directive `{line}`")));
            }
            let (inner, end) = extract_parens_at(rest, open);
            let inner = inner.ok_or_else(|| ViewError::Structure(format!("{name} chưa đóng ngoặc")))?;
            if !rest[end..].trim().is_empty() {
                return Err(ViewError::Unsupported(format!("nội dung sau {name}(…): `{line}`")));
            }
            Ok(inner)
        };
        let cond = |src: String| -> R<Expr> {
            parse_expr(php::trim(&src)).map_err(|error| ViewError::Expr { source: src.clone(), error })
        };
        if rx!(r"(?-u)\A@if\s*\(").is_match(b) {
            let c = cond(arg("@if")?)?;
            self.stack.push(Frame::If(vec![(Some(c), Vec::new())]));
        } else if rx!(r"(?-u)\A@elseif\s*\(").is_match(b) {
            let c = cond(arg("@elseif")?)?;
            match self.stack.last_mut() {
                Some(Frame::If(br)) => br.push((Some(c), Vec::new())),
                _ => return Err(ViewError::Structure("@elseif ngoài @if".into())),
            }
        } else if rx!(r"(?-u)\A@else\s*\z").is_match(b) {
            match self.stack.last_mut() {
                Some(Frame::If(br)) => br.push((None, Vec::new())),
                _ => return Err(ViewError::Structure("@else ngoài @if".into())),
            }
        } else if rx!(r"(?-u)\A@endif\s*\z").is_match(b) {
            // đóng các phần tử mở dở trong nhánh, rồi chính khối if
            while !matches!(self.stack.last(), Some(Frame::If(_)) | None) {
                if self.stack.len() <= 1 {
                    return Err(ViewError::Structure("@endif ngoài @if".into()));
                }
                self.pop_frame();
            }
            if !matches!(self.stack.last(), Some(Frame::If(_))) {
                return Err(ViewError::Structure("@endif ngoài @if".into()));
            }
            self.pop_frame();
        } else {
            return Err(ViewError::Unsupported(format!("directive `{}`", line.split(|c: char| c == '(' || c.is_whitespace()).next().unwrap_or(line))));
        }
        Ok(())
    }

    fn content_line(&mut self, line: &str) -> R<()> {
        let bytes = line.as_bytes();
        let mut pos = 0;
        while pos < bytes.len() {
            let rest = &line[pos..];
            if rest.starts_with("<!--") {
                match rest[4..].find("-->") {
                    Some(e) => pos += 4 + e + 3,
                    None => break,
                }
                continue;
            }
            if rest.starts_with("<!") {
                match rest[2..].find('>') {
                    Some(e) => pos += 2 + e + 1,
                    None => break,
                }
                continue;
            }
            if let Some(m) = rx!(r"(?-u)\A</\s*([a-zA-Z][\w-]*)\s*>").captures(rest.as_bytes()) {
                let tag = normalize_tag(&php::to_string(m.get(1).unwrap().as_bytes()))?;
                self.close_tag(&tag);
                pos += m.get(0).unwrap().len();
                continue;
            }
            if let Some(m) = rx!(r"(?-u)\A<([a-zA-Z][\w-]*)").captures(rest.as_bytes()) {
                let tag = normalize_tag(&php::to_string(m.get(1).unwrap().as_bytes()))?;
                pos += m.get(0).unwrap().len();
                let (attrs, end, self_closing) = scan_tag_end(line, pos);
                pos = end;
                let void = VOID_ELEMENTS.contains(&tag.as_str()) || self_closing;
                let attrs = parse_attrs(&attrs, &tag)?;
                if matches!(tag.as_str(), "textarea" | "title" | "pre" | "code" | "script" | "style") {
                    return Err(ViewError::Unsupported(format!("<{tag}> (nội dung rawtext/RCDATA)")));
                }
                if void {
                    self.push_node(Node::Element(Element { tag, void: true, classes: attrs.classes, events: attrs.events, preserve: attrs.preserve, inline: attrs.inline, children: vec![] }));
                } else {
                    self.stack.push(Frame::Elem { tag, void: false, attrs, children: vec![] });
                }
                continue;
            }
            let next_tag = rest.find('<').unwrap_or(rest.len());
            if next_tag == 0 {
                pos += 1; // `<` lẻ: PHP bỏ qua
                continue;
            }
            self.inline(&rest[..next_tag])?;
            pos += next_tag;
        }
        Ok(())
    }

    /// Đóng phần tử `tag` gần nhất (đóng luôn các phần tử mở dở nằm trên nó). Không có thì bỏ qua như PHP.
    fn close_tag(&mut self, tag: &str) {
        let found = self.stack.iter().rposition(|f| matches!(f, Frame::Elem { tag: t, .. } if t == tag));
        // không đóng xuyên qua khối @if đang mở
        let blocked = found.is_some_and(|i| self.stack[i..].iter().any(|f| matches!(f, Frame::If(_))));
        if let (Some(i), false) = (found, blocked) {
            while self.stack.len() > i {
                self.pop_frame();
            }
        }
    }

    /// Nội dung giữa các thẻ: văn bản, `{{ expr }}`, `{!! expr !!}`, comment.
    fn inline(&mut self, content: &str) -> R<()> {
        let mut buf = String::new();
        let mut pos = 0;
        let bytes = content.as_bytes();
        let echo = rx!(r"(?-u)\A\{\{\s*((?s:.)*?)\s*\}\}");
        let raw = rx!(r"(?-u)\A\{!!\s*((?s:.)*?)\s*!!\}");
        while pos < content.len() {
            let rest = &content[pos..];
            if rest.starts_with("{{--") {
                // Comment giữa dòng bị bóc TRƯỚC khi parse: văn bản hai bên gộp thành một nút (đối chiếu PHP).
                if let Some(e) = rest.find("--}}") {
                    pos += e + 4;
                    continue;
                }
            }
            if rest.starts_with("{!!") {
                if let Some(m) = raw.captures(rest.as_bytes()) {
                    self.flush(&mut buf);
                    self.echo(&php::to_string(m.get(1).unwrap().as_bytes()), false)?;
                    pos += m.get(0).unwrap().len();
                    continue;
                }
            }
            if rest.starts_with("{{") {
                if let Some(m) = echo.captures(rest.as_bytes()) {
                    self.flush(&mut buf);
                    self.echo(&php::to_string(m.get(1).unwrap().as_bytes()), true)?;
                    pos += m.get(0).unwrap().len();
                    continue;
                }
            }
            if rx!(r"(?-u)\A@(lang|choice|children|if)\b").is_match(rest.as_bytes()) {
                return Err(ViewError::Unsupported("directive nội dòng (@lang/@choice/@children/@if)".into()));
            }
            let c = rest.chars().next().unwrap();
            buf.push(c);
            pos += c.len_utf8();
            let _ = bytes;
        }
        self.flush(&mut buf);
        Ok(())
    }

    fn flush(&mut self, buf: &mut String) {
        if !buf.is_empty() {
            let t = std::mem::take(buf);
            self.push_node(Node::Text(t));
        }
    }

    fn echo(&mut self, src: &str, escaped: bool) -> R<()> {
        let expr = parse_expr(src).map_err(|error| ViewError::Expr { source: src.to_string(), error })?;
        self.push_node(Node::Echo { expr, escaped });
        Ok(())
    }
}

/// Thẻ hoa/thường: chữ thường như HTML; thẻ có chữ hoa (component, SVG) chưa hỗ trợ.
fn normalize_tag(raw: &str) -> R<String> {
    if raw.chars().any(|c| c.is_ascii_uppercase()) {
        return Err(ViewError::Unsupported(format!("thẻ `{raw}` (component hoặc SVG)")));
    }
    if raw.contains(':') || raw.contains('-') {
        return Err(ViewError::Unsupported(format!("thẻ `{raw}` (custom element)")));
    }
    Ok(raw.to_string())
}

/// Từ ngay sau tên thẻ tới `>`: bỏ qua `>` trong nháy và trong ngoặc (`@click(a > b)`).
/// Trả `(chuỗi thuộc tính, vị trí sau '>', tự đóng)`.
fn scan_tag_end(line: &str, start: usize) -> (String, usize, bool) {
    let b = line.as_bytes();
    let (mut i, mut quote, mut depth) = (start, 0u8, 0i32);
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'(' || c == b'[' || c == b'{' {
            depth += 1;
        } else if c == b')' || c == b']' || c == b'}' {
            depth -= 1;
        } else if c == b'>' && depth <= 0 {
            let attrs = &line[start..i];
            let self_closing = attrs.trim_end().ends_with('/');
            let attrs = if self_closing { attrs.trim_end().trim_end_matches('/') } else { attrs };
            return (attrs.to_string(), i + 1, self_closing);
        }
        i += 1;
    }
    (line[start..].to_string(), b.len(), false)
}

/// Thuộc tính của lát cắt đầu: `class="a b"` tĩnh và `@sự_kiện(biểu thức)`. Còn lại: `Unsupported`.
struct Attrs {
    classes: Vec<String>,
    events: Vec<EventBinding>,
    preserve: bool,
    inline: bool,
}

fn parse_attrs(attrs: &str, tag: &str) -> R<Attrs> {
    let (mut classes, mut events) = (Vec::new(), Vec::new());
    let (mut preserve, mut inline) = (false, false);
    let b = attrs.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // @event(…)
        if b[i] == b'@' {
            let name_end = attrs[i + 1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map_or(attrs.len(), |e| i + 1 + e);
            let name = &attrs[i + 1..name_end];
            if name.is_empty() || !attrs[name_end..].starts_with('(') {
                return Err(ViewError::Unsupported(format!("thuộc tính `{}` trên <{tag}>", &attrs[i..])));
            }
            let (inner, end) = extract_parens_at(attrs, name_end);
            let inner = inner.ok_or_else(|| ViewError::Structure(format!("@{name}( chưa đóng")))?;
            if !matches!(name, "click" | "dblclick" | "change" | "input" | "submit" | "keyup" | "keydown" | "focus" | "blur") {
                return Err(ViewError::Unsupported(format!("directive thuộc tính `@{name}` trên <{tag}>")));
            }
            let handler = parse_handler(&inner).map_err(|error| ViewError::Expr { source: inner.clone(), error })?;
            events.push(EventBinding { name: name.to_string(), handler });
            i = end;
            continue;
        }
        // `#preserve` / `#inline`: chỉ dẫn cho bộ chuẩn hoá khoảng trắng, không sinh ra thuộc tính
        if b[i] == b'#' {
            let end = attrs[i..].find(|c: char| c.is_whitespace()).map_or(attrs.len(), |e| i + e);
            match &attrs[i..end] {
                "#preserve" => preserve = true,
                "#inline" => inline = true,
                other => return Err(ViewError::Unsupported(format!("directive thuộc tính `{other}` trên <{tag}>"))),
            }
            i = end;
            continue;
        }
        // name="value"
        let name_end = attrs[i..].find(|c: char| c == '=' || c.is_whitespace()).map_or(attrs.len(), |e| i + e);
        let name = &attrs[i..name_end];
        let rest = attrs[name_end..].trim_start();
        let (value, after) = if let Some(r) = rest.strip_prefix('=') {
            let r = r.trim_start();
            match r.chars().next() {
                Some(q @ ('"' | '\'')) => match r[1..].find(q) {
                    Some(e) => (Some(r[1..1 + e].to_string()), attrs.len() - r.len() + 1 + e + 1),
                    None => return Err(ViewError::Structure("thuộc tính chưa đóng nháy".into())),
                },
                _ => return Err(ViewError::Unsupported(format!("thuộc tính `{name}` không có nháy"))),
            }
        } else {
            (None, name_end)
        };
        if name == "class" {
            let v = value.ok_or_else(|| ViewError::Unsupported("class không giá trị".into()))?;
            if v.contains("{{") || v.contains('@') {
                return Err(ViewError::Unsupported("class có nội suy".into()));
            }
            classes.extend(v.split_whitespace().map(str::to_string));
        } else {
            return Err(ViewError::Unsupported(format!("thuộc tính `{name}` trên <{tag}>")));
        }
        i = after;
    }
    Ok(Attrs { classes, events, preserve, inline })
}
