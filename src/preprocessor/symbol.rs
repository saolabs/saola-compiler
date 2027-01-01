/// Loại ký hiệu do người dùng khai báo. Quyết định cách đối xử định danh (thêm `$`, bung `asset(...)`, giữ nguyên).
/// Giá trị chuỗi khớp `SymbolType` của PHP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolType {
    State,
    Setter,
    Var,
    Local,
    Constant,
    Func,
    LoopVar,
    Asset,
    /// `@computed(tên = biểu_thức)`: đọc thành `get$tên()`; tính như state ở `stateKeys`.
    Computed,
    /// Tên lấy từ `import` JS/TS: template và khai báo không gọi trực tiếp được.
    Import,
}

impl SymbolType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::State => "state",
            Self::Setter => "setter",
            Self::Var => "var",
            Self::Local => "local",
            Self::Constant => "constant",
            Self::Func => "function",
            Self::LoopVar => "loop_var",
            Self::Import => "import",
            Self::Asset => "asset",
            Self::Computed => "computed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub ty: SymbolType,
    pub source: String,
    /// Với setter: tên state mà nó ghi vào.
    pub state_of: Option<String>,
    /// Với asset: đường dẫn tương đối trong `assets/`.
    pub asset_path: Option<String>,
    /// `Some("destructured")` khi đến từ khai báo phá cấu trúc.
    pub pattern: Option<String>,
    /// Với hàm `<script setup>`: state/biến/computed mà nó đọc (bắc cầu), tức khoá phản ứng của lời gọi trong template.
    pub reads: Vec<String>,
}

impl Symbol {
    pub fn new(ty: SymbolType, source: &str) -> Self {
        Self { ty, source: source.to_string(), state_of: None, asset_path: None, pattern: None, reads: Vec::new() }
    }
}
