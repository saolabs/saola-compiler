use crate::expr::{Expr, TemplatePart};

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub children: Vec<Node>,
    /// `@extends(layout[, {dữ liệu}])`. Khi có, chỉ `@block/@section` ở gốc được phát; mọi thứ khác ở gốc bị bỏ (như PHP).
    pub extends: Option<Extends>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Extends {
    pub layout: Layout,
    /// Cặp `khoá: giá trị` của object dữ liệu truyền cho layout.
    pub data: Vec<(String, Expr)>,
}

/// Tên layout. `Literal('layouts.x')` → `__layout__ + 'layouts.x'`; `Concat` là chuỗi nối `+` của định danh và chuỗi (vd `__base__ + 'layouts.shell'`),
/// giữ nguyên chữ viết của từng mảnh như PHP.
#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    Literal(String),
    Concat(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Element(Element),
    /// Văn bản nguyên văn (còn entity); emitter giải mã.
    Text(String),
    Echo { expr: Expr, escaped: bool },
    If(IfBlock),
    Foreach(Foreach),
    Include(Include),
    /// `@useBlock('tên')` / `@blockOutlet('tên')`: chỗ layout nhận nội dung `@block` của trang con.
    BlockOutlet(String),
    /// `@children`: chỗ component nhận nội dung con do nơi dùng truyền vào (tối đa một mỗi view).
    Children,
    /// `@slot('tên')`: chỗ nhận slot có tên (`@children` = slot `default`). Dữ liệu ngầm `__SLOT_tên__`.
    Slot(String),
    /// nội dung của một slot có tên, do `#slot="tên"` trên con trực tiếp của thẻ component sinh ra (`@fill('tên')…@endfill`)
    Fill { name: String, children: Vec<Node> },
    /// Dấu nội bộ của parser: thẻ kế tiếp mang `#case`/`#default` (`None`). Không bao giờ ra khỏi parser.
    CaseMark(Option<Expr>),
    /// `@block('tên') … @endblock` ở gốc của view có `@extends`: nội dung điền vào vùng của layout. Id hydrate bên trong có tiền tố `s<tên>-`.
    Block { name: String, children: Vec<Node>, src: String, registered: bool },
    /// `@section('tên', biểu_thức)`: giá trị ngắn (meta title…).
    Section { name: String, value: Expr, src: String },
    /// `@section('tên') … @endsection`: section nhiều dòng (HTML); khác `Block` ở chỗ không đổi tiền tố id.
    LongSection { name: String, children: Vec<Node>, src: String, registered: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub tag: String,
    pub void: bool,
    /// Class tĩnh, theo thứ tự.
    pub classes: Vec<String>,
    /// Mỗi token class có `{{ }}` là một mục động riêng (`class="a-{{ x }} b"` → tĩnh `b` + động `a-${x}`).
    pub dynamic_classes: Vec<AttrTemplate>,
    /// Mục của `@class({'a', 'b': cond})` theo thứ tự nguồn (đứng sau class tĩnh/động của `class=`).
    pub class_items: Vec<ClassItem>,
    /// Thuộc tính HTML theo thứ tự nguồn (emitter đưa tĩnh lên trước, động sau, như PHP).
    pub attrs: Vec<Attr>,
    /// Thuộc tính boolean của DOM qua `@disabled(…)`, `@checked(…)`…
    pub props: Vec<PropBinding>,
    pub events: Vec<EventBinding>,
    /// `#preserve`: giữ nguyên khoảng trắng của cả cây con khi chuẩn hoá HTML.
    /// `@bind(tên)`: ràng buộc hai chiều ô nhập với state `tên` → `bind: { key: 'tên' }`.
    pub bind: Option<String>,
    /// `@transition('tên')`: lớp enter/leave của client.
    pub transition: Option<String>,
    pub preserve: bool,
    /// `#inline`: coi phần tử là inline-level dù thẻ mặc định là khối (khi CSS đổi `display`).
    pub inline: bool,
    pub children: Vec<Node>,
    /// `<textarea>`: nội dung là văn bản có nội suy, không có phần tử con. Bộ phát đưa nó vào tùy chọn `content` thay vì mảng con.
    pub content: Option<Vec<Content>>,
}

/// Mảnh nội dung của `<textarea>`.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// Văn bản nguyên văn (còn entity), có thể chứa xuống dòng.
    Text(String),
    Echo { expr: Expr, escaped: bool },
}

/// `@click(setCount(count + 1))` → `name: "click"`, `handler` là các lệnh của handler.
#[derive(Clone, Debug, PartialEq)]
pub struct EventBinding {
    pub name: String,
    pub handler: Vec<Expr>,
    /// `@submit.prevent(…)`: chỉ nhận `prevent`, `stop`, `self`, `once` (tên khác bị PHP bỏ qua lặng lẽ), theo thứ tự nguồn.
    pub modifiers: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IfBlock {
    /// `@switch(expr)`: khối là `switch`, `cond` của nhánh là giá trị `@case`, `None` là `@default`.
    pub switch: Option<Expr>,
    /// `cond = None` là nhánh `@else`.
    pub branches: Vec<(Option<Expr>, Vec<Node>)>,
}

/// Chuỗi có chỗ nội suy `{{ expr }}`: văn bản nguyên văn xen kẽ biểu thức.
#[derive(Clone, Debug, PartialEq)]
pub struct AttrTemplate {
    pub parts: Vec<TemplatePart>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    pub name: String,
    pub value: AttrValue,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AttrValue {
    /// Thuộc tính không có giá trị (`disabled`, `hidden`).
    True,
    /// Giá trị tĩnh nguyên văn (KHÔNG giải mã entity — đúng như compiler PHP).
    Static(String),
    Binding(AttrTemplate),
}

impl Element {
    /// `@disabled(e)`, `disabled="{{ e }}"` → `Some(Some(e))`; `disabled` tĩnh → `Some(None)`.
    pub fn disabled(&self) -> Option<Option<&Expr>> {
        if let Some(p) = self.props.iter().find(|p| p.name == "disabled") {
            return Some(Some(&p.expr));
        }
        self.attrs.iter().find(|a| a.name == "disabled").map(|a| match &a.value {
            AttrValue::Binding(t) => match t.parts.as_slice() {
                [TemplatePart::Expr(x)] => Some(x),
                _ => None,
            },
            _ => None,
        })
    }
}

/// `@disabled(n > 1)` → thuộc tính DOM `disabled` ràng buộc với biểu thức.
#[derive(Clone, Debug, PartialEq)]
pub struct PropBinding {
    pub name: String,
    pub expr: Expr,
}

/// `@foreach(nguồn as item)` … `@endforeach`, kèm `@key(biểu thức)` tuỳ chọn ở đầu thân.
#[derive(Clone, Debug, PartialEq)]
pub struct Foreach {
    pub source: Expr,
    pub item: String,
    /// `@key(…)`: khoá nhận diện dòng (thay `__loopIdentity` trong id và đưa vào tham số khoá của `__foreach`).
    pub key: Option<Expr>,
    pub children: Vec<Node>,
    /// `@for(i = a; i < b; i++)`: vòng đếm (`item` là biến đếm, `source` không dùng).
    pub count: Option<CountLoop>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CountLoop {
    pub start: Expr,
    /// `<` hoặc `<=`
    pub op: String,
    pub end: Expr,
}

/// `@include(đường_dẫn, {khoá: giá_trị, …})`: nhúng view con. Dữ liệu truyền xuống là các cặp tên → biểu thức.
#[derive(Clone, Debug, PartialEq)]
pub struct Include {
    pub path: Expr,
    pub data: Vec<(String, Expr)>,
    /// `on$tên: (đối_số) => …` của dữ liệu: callback của view con, truyền làm đối số thứ sáu của `this.include`.
    pub listeners: Vec<(String, Expr)>,
    /// thẻ component có nội dung (`<tên>…</tên>` hoặc `@importInclude`): truyền xuống làm `__ONE_CHILDREN_CONTENT__`
    pub children: Vec<Node>,
    /// khoá của thuộc tính TĨNH `tên="giá trị"` trên thẻ component: PHP in `"giá trị"` (hoặc `` `giá trị` `` khi có dấu chấm), không phải `'giá trị'`
    pub static_keys: Vec<String>,
}

/// Một mục của `@class`: tên class (có thể nhiều token) và điều kiện bật (`None` = luôn bật).
#[derive(Clone, Debug, PartialEq)]
pub struct ClassItem {
    pub name: String,
    pub cond: Option<Expr>,
}

impl Node {
    /// `@section('meta:…', giá_trị)` ngắn: dữ liệu `<head>` (tiêu đề, mô tả…) — hợp lệ cả ở gốc view KHÔNG `@extends`,
    /// vì runtime đẩy nó thẳng vào `<head>` và trang SSR đã kế thừa view hệ thống.
    pub fn head_section(&self) -> Option<(&str, &Expr)> {
        match self {
            Node::Section { name, value, .. } if name.starts_with("meta:") => Some((name, value)),
            _ => None,
        }
    }
}

impl Include {
    /// Nội dung con tách theo slot: `(mặc định, [(tên, nội dung)])`. Nhiều con cùng `#slot` gộp theo thứ tự.
    /// Slot mặc định chỉ có khoảng trắng (thẻ chỉ chứa các `#slot`) coi như không truyền.
    pub fn slots(&self) -> (Vec<Node>, Vec<(String, Vec<Node>)>) {
        let (mut default, mut named): (Vec<Node>, Vec<(String, Vec<Node>)>) = (Vec::new(), Vec::new());
        for n in &self.children {
            match n {
                Node::Fill { name, children } => match named.iter_mut().find(|(k, _)| k == name) {
                    Some((_, c)) => c.extend(children.iter().cloned()),
                    None => named.push((name.clone(), children.clone())),
                },
                other => default.push(other.clone()),
            }
        }
        if !named.is_empty() && default.iter().all(|n| matches!(n, Node::Text(t) if t.trim().is_empty())) {
            default.clear();
        }
        (default, named)
    }
}
