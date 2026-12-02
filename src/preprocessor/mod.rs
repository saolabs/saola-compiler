//! Preprocessor: bảng ký hiệu và (sau này) bộ đổi biểu thức. Port của `compiler/src/Preprocessor/`.
//!
//! LƯU Ý THIẾT KẾ: `ExpressionTransformer` (1,3k dòng) và `Tokenizer` của nó đổi biểu thức
//! Saola Syntax sang dạng PHP/Blade để các tầng sau đọc lại. Theo `docs/SAOLA_IR_SPEC_2026-12-02.md`
//! phần đó sẽ được thay bằng parser biểu thức dựng IR, nên chưa port 1:1.

mod symbol;
mod symbol_collector;
mod symbol_table;

pub use symbol::{Symbol, SymbolType};
pub use symbol_collector::SymbolCollector;
pub use symbol_table::SymbolTable;
