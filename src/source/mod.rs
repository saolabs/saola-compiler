//! Tách tệp `.sao` thành khai báo / template / script / style. Port của `compiler/src/Source/`.

mod bare;
mod setup;
mod setup_functions;
mod splitter;
mod wrapper;

pub use setup::{SetupDeclaration, SetupDeclarations};
pub use setup_functions::SetupFunctions;
pub use splitter::{SourceParts, SourceSplitter};
pub use wrapper::{WrapperScanner, WrapperTag};
