//! Tách tệp `.sao` thành khai báo / template / script / style. Port của `compiler/src/Source/`.

mod setup;
mod splitter;
mod wrapper;

pub use setup::{SetupDeclaration, SetupDeclarations};
pub use splitter::{SourceParts, SourceSplitter};
pub use wrapper::{WrapperScanner, WrapperTag};
