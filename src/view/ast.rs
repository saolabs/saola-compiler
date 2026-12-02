use crate::expr::{Expr, TemplatePart};

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub children: Vec<Node>,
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
    pub preserve: bool,
    /// `#inline`: coi phần tử là inline-level dù thẻ mặc định là khối (khi CSS đổi `display`).
    pub inline: bool,
    pub children: Vec<Node>,
}

/// `@click(setCount(count + 1))` → `name: "click"`, `handler` là các lệnh của handler.
#[derive(Clone, Debug, PartialEq)]
pub struct EventBinding {
    pub name: String,
    pub handler: Vec<Expr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IfBlock {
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
}

/// `@include(đường_dẫn, {khoá: giá_trị, …})`: nhúng view con. Dữ liệu truyền xuống là các cặp tên → biểu thức.
#[derive(Clone, Debug, PartialEq)]
pub struct Include {
    pub path: Expr,
    pub data: Vec<(String, Expr)>,
}

/// Một mục của `@class`: tên class (có thể nhiều token) và điều kiện bật (`None` = luôn bật).
#[derive(Clone, Debug, PartialEq)]
pub struct ClassItem {
    pub name: String,
    pub cond: Option<Expr>,
}
