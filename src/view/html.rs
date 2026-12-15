//! IR view → HTML tĩnh, để KIỂM BỐ CỤC bằng trình duyệt thật (không chạy runtime client).
//! `{{ expr }}` thành chỗ giữ chỗ `⟦expr⟧`; `@if` chỉ dựng một nhánh được chọn. Không dùng cho sản phẩm.

use super::ast::*;
use crate::expr::print;

pub fn to_html(view: &View, branch: usize) -> String {
    let mut out = String::new();
    nodes(&mut out, &view.children, branch);
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn nodes(out: &mut String, ns: &[Node], branch: usize) {
    for n in ns {
        match n {
            // văn bản nguyên văn (còn entity) đã là HTML hợp lệ
            Node::Text(t) => out.push_str(t),
            Node::Echo { expr, .. } => out.push_str(&format!("⟦{}⟧", esc(&print(expr)))),
            Node::If(b) => {
                if let Some((_, body)) = b.branches.get(branch.min(b.branches.len().saturating_sub(1))) {
                    nodes(out, body, branch);
                }
            }
            // dựng thân vòng lặp MỘT lần để kiểm bố cục
            Node::Foreach(f) => nodes(out, &f.children, branch),
            Node::Include(_) => out.push_str("<!--include-->"),
            Node::BlockOutlet(_) => out.push_str("<!--outlet-->"),
            Node::Children | Node::Slot(_) => out.push_str("<!--children-->"),
            Node::Fill { .. } => {}
            Node::CaseMark(_) => {}
            Node::Block { children, .. } | Node::LongSection { children, .. } => nodes(out, children, branch),
            Node::Section { .. } => {}
            Node::Element(e) => {
                out.push('<');
                out.push_str(&e.tag);
                if !e.classes.is_empty() {
                    out.push_str(&format!(" class=\"{}\"", e.classes.join(" ")));
                }
                for a in &e.attrs {
                    match &a.value {
                        AttrValue::True => out.push_str(&format!(" {}", a.name)),
                        AttrValue::Static(v) => out.push_str(&format!(" {}=\"{}\"", a.name, v.replace('"', "&quot;"))),
                        // giá trị động: giữ chỗ để bố cục ổn định giữa hai bản
                        AttrValue::Binding(_) => out.push_str(&format!(" {}=\"⟦⟧\"", a.name)),
                    }
                }
                out.push('>');
                if !e.void {
                    nodes(out, &e.children, branch);
                    for c in e.content.iter().flatten() {
                        match c {
                            Content::Text(t) => out.push_str(t),
                            Content::Echo { expr, .. } => out.push_str(&format!("⟦{}⟧", esc(&print(expr)))),
                        }
                    }
                    out.push_str(&format!("</{}>", e.tag));
                }
            }
        }
    }
}
