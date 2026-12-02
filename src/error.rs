//! Lỗi biên dịch. Tương ứng `Saola\Compiler\CompileException`.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileError {
    pub message: String,
    pub source_line: Option<usize>,
}

impl CompileError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into(), source_line: None }
    }
    pub fn at(message: impl Into<String>, line: usize) -> Self {
        Self { message: message.into(), source_line: Some(line) }
    }
}

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.source_line {
            Some(l) => write!(f, "{} [:{l}]", self.message),
            None => write!(f, "{}", self.message),
        }
    }
}
impl std::error::Error for CompileError {}
