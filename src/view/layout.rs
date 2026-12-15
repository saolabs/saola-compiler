//! Giải `@extends` lúc biên dịch cho đích không có `@extends` (native). Xem `docs/NATIVE_CODEGEN_PLAN_2026-12-09.md` §2.2.
//!
//! Từ một trang, truy ngược chuỗi layout đến layout gốc, kiểm tra mỗi `@block` của lớp con có chỗ trống (`@useBlock` /
//! `@blockOutlet`) ở lớp cha, rồi cho phép dựng cây phẳng từ gốc xuống (`Chain::flatten`) hoặc đọc từng lớp (`Chain::layers`)
//! để phát mỗi layout thành một view riêng có tham số cho từng chỗ trống.
use super::ast::{Extends, Layout, Node, View};
use crate::expr::Expr;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub enum LayoutError {
    /// Tên layout còn mảnh động (`@extends($x)`): đích native cần tên cố định lúc biên dịch.
    Dynamic { from: String, piece: String },
    NotFound { layout: String, from: String },
    /// `a → b → a`.
    Cycle(Vec<String>),
    /// `@block('x')` ở `child` mà `layout` không có chỗ trống `x`.
    UnknownOutlet { layout: String, child: String, block: String },
}

impl std::fmt::Display for LayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Dynamic { from, piece } => write!(f, "{from}: tên layout không cố định được lúc biên dịch (`{piece}`)"),
            Self::NotFound { layout, from } => write!(f, "{from}: không tìm thấy layout `{layout}`"),
            Self::Cycle(path) => write!(f, "layout kế thừa vòng: {}", path.join(" → ")),
            Self::UnknownOutlet { layout, child, block } => write!(f, "{child}: @block('{block}') không có chỗ trống cùng tên trong layout `{layout}`"),
        }
    }
}
impl std::error::Error for LayoutError {}

/// Một bậc của chuỗi: trang, layout giữa, hoặc layout gốc.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub name: String,
    pub view: View,
    /// Tên (đã cố định) của layout mà bậc này kế thừa; `None` ở layout gốc.
    pub parent: Option<String>,
    /// Dữ liệu của `@extends(layout, {…})` truyền cho `parent`.
    pub data: Vec<(String, Expr)>,
}

impl Layer {
    /// Các `@block` bậc này điền vào chỗ trống của `parent`.
    pub fn blocks(&self) -> Vec<(&str, &[Node])> {
        self.view.children.iter().filter_map(|n| if let Node::Block { name, children, .. } = n { Some((name.as_str(), children.as_slice())) } else { None }).collect()
    }

    /// Chỗ trống mà bậc con có thể điền: ở layout gốc là mọi `@useBlock` trong cây; ở layout giữa là các chỗ nằm trong nội dung `@block` của nó
    /// (phần còn lại ngoài `@block` bị bỏ khi có `@extends`).
    pub fn outlets(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.parent.is_some() {
            for (_, children) in self.blocks() {
                collect_outlets(children, &mut out);
            }
        } else {
            collect_outlets(&self.view.children, &mut out);
        }
        out
    }
}

/// Kết quả: `layers[0]` là trang, `layers.last()` là layout gốc.
#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    pub layers: Vec<Layer>,
    /// Điều không sai nhưng nhiều khả năng là lỗi của tác giả: chỗ trống bỏ trống, nội dung ngoài `@block` bị bỏ, `@block` trùng tên.
    pub warnings: Vec<String>,
}

/// `load(tên)` trả view của layout (đã `parse_view`); `consts` gấp các mảnh định danh của tên layout (vd `__base__` → `web.`).
pub fn resolve(page: View, page_name: &str, load: &dyn Fn(&str) -> Option<View>, consts: &HashMap<String, String>) -> Result<Chain, LayoutError> {
    let mut layers = vec![Layer { name: page_name.to_string(), view: page, parent: None, data: vec![] }];
    let mut seen: HashSet<String> = HashSet::from([page_name.to_string()]);
    let mut warnings = Vec::new();
    while let Some(ext) = layers.last().and_then(|l| l.view.extends.clone()) {
        let from = layers.last().map(|l| l.name.clone()).unwrap_or_default();
        let name = fold_name(&ext, &from, consts)?;
        if !seen.insert(name.clone()) {
            let mut path: Vec<String> = layers.iter().map(|l| l.name.clone()).collect();
            path.push(name);
            return Err(LayoutError::Cycle(path));
        }
        let view = load(&name).ok_or_else(|| LayoutError::NotFound { layout: name.clone(), from: from.clone() })?;
        if let Some(last) = layers.last_mut() {
            last.parent = Some(name.clone());
            last.data = ext.data;
        }
        layers.push(Layer { name, view, parent: None, data: vec![] });
    }
    for i in 0..layers.len() {
        let layer = &layers[i];
        if layer.parent.is_some() {
            let stray = layer.view.children.iter().any(|n| match n {
                Node::Block { .. } | Node::Section { .. } | Node::LongSection { .. } => false,
                Node::Text(t) => !t.trim().is_empty(),
                _ => true,
            });
            if stray {
                warnings.push(format!("{}: nội dung ngoài @block/@section bị bỏ vì có @extends", layer.name));
            }
        }
        let mut names = HashSet::new();
        for (block, _) in layer.blocks() {
            if !names.insert(block) {
                warnings.push(format!("{}: @block('{block}') xuất hiện nhiều lần", layer.name));
            }
        }
        let Some(parent) = layers.get(i + 1) else { continue };
        let available = parent.outlets();
        for (block, _) in layer.blocks() {
            if !available.iter().any(|o| o == block) {
                return Err(LayoutError::UnknownOutlet { layout: parent.name.clone(), child: layer.name.clone(), block: block.to_string() });
            }
        }
        let filled: HashSet<&str> = layer.blocks().into_iter().map(|(n, _)| n).collect();
        let mut reported = HashSet::new();
        for outlet in &available {
            if !filled.contains(outlet.as_str()) && reported.insert(outlet.clone()) {
                warnings.push(format!("{}: chỗ trống `{outlet}` của layout `{}` không được điền", layer.name, parent.name));
            }
        }
    }
    Ok(Chain { layers, warnings })
}

impl Chain {
    /// Cây phẳng, không còn `@extends`: bắt đầu từ layout gốc, lần lượt thay chỗ trống bằng `@block` của từng bậc con đến trang.
    /// Chỗ trống không ai điền biến mất (như phía web).
    pub fn flatten(&self) -> View {
        let Some(root) = self.layers.last() else { return View { children: vec![], extends: None } };
        let mut current = root.view.children.clone();
        for layer in self.layers.iter().rev().skip(1) {
            let blocks: HashMap<&str, &[Node]> = layer.blocks().into_iter().collect();
            current = substitute(&current, &blocks);
        }
        current = substitute(&current, &HashMap::new());
        View { children: current, extends: None }
    }

    /// `@section` của cả chuỗi (tiêu đề, meta…); bậc gần trang hơn thắng khi trùng tên.
    pub fn sections(&self) -> Vec<&Node> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for layer in &self.layers {
            for node in &layer.view.children {
                if let Node::Section { name, .. } | Node::LongSection { name, .. } = node
                    && seen.insert(name.as_str())
                {
                    out.push(node);
                }
            }
        }
        out
    }
}

fn fold_name(ext: &Extends, from: &str, consts: &HashMap<String, String>) -> Result<String, LayoutError> {
    match &ext.layout {
        Layout::Literal(name) => Ok(name.clone()),
        Layout::Concat(pieces) => {
            let mut name = String::new();
            for piece in pieces {
                let piece = piece.trim();
                let quoted = piece.len() >= 2 && (piece.starts_with('\'') || piece.starts_with('"')) && piece.ends_with(piece.chars().next().unwrap_or('\''));
                if quoted {
                    name.push_str(&piece[1..piece.len() - 1]);
                } else if let Some(value) = consts.get(piece) {
                    name.push_str(value);
                } else {
                    return Err(LayoutError::Dynamic { from: from.to_string(), piece: piece.to_string() });
                }
            }
            Ok(name)
        }
    }
}

fn collect_outlets(nodes: &[Node], out: &mut Vec<String>) {
    for node in nodes {
        match node {
            Node::BlockOutlet(name) => out.push(name.clone()),
            Node::Element(e) => collect_outlets(&e.children, out),
            Node::If(i) => i.branches.iter().for_each(|(_, body)| collect_outlets(body, out)),
            Node::Foreach(f) => collect_outlets(&f.children, out),
            Node::Include(i) => collect_outlets(&i.children, out),
            Node::Block { children, .. } | Node::LongSection { children, .. } | Node::Fill { children, .. } => collect_outlets(children, out),
            _ => {}
        }
    }
}

/// Thay mỗi `BlockOutlet(n)` bằng `blocks[n]` (hoặc bỏ nếu không có). Không đi vào nội dung vừa chèn.
fn substitute(nodes: &[Node], blocks: &HashMap<&str, &[Node]>) -> Vec<Node> {
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        match node {
            Node::BlockOutlet(name) => {
                if let Some(content) = blocks.get(name.as_str()) {
                    out.extend(content.iter().cloned());
                }
            }
            Node::Element(e) => {
                let mut e = e.clone();
                e.children = substitute(&e.children, blocks);
                out.push(Node::Element(e));
            }
            Node::If(i) => {
                let mut i = i.clone();
                for (_, body) in &mut i.branches {
                    *body = substitute(body, blocks);
                }
                out.push(Node::If(i));
            }
            Node::Foreach(f) => {
                let mut f = f.clone();
                f.children = substitute(&f.children, blocks);
                out.push(Node::Foreach(f));
            }
            Node::Include(i) => {
                let mut i = i.clone();
                i.children = substitute(&i.children, blocks);
                out.push(Node::Include(i));
            }
            Node::Fill { name, children } => out.push(Node::Fill { name: name.clone(), children: substitute(children, blocks) }),
            other => out.push(other.clone()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::parse_view;

    fn views(sources: &[(&str, &str)]) -> HashMap<String, View> {
        sources.iter().map(|(n, s)| (n.to_string(), parse_view(s).unwrap_or_else(|e| panic!("{n}: {e}")))).collect()
    }

    fn run(page: &str, layouts: &[(&str, &str)]) -> Result<Chain, LayoutError> {
        let map = views(layouts);
        resolve(parse_view(page).unwrap(), "page", &|n| map.get(n).cloned(), &HashMap::from([("__base__".to_string(), "web.".to_string())]))
    }

    fn text(v: &View) -> String {
        fn go(nodes: &[Node], out: &mut String) {
            for n in nodes {
                match n {
                    Node::Text(t) => out.push_str(t.trim()),
                    Node::Element(e) => {
                        out.push_str(&format!("<{}>", e.tag));
                        go(&e.children, out);
                        out.push_str(&format!("</{}>", e.tag));
                    }
                    Node::BlockOutlet(n) => out.push_str(&format!("[{n}]")),
                    _ => {}
                }
            }
        }
        let mut s = String::new();
        go(&v.children, &mut s);
        s
    }

    const ROOT: &str = "<div class=\"shell\"><header>h</header>@useBlock('content')<aside>@useBlock('side')</aside></div>";

    #[test]
    fn a_page_fills_the_outlets_of_its_layout() {
        let chain = run("@extends('layouts.main')\n@block('content')<p>hello</p>@endblock", &[("layouts.main", ROOT)]).unwrap();
        assert_eq!(chain.layers.len(), 2);
        assert_eq!(text(&chain.flatten()), "<div><header>h</header><p>hello</p><aside></aside></div>");
        assert_eq!(chain.warnings, vec!["page: chỗ trống `side` của layout `layouts.main` không được điền"]);
    }

    #[test]
    fn a_page_without_extends_is_its_own_chain() {
        let chain = run("<p>x</p>", &[]).unwrap();
        assert_eq!(chain.layers.len(), 1);
        assert_eq!(text(&chain.flatten()), "<p>x</p>");
    }

    #[test]
    fn three_levels_fill_from_the_root_down() {
        let layouts = [
            ("layouts.root", "<html>@useBlock('body')</html>"),
            ("layouts.app", "@extends('layouts.root')\n@block('body')\n<nav>n</nav><main>@useBlock('content')</main>\n@endblock"),
        ];
        let chain = run("@extends('layouts.app')\n@block('content')<p>page</p>@endblock", &layouts).unwrap();
        assert_eq!(chain.layers.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["page", "layouts.app", "layouts.root"]);
        assert_eq!(text(&chain.flatten()), "<html><nav>n</nav><main><p>page</p></main></html>");
        assert!(chain.warnings.is_empty(), "{:?}", chain.warnings);
        assert_eq!(chain.layers[1].outlets(), ["content"]);
        assert_eq!(chain.layers[2].outlets(), ["body"]);
    }

    #[test]
    fn extends_data_goes_to_the_parent() {
        let chain = run("@extends('layouts.main', { title: 'Hi' })\n@block('content')x@endblock", &[("layouts.main", ROOT)]).unwrap();
        assert_eq!(chain.layers[0].parent.as_deref(), Some("layouts.main"));
        assert_eq!(chain.layers[0].data.len(), 1);
        assert_eq!(chain.layers[0].data[0].0, "title");
    }

    #[test]
    fn a_block_without_an_outlet_is_an_error() {
        let err = run("@extends('layouts.main')\n@block('footer')x@endblock", &[("layouts.main", ROOT)]).unwrap_err();
        assert_eq!(err, LayoutError::UnknownOutlet { layout: "layouts.main".into(), child: "page".into(), block: "footer".into() });
    }

    #[test]
    fn a_missing_layout_names_who_asked() {
        let err = run("@extends('layouts.nope')\n@block('content')x@endblock", &[]).unwrap_err();
        assert_eq!(err, LayoutError::NotFound { layout: "layouts.nope".into(), from: "page".into() });
    }

    #[test]
    fn a_cycle_is_reported_with_its_path() {
        let layouts = [
            ("a", "@extends('b')\n@block('x')\n<i>@useBlock('y')</i>\n@endblock"),
            ("b", "@extends('a')\n@block('x')\n<b>@useBlock('y')</b>\n@endblock"),
        ];
        let err = run("@extends('a')\n@block('y')z@endblock", &layouts).unwrap_err();
        assert_eq!(err, LayoutError::Cycle(vec!["page".into(), "a".into(), "b".into(), "a".into()]));
    }

    #[test]
    fn concat_names_fold_known_constants_and_reject_unknown_ones() {
        let layouts = [("web.layouts.shell", ROOT)];
        let chain = run("@extends(__base__ + 'layouts.shell')\n@block('content')x@endblock", &layouts).unwrap();
        assert_eq!(chain.layers[1].name, "web.layouts.shell");
        let err = run("@extends(other + 'layouts.shell')\n@block('content')x@endblock", &layouts).unwrap_err();
        assert!(matches!(err, LayoutError::Dynamic { ref piece, .. } if piece == "other"), "{err:?}");
    }

    #[test]
    fn content_outside_blocks_and_repeated_blocks_are_warned() {
        let chain = run("@extends('layouts.main')\n<p>lost</p>\n@block('content')a@endblock\n@block('content')b@endblock", &[("layouts.main", ROOT)]).unwrap();
        assert!(chain.warnings.iter().any(|w| w.contains("ngoài @block")), "{:?}", chain.warnings);
        assert!(chain.warnings.iter().any(|w| w.contains("nhiều lần")), "{:?}", chain.warnings);
    }

    #[test]
    fn sections_come_from_the_nearest_layer() {
        let layouts = [("layouts.main", "@section('title', 'Default')\n<div>@useBlock('content')</div>")];
        let chain = run("@extends('layouts.main')\n@section('title', 'Mine')\n@block('content')x@endblock", &layouts).unwrap();
        let titles: Vec<&Node> = chain.sections();
        assert_eq!(titles.len(), 1);
        assert!(matches!(titles[0], Node::Section { value: Expr::Str(s), .. } if s == "Mine"), "{:?}", titles[0]);
    }

    #[test]
    fn outlets_inside_foreach_are_found_and_filled() {
        let root = "<ul>@foreach(items as item)<li>@useBlock('row')</li>@endforeach</ul>";
        let chain = run("@extends('layouts.list')\n@block('row')<b>r</b>@endblock", &[("layouts.list", root)]).unwrap();
        let mut found = false;
        fn walk(nodes: &[Node], found: &mut bool) {
            for n in nodes {
                match n {
                    Node::Element(e) if e.tag == "b" => *found = true,
                    Node::Element(e) => walk(&e.children, found),
                    Node::Foreach(f) => walk(&f.children, found),
                    _ => {}
                }
            }
        }
        walk(&chain.flatten().children, &mut found);
        assert!(found);
    }
}
