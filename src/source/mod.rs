//! Tách tệp `.sao` thành khai báo / template / script / style. Port của `compiler/src/Source/`.

mod bare;
pub mod platform;
mod setup;
mod setup_functions;
mod splitter;
mod wrapper;

pub use platform::Platform;
pub use setup::{SetupDeclaration, SetupDeclarations};
pub use setup_functions::SetupFunctions;
pub(crate) use splitter::styles;
pub use splitter::{SourceParts, SourceSplitter};
pub use wrapper::{WrapperScanner, WrapperTag};
