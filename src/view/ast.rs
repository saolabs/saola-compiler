use crate::expr::Expr;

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
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub tag: String,
    pub void: bool,
    pub classes: Vec<String>,
    pub events: Vec<EventBinding>,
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
