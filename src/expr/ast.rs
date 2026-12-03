/// Cây biểu thức. Không mang vị trí nguồn trong IR-0 (lỗi mang offset riêng); so sánh cấu trúc bằng `==`.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Null,
    Bool(bool),
    /// Văn bản số nguyên bản (giữ `1.50` để in lại y hệt, tránh lệch định dạng số thực).
    Num(String),
    Str(String),
    Template(Vec<TemplatePart>),
    /// Định danh trần. Việc phân loại (state/var/helper/…) làm ở bước resolve sau, không phải lúc parse.
    Ident(String),
    Member { obj: Box<Expr>, name: String, optional: bool },
    Index { obj: Box<Expr>, key: Box<Expr>, optional: bool },
    /// `callee` là `Ident` (hàm tự do/helper) hoặc `Member` (method).
    Call { callee: Box<Expr>, args: Vec<Expr>, optional: bool },
    /// Ngoặc do người viết đặt (`(a ? b : c)`): giữ lại để đầu ra giống cách viết của tác giả, như compiler PHP.
    Paren(Box<Expr>),
    Unary { op: UnaryOp, expr: Box<Expr> },
    Binary { op: BinaryOp, left: Box<Expr>, right: Box<Expr> },
    Logical { op: LogicalOp, left: Box<Expr>, right: Box<Expr> },
    Ternary { cond: Box<Expr>, then: Box<Expr>, otherwise: Box<Expr> },
    Array(Vec<Expr>),
    Object(Vec<ObjectEntry>),
    /// Chỉ cho callback của helper/method biết sẵn (`filter`, `map`…).
    Arrow { params: Vec<String>, body: Box<Expr> },
    /// Thân khối của arrow (`{ a(); b() }`): chỉ các câu lệnh biểu thức, ngăn bằng `;`.
    Block(Vec<Expr>),
    /// Ép kiểu TS `x as T` (gợi ý kiểu; không đổi giá trị). `ty` là tên kiểu nguyên văn.
    Cast { expr: Box<Expr>, ty: String },
    /// Chỉ hợp lệ ở mức handler sự kiện (`x = 1`); chỗ khác là lỗi.
    Assign { target: Box<Expr>, value: Box<Expr> },
}

#[derive(Clone, Debug, PartialEq)]
pub enum TemplatePart {
    Text(String),
    Expr(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ObjectKey {
    Ident(String),
    Str(String),
    Num(String),
    Computed(Expr),
}

/// `{'a', 'b': cond}` — dạng tập class của Saola: mục không có giá trị là "luôn bật".
#[derive(Clone, Debug, PartialEq)]
pub enum ObjectEntry {
    Pair(ObjectKey, Expr),
    Flag(Expr),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
    Neg,
    Plus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Lt,
    Le,
    Gt,
    Ge,
    /// `===`
    Eq,
    /// `!==`
    Ne,
    /// `==` viết ở nguồn Saola (không phải Jinja): giữ nguyên làm so sánh lỏng của JS, đúng ý tác giả
    LooseEq,
    /// `!=` (xem `LooseEq`)
    LooseNe,
    /// Jinja `a ~ b` (nối chuỗi)
    Concat,
    /// Jinja `a // b` (chia lấy phần nguyên, làm tròn xuống)
    FloorDiv,
    /// Jinja `a ** b`
    Pow,
    /// Jinja `a in b`
    In,
    /// Jinja `a not in b`
    NotIn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogicalOp {
    And,
    Or,
    Nullish,
}

/// Đầu `@foreach(nguồn as item)` hoặc `as khoá => item`.
#[derive(Clone, Debug, PartialEq)]
pub struct ForeachHead {
    pub source: Expr,
    pub key: Option<String>,
    pub item: String,
}
