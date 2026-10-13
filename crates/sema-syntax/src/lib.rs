//! sema-syntax: the single definition of the Sema clause vocabulary.
//!
//! The surface language has a soft-keyword tier — statement-leading words that
//! introduce declarative configuration rather than executable code. Before this
//! crate every one of them travelled through the AST as a `String`, and the
//! *closed* facts about them (which words start a suite, which take a `: block`,
//! which are legal in a `def` body, which group config) lived in four
//! hand-maintained `&[&str]` tables in three different crates. The tables had
//! already drifted from each other.
//!
//! Everything here is therefore a type, not a table: [`Directive`],
//! [`SuiteKind`], [`Membrane`], and [`EffectRow`]. Adding a clause word means
//! adding a variant, and the compiler then walks you through every decision the
//! old tables let you forget.
//!
//! The crate has no dependencies on purpose (see `Cargo.toml`), which is also
//! why [`Span`] lives here: it is two `u32`s, [`EffectRow::Wildcard`] needs one,
//! and a vocabulary crate that could not name a source location would push every
//! consumer into a generic span parameter for no gain.

pub mod budget;
pub mod collector;
pub mod directive;
pub mod effect;
pub mod membrane;
pub mod span;
pub mod suite;
pub mod units;

pub use budget::{BudgetKey, BudgetSite};
pub use collector::{CollectorMode, CollectorSpec, Retention};
pub use directive::{Directive, DirectiveHandling};
pub use effect::EffectRow;
pub use membrane::Membrane;
pub use span::Span;
pub use suite::SuiteKind;
