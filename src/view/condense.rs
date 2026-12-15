//! ĐỀ XUẤT: chuẩn hoá khoảng trắng kiểu HTML cho IR view (chưa nối vào cổng so PHP).
//!
//! Mục tiêu: bỏ các nút text chỉ chứa thụt lề/xuống dòng mà TRÌNH DUYỆT không hiển thị, nhưng KHÔNG đổi cách
//! hiển thị. Khác với `whitespace: 'condense'` của Vue (bỏ mọi khoảng trắng-có-xuống-dòng giữa hai phần tử, làm
//! `<span>a</span>⏎<span>b</span>` mất khoảng cách), phép này theo đúng quy tắc CSS `white-space: normal`:
//!
//! 1. Chuỗi khoảng trắng liên tiếp trong text → MỘT dấu cách.
//! 2. Text chỉ có khoảng trắng:
//!    - đầu/cuối phần tử cha dạng khối  → bỏ (CSS cũng bỏ);
//!    - cạnh anh em dạng khối (`div`, `p`, `li`, `br`…) → bỏ;
//!    - còn lại (giữa hai phần tử inline, cạnh `{{ }}`) → một dấu cách.
//! 3. Text có chữ: cắt khoảng trắng ở phía tiếp giáp khối / rìa cha dạng khối.
//! 4. Không đụng vào vùng `white-space` đặc biệt (`pre`, `textarea`, `code`, `script`, `style`).
//!
//! Id hydrate không đổi (chỉ đếm phần tử/echo/reactive, không đếm text).

use super::ast::*;
use super::css::CssFacts;

/// Thẻ mà trình duyệt mặc định hiển thị dạng khối (hoặc ngắt dòng): khoảng trắng chạm các thẻ này bị CSS bỏ.
const BLOCK: &[&str] = &[
    "address", "article", "aside", "blockquote", "br", "caption", "col", "colgroup", "dd", "details", "dialog", "div", "dl", "dt",
    "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hgroup", "hr", "li", "main",
    "menu", "nav", "ol", "p", "section", "summary", "table", "tbody", "td", "tfoot", "th", "thead", "tr", "ul",
];
const PRESERVE: &[&str] = &["pre", "textarea", "code", "script", "style"];

/// `id` của phần tử: tĩnh (biết được), động (không biết), hoặc không có.
enum IdInfo<'a> {
    None,
    Known(&'a str),
    Unknown,
}

fn id_of(el: &Element) -> IdInfo<'_> {
    match el.attrs.iter().find(|a| a.name == "id").map(|a| &a.value) {
        Some(AttrValue::Static(v)) => IdInfo::Known(v),
        Some(AttrValue::Binding(_)) => IdInfo::Unknown,
        _ => IdInfo::None,
    }
}

/// Phần tử có ĐƯỢC coi là khối không: thẻ khối mặc định, trừ khi chỉ dẫn `#inline` hoặc CSS của dự án đổi nó thành inline-level.
/// Class/id ĐỘNG là "không biết": nếu dự án có bất kỳ quy tắc inline theo class/id thì coi như có thể khớp.
fn is_block(el: &Element, facts: &CssFacts) -> bool {
    BLOCK.contains(&el.tag.as_str())
        && !el.inline
        && !facts.inline_tags.contains(&el.tag)
        && !el.classes.iter().any(|c| facts.inline_classes.contains(c))
        && !(!el.dynamic_classes.is_empty() && !facts.inline_classes.is_empty())
        && match id_of(el) {
            IdInfo::Known(id) => !facts.inline_ids.contains(id),
            IdInfo::Unknown => facts.inline_ids.is_empty(),
            IdInfo::None => true,
        }
}

/// Phần tử có giữ nguyên khoảng trắng của cả cây con không (`white-space` được thừa hưởng). Class/id động: như trên.
fn preserves(el: &Element, facts: &CssFacts) -> bool {
    el.preserve
        || PRESERVE.contains(&el.tag.as_str())
        || facts.pre_tags.contains(&el.tag)
        || el.classes.iter().any(|c| facts.pre_classes.contains(c))
        || (!el.dynamic_classes.is_empty() && !facts.pre_classes.is_empty())
        || match id_of(el) {
            IdInfo::Known(id) => facts.pre_ids.contains(id),
            IdInfo::Unknown => !facts.pre_ids.is_empty(),
            IdInfo::None => false,
        }
}

fn is_ws(s: &str) -> bool {
    s.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c'))
}

/// Gộp mọi chuỗi khoảng trắng ASCII thành một dấu cách (không đụng `\u{a0}`: đó là khoảng trắng cứng).
fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for c in s.chars() {
        let ws = matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c');
        if ws {
            if !prev_ws {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
        prev_ws = ws;
    }
    out
}

/// Kết quả của một lần chuẩn hoá.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CondenseReport {
    pub applied: bool,
    /// Lý do tắt chuẩn hoá cho cả dự án (CSS không phân tích được…).
    pub disabled_reason: Option<String>,
    pub text_nodes_before: usize,
    pub text_nodes_after: usize,
}

fn has_include(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| match n {
        Node::Include(_) | Node::BlockOutlet(_) | Node::Children | Node::Slot(_) => true,
        Node::Fill { children, .. } => has_include(children),
        Node::Element(e) => has_include(&e.children),
        Node::If(b) => b.branches.iter().any(|(_, c)| has_include(c)),
        Node::Foreach(f) => has_include(&f.children),
        Node::Block { children, .. } | Node::LongSection { children, .. } => has_include(children),
        _ => false,
    })
}

fn count_text(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|n| match n {
            Node::Text(_) => 1,
            Node::Element(e) => count_text(&e.children),
            Node::If(b) => b.branches.iter().map(|(_, c)| count_text(c)).sum(),
            Node::Foreach(f) => count_text(&f.children),
            Node::Block { children, .. } | Node::LongSection { children, .. } | Node::Fill { children, .. } => count_text(children),
            Node::Slot(_) => 0,
            Node::Echo { .. } | Node::Include(_) | Node::BlockOutlet(_) | Node::Children | Node::Section { .. } | Node::CaseMark(_) => 0,
        })
        .sum()
}

/// Chuẩn hoá khoảng trắng của view. Nếu CSS của dự án khiến không thể bảo đảm an toàn, KHÔNG làm gì và nói rõ vì sao.
pub fn condense(view: &mut View, facts: &CssFacts) -> CondenseReport {
    let before = count_text(&view.children);
    // nội dung của view con không biết lúc biên dịch (có thể là khối) nên không thể chắc khoảng trắng quanh nó có an toàn để gộp
    if has_include(&view.children) {
        return CondenseReport { applied: false, disabled_reason: Some("view chứa @include: nội dung view con không biết lúc biên dịch".into()), text_nodes_before: before, text_nodes_after: before };
    }
    if let Some(reason) = facts.blocks_condensing() {
        return CondenseReport { applied: false, disabled_reason: Some(reason.into()), text_nodes_before: before, text_nodes_after: before };
    }
    // Gốc view được xem như cha dạng khối: trình duyệt dựng view vào một phần tử chứa dạng khối.
    view.children = children(std::mem::take(&mut view.children), true, false, facts);
    CondenseReport { applied: true, disabled_reason: None, text_nodes_before: before, text_nodes_after: count_text(&view.children) }
}

/// `parent_block`: cha là khối (hoặc gốc). `preserve`: đang trong vùng giữ nguyên khoảng trắng.
fn children(nodes: Vec<Node>, parent_block: bool, preserve: bool, facts: &CssFacts) -> Vec<Node> {
    // 1. đệ quy xuống con và gộp các Text liền nhau (parser sinh riêng thụt lề và `\n`)
    let mut merged: Vec<Node> = Vec::new();
    for n in nodes {
        let n = match n {
            Node::Element(mut el) => {
                let keep = preserve || preserves(&el, facts);
                let block = is_block(&el, facts);
                el.children = children(std::mem::take(&mut el.children), block, keep, facts);
                Node::Element(el)
            }
            // nhánh `@if` giữ nguyên ngữ cảnh của cha: nội dung nhánh nằm trong cùng cha
            Node::If(mut b) => {
                for (_, body) in &mut b.branches {
                    *body = children(std::mem::take(body), parent_block, preserve, facts);
                }
                Node::If(b)
            }
            // thân vòng lặp cũng nằm trong cùng cha
            Node::Foreach(mut f) => {
                f.children = children(std::mem::take(&mut f.children), parent_block, preserve, facts);
                Node::Foreach(f)
            }
            // vùng của layout: nội dung đứng giữa khối nên coi cha là khối
            Node::Block { name, children: c, src, registered } => Node::Block { name, children: children(c, true, false, facts), src, registered },
            Node::LongSection { name, children: c, src, registered } => Node::LongSection { name, children: children(c, true, false, facts), src, registered },
            other => other,
        };
        match (merged.last_mut(), n) {
            (Some(Node::Text(prev)), Node::Text(t)) => prev.push_str(&t),
            (_, n) => merged.push(n),
        }
    }
    if preserve {
        return merged;
    }

    // 2. quyết định từng nút text theo hàng xóm
    let neighbour_block = |n: Option<&Node>| matches!(n, Some(Node::Element(e)) if is_block(e, facts));
    let len = merged.len();
    let mut out: Vec<Node> = Vec::with_capacity(len);
    for i in 0..len {
        let (prev, next) = (if i > 0 { merged.get(i - 1) } else { None }, merged.get(i + 1));
        let at_start = i == 0;
        let at_end = i + 1 == len;
        match &merged[i] {
            Node::Text(t) => {
                let trim_left = (at_start && parent_block) || neighbour_block(prev);
                let trim_right = (at_end && parent_block) || neighbour_block(next);
                if is_ws(t) {
                    if trim_left || trim_right {
                        continue; // CSS bỏ khoảng trắng này
                    }
                    out.push(Node::Text(" ".into()));
                } else {
                    let mut s = collapse(t);
                    if trim_left {
                        s = s.trim_start_matches(' ').to_string();
                    }
                    if trim_right {
                        s = s.trim_end_matches(' ').to_string();
                    }
                    out.push(Node::Text(s));
                }
            }
            other => out.push(other.clone()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::parse_view;

    fn run(t: &str) -> Vec<Node> {
        run_with(t, &CssFacts::assume_no_css()).0
    }

    fn run_with(t: &str, facts: &CssFacts) -> (Vec<Node>, CondenseReport) {
        let mut v = parse_view(t).unwrap();
        let r = condense(&mut v, facts);
        (v.children, r)
    }

    fn texts(nodes: &[Node]) -> Vec<String> {
        nodes.iter().filter_map(|n| if let Node::Text(t) = n { Some(t.clone()) } else { None }).collect()
    }

    #[test]
    fn indentation_between_blocks_disappears() {
        let nodes = run("<div>\n    <p>a</p>\n    <p>b</p>\n</div>");
        let Node::Element(div) = &nodes[0] else { panic!() };
        assert!(texts(&div.children).is_empty(), "{:?}", div.children);
    }

    #[test]
    fn inline_siblings_keep_one_space_so_layout_is_unchanged() {
        let nodes = run("<p>\n  <b>a</b>\n  <b>b</b>\n</p>");
        let Node::Element(p) = &nodes[0] else { panic!() };
        // `<b>a</b> <b>b</b>`: một dấu cách GIỮ LẠI giữa hai phần tử inline
        assert_eq!(texts(&p.children), vec![" "]);
    }

    #[test]
    fn runs_collapse_and_edges_of_block_are_trimmed() {
        let nodes = run("<p>  nhiều    dấu\n  cách  </p>");
        let Node::Element(p) = &nodes[0] else { panic!() };
        assert_eq!(texts(&p.children), vec!["nhiều dấu cách"]);
    }

    #[test]
    fn echo_neighbours_keep_their_spaces() {
        let nodes = run("<span>{{ a }} và {{ b }}</span>");
        let Node::Element(s) = &nodes[0] else { panic!() };
        assert_eq!(texts(&s.children), vec![" và "]);
    }

    #[test]
    fn if_branches_follow_the_container() {
        let nodes = run("<div>\n  @if(a)\n    <p>x</p>\n  @endif\n</div>");
        let Node::Element(div) = &nodes[0] else { panic!() };
        let Node::If(b) = &div.children[0] else { panic!("{:?}", div.children) };
        assert_eq!(b.branches[0].1.len(), 1); // chỉ còn <p>
    }
}

#[cfg(test)]
mod safety_tests {
    use super::*;
    use crate::view::parse_view;

    fn run_with(t: &str, css: &str) -> (Vec<Node>, CondenseReport) {
        let mut v = parse_view(t).unwrap();
        let facts = if css.is_empty() { CssFacts::assume_no_css() } else { CssFacts::from_sources(&[css]) };
        let r = condense(&mut v, &facts);
        (v.children, r)
    }
    fn texts(nodes: &[Node]) -> Vec<String> {
        nodes.iter().filter_map(|n| if let Node::Text(t) = n { Some(t.clone()) } else { None }).collect()
    }

    #[test]
    fn css_inline_block_on_a_block_tag_keeps_the_gap() {
        let html = "<ul>\n  <li>a</li>\n  <li>b</li>\n</ul>";
        // không CSS: khoảng trắng giữa `li` bị bỏ (đúng, vì li là khối)
        let (n, _) = run_with(html, "");
        let Node::Element(ul) = &n[0] else { panic!() };
        assert!(texts(&ul.children).is_empty());
        // CSS biến li thành inline-block: khe giữa hai li PHẢI còn
        let (n, _) = run_with(html, "li{display:inline-block}");
        let Node::Element(ul) = &n[0] else { panic!() };
        assert_eq!(texts(&ul.children), vec![" "]);
        // cùng kết quả khi khai theo class
        let (n, _) = run_with("<div>\n<div class=\"chip\">a</div>\n<div class=\"chip\">b</div>\n</div>", ".chip{display:inline-block}");
        let Node::Element(d) = &n[0] else { panic!() };
        assert_eq!(texts(&d.children), vec![" "]);
    }

    #[test]
    fn css_pre_keeps_text_verbatim_for_the_whole_subtree() {
        let html = "<div class=\"poem\">\n  dòng 1\n    dòng 2\n  <b>x</b>\n</div>";
        let (n, _) = run_with(html, ".poem{white-space:pre-wrap}");
        let Node::Element(d) = &n[0] else { panic!() };
        assert_eq!(texts(&d.children)[0], "\n  dòng 1\n    dòng 2\n  ");
        let (n, _) = run_with(html, "");
        let Node::Element(d) = &n[0] else { panic!() };
        assert_eq!(texts(&d.children)[0], "dòng 1 dòng 2 ");
    }

    #[test]
    fn css_pre_by_tag_preserves_the_subtree() {
        let (n, _) = run_with("<div>\n<blockquote>\n  a\n    b\n</blockquote>\n</div>", "blockquote{white-space:pre-line}");
        let Node::Element(d) = &n[0] else { panic!() };
        let Node::Element(q) = &d.children[0] else { panic!("{:?}", d.children) };
        assert_eq!(texts(&q.children), vec!["\n  a\n    b\n"]);
    }

    #[test]
    fn explicit_directives_override() {
        let (n, _) = run_with("<div #preserve>\n  a\n    b\n</div>", "");
        let Node::Element(d) = &n[0] else { panic!() };
        assert_eq!(texts(&d.children), vec!["\n  a\n    b\n"]);
        let (n, _) = run_with("<div>\n<p #inline>a</p>\n<p #inline>b</p>\n</div>", "");
        let Node::Element(d) = &n[0] else { panic!() };
        assert_eq!(texts(&d.children), vec![" "]);
    }

    #[test]
    fn unresolvable_css_disables_condensing_and_says_why() {
        let (n, r) = run_with("<div>\n  <p>a</p>\n</div>", "*{white-space:pre}");
        assert!(!r.applied && r.disabled_reason.is_some());
        // cây nguyên vẹn, y như parser sinh ra
        assert_eq!(n, parse_view("<div>\n  <p>a</p>\n</div>").unwrap().children);
    }

    #[test]
    fn report_counts_text_nodes() {
        let (_, r) = run_with("<div>\n  <p>a</p>\n  <p>b</p>\n</div>", "");
        assert!(r.applied && r.text_nodes_before > r.text_nodes_after);
    }
}

#[cfg(test)]
mod id_and_dynamic_tests {
    use super::*;
    use crate::view::parse_view;

    fn run(t: &str, css: &str) -> Vec<Node> {
        let mut v = parse_view(t).unwrap();
        condense(&mut v, &CssFacts::from_sources(&[css]));
        v.children
    }
    fn gap(nodes: &[Node]) -> usize {
        let Node::Element(parent) = &nodes[0] else { panic!() };
        parent.children.iter().filter(|n| matches!(n, Node::Text(_))).count()
    }

    #[test]
    fn id_selectors_keep_the_gap_between_inline_blocks() {
        let html = "<div>\n<div id=\"a\">1</div>\n<div id=\"b\">2</div>\n</div>";
        assert_eq!(gap(&run(html, "")), 0 + 0);
        assert_eq!(gap(&run(html, "#a,#b{display:inline-block}")), 1);
        // id khác không bị ảnh hưởng
        assert_eq!(gap(&run(html, "#zzz{display:inline-block}")), 0);
    }

    #[test]
    fn dynamic_class_or_id_is_treated_as_possibly_matching() {
        let dynamic = "<div>\n<div class=\"{{ c }}\">1</div>\n<div class=\"{{ c }}\">2</div>\n</div>";
        // có quy tắc inline theo class ở đâu đó → không dám bỏ khe
        assert_eq!(gap(&run(dynamic, ".chip{display:inline-block}")), 1);
        // dự án không có quy tắc inline theo class nào → bỏ khe được
        assert_eq!(gap(&run(dynamic, ".x{color:red}")), 0);
        // class động + white-space theo class ở đâu đó → giữ nguyên nội dung
        let pre = "<div class=\"{{ c }}\">\n  a\n    b\n</div>";
        let n = run(pre, ".poem{white-space:pre}");
        let Node::Element(d) = &n[0] else { panic!() };
        assert!(matches!(&d.children[0], Node::Text(t) if t == "\n  a\n    b\n"));
        // id động tương tự
        let idd = "<div>\n<div id=\"{{ k }}\">1</div>\n<div id=\"{{ k }}\">2</div>\n</div>";
        assert_eq!(gap(&run(idd, "#a{display:inline-block}")), 1);
    }
}
