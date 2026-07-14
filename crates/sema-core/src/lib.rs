//! sema-core: lexer, parser, AST, and diagnostics for the Sema language.
//! The reference grammar lives in docs/LANGUAGE.md §6; this crate is its
//! executable counterpart.

/// Parser/AST package identity recorded in immutable execution provenance.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod ast;
pub mod lexer;
pub mod math_ast;
pub mod parser;
pub mod span;
pub mod token;
pub mod typed_ir;
