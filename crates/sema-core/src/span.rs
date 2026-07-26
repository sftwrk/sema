//! Byte-offset spans and source maps for diagnostics.
//!
//! [`Span`] itself lives in `sema-syntax`, the dependency-free vocabulary crate,
//! because `EffectRow::Wildcard` carries one. It is re-exported here so every
//! `crate::span::Span` / `sema_core::span::Span` path keeps resolving.

pub use sema_syntax::Span;

/// Maps byte offsets to 1-based line/column pairs for rendering.
pub struct SourceMap {
    line_starts: Vec<u32>,
}

impl SourceMap {
    pub fn new(src: &str) -> Self {
        let mut line_starts = vec![0u32];
        for (i, b) in src.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i as u32 + 1);
            }
        }
        SourceMap { line_starts }
    }

    /// (line, column), both 1-based.
    pub fn locate(&self, offset: u32) -> (u32, u32) {
        let line_idx = match self.line_starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i - 1,
        };
        let col = offset - self.line_starts[line_idx] + 1;
        (line_idx as u32 + 1, col)
    }

    pub fn line_text<'a>(&self, src: &'a str, line: u32) -> &'a str {
        let start = self.line_starts[(line - 1) as usize] as usize;
        let end = self
            .line_starts
            .get(line as usize)
            .map(|&e| e as usize)
            .unwrap_or(src.len());
        src[start..end].trim_end_matches('\n')
    }
}
