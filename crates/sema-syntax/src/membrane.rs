//! Import membranes.
//!
//! `import a.b` reaches into the project's own package graph; `native import`
//! and `ported import` reach *through a membrane* into foreign code, and are
//! resolved and checked by a different path entirely (INTEROP). The AST used to
//! record this as `"native" | "ported" | ""`, tested with `!membrane.is_empty()`
//! — a three-state distinction encoded as "is this string blank".

use core::fmt;

/// How an `import` reaches its target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Membrane {
    /// `import a.b` — an ordinary module in the project package graph.
    #[default]
    Plain,
    /// `native import ...` — a host-language module behind the native bridge.
    Native,
    /// `ported import ...` — a differential-tested translation of foreign source.
    Ported,
}

impl Membrane {
    /// Whether the import crosses a foreign membrane and therefore resolves
    /// outside the package graph. Replaces `!membrane.is_empty()`.
    pub fn is_foreign(self) -> bool {
        match self {
            Self::Plain => false,
            Self::Native | Self::Ported => true,
        }
    }

    /// The source spelling; `Plain` has none, so it renders empty exactly as the
    /// old `""` did in reflection and snapshot output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Native => "native",
            Self::Ported => "ported",
        }
    }
}

impl fmt::Display for Membrane {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreign_is_exactly_the_non_empty_spellings() {
        for membrane in [Membrane::Plain, Membrane::Native, Membrane::Ported] {
            assert_eq!(
                membrane.is_foreign(),
                !membrane.as_str().is_empty(),
                "`{membrane:?}` disagrees with the historical `!membrane.is_empty()` test"
            );
        }
        assert_eq!(Membrane::default(), Membrane::Plain);
    }
}
