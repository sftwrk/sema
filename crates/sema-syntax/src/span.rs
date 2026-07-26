//! Byte-offset spans.
//!
//! A span is two `u32` byte offsets into one source file and nothing else, so it
//! lives in the dependency-free vocabulary crate: [`crate::EffectRow::Wildcard`]
//! carries one, and `sema-core` re-exports this type as `sema_core::span::Span`
//! together with the `SourceMap` that renders offsets as line/column.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn new(start: u32, end: u32) -> Self {
        Span { start, end }
    }

    pub fn merge(self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    pub fn dummy() -> Span {
        Span { start: 0, end: 0 }
    }
}
