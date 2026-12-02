//! laravel-rust-compiler: port của `saola/compiler` (PHP) sang Rust.
//!
//! Kiến trúc giữ nguyên: Preprocessor → Ast → Declaration/Directive → Expr →
//! Hydration → Emit (`js`, `jinja`, `blade`). Xem `docs/RUST_LIBRARIES_PLAN_2026-12-02.md`.
//!
//! Mỗi tầng được kiểm bằng các cổng golden của compiler PHP
//! (`compiler/tests/Parity/<cổng>/`): cùng stdin, stdout phải khớp từng byte.
pub mod hydration;
pub mod error;
pub mod expr;
pub mod preprocessor;
pub mod source;
pub mod view;
pub mod support;
