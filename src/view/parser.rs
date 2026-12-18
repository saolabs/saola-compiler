//! Parser template theo DÒNG, tái hiện cách `Ast/Parser.php` xử lý khoảng trắng, nhưng đọc thẳng cú pháp
//! nguồn (biểu thức đi qua parser IR, không qua dạng PHP).

use super::ast::*;
use crate::expr::{parse_expr, parse_foreach_head, parse_handler_items, Expr, ObjectEntry, ObjectKey, ParseError, TemplatePart};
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

/// Dòng mới ngay trước `@endImportInclude`/`@endfill` là dòng `imports.rs` chèn khi đổi `<Tag>…</Tag>`, không phải nội dung:
/// giữ lại thì `<Em>nghiêng</Em>.` ra `<em>nghiêng </em>.` (thừa dấu cách trước dấu chấm).
/// Áp cho component thư viện và `#slot`; component dự án vẫn giữ như PHP.
fn drop_closing_break(children: &mut Vec<Node>) {
    if let Some(Node::Text(t)) = children.last_mut() {
        if let Some(rest) = t.strip_suffix('\n') {
            *t = rest.to_string();
            if t.is_empty() {
                children.pop();
            }
        }
    }
}

pub(crate) const VOID_ELEMENTS: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

enum Frame {
    Root(Vec<Node>),
    Elem { tag: String, void: bool, attrs: Attrs, children: Vec<Node> },
    If(Vec<(Option<Expr>, Vec<Node>)>),
    /// `@switch(biểu_thức)`: các nhánh `@case`/`@default`; chữ trước `@case` đầu tiên bị bỏ
    Switch(Expr, Vec<(Option<Expr>, Vec<Node>)>),
    Foreach { source: Expr, item: String, key: Option<Expr>, children: Vec<Node>, count: Option<CountLoop> },
    Block { name: String, children: Vec<Node>, src: String },
    LongSection { name: String, children: Vec<Node>, src: String },
    /// `@importInclude(…) … @endImportInclude`: thẻ component có nội dung
    Include(Include, Vec<Node>),
    /// `@fill('tên') … @endfill`: nội dung slot có tên, con trực tiếp của `Include`
    Fill(String, Vec<Node>),
}

struct P {
    /// lỗi phát hiện lúc đóng khung (hàm đóng không trả `Result`), báo ngay sau dòng hiện tại
    pending: Option<ViewError>,
    extends: Option<Extends>,
    /// đang đóng `@block` viết cùng dòng với nội dung (`@endblock` không đứng đầu dòng)
    inline_close: bool,
    /// dòng nguồn của `@block(…)`/`@section(…)` đang xử lý có `@endblock` ngay trên dòng đó (đã bị tách): khối mới mở mang dấu `\u{1}` trong `src`
    opener_flag: bool,
    stack: Vec<Frame>,
    /// dòng hiện tại đã được thêm xuống dòng (vào TRONG vòng lặp `#foreach` vừa đóng ở cuối dòng)
    newline_done: bool,
    /// khung `If` trên cùng đang chờ nhánh `#elseif`/`#else` ở phần tử kế tiếp (đã chắc chắn nhờ nhìn trước)
    chain_open: bool,
    /// dòng không-trống kế tiếp bắt đầu bằng thẻ mang `#elseif`/`#else`
    peek_cont: bool,
    /// đã gặp `@children` (tối đa một)
    children_seen: bool,
}

/// `@verbatim … @endverbatim` là văn bản nguyên văn. PHP thay bằng dấu `__VERBATIM_BLOCK_n__` ngay từ đầu rồi đặt lại nội dung vào đầu ra JS;
/// nó chỉ ra JS hợp lệ khi dấu là TOÀN BỘ một nút chữ (`'__VERBATIM_BLOCK_n__'`). Chỗ khác (lẫn chữ, thụt lề, trong thuộc tính) → bị từ chối.
pub fn parse_view(template: &str) -> R<View> {
    let mut view = parse_view_all(template)?;
    if super::uilib::in_library_view() {
        // `<em>@children</em>` + dòng mới cuối tệp: `<Em>x</Em>.` ra `x .` trên web
        drop_closing_break(&mut view.children);
    }
    Ok(view)
}

fn parse_view_all(template: &str) -> R<View> {
    // `@hasSlot('tên')` trong biểu thức = dữ liệu ngầm của slot đó (rỗng khi nơi dùng không truyền)
    let has_slot = rx!(r#"(?-u)@hasSlot\s*\(\s*(?:'(\w+)'|"(\w+)")\s*\)"#);
    let replaced;
    let template = if has_slot.is_match(template.as_bytes()) {
        replaced = php::to_string(&has_slot.replace_all(template.as_bytes(), |c: &regex::bytes::Captures| slot_var(&php::to_string(c.get(1).or_else(|| c.get(2)).unwrap().as_bytes())).into_bytes()));
        replaced.as_str()
    } else {
        template
    };
    let re = rx!(r"(?-u)(?i)@verbatim(?s:.)*?@endverbatim");
    if !re.is_match(template.as_bytes()) {
        return parse_view_inner(template);
    }
    let mut blocks: Vec<String> = Vec::new();
    let mut protected = String::with_capacity(template.len());
    let mut last = 0;
    for m in re.find_iter(template.as_bytes()) {
        protected.push_str(&template[last..m.start()]);
        let whole = &template[m.start()..m.end()];
        blocks.push(whole["@verbatim".len()..whole.len() - "@endverbatim".len()].to_string());
        protected.push_str(&format!("__VERBATIM_BLOCK_{}__", blocks.len() - 1));
        last = m.end();
    }
    protected.push_str(&template[last..]);
    let mut view = parse_view_inner(&protected)?;
    let mut restored = 0;
    fn walk(nodes: &mut [Node], blocks: &[String], restored: &mut usize) {
        for n in nodes {
            match n {
                Node::Text(t) => {
                    if let Some(i) = t.strip_prefix("__VERBATIM_BLOCK_").and_then(|r| r.strip_suffix("__")).and_then(|i| i.parse::<usize>().ok()).filter(|i| *i < blocks.len()) {
                        *t = blocks[i].clone();
                        *restored += 1;
                    }
                }
                Node::Element(e) => walk(&mut e.children, blocks, restored),
                Node::If(b) => b.branches.iter_mut().for_each(|(_, c)| walk(c, blocks, restored)),
                Node::Foreach(f) => walk(&mut f.children, blocks, restored),
                Node::Include(i) => walk(&mut i.children, blocks, restored),
                Node::Block { children, .. } | Node::LongSection { children, .. } | Node::Fill { children, .. } => walk(children, blocks, restored),
                _ => {}
            }
        }
    }
    walk(&mut view.children, &blocks, &mut restored);
    if restored != blocks.len() {
        return Err(ViewError::Unsupported("@verbatim không chiếm trọn một nút chữ (PHP: dấu giữ chỗ lọt vào đầu ra JS)".into()));
    }
    Ok(view)
}

fn parse_view_inner(template: &str) -> R<View> {
    let mut p = P { pending: None, extends: None, inline_close: false, opener_flag: false, stack: vec![Frame::Root(Vec::new())], newline_done: false, chain_open: false, peek_cont: false, children_seen: false };
    // Phần rìa (dòng trống đầu/cuối do cắt @states, <template>) không thuộc nội dung.
    // mặt chữ Jinja: hạ về dòng directive, đồng thời bật phương ngữ biểu thức Jinja cho cả lần parse này
    let lowered = super::jinja::lower(template)?;
    let _dialect = crate::expr::jinja_dialect(lowered.is_some());
    // PHP cắt rìa trước, gỡ `@pageStart/@pageEnd` sau: khoảng trắng đứng trước/sau chúng còn lại trong cây.
    let stripped = strip_multiline_comments(lowered.as_deref().unwrap_or(template));
    let edge = stripped.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r'));
    let joined = split_inline_directives(&join_multiline_open_tags(&remove_page_directives(&join_multiline_directives(edge))));
    let template = joined.as_str();
    let all_lines: Vec<&str> = template.split('\n').collect();
    for (idx, line) in all_lines.iter().copied().enumerate() {
        p.peek_cont = all_lines[idx + 1..].iter().find(|l| !l.trim().is_empty()).is_some_and(|l| starts_chain_branch(l.trim_start()));
        if let Some(ws) = line.strip_suffix('\u{2}') {
            p.add_text(ws);
            continue;
        }
        let flagged = line.contains('\u{1}');
        let cleaned: String;
        let line = if flagged {
            cleaned = line.replace('\u{1}', "");
            cleaned.as_str()
        } else {
            line
        };
        if let Some(Frame::Block { src, .. } | Frame::LongSection { src, .. }) = p.stack.get_mut(1) {
            src.push_str(line);
            if flagged {
                src.push('\u{1}');
            }
            src.push('\n');
        }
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
            // `@key` là metadata biên dịch: dòng này bị xoá hẳn khỏi đầu ra (không thụt lề, không xuống dòng)
            if rx!(r"(?-u)(?i)\A@key\b").is_match(stripped.as_bytes()) {
                p.key(stripped)?;
                continue;
            }
            // thụt lề TRƯỚC khi chạy directive: directive đóng pop stack nên thụt lề vào cha còn mở.
            p.add_text(indent);
            p.opener_flag = flagged;
            let r = p.directive(stripped);
            p.opener_flag = false;
            r?;
            continue;
        }
        if stripped.contains("{{--") && !stripped.contains("--}}") {
            return Err(ViewError::Unsupported("comment {{-- --}} nhiều dòng".into()));
        }
        p.newline_done = false;
        p.content_line(line)?;
        if !p.newline_done {
            p.add_text("\n");
        }
        if let Some(e) = p.pending.take() {
            return Err(e);
        }
    }
    // đóng các phần tử còn mở (HTML lỏng lẻo)
    while p.stack.len() > 1 {
        match p.stack.last() {
            Some(Frame::If(_)) => return Err(ViewError::Structure("@if chưa có @endif".into())),
            Some(Frame::Switch(..)) => return Err(ViewError::Structure("@switch chưa có @endswitch".into())),
            Some(Frame::Foreach { .. }) => return Err(ViewError::Structure("@foreach chưa có @endforeach".into())),
            Some(Frame::Block { .. }) => return Err(ViewError::Structure("@block chưa có @endblock".into())),
            Some(Frame::Include(..)) => return Err(ViewError::Structure("thẻ component chưa đóng".into())),
            Some(Frame::Fill(..)) => return Err(ViewError::Structure("#slot chưa đóng".into())),
            Some(Frame::LongSection { .. }) => return Err(ViewError::Structure("@section chưa có @endsection".into())),
            _ => p.pop_frame(),
        }
    }
    if let Some(e) = p.pending.take() {
        return Err(e);
    }
    match p.stack.pop() {
        Some(Frame::Root(children)) => Ok(View { children, extends: p.extends }),
        _ => unreachable!(),
    }
}

impl P {
    fn push_node(&mut self, node: Node) {
        match self.stack.last_mut().expect("có Root") {
            Frame::Root(c) => c.push(node),
            Frame::Elem { children, .. } => children.push(node),
            Frame::If(branches) => branches.last_mut().expect("có nhánh").1.push(node),
            Frame::Switch(_, branches) => {
                if let Some(last) = branches.last_mut() {
                    last.1.push(node)
                }
            }
            Frame::Foreach { children, .. } | Frame::Block { children, .. } | Frame::LongSection { children, .. } | Frame::Include(_, children) | Frame::Fill(_, children) => children.push(node),
        }
    }

    /// Con của thẻ `#switch`: phần trước `#case` đầu tiên ở NGOÀI khối, rồi mỗi thẻ `#case`/`#default` mở một nhánh, nút đứng sau thuộc nhánh đó.
    fn split_cases(&mut self, subject: Expr, children: Vec<Node>) -> Vec<Node> {
        let (mut head, mut branches): (Vec<Node>, Vec<(Option<Expr>, Vec<Node>)>) = (Vec::new(), Vec::new());
        for n in children {
            match n {
                // thụt lề (chữ chỉ có dấu cách/tab) giữa các nhánh bị bỏ, như PHP: chỉ một nhánh hiện nên khoảng trắng ấy vô nghĩa
                Node::Text(t) if !t.is_empty() && t.bytes().all(|c| c == b' ' || c == b'\t') => {}
                Node::CaseMark(c) => branches.push((c, Vec::new())),
                other => match branches.last_mut() {
                    Some(b) => b.1.push(other),
                    None => head.push(other),
                },
            }
        }
        if branches.is_empty() {
            self.pending.get_or_insert(ViewError::Structure("`#switch` không có thẻ con `#case`/`#default`".into()));
            return head;
        }
        head.push(Node::If(IfBlock { switch: Some(subject), branches }));
        head
    }

    fn add_text(&mut self, text: &str) {
        if !text.is_empty() {
            self.push_node(Node::Text(text.to_string()));
        }
    }

    /// Đóng khung trên cùng (phần tử) và gắn vào cha.
    fn pop_frame(&mut self) {
        self.pop_frame_with(false, false);
    }

    /// `end_of_line`: phần tử đóng ở CUỐI dòng. Với `#foreach` trên thẻ, PHP đặt `@endforeach` sau thẻ đóng rồi tách dòng,
    /// nên xuống dòng của dòng đó nằm TRONG vòng lặp (thụt lề đầu dòng nằm NGOÀI).
    fn pop_frame_with(&mut self, end_of_line: bool, cont: bool) {
        match self.stack.pop() {
            Some(Frame::Elem { tag, void, attrs, children }) => {
                let (n, chain) = (wrapper_count(&attrs), chainable(&attrs));
                // `<textarea>`: nội dung là chữ + `{{ }}` (RCDATA), không phải cây con
                let (children, content) = if tag == "textarea" { match textarea_content(children) {
                    Some(c) => (Vec::new(), Some(c)),
                    None => {
                        self.pending.get_or_insert(ViewError::Unsupported("<textarea> chứa phần tử/khối con (RCDATA: PHP coi là chữ)".into()));
                        (Vec::new(), Some(Vec::new()))
                    }
                } } else { (children, None) };
                // `<textarea @bind(x)>` rỗng (hoặc chỉ khoảng trắng) lấy nội dung ban đầu từ state `x`, như `{{ x }}` (PHP tự thêm)
                let content = match (&attrs.bind, content) {
                    (Some(k), Some(c)) if c.iter().all(|p| matches!(p, Content::Text(t) if php::trim(t).is_empty())) => Some(vec![Content::Echo { expr: Expr::Ident(k.clone()), escaped: true }]),
                    (_, c) => c,
                };
                let (switch, case) = (attrs.switch.clone(), attrs.case.clone());
                let children = match switch {
                    Some(subject) => self.split_cases(subject, children),
                    None => children,
                };
                if let Some(c) = case {
                    self.push_node(Node::CaseMark(c));
                }
                self.push_node(Node::Element(Element { tag, void, classes: attrs.classes, dynamic_classes: attrs.dynamic_classes, class_items: attrs.class_items, attrs: attrs.attrs, props: attrs.props, events: attrs.events, bind: attrs.bind, transition: attrs.transition, preserve: attrs.preserve, inline: attrs.inline, children, content }));
                self.close_wrappers(n, chain, end_of_line, cont);
            }
            Some(Frame::If(branches)) => self.push_node(Node::If(IfBlock { switch: None, branches })),
            Some(Frame::Switch(expr, branches)) => self.push_node(Node::If(IfBlock { switch: Some(expr), branches })),
            Some(Frame::Include(mut inc, mut children)) => {
                // chỉ component thư viện: component dự án giữ đúng đầu ra của compiler PHP (cổng view-render)
                if matches!(&inc.path, Expr::Str(p) if super::uilib::by_view(p).is_some()) {
                    drop_closing_break(&mut children);
                }
                inc.children = children;
                self.push_node(Node::Include(inc))
            }
            Some(Frame::Fill(name, mut children)) => {
                drop_closing_break(&mut children);
                self.push_node(Node::Fill { name, children })
            }
            Some(Frame::Foreach { source, item, key, children, count }) => self.push_node(Node::Foreach(Foreach { source, item, key, children, count })),
            Some(Frame::Block { name, children, src }) => {
                let registered = !self.inline_close && legacy_registers(&src);
                self.push_node(Node::Block { name, children, src, registered })
            }
            Some(Frame::LongSection { name, children, src }) => {
                let registered = legacy_registers(&src);
                self.push_node(Node::LongSection { name, children, src, registered })
            }
            Some(Frame::Root(c)) => self.stack.push(Frame::Root(c)),
            None => {}
        }
    }

    /// Đóng các khung bọc (`#foreach`/`#if`) của một phần tử vừa xong. PHP đặt `@endforeach`/`@endif` sau thẻ đóng rồi tách dòng nên
    /// xuống dòng của dòng đó nằm TRONG khung trong cùng. Nếu nhánh `#if`/`#elseif` còn tiếp (`cont`) thì giữ khung `If` mở cho nhánh kế.
    fn close_wrappers(&mut self, n: usize, chainable: bool, end_of_line: bool, cont: bool) {
        if n == 0 {
            return;
        }
        // Ends mid-line (`<b #if>…</b><i #else>…</i>.`): no line break to carry, or a space shows before the next inline text.
        if end_of_line {
            self.add_text("\n");
        }
        self.newline_done = end_of_line;
        for k in 0..n {
            if chainable && cont && k == n - 1 {
                self.chain_open = true;
                return;
            }
            self.pop_frame();
        }
    }

    /// Phần tử kế tiếp trên dòng có phải nhánh tiếp theo của chuỗi `#if` không (`rest` = phần dòng còn lại sau thẻ đóng).
    fn chain_continues(&self, rest: &str) -> R<bool> {
        if rest.is_empty() {
            return Ok(self.peek_cont);
        }
        if starts_chain_branch(rest) {
            return Ok(true);
        }
        if starts_chain_branch(rest.trim_start()) {
            return Err(ViewError::Unsupported("khoảng trắng giữa hai nhánh `#if`/`#else` trên cùng dòng".into()));
        }
        Ok(false)
    }

    fn directive(&mut self, line: &str) -> R<()> {
        let b = line.as_bytes();
        if rx!(r"(?-u)\A@(?:extends|block|endblock|endBlock|section|endsection)\b").is_match(b) {
            return self.layout_directive(line);
        }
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
        } else if rx!(r"(?-u)\A@switch\s*\(").is_match(b) {
            let c = cond(arg("@switch")?)?;
            self.stack.push(Frame::Switch(c, Vec::new()));
        } else if rx!(r"(?-u)\A@case\s*\(").is_match(b) {
            let c = cond(arg("@case")?)?;
            match self.stack.last_mut() {
                Some(Frame::Switch(_, br)) => br.push((Some(c), Vec::new())),
                _ => return Err(ViewError::Structure("@case ngoài @switch".into())),
            }
        } else if rx!(r"(?-u)\A@default\s*\z").is_match(b) {
            match self.stack.last_mut() {
                Some(Frame::Switch(_, br)) => br.push((None, Vec::new())),
                _ => return Err(ViewError::Structure("@default ngoài @switch".into())),
            }
        } else if rx!(r"(?-u)\A@break\s*\z").is_match(b) && matches!(self.stack.last(), Some(Frame::Switch(..))) {
            // `@break` chỉ kết thúc nhánh: mỗi nhánh tự `break` ở đầu ra
        } else if rx!(r"(?-u)\A@endswitch\s*\z").is_match(b) {
            while !matches!(self.stack.last(), Some(Frame::Switch(..)) | None) {
                if self.stack.len() <= 1 || matches!(self.stack.last(), Some(Frame::If(_) | Frame::Switch(..) | Frame::Foreach { .. } | Frame::Block { .. } | Frame::LongSection { .. } | Frame::Include(..) | Frame::Fill(..))) {
                    return Err(ViewError::Structure("@endswitch ngoài @switch".into()));
                }
                self.pop_frame();
            }
            if !matches!(self.stack.last(), Some(Frame::Switch(..))) {
                return Err(ViewError::Structure("@endswitch ngoài @switch".into()));
            }
            self.pop_frame();
        } else if rx!(r"(?-u)\A@endif\s*\z").is_match(b) {
            // đóng các phần tử mở dở trong nhánh, rồi chính khối if
            while !matches!(self.stack.last(), Some(Frame::If(_)) | None) {
                if self.stack.len() <= 1 || matches!(self.stack.last(), Some(Frame::Foreach { .. } | Frame::Block { .. } | Frame::LongSection { .. } | Frame::Include(..) | Frame::Fill(..))) {
                    return Err(ViewError::Structure("@endif ngoài @if".into()));
                }
                self.pop_frame();
            }
            if !matches!(self.stack.last(), Some(Frame::If(_))) {
                return Err(ViewError::Structure("@endif ngoài @if".into()));
            }
            self.pop_frame();
        } else if rx!(r"(?-u)\A@include\s*\(").is_match(b) {
            let inner = arg("@include")?;
            let include = parse_include(&inner)?;
            self.push_node(Node::Include(include));
        } else if rx!(r"(?-u)\A@importInclude\s*\(").is_match(b) {
            // do `view::imports` sinh ra từ thẻ component có nội dung: `@importInclude(đường_dẫn[, {dữ_liệu}])` … `@endImportInclude`
            let inner = arg("@importInclude")?;
            let include = parse_include(&inner)?;
            self.stack.push(Frame::Include(include, Vec::new()));
        } else if rx!(r"(?-u)\A@endImportInclude\b").is_match(b) {
            while !matches!(self.stack.last(), Some(Frame::Include(..)) | None) {
                if self.stack.len() <= 1 || matches!(self.stack.last(), Some(Frame::If(_) | Frame::Switch(..) | Frame::Foreach { .. } | Frame::Block { .. } | Frame::LongSection { .. } | Frame::Fill(..))) {
                    return Err(ViewError::Structure("thẻ component đóng không khớp khối đang mở".into()));
                }
                self.pop_frame();
            }
            if !matches!(self.stack.last(), Some(Frame::Include(..))) {
                return Err(ViewError::Structure("@endImportInclude ngoài @importInclude".into()));
            }
            self.pop_frame();
        } else if let Some(c) = rx!(r#"(?-u)\A@fill\s*\(\s*'(\w+)'\s*\)\z"#).captures(b) {
            // do `view::imports::wrap_slots` sinh ra từ `#slot="tên"`: chỉ hợp lệ ngay trong thẻ component
            let name = php::to_string(&c[1]);
            let Some(Frame::Include(inc, _)) = self.stack.last() else {
                return Err(ViewError::Structure("`#slot` chỉ đặt được trên con trực tiếp của thẻ component".into()));
            };
            // component thư viện: tên slot phải có trong spec (không sai im lặng)
            if let Expr::Str(path) = &inc.path
                && let Some((_, comp)) = super::uilib::by_view(path)
                && !comp.slots.contains(&name)
            {
                return Err(ViewError::Structure(format!("{}::{} không có slot `{name}` (có: {})", comp.library, comp.path, comp.slots.join(", "))));
            }
            self.stack.push(Frame::Fill(name, Vec::new()));
        } else if rx!(r"(?-u)\A@endfill\b").is_match(b) {
            while !matches!(self.stack.last(), Some(Frame::Fill(..)) | None) {
                if self.stack.len() <= 1 || matches!(self.stack.last(), Some(Frame::If(_) | Frame::Switch(..) | Frame::Foreach { .. } | Frame::Block { .. } | Frame::LongSection { .. } | Frame::Include(..))) {
                    return Err(ViewError::Structure("phần tử `#slot` đóng không khớp khối đang mở".into()));
                }
                self.pop_frame();
            }
            if !matches!(self.stack.last(), Some(Frame::Fill(..))) {
                return Err(ViewError::Structure("@endfill ngoài #slot".into()));
            }
            self.pop_frame();
        } else if rx!(r"(?-u)\A@foreach\s*\(").is_match(b) {
            let inner = arg("@foreach")?;
            let head = parse_foreach_head(&inner).map_err(|error| ViewError::Expr { source: inner.clone(), error })?;
            if head.key.is_some() {
                return Err(ViewError::Unsupported("@foreach với khoá `as k => v`".into()));
            }
            self.stack.push(Frame::Foreach { source: head.source, item: head.item, key: None, children: Vec::new(), count: None });
        } else if rx!(r"(?-u)\A@for\s*\(").is_match(b) {
            let inner = arg("@for")?;
            let (var, count) = parse_count_loop(&inner)?;
            self.stack.push(Frame::Foreach { source: Expr::Null, item: var, key: None, children: Vec::new(), count: Some(count) });
        } else if rx!(r"(?-u)\A@endfor\b").is_match(b) {
            while !matches!(self.stack.last(), Some(Frame::Foreach { .. }) | None) {
                if self.stack.len() <= 1 || matches!(self.stack.last(), Some(Frame::If(_) | Frame::Switch(..) | Frame::Block { .. } | Frame::LongSection { .. } | Frame::Include(..) | Frame::Fill(..))) {
                    return Err(ViewError::Structure("@endfor không khớp @for".into()));
                }
                self.pop_frame();
            }
            if !matches!(self.stack.last(), Some(Frame::Foreach { count: Some(_), .. })) {
                return Err(ViewError::Structure("@endfor ngoài @for".into()));
            }
            self.pop_frame();
        } else if rx!(r"(?-u)\A@endforeach\b").is_match(b) {
            // đóng các phần tử mở dở trong thân, rồi chính vòng lặp
            while !matches!(self.stack.last(), Some(Frame::Foreach { .. }) | None) {
                if self.stack.len() <= 1 || matches!(self.stack.last(), Some(Frame::If(_) | Frame::Switch(..) | Frame::Block { .. } | Frame::LongSection { .. } | Frame::Include(..) | Frame::Fill(..))) {
                    return Err(ViewError::Structure("@endforeach không khớp @foreach (còn @if mở)".into()));
                }
                self.pop_frame();
            }
            if !matches!(self.stack.last(), Some(Frame::Foreach { .. })) {
                return Err(ViewError::Structure("@endforeach ngoài @foreach".into()));
            }
            self.pop_frame();
        } else if rx!(r"(?-u)\A@children\b[ \t]*(?:\([ \t]*\))?\z").is_match(b) {
            self.add_children()?;
            // khác các directive khác, `@children` không nuốt xuống dòng của chính dòng nó (PHP thêm "\n" ngay sau)
            self.add_text("\n");
        } else if let Some(c) = rx!(r#"(?-u)\A@(?:useBlock|blockOutlet|blockoutlet)\s*\(\s*(?:'(\w+)'|"(\w+)")\s*\)\z"#).captures(b) {
            let name = php::to_string(c.get(1).or_else(|| c.get(2)).expect("tên outlet").as_bytes());
            self.push_node(Node::BlockOutlet(name));
        } else {
            return Err(ViewError::Unsupported(format!("directive `{}`", line.split(|c: char| c == '(' || c.is_whitespace()).next().unwrap_or(line))));
        }
        Ok(())
    }

    /// `@extends`, `@block`, `@section` và các thẻ đóng. Chỉ hợp lệ ở gốc của `<template>` (PHP báo lỗi khi `@block` lồng trong thẻ,
    /// `@if` hay `@foreach`).
    fn layout_directive(&mut self, line: &str) -> R<()> {
        let word = rx!(r"(?-u)\A@([A-Za-z]+)").captures(line.as_bytes()).map(|c| php::to_string(c.get(1).unwrap().as_bytes())).unwrap_or_default();
        let at_root = self.stack.len() == 1;
        match word.as_str() {
            "endblock" | "endBlock" | "endsection" => {
                if !line.trim_end().eq_ignore_ascii_case(&format!("@{word}")) {
                    return Err(ViewError::Unsupported(format!("nội dung sau @{word}: `{line}`")));
                }
                self.close_layout(word.ends_with("lock"))
            }
            "extends" => {
                if !at_root {
                    return Err(ViewError::Unsupported("@extends trong thẻ/@if/@foreach".into()));
                }
                if self.extends.is_some() {
                    return Err(ViewError::Unsupported("nhiều @extends trong một view".into()));
                }
                let (inner, rest) = paren_arg(line, "@extends")?;
                if !rest.trim().is_empty() {
                    return Err(ViewError::Unsupported(format!("nội dung sau @extends(…): `{line}`")));
                }
                self.extends = Some(parse_extends(&inner)?);
                Ok(())
            }
            "block" | "section" => {
                if !at_root {
                    return Err(ViewError::Unsupported(format!("@{word} trong thẻ/@if/@foreach (PHP báo lỗi: chỉ ở gốc view có @extends)")));
                }
                let (inner, rest) = paren_arg(line, &format!("@{word}"))?;
                if word == "block" {
                    let name = quoted(inner.trim()).filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
                    let Some(name) = name else {
                        return Err(ViewError::Structure(format!("@block({}): tên block chỉ gồm chữ, số và dấu gạch dưới", inner.trim())));
                    };
                    let src = if std::mem::take(&mut self.opener_flag) { "\u{1}".to_string() } else { String::new() };
                    self.stack.push(Frame::Block { name, children: Vec::new(), src });
                    // PHP tách `@block('x')…@endblock` trên cùng dòng thành ba dòng: phần giữa là dòng nội dung thường
                    let (content, closes) = match rest.trim_end().strip_suffix("@endblock") {
                        Some(c) => (c, true),
                        None => (rest.as_str(), false),
                    };
                    if let Some(Frame::Block { src, .. }) = self.stack.last_mut() {
                        src.push_str(content);
                    }
                    if !content.trim().is_empty() {
                        self.newline_done = false;
                        self.content_line(content)?;
                        if !self.newline_done {
                            self.add_text("\n");
                        }
                    }
                    if closes {
                        self.inline_close = true;
                        let r = self.close_layout(true);
                        self.inline_close = false;
                        r?;
                    }
                    return Ok(());
                }
                // section
                if !rest.trim().is_empty() {
                    return Err(ViewError::Unsupported(format!("nội dung sau @section(…): `{line}`")));
                }
                let parts = crate::support::split_top_level_loose(&inner, ",");
                if let Some(first) = parts.first().filter(|_| parts.len() > 1) {
                    let name = quoted(first.trim()).ok_or_else(|| ViewError::Unsupported("@section với tên không phải chuỗi".into()))?;
                    let comma = first.len() + inner[first.len()..].find(',').unwrap_or(0) + 1;
                    let src = inner[comma..].trim().to_string();
                    if src.is_empty() {
                        return Err(ViewError::Unsupported("@section không có giá trị".into()));
                    }
                    let value = parse_expr(php::trim(&src)).map_err(|error| ViewError::Expr { source: src.clone(), error })?;
                    self.push_node(Node::Section { name, value, src });
                } else {
                    let name = quoted(inner.trim()).ok_or_else(|| ViewError::Unsupported("@section với tên không phải chuỗi".into()))?;
                    let src = if std::mem::take(&mut self.opener_flag) { "\u{1}".to_string() } else { String::new() };
                    self.stack.push(Frame::LongSection { name, children: Vec::new(), src });
                }
                Ok(())
            }
            _ => unreachable!(),
        }
    }

    /// `@endblock` / `@endsection`: đóng các phần tử mở dở rồi chính khối.
    fn close_layout(&mut self, block: bool) -> R<()> {
        let is_target = |f: &Frame| if block { matches!(f, Frame::Block { .. }) } else { matches!(f, Frame::LongSection { .. }) };
        let name = if block { "@endblock" } else { "@endsection" };
        while !self.stack.last().is_some_and(is_target) {
            if self.stack.len() <= 1 || matches!(self.stack.last(), Some(Frame::If(_) | Frame::Switch(..) | Frame::Foreach { .. } | Frame::Block { .. } | Frame::LongSection { .. } | Frame::Include(..) | Frame::Fill(..))) {
                return Err(ViewError::Structure(format!("{name} không khớp khối đang mở")));
            }
            self.pop_frame();
        }
        self.pop_frame();
        Ok(())
    }

    /// `@key(expr)`: gán khoá cho vòng lặp gần nhất đang mở; không có vòng lặp thì bỏ qua (như PHP).
    fn key(&mut self, line: &str) -> R<()> {
        let open = line.find('(').ok_or_else(|| ViewError::Structure("@key thiếu ngoặc".into()))?;
        let (inner, _) = extract_parens_at(line, open);
        let inner = inner.ok_or_else(|| ViewError::Structure("@key chưa đóng ngoặc".into()))?;
        let expr = parse_expr(php::trim(&inner)).map_err(|error| ViewError::Expr { source: inner.clone(), error })?;
        if let Some(Frame::Foreach { key, .. }) = self.stack.iter_mut().rev().find(|f| matches!(f, Frame::Foreach { .. })) {
            *key = Some(expr);
        }
        Ok(())
    }

    fn content_line(&mut self, line: &str) -> R<()> {
        let bytes = line.as_bytes();
        let mut pos = 0;
        // đầu "dòng tách" hiện tại: PHP đẩy mỗi `@foreach`/`@endforeach` do `#foreach` sinh ra xuống dòng riêng
        let mut seg_start = 0;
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
                pos += m.get(0).unwrap().len();
                let cont = self.chain_continues(&line[pos..])?;
                if self.close_tag(&tag, pos == line.len(), cont) {
                    seg_start = pos;
                }
                continue;
            }
            if let Some(m) = rx!(r"(?-u)\A<([a-zA-Z][\w-]*)").captures(rest.as_bytes()) {
                let tag = normalize_tag(&php::to_string(m.get(1).unwrap().as_bytes()))?;
                let tag_start = pos;
                pos += m.get(0).unwrap().len();
                let Some((attrs, end, self_closing)) = scan_tag_end(line, pos) else {
                    return Err(ViewError::Unsupported(format!("thẻ mở <{tag}> không đóng trên dòng (trải nhiều dòng mà PHP không ghép): {}", line[tag_start..].chars().take(120).collect::<String>())));
                };
                pos = end;
                let void = VOID_ELEMENTS.contains(&tag.as_str()) || self_closing;
                let attrs = parse_attrs(&attrs, &tag)?;
                if (void && tag == "textarea") || matches!(tag.as_str(), "title" | "script" | "style") {
                    return Err(ViewError::Unsupported(format!("<{tag}> (nội dung rawtext/RCDATA)")));
                }
                let before = &line[seg_start..tag_start];
                let continuation = matches!(attrs.branch, Some(Branch::ElseIf(_) | Branch::Else));
                if continuation && attrs.each.is_some() {
                    return Err(ViewError::Unsupported("`#elseif`/`#else` cùng `#foreach` trên một thẻ".into()));
                }
                if let Some(Branch::ElseIf(_) | Branch::Else) = &attrs.branch {
                    if !before.trim().is_empty() || !self.chain_open || !matches!(self.stack.last(), Some(Frame::If(_))) {
                        return Err(ViewError::Structure("`#elseif`/`#else` không đứng ngay sau một phần tử `#if`".into()));
                    }
                    let cond = if let Some(Branch::ElseIf(c)) = &attrs.branch { Some(c.clone()) } else { None };
                    if let Some(Frame::If(br)) = self.stack.last_mut() {
                        br.push((cond, Vec::new()));
                    }
                    self.chain_open = false;
                } else if attrs.each.is_some() || attrs.branch.is_some() {
                    self.chain_open = false;
                    if !before.trim().is_empty() {
                        // nội dung đứng trước trên cùng dòng: PHP đặt `@foreach`/`@if` ở dòng mới nên có thêm một xuống dòng
                        // (dấu cách cuối của nội dung trước vẫn là một phần của chữ)
                        self.add_text("\n");
                    }
                    if let Some((source, item, key)) = &attrs.each {
                        self.stack.push(Frame::Foreach { source: source.clone(), item: item.clone(), key: key.clone(), children: Vec::new(), count: attrs.count.clone() });
                    }
                    if let Some(Branch::If(c)) = &attrs.branch {
                        self.stack.push(Frame::If(vec![(Some(c.clone()), Vec::new())]));
                    }
                } else {
                    self.chain_open = false;
                }
                if void {
                    let (n, chain) = (wrapper_count(&attrs), chainable(&attrs));
                    if tag == "textarea" && attrs.bind.is_some() {
                        return Err(ViewError::Unsupported("<textarea @bind(…)/> tự đóng".into()));
                    }
                    self.push_node(Node::Element(Element { tag, void: true, classes: attrs.classes, dynamic_classes: attrs.dynamic_classes, class_items: attrs.class_items, attrs: attrs.attrs, props: attrs.props, events: attrs.events, bind: attrs.bind, transition: attrs.transition, preserve: attrs.preserve, inline: attrs.inline, children: vec![], content: None }));
                    if n > 0 {
                        let cont = self.chain_continues(&line[pos..])?;
                        self.close_wrappers(n, chain, pos == line.len(), cont);
                        seg_start = pos;
                    }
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
    fn close_tag(&mut self, tag: &str, end_of_line: bool, cont: bool) -> bool {
        let found = self.stack.iter().rposition(|f| matches!(f, Frame::Elem { tag: t, .. } if t == tag));
        // không đóng xuyên qua khối @if đang mở
        let blocked = found.is_some_and(|i| self.stack[i..].iter().any(|f| matches!(f, Frame::If(_) | Frame::Switch(..) | Frame::Foreach { .. } | Frame::Block { .. } | Frame::LongSection { .. } | Frame::Include(..) | Frame::Fill(..))));
        if let (Some(i), false) = (found, blocked) {
            while self.stack.len() > i + 1 {
                self.pop_frame();
            }
            let owned = matches!(&self.stack[i], Frame::Elem { attrs, .. } if wrapper_count(attrs) > 0);
            self.pop_frame_with(end_of_line, cont);
            return owned;
        }
        false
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
            if let Some(m) = rx!(r"(?-u)\A@children\b[ \t]*(?:\([ \t]*\))?").find(rest.as_bytes()) {
                self.flush(&mut buf);
                self.add_children()?;
                pos += m.end();
                continue;
            }
            if let Some(c) = rx!(r#"(?-u)\A@slot\s*\(\s*(?:'(\w+)'|"(\w+)")\s*\)"#).captures(rest.as_bytes()) {
                self.flush(&mut buf);
                let name = php::to_string(c.get(1).or_else(|| c.get(2)).expect("tên slot").as_bytes());
                if name == "default" { self.add_children()?; } else { self.push_node(Node::Slot(name)); }
                pos += c.get(0).unwrap().end();
                continue;
            }
            // directive nằm GIỮA dòng (`<div>@include(…)</div>`): PHP tách chúng ra dòng riêng rồi xử lý; ở đây KHÔNG được coi là chữ thường.
            // Nhận diện: `@tên(` hoặc các từ khoá điều khiển (`@else`, `@endif`, `@endforeach`…) đứng sau ranh giới từ.
            if rx!(r"(?-u)\A@(?:[A-Za-z][A-Za-z0-9_]*\s*\(|else\b|end[a-z]+\b|empty\b|break\b|continue\b|default\b|children\b)").is_match(rest.as_bytes())
                && !buf.ends_with(|c: char| c.is_alphanumeric())
            {
                let near: String = rest.chars().take(40).collect();
                return Err(ViewError::Unsupported(format!("directive nội dòng (`@tên(…)` hoặc `@else/@end…` cùng dòng với nội dung): `{near}`")));
            }
            let c = rest.chars().next().unwrap();
            buf.push(c);
            pos += c.len_utf8();
            let _ = bytes;
        }
        // `{{`/`{!!` còn sót trong chữ nghĩa là echo không đóng (hay bị `<` cắt ngang): PHP cũng phát chữ rác, nên từ chối thay vì chép lại
        if buf.contains("{{") || buf.contains("{!!") {
            let at = buf.find("{{").or_else(|| buf.find("{!!")).unwrap_or(0);
            let near: String = buf[at..].chars().take(60).collect();
            return Err(ViewError::Unsupported(format!("echo `{{{{ }}}}` không đóng trong cùng đoạn chữ (bị `<` hay hết dòng cắt ngang): `{}`", near.replace('\n', "⏎"))));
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

    /// PHP `addChildrenPlaceholder`: một view chỉ có MỘT chỗ nhận nội dung con.
    fn add_children(&mut self) -> R<()> {
        if self.children_seen {
            return Err(ViewError::Structure("view chỉ được có một @children (hoặc {{ $children }})".into()));
        }
        self.children_seen = true;
        self.push_node(Node::Children);
        Ok(())
    }

    fn echo(&mut self, src: &str, escaped: bool) -> R<()> {
        // PHP đổi `{{ $children }}`/`{{ children }}` thành chỗ nhận nội dung con (còn `{!! $children !!}` thì không): mơ hồ, chưa làm
        if matches!(php::trim(src), "children" | "$children") {
            return Err(ViewError::Unsupported("echo `children` (PHP coi như @children tuỳ dạng viết); dùng @children".into()));
        }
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
fn scan_tag_end(line: &str, start: usize) -> Option<(String, usize, bool)> {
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
            return Some((attrs.to_string(), i + 1, self_closing));
        }
        i += 1;
    }
    None
}

/// Thuộc tính của lát cắt đầu: `class="a b"` tĩnh và `@sự_kiện(biểu thức)`. Còn lại: `Unsupported`.
struct Attrs {
    classes: Vec<String>,
    dynamic_classes: Vec<AttrTemplate>,
    class_items: Vec<ClassItem>,
    attrs: Vec<Attr>,
    props: Vec<PropBinding>,
    events: Vec<EventBinding>,
    bind: Option<String>,
    /// `@transition('tên')` → tuỳ chọn `transition: { name }`
    transition: Option<String>,
    preserve: bool,    inline: bool,
    /// `#foreach="nguồn as phần_tử"` (+ `#key`) trên thẻ: bọc CHÍNH phần tử trong một vòng lặp.
    each: Option<(Expr, String, Option<Expr>)>,
    /// `#for="i = a; i < b; i++"`: `each` mang tên biến đếm và nguồn rỗng.
    count: Option<CountLoop>,
    /// `#if`/`#elseif`/`#else` trên thẻ.
    branch: Option<Branch>,
    /// `#switch="biểu_thức"` trên thẻ cha; `#case="giá_trị"` / `#default` trên thẻ con (`Some(None)` là default).
    switch: Option<Expr>,
    case: Option<Option<Expr>>,
}

#[derive(Clone)]
enum Branch {
    If(Expr),
    ElseIf(Expr),
    Else,
}

/// Dòng (đã bỏ thụt lề) mở một thẻ mang `#elseif=`/`#else`: nhánh tiếp theo của chuỗi `#if`.
fn starts_chain_branch(line: &str) -> bool {
    rx!(r"(?-u)\A<[a-zA-Z][\w-]*[^>]*\s#(?:elseif\s*=|else\b)").is_match(line.as_bytes())
}

/// `{{ expr }}` trong giá trị thuộc tính → các phần văn bản/biểu thức. Văn bản giữ nguyên văn.
fn parse_template(value: &str) -> R<Vec<TemplatePart>> {
    let mut parts = Vec::new();
    let mut rest = value;
    while let Some(open) = rest.find("{{") {
        if open > 0 {
            parts.push(TemplatePart::Text(rest[..open].to_string()));
        }
        let after = &rest[open + 2..];
        let close = after.find("}}").ok_or_else(|| ViewError::Structure("`{{` trong thuộc tính chưa đóng".into()))?;
        let src = after[..close].trim();
        let expr = parse_expr(src).map_err(|error| ViewError::Expr { source: src.to_string(), error })?;
        parts.push(TemplatePart::Expr(expr));
        rest = &after[close + 2..];
    }
    if !rest.is_empty() {
        parts.push(TemplatePart::Text(rest.to_string()));
    }
    Ok(parts)
}

/// Tách giá trị `class` thành token theo khoảng trắng NGOÀI `{{ }}`.
fn class_tokens(value: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth) = (Vec::new(), String::new(), 0i32);
    let b = value.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if value[i..].starts_with("{{") {
            depth += 1;
            cur.push_str("{{");
            i += 2;
        } else if value[i..].starts_with("}}") && depth > 0 {
            depth -= 1;
            cur.push_str("}}");
            i += 2;
        } else {
            let c = value[i..].chars().next().unwrap();
            if c.is_whitespace() && depth == 0 {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            } else {
                cur.push(c);
            }
            i += c.len_utf8();
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Tên thuộc tính DOM của directive boolean (`@readonly` → `readOnly`). Directive khác: chưa hỗ trợ.
fn bool_prop(name: &str) -> Option<&'static str> {
    match name {
        "disabled" => Some("disabled"),
        "checked" => Some("checked"),
        "selected" => Some("selected"),
        "readonly" => Some("readOnly"),
        "required" => Some("required"),
        _ => None,
    }
}

/// Thuộc tính của phần tử: `class` (tĩnh/động), thuộc tính HTML (tĩnh/động/không giá trị), `@sự_kiện(…)`, `@disabled(…)`…,
/// và chỉ dẫn `#preserve`/`#inline`. Còn lại: `Unsupported`.
fn parse_attrs(attrs: &str, tag: &str) -> R<Attrs> {
    // `:tên="biểu_thức"` trên phần tử thường = `tên="{{ biểu_thức }}"` (thẻ component giữ `:prop`, đã được `imports` xử lý trước đó)
    let shorthand = rx!(r#"(?-u)(^|\s):([A-Za-z_][\w.-]*)="([^"]*)""#);
    let rewritten;
    let attrs = if shorthand.is_match(attrs.as_bytes()) {
        let text = shorthand.replace_all(attrs.as_bytes(), |c: &regex::bytes::Captures| {
            let g = |i: usize| php::to_string(c.get(i).unwrap().as_bytes());
            format!("{}{}=\"{{{{ {} }}}}\"", g(1), g(2), g(3)).into_bytes()
        });
        rewritten = php::to_string(&text);
        rewritten.as_str()
    } else {
        attrs
    };
    let mut out = Attrs { classes: vec![], dynamic_classes: vec![], class_items: vec![], attrs: vec![], props: vec![], events: vec![], bind: None, transition: None, preserve: false, inline: false, each: None, count: None, branch: None, switch: None, case: None };
    let mut each_key: Option<Expr> = None;
    let b = attrs.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // @sự_kiện(…) và @disabled(…)
        if b[i] == b'@' {
            let name_end = attrs[i + 1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map_or(attrs.len(), |e| i + 1 + e);
            let name = &attrs[i + 1..name_end];
            // `.modifier` liền sau tên (`@submit.prevent(…)`)
            let mut mods_end = name_end;
            while attrs[mods_end..].starts_with('.') {
                mods_end += 1 + attrs[mods_end + 1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(attrs.len() - mods_end - 1);
            }
            let modifiers: Vec<String> = attrs[name_end..mods_end].split('.').filter(|m| !m.is_empty()).map(|m| m.to_ascii_lowercase()).filter(|m| matches!(m.as_str(), "prevent" | "stop" | "self" | "once")).collect();
            let has_dots = mods_end > name_end;
            let name_end = mods_end;
            // `@mousedown.prevent` TRẦN (không ngoặc): chỉ chặn hành vi mặc định/nổi bọt, không gọi handler nào. PHP biến nó thành thuộc tính tĩnh vô dụng;
            // đầu ra đúng là sự kiện với danh sách handler rỗng kèm modifier.
            if !super::handler::strict_php() && !name.is_empty() && has_dots && !modifiers.is_empty() && !attrs[name_end..].starts_with('(') {
                if let Some(event) = event_name(name) {
                    out.events.push(EventBinding { name: event.to_string(), handler: Vec::new(), modifiers });
                    i = name_end;
                    continue;
                }
            }
            if name.is_empty() || !attrs[name_end..].starts_with('(') {
                return Err(ViewError::Unsupported(format!("thuộc tính `{}` trên <{tag}>", &attrs[i..])));
            }
            let (inner, end) = extract_parens_at(attrs, name_end);
            let inner = inner.ok_or_else(|| ViewError::Structure(format!("@{name}( chưa đóng")))?;
            if name == "class" {
                let obj = parse_expr(inner.trim()).map_err(|error| ViewError::Expr { source: inner.clone(), error })?;
                let Expr::Object(entries) = obj else {
                    return Err(ViewError::Unsupported(format!("@class không phải object literal trên <{tag}>")));
                };
                for e in entries {
                    out.class_items.push(match e {
                        ObjectEntry::Flag(Expr::Str(s)) => ClassItem { name: s, cond: None },
                        ObjectEntry::Pair(ObjectKey::Str(k) | ObjectKey::Ident(k), v) => ClassItem { name: k, cond: Some(v) },
                        _ => return Err(ViewError::Unsupported(format!("mục @class không phải 'tên' hoặc 'tên': điều_kiện trên <{tag}>"))),
                    });
                }
            } else if name == "attr" && !has_dots {
                // `@attr({'khoá': biểu_thức, …})`: mỗi mục là một thuộc tính động (PHP xếp chung với `x="{{ … }}"`, theo thứ tự nguồn)
                let obj = parse_expr(inner.trim()).map_err(|error| ViewError::Expr { source: inner.clone(), error })?;
                let Expr::Object(entries) = obj else {
                    return Err(ViewError::Unsupported(format!("@attr không phải object literal trên <{tag}>")));
                };
                for e in entries {
                    let ObjectEntry::Pair(ObjectKey::Str(k) | ObjectKey::Ident(k), v) = e else {
                        return Err(ViewError::Unsupported(format!("mục @attr không phải 'khoá': giá_trị trên <{tag}>")));
                    };
                    if matches!(k.to_ascii_lowercase().as_str(), "class" | "style") || matches!(v, Expr::Object(_)) {
                        return Err(ViewError::Unsupported(format!("@attr với khoá `{k}` hoặc giá trị object trên <{tag}> (PHP sinh JS sai/không hợp nhất)")));
                    }
                    if out.attrs.iter().any(|a| a.name == k) || out.props.iter().any(|p| p.name == k) {
                        return Err(ViewError::Unsupported(format!("@attr `{k}` trùng thuộc tính khác trên <{tag}>")));
                    }
                    out.attrs.push(Attr { name: k, value: AttrValue::Binding(AttrTemplate { parts: vec![TemplatePart::Expr(v)] }) });
                }
            } else if name == "transition" && !has_dots {
                let t = inner.trim();
                let literal = t.len() >= 2 && ((t.starts_with('\'') && t.ends_with('\'')) || (t.starts_with('"') && t.ends_with('"'))) && !t[1..t.len() - 1].contains(['\'', '"', '\\']);
                if !literal || out.transition.is_some() {
                    return Err(ViewError::Unsupported(format!("@transition không phải một chuỗi tên (hoặc lặp) trên <{tag}>")));
                }
                out.transition = Some(t[1..t.len() - 1].to_string());
            } else if name == "bind" && !has_dots {
                // chỉ nhận tên state trần: PHP in nguyên biểu thức đã dịch làm `key`, dạng khác chưa được kiểm
                let Ok(Expr::Ident(k)) = parse_expr(inner.trim()) else {
                    return Err(ViewError::Unsupported(format!("@bind không phải tên biến trần trên <{tag}>")));
                };
                if out.bind.is_some() {
                    return Err(ViewError::Unsupported(format!("<{tag}> mang hai @bind")));
                }
                out.bind = Some(k);
            } else if let Some(prop) = bool_prop(name) {
                let expr = parse_expr(inner.trim()).map_err(|error| ViewError::Expr { source: inner.clone(), error })?;
                out.props.push(PropBinding { name: prop.to_string(), expr });
            } else if let Some(event) = event_name(name) {
                // `@event` là cách viết tắt của `$event` (chính sự kiện) trong tham số handler
                let shorthand = crate::rx!(r"(?-u)(^|[(,\s])@event\b").replace_all(inner.as_bytes(), &b"${1}$$event"[..]).into_owned();
                let inner = String::from_utf8_lossy(&shorthand).into_owned();
                let handler = parse_handler_items(&inner).map_err(|error| ViewError::Expr { source: inner.clone(), error })?;
                out.events.push(EventBinding { name: event.to_string(), handler, modifiers });
            } else if has_dots {
                return Err(ViewError::Unsupported(format!("`@{name}` với modifier trên <{tag}> (không phải sự kiện)")));
            } else {
                return Err(ViewError::Unsupported(format!("directive thuộc tính `@{name}` trên <{tag}>")));
            }
            i = end;
            continue;
        }
        // `#preserve` / `#inline`: chỉ dẫn cho bộ chuẩn hoá khoảng trắng, không sinh ra thuộc tính
        if b[i] == b'#' && matches!(attrs[i..].split(|c: char| c == '=' || c.is_whitespace()).next(), Some("#foreach" | "#for" | "#key" | "#if" | "#elseif" | "#else" | "#switch" | "#case" | "#default")) {
            let name_end = attrs[i..].find(|c: char| c == '=' || c.is_whitespace()).map_or(attrs.len(), |e| i + e);
            let name = &attrs[i..name_end];
            let rest = attrs[name_end..].trim_start();
            if name == "#default" {
                if rest.starts_with('=') || out.case.is_some() {
                    return Err(ViewError::Structure(format!("`#default` trên <{tag}> không nhận giá trị hoặc lặp")));
                }
                out.case = Some(None);
                i = name_end;
                continue;
            }
            if name == "#else" {
                if rest.starts_with('=') {
                    return Err(ViewError::Structure(format!("`#else` trên <{tag}> không nhận giá trị")));
                }
                if out.branch.is_some() {
                    return Err(ViewError::Structure(format!("<{tag}> mang nhiều directive nhánh")));
                }
                out.branch = Some(Branch::Else);
                i = name_end;
                continue;
            }
            let Some(r) = rest.strip_prefix('=').map(str::trim_start) else {
                return Err(ViewError::Structure(format!("`{name}` trên <{tag}> thiếu biểu thức")));
            };
            let Some(q @ ('"' | '\'')) = r.chars().next() else {
                return Err(ViewError::Unsupported(format!("`{name}` trên <{tag}> không có nháy")));
            };
            let Some(e) = r[1..].find(q) else { return Err(ViewError::Structure("thuộc tính chưa đóng nháy".into())) };
            let value = r[1..1 + e].to_string();
            if php::trim(&value).is_empty() {
                return Err(ViewError::Structure(format!("`{name}` trên <{tag}> thiếu biểu thức")));
            }
            match name {
                "#foreach" => {
                    if out.each.is_some() {
                        return Err(ViewError::Structure(format!("<{tag}> mang hai `#foreach`")));
                    }
                    let head = parse_foreach_head(php::trim(&value)).map_err(|error| ViewError::Expr { source: value.clone(), error })?;
                    if head.key.is_some() {
                        return Err(ViewError::Unsupported("#foreach với khoá `as k => v`".into()));
                    }
                    out.each = Some((head.source, head.item, None));
                }
                "#for" => {
                    if out.each.is_some() {
                        return Err(ViewError::Structure(format!("<{tag}> mang hai `#foreach`/`#for`")));
                    }
                    let (var, count) = parse_count_loop(&value)?;
                    out.each = Some((Expr::Null, var, None));
                    out.count = Some(count);
                }
                "#key" => {
                    if each_key.is_some() {
                        return Err(ViewError::Structure(format!("<{tag}> mang hai `#key`")));
                    }
                    each_key = Some(parse_expr(php::trim(&value)).map_err(|error| ViewError::Expr { source: value.clone(), error })?);
                }
                "#switch" => {
                    if out.switch.is_some() {
                        return Err(ViewError::Structure(format!("<{tag}> mang hai `#switch`")));
                    }
                    out.switch = Some(parse_expr(php::trim(&value)).map_err(|error| ViewError::Expr { source: value.clone(), error })?);
                }
                "#case" => {
                    if out.case.is_some() {
                        return Err(ViewError::Structure(format!("<{tag}> mang hai `#case`/`#default`")));
                    }
                    out.case = Some(Some(parse_expr(php::trim(&value)).map_err(|error| ViewError::Expr { source: value.clone(), error })?));
                }
                _ => {
                    if out.branch.is_some() {
                        return Err(ViewError::Structure(format!("<{tag}> mang nhiều directive nhánh")));
                    }
                    let cond = parse_expr(php::trim(&value)).map_err(|error| ViewError::Expr { source: value.clone(), error })?;
                    out.branch = Some(if name == "#if" { Branch::If(cond) } else { Branch::ElseIf(cond) });
                }
            }
            i = attrs.len() - r.len() + 1 + e + 1;
            continue;
        }
        if b[i] == b'#' {
            let end = attrs[i..].find(|c: char| c.is_whitespace()).map_or(attrs.len(), |e| i + e);
            match &attrs[i..end] {
                "#preserve" => out.preserve = true,
                "#inline" => out.inline = true,
                other => return Err(ViewError::Unsupported(format!("directive thuộc tính `{other}` trên <{tag}>"))),
            }
            i = end;
            continue;
        }
        if b[i] == b':' {
            return Err(ViewError::Unsupported(format!("thuộc tính rút gọn `:attr` trên <{tag}>")));
        }
        // name="value" | name='value' | name
        let name_end = attrs[i..].find(|c: char| c == '=' || c.is_whitespace()).map_or(attrs.len(), |e| i + e);
        let name = &attrs[i..name_end];
        if name.is_empty() || name.contains(|c: char| matches!(c, '{' | '}' | '<' | '"' | '\'')) {
            return Err(ViewError::Unsupported(format!("thuộc tính `{name}` trên <{tag}>")));
        }
        let rest = attrs[name_end..].trim_start();
        let (value, after) = if let Some(r) = rest.strip_prefix('=') {
            let r = r.trim_start();
            match r.chars().next() {
                Some(q @ ('"' | '\'')) => match r[1..].find(q) {
                    Some(e) => (Some(r[1..1 + e].to_string()), attrs.len() - r.len() + 1 + e + 1),
                    None => return Err(ViewError::Structure("thuộc tính chưa đóng nháy".into())),
                },
                // compiler PHP hiểu `type=text` thành ba thuộc tính boolean: không sao chép lỗi đó
                _ => return Err(ViewError::Unsupported(format!("thuộc tính `{name}` không có nháy"))),
            }
        } else {
            (None, name_end)
        };
        match name {
            "class" => {
                let v = value.ok_or_else(|| ViewError::Unsupported("class không giá trị".into()))?;
                for tok in class_tokens(&v) {
                    if tok.contains("{{") {
                        out.dynamic_classes.push(AttrTemplate { parts: parse_template(&tok)? });
                    } else if tok.contains('@') {
                        return Err(ViewError::Unsupported("class chứa `@`".into()));
                    } else {
                        out.classes.push(tok);
                    }
                }
            }
            _ => {
                if out.attrs.iter().any(|a| a.name == name) {
                    return Err(ViewError::Unsupported(format!("thuộc tính `{name}` lặp trên <{tag}>")));
                }
                let value = match value {
                    None => AttrValue::True,
                    Some(v) if v.contains("{{") => AttrValue::Binding(AttrTemplate { parts: parse_template(&v)? }),
                    Some(v) if v.contains('@') && v.contains('(') => {
                        return Err(ViewError::Unsupported(format!("thuộc tính `{name}` có directive nội dòng")));
                    }
                    Some(v) => AttrValue::Static(v),
                };
                out.attrs.push(Attr { name: name.to_string(), value });
            }
        }
        i = after;
    }
    match (&mut out.each, each_key) {
        (Some(e), k) => e.2 = k,
        (None, Some(_)) => return Err(ViewError::Structure(format!("`#key` trên <{tag}> phải đi kèm `#foreach`"))),
        (None, None) => {}
    }
    Ok(out)
}

/// `@include(đường_dẫn[, {dữ_liệu}])`. Dữ liệu phải là object literal với khoá tĩnh; `on$sự_kiện` (kênh listener) chưa hỗ trợ.
/// Bộ xử lý template cũ của PHP (`SectionHandlers`, theo dòng, dùng một ngăn xếp) chỉ ghi nhận block/section vào cấu hình `sections`
/// khi ngăn xếp sạch lúc gặp `@endblock`/`@endsection`. Thuộc tính `#if/#elseif/#else/#foreach/#for/#while/#key` (được nó đổi thành lệnh nội dòng không bao giờ đóng), nên khối chứa chúng bị bỏ khỏi cấu hình (nhưng vẫn được phát
/// trong `render()`). Quy tắc suy ra từ đầu ra thật của PHP (cổng `view-meta` kiểm lại).
/// `i = a; i < b; i++` (chỉ đếm lên với `<`/`<=`: PHP luôn phát `i++`, nên `>`/`>=` là vòng lặp vô hạn)
fn parse_count_loop(src: &str) -> R<(String, CountLoop)> {
    let bad = || ViewError::Unsupported(format!("vòng `@for`/`#for` ngoài dạng `i = a; i < b; i++`: `{}`", src.trim()));
    let parts: Vec<&str> = src.split(';').collect();
    if parts.len() != 3 {
        return Err(bad());
    }
    let (init, cond, step) = (parts[0].trim(), parts[1].trim(), parts[2].trim());
    let (name, start) = init.split_once('=').ok_or_else(bad)?;
    let name = name.trim();
    if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') || name.as_bytes()[0].is_ascii_digit() {
        return Err(bad());
    }
    let after = cond.strip_prefix(name).ok_or_else(bad)?.trim_start();
    let (op, end) = if let Some(r) = after.strip_prefix("<=") { ("<=", r) } else if let Some(r) = after.strip_prefix('<') { ("<", r) } else { return Err(bad()) };
    if step.replace(' ', "") != format!("{name}++") {
        return Err(bad());
    }
    let ex = |s: &str| parse_expr(php::trim(s)).map_err(|error| ViewError::Expr { source: s.to_string(), error });
    Ok((name.to_string(), CountLoop { start: ex(start)?, op: op.to_string(), end: ex(end)? }))
}

fn legacy_registers(src: &str) -> bool {
    let hash_attr = rx!(r#"(?-u)<[a-zA-Z][\w:-]*(?:[^<>"']|"[^"]*"|'[^']*')*?\s#(?:if|elseif|else|foreach|for|while|key|switch|case|default)\b"#);
    // và dòng BẮT ĐẦU bằng lệnh khối mà đóng luôn trên dòng đó (`@if(a)<i>y</i>@endif`, `@else<s>n</s>@endif`, `@foreach(…)@key(k)<li>…</li>@endforeach`):
    // dòng chỉ mở (đóng ở dòng sau) hay nội dung đứng trước lệnh (`<b>x</b>@if(a)…@endif`) thì vẫn được ghi nhận (suy ra từ oracle)
    !hash_attr.is_match(src.as_bytes()) && !src.contains('\u{1}')
}

/// Nội dung `<textarea>` từ các nút con parser đã dựng: chỉ chữ và `{{ }}` (mọi thứ khác → `None`).
fn textarea_content(children: Vec<Node>) -> Option<Vec<Content>> {
    children
        .into_iter()
        .map(|n| match n {
            Node::Text(t) => Some(Content::Text(t)),
            Node::Echo { expr, escaped } => Some(Content::Echo { expr, escaped }),
            _ => None,
        })
        .collect()
}

/// `EVENT_NAMES` của `Ast/Parser.php`; PHP cũng nhận dạng `@onclick`.
const EVENT_NAMES: &[&str] = &[
    "click", "dblclick", "mousedown", "mouseup", "mouseover", "mouseout", "mousemove", "mouseenter", "mouseleave", "wheel", "keydown", "keyup",
    "keypress", "input", "change", "submit", "reset", "invalid", "focus", "blur", "focusin", "focusout", "touchstart", "touchmove", "touchend",
    "touchcancel", "dragstart", "drag", "dragend", "dragenter", "dragleave", "dragover", "drop", "scroll", "resize", "contextmenu", "copy", "cut",
    "paste", "select", "load", "error", "abort", "animationstart", "animationend", "animationiteration", "transitionstart", "transitionend",
    "transitionrun", "transitioncancel", "pointerdown", "pointerup", "pointermove", "pointerover", "pointerout", "pointerenter", "pointerleave",
    "pointercancel",
];

fn event_name(directive: &str) -> Option<&'static str> {
    let d = directive.to_ascii_lowercase();
    EVENT_NAMES.iter().copied().find(|e| *e == d).or_else(|| d.strip_prefix("on").and_then(|r| EVENT_NAMES.iter().copied().find(|e| *e == r)))
}

/// PHP xoá mọi `{{-- … --}}` trước khi xử lý theo dòng (`preg_replace('/{{--.*?--}}/s', …)`), nên comment trải nhiều dòng biến mất hẳn và chữ hai bên
/// ghép lại. Comment một dòng đã có đường xử lý riêng (cho cùng kết quả) nên giữ nguyên.
fn strip_multiline_comments(template: &str) -> String {
    if !template.contains("{{--") {
        return template.to_string();
    }
    let re = rx!(r"(?-u)\{\{--(?s:.*?)--\}\}");
    php::to_string(&re.replace_all(template.as_bytes(), |c: &regex::bytes::Captures| if c[0].contains(&b'\n') { Vec::new() } else { c[0].to_vec() }))
}

/// `cur` có thẻ mở chưa đóng (`<a href="…`): không tách lệnh ở trong thẻ (thuộc tính có lệnh nội dòng vẫn bị từ chối như trước).
fn in_open_tag(cur: &str) -> bool {
    cur.rfind('<').is_some_and(|i| cur[i + 1..].starts_with(|c: char| c.is_ascii_alphabetic()) && !cur[i..].contains('>'))
}

/// Dòng có thuộc tính sự kiện `@click(…)`: PHP vẫn ghi nhận khối chứa cặp lệnh cùng dòng (suy ra từ oracle).
fn has_event_attr(line: &str) -> bool {
    let re = rx!(r"(?-u)@([a-zA-Z]+)(?:\.[a-zA-Z]+)*\(");
    re.captures_iter(line.as_bytes()).any(|c| event_name(&php::to_string(c.get(1).unwrap().as_bytes())).is_some())
}

fn inline_pair_line() -> &'static regex::bytes::Regex {
    rx!(r"(?-u)^\s*(?:@(?:if|elseif|else|foreach|for|while|switch|unless)\b[^\n]*@end(?:if|foreach|for|while|switch|unless)\b|@(?:block|section)\s*\([^\n]*@end(?:block|section)\b)")
}

/// PHP tách lệnh khối viết cùng dòng với nội dung (`@if(a)<i>y</i>@endif`, `@else<s>n</s>@endif`, `@foreach(…)@key(k)<li>…</li>@endforeach`,
/// `<b>x</b>@if(a)…`) thành các dòng riêng: mỗi lệnh một dòng, phần nội dung giữa các lệnh là dòng nội dung thường (không thụt lề).
/// Chỉ tách khi lệnh đứng đầu dòng, hoặc sau `>` / `}` / dấu cách / một lệnh khác (không đụng chữ dính liền như `a@else.com` hay nháy thuộc tính).
/// `@pageStart/@pageEnd/@pageOpen/@pageClose/@docStart/@docEnd` chỉ có nghĩa cho bộ phát Blade; JS bỏ chúng theo từng dòng: phần còn
/// lại của dòng giữ nguyên (thụt lề của dòng `@pageEnd` thành một đoạn chữ), dòng chỉ có lệnh thì biến mất cả xuống dòng.
fn remove_page_directives(template: &str) -> String {
    let re = rx!(r"(?-u)(?i)@(?:pageStart|pageOpen|pageEnd|pageClose|docStart|docEnd)\b");
    let lines: Vec<String> = template
        .split('\n')
        .filter_map(|l| {
            if !re.is_match(l.as_bytes()) {
                return Some(l.to_string());
            }
            let rest = php::to_string(&re.replace_all(l.as_bytes(), &b""[..]));
            // chỉ còn khoảng trắng: giữ làm một đoạn chữ riêng NHƯNG không xuống dòng (`\u{2}` báo cho vòng đọc dòng)
            if rest.is_empty() { None } else if rest.trim().is_empty() { Some(format!("{rest}\u{2}")) } else { Some(rest) }
        })
        .collect();
    lines.join("\n")
}

fn split_inline_directives(template: &str) -> String {
    let head = rx!(r"(?-u)\A@(?:(?:if|elseif|foreach|key|include|importInclude|useBlock|fill)\s*\(|(?:else|endif|endforeach|endImportInclude|endfill)\b)");
    let mut out: Vec<String> = Vec::new();
    for line in template.split('\n') {
        let b = line.as_bytes();
        if !b.windows(2).any(|w| w[0] == b'@' && w[1].is_ascii_alphabetic()) || line.trim_start().starts_with("{{--") {
            out.push(line.to_string());
            continue;
        }
        let mut segs: Vec<String> = Vec::new();
        let (mut cur, mut i) = (String::new(), 0usize);
        while i < line.len() {
            if b[i] == b'@' && !in_open_tag(&cur) {
                if let Some(m) = head.find(&b[i..]).filter(|m| {
                    // dạng có ngoặc (`@if(`…) tách ở mọi nơi ngoài thẻ đang mở; dạng trần (`@else`, `@endif`, `@endforeach`) chỉ khi không dính vào chữ (`a@else.com` giữ là chữ)
                    line[i..i + m.end()].ends_with('(')
                        || cur.trim().is_empty()
                        || cur.ends_with(|c: char| c == '>' || c == '}' || c.is_whitespace())
                        || line[i + m.end()..].chars().next().map_or(true, |c| c.is_whitespace() || c == '<' || c == '{')
                }) {
                    let mut end = i + m.end();
                    if line[i..end].ends_with('(') {
                        let (inner, close) = extract_parens_at(line, end - 1);
                        if inner.is_none() {
                            cur.push('@');
                            i += 1;
                            continue;
                        }
                        end = close;
                    }
                    // nội dung đứng trước lệnh là một dòng riêng; chỉ có thụt lề thì thụt lề đi cùng lệnh
                    if !cur.trim().is_empty() {
                        segs.push(std::mem::take(&mut cur));
                    }
                    cur.push_str(&line[i..end]);
                    segs.push(std::mem::take(&mut cur));
                    i = end;
                    continue;
                }
            }
            let ch = line[i..].chars().next().expect("còn ký tự");
            cur.push(ch);
            i += ch.len_utf8();
        }
        if !cur.trim().is_empty() || segs.is_empty() {
            segs.push(cur);
        }
        let joined = segs.join("\n");
        // dấu `\u{1}` báo cho `legacy_registers` biết dòng nguồn này là cặp lệnh mở/đóng viết cùng dòng (sau khi tách không còn thấy được)
        out.push(if segs.len() > 1 && inline_pair_line().is_match(line.as_bytes()) && !has_event_attr(line) { format!("\u{1}{joined}") } else { joined });
    }
    out.join("\n")
}

/// `(@tên)(nội dung)phần_còn_lại` → `(nội dung, phần_còn_lại)`.
fn paren_arg(line: &str, name: &str) -> R<(String, String)> {
    let rest = &line[name.len()..];
    let open = rest.find('(').ok_or_else(|| ViewError::Structure(format!("{name} thiếu ngoặc")))?;
    if !rest[..open].trim().is_empty() {
        return Err(ViewError::Unsupported(format!("directive `{line}`")));
    }
    let (inner, end) = extract_parens_at(rest, open);
    let inner = inner.ok_or_else(|| ViewError::Structure(format!("{name} chưa đóng ngoặc")))?;
    Ok((inner, rest[end..].to_string()))
}

/// Nội dung của một chuỗi nháy đơn/kép nguyên khối (`'a.b'` → `a.b`); `None` nếu không phải.
fn quoted(s: &str) -> Option<String> {
    let b = s.as_bytes();
    (b.len() >= 2 && (b[0] == b'\'' || b[0] == b'"') && b[b.len() - 1] == b[0] && !s[1..s.len() - 1].contains(b[0] as char)).then(|| s[1..s.len() - 1].to_string())
}

/// `@extends(layout[, {dữ liệu}])`.
fn parse_extends(inner: &str) -> R<Extends> {
    let parts = crate::support::split_top_level_loose(inner, ",");
    if parts.is_empty() || parts.len() > 2 {
        return Err(ViewError::Unsupported(format!("@extends với {} tham số", parts.len())));
    }
    let view = parts[0].trim();
    // dạng PHP `isSimpleStringLiteral`: chuỗi nguyên khối không `$`, không `(`
    let layout = match quoted(view).filter(|v| !v.contains('$') && !v.contains('(')) {
        Some(v) => Layout::Literal(v),
        None => {
            let pieces: Vec<String> = crate::support::split_top_level_loose(view, "+").iter().map(|p| p.trim().to_string()).collect();
            let word = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !p.starts_with(|c: char| c.is_ascii_digit());
            if pieces.len() < 2 || !pieces.iter().all(|p| word(p) || quoted(p).is_some()) {
                return Err(ViewError::Unsupported(format!("@extends với tên layout `{view}` (chỉ nhận chuỗi, hoặc nối `+` định danh và chuỗi)")));
            }
            Layout::Concat(pieces)
        }
    };
    let mut data = Vec::new();
    if let Some(d) = parts.get(1) {
        match parse_expr(d.trim()).map_err(|error| ViewError::Expr { source: d.clone(), error })? {
            Expr::Object(entries) => {
                for e in entries {
                    match e {
                        ObjectEntry::Pair(ObjectKey::Ident(k) | ObjectKey::Str(k), v) => data.push((k, v)),
                        _ => return Err(ViewError::Unsupported("dữ liệu @extends có khoá tính toán/số/mục không giá trị".into())),
                    }
                }
            }
            _ => return Err(ViewError::Unsupported("dữ liệu @extends không phải object literal".into())),
        }
    }
    Ok(Extends { layout, data })
}

fn parse_include(inner: &str) -> R<Include> {
    let parsed = parse_expr(&format!("[{inner}]")).map_err(|error| ViewError::Expr { source: inner.to_string(), error })?;
    let Expr::Array(mut items) = parsed else { unreachable!("bọc trong [] luôn là mảng") };
    if items.is_empty() || items.len() > 2 {
        return Err(ViewError::Unsupported(format!("@include với {} tham số", items.len())));
    }
    let data = if items.len() == 2 { Some(items.remove(1)) } else { None };
    let path = items.remove(0);
    let (mut pairs, mut listeners, mut static_keys) = (Vec::new(), Vec::new(), Vec::<String>::new());
    match data {
        None => {}
        Some(Expr::Object(entries)) => {
            for e in entries {
                match e {
                    ObjectEntry::Pair(ObjectKey::Ident(k) | ObjectKey::Str(k), v) if k.starts_with("on$") && k.len() > 3 => {
                        // arrow viết tay, tên hàm trần, hoặc một lời gọi (`@pick(setPicked(event))`) mà PHP bọc thành `(event) => …`
                        let v = match v {
                            Expr::Arrow { .. } | Expr::Ident(_) => v,
                            // chỉ `$view.emit` (chuyển tiếp); tham chiếu member khác bị PHP bọc `() => ref` mà không gọi, nên từ chối
                            Expr::Member { ref obj, ref name, .. } if name == "emit" && matches!(&**obj, Expr::Ident(i) if i == "$view") => v,
                            Expr::Call { .. } => Expr::Arrow { params: if super::handler::mentions_event(&v) { vec!["event".into()] } else { Vec::new() }, body: Box::new(v) },
                            _ => return Err(ViewError::Unsupported(format!("listener `{k}` không phải arrow, tên hàm trần hay lời gọi"))),
                        };
                        listeners.push((k[3..].to_string(), v));
                    }
                    ObjectEntry::Pair(ObjectKey::Ident(k) | ObjectKey::Str(k), v) => {
                        // khoá mang dấu `\u{3}` do `view::imports` sinh ra: thuộc tính tĩnh của thẻ component
                        match k.strip_prefix('\u{3}') {
                            Some(real) => {
                                static_keys.push(real.to_string());
                                pairs.push((real.to_string(), v));
                            }
                            None => pairs.push((k, v)),
                        }
                    }
                    _ => return Err(ViewError::Unsupported("dữ liệu @include có khoá tính toán/số/mục không giá trị".into())),
                }
            }
        }
        Some(_) => return Err(ViewError::Unsupported("dữ liệu @include không phải object literal".into())),
    }
    Ok(Include { path, data: pairs, listeners, children: Vec::new(), static_keys })
}

fn wrapper_count(a: &Attrs) -> usize {
    a.each.is_some() as usize + a.branch.is_some() as usize
}

/// Phần tử có thể được nối tiếp bởi `#elseif`/`#else`: chỉ `#if`/`#elseif` đứng một mình (không có vòng lặp bọc ngoài).
fn chainable(a: &Attrs) -> bool {
    a.each.is_none() && matches!(a.branch, Some(Branch::If(_) | Branch::ElseIf(_)))
}

/// Directive có ngoặc trải nhiều dòng (`@include(đường_dẫn, {` … `})`): ghép thành MỘT dòng (xuống dòng đổi thành dấu cách) để bộ xử lý theo dòng nhìn thấy trọn lệnh.
/// Lệnh không để lại chữ nào ngoài thụt lề, nên số dòng bị gộp không ảnh hưởng đầu ra.
/// `(` ở `open` có `)` khớp trong `t` không (bỏ qua chữ trong nháy).
fn parens_balanced(t: &str, open: usize) -> bool {
    let (mut depth, mut quote) = (0i32, None::<u8>);
    let b = t.as_bytes();
    let mut i = open;
    while i < b.len() {
        let c = b[i];
        match quote {
            Some(q) => {
                if c == b'\\' {
                    i += 1;
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                b'\'' | b'"' | b'`' => quote = Some(c),
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return true;
                    }
                }
                _ => {}
            },
        }
        i += 1;
    }
    false
}

fn join_multiline_directives(t: &str) -> String {
    let head = rx!(r"(?-u)\A\s*@[a-zA-Z]+\s*\(");
    let lines: Vec<&str> = t.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some(m) = head.find(line.as_bytes()) {
            let open = m.end() - 1;
            if !parens_balanced(line, open) {
                // gom thêm dòng cho tới khi ngoặc cân (tối đa 200 dòng để không nuốt cả tệp khi nguồn thiếu ngoặc)
                let mut joined = line.to_string();
                let mut j = i + 1;
                while j < lines.len() && j <= i + 200 {
                    joined.push(' ');
                    joined.push_str(lines[j].trim());
                    j += 1;
                    if parens_balanced(&joined, open) {
                        break;
                    }
                }
                if parens_balanced(&joined, open) {
                    out.push(joined);
                    i = j;
                    continue;
                }
            }
        }
        out.push(line.to_string());
        i += 1;
    }
    out.join("\n")
}

/// Ghép các dòng của một thẻ MỞ thành một dòng (port `Html::joinMultilineOpenTags`): chỉ đổi `\n` NẰM TRONG thẻ mở (ngoài nháy) thành dấu cách.
/// Nhận diện thẻ: sau tên phải là `>`, `/` hoặc khoảng trắng rồi một ký tự mở đầu thuộc tính (`[A-Za-z_@:>/]`) — loại `{{ n<m }}`. Dấu `>` chỉ tính khi ngoài nháy và ngoài ngoặc `()`.
fn join_multiline_open_tags(t: &str) -> String {
    let b = t.as_bytes();
    let mut out = String::with_capacity(t.len());
    let mut i = 0;
    let name = rx!(r"(?-u)\A<[a-zA-Z][\w-]*");
    while i < b.len() {
        let Some(m) = (if b[i] == b'<' { name.find(&b[i..]) } else { None }) else {
            let ch = t[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        };
        let after = i + m.end();
        let next = b.get(after).copied();
        let is_space = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
        let ok = match next {
            Some(b'>') | Some(b'/') => true,
            Some(c) if is_space(c) => {
                let mut probe = after;
                while probe < b.len() && is_space(b[probe]) {
                    probe += 1;
                }
                b.get(probe).is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'_' | b'@' | b':' | b'>' | b'/' | b'#'))
            }
            _ => false,
        };
        if !ok {
            out.push('<');
            i += 1;
            continue;
        }
        let mut buf = t[i..after].to_string();
        let (mut j, mut depth, mut quote, mut closed) = (after, 0i32, 0u8, false);
        let mut raw = Vec::new();
        while j < b.len() {
            let c = b[j];
            if quote != 0 {
                raw.push(c);
                if c == quote {
                    quote = 0;
                }
                j += 1;
                continue;
            }
            if c == b'"' || c == b'\'' {
                quote = c;
                raw.push(c);
                j += 1;
                continue;
            }
            if c == b'(' {
                depth += 1;
            } else if c == b')' && depth > 0 {
                depth -= 1;
            }
            if c == b'>' && depth == 0 {
                raw.push(c);
                j += 1;
                closed = true;
                break;
            }
            raw.push(if c == b'\n' { b' ' } else { c });
            j += 1;
        }
        if !closed {
            out.push('<');
            i += 1;
            continue;
        }
        buf.push_str(&String::from_utf8_lossy(&raw));
        out.push_str(&buf);
        i = j;
    }
    out
}

#[cfg(test)]
mod join_tests {
    use super::join_multiline_open_tags as join;

    #[test]
    fn ghep_the_mo_nhieu_dong() {
        assert_eq!(join("<a\n  href=\"x\"\n  class=\"y\"\n>t</a>"), "<a   href=\"x\"   class=\"y\" >t</a>");
    }

    #[test]
    fn xuong_dong_trong_nhay_duoc_giu() {
        assert_eq!(join("<a title=\"p\nq\">t</a>"), "<a title=\"p\nq\">t</a>");
    }

    #[test]
    fn khong_nham_so_sanh_trong_echo_la_the() {
        // `<m }}` có `}` sau khoảng trắng nên không phải thẻ: dòng sau không bị ghép
        let s = "{{ a<m }}\n</p>";
        assert_eq!(join(s), s);
        assert_eq!(join("a<b\n>c"), "a<b\n>c".replace("<b\n>", "<b >"));
    }

    #[test]
    fn dau_lon_hon_trong_ngoac_khong_dong_the() {
        assert_eq!(join("<a @if(x>1)\n y>t</a>"), "<a @if(x>1)  y>t</a>");
    }
}

#[cfg(test)]
mod inline_directive_tests {
    use super::split_inline_directives;

    /// bỏ dấu `\u{1}` (chỉ để báo cặp lệnh cùng dòng cho `legacy_registers`)
    fn split(l: &str) -> String {
        split_inline_directives(l).replace('\u{1}', "")
    }

    #[test]
    fn only_a_line_that_opens_and_closes_is_marked() {
        assert!(split_inline_directives("@if(a)<i>y</i>@endif").starts_with('\u{1}'));
        assert!(split_inline_directives("@else<s>n</s>@endif").starts_with('\u{1}'));
        assert!(!split_inline_directives("@if(a)<i>y</i>").contains('\u{1}'));
        assert!(!split_inline_directives("<b>x</b>@if(a)<i>y</i>@endif").contains('\u{1}'));
    }

    #[test]
    fn leading_and_trailing_directives_become_lines() {
        assert_eq!(split("    @if(a)<i>y</i>@endif"), "    @if(a)\n<i>y</i>\n@endif");
        assert_eq!(split("@else<s>n</s>@endif"), "@else\n<s>n</s>\n@endif");
        assert_eq!(split("@foreach(xs as x)@key(x)<li>1</li>@endforeach"), "@foreach(xs as x)\n@key(x)\n<li>1</li>\n@endforeach");
    }

    #[test]
    fn content_before_a_directive_is_its_own_line() {
        assert_eq!(split("<b>x</b>@if(a)<i>y</i>@endif<u>z</u>"), "<b>x</b>\n@if(a)\n<i>y</i>\n@endif\n<u>z</u>");
    }

    #[test]
    fn nothing_changes_without_a_boundary() {
        // chữ thường, nháy thuộc tính và lệnh sự kiện không phải lệnh khối
        for l in ["a@else.com", "<a title=\"@if(x)\">t</a>", "<b @click(go())>x</b>", "<p>@endif tail</p>", "    @if(a)", "  @endif"] {
            let got = split(l);
            assert!(got == l || l == "<p>@endif tail</p>", "{l} -> {got}");
        }
        assert_eq!(split("    @if(a)"), "    @if(a)");
    }
}

/// Dữ liệu ngầm mang nội dung của slot `name` (`default` là `@children`).
pub fn slot_var(name: &str) -> String {
    if name == "default" { "__ONE_CHILDREN_CONTENT__".into() } else { format!("__SLOT_{name}__") }
}
