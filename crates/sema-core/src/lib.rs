//! sema-core: lexer, parser, AST, and diagnostics for the Sema language.
//! The reference grammar lives in docs/LANGUAGE.md §6; this crate is its
//! executable counterpart.

pub mod ast;
pub mod lexer;
pub mod math_ast;
pub mod parser;
pub mod span;
pub mod token;
