//! The collector channel vocabulary (LANGUAGE §5.16): a field's `mode` and
//! `retention` tail, parsed into types instead of being re-read from the
//! source line at load.
//!
//! The vocabulary is exactly what the runtime implements. Modes the spec
//! once listed but no code path ever honoured (`stack`, `histogram`,
//! `counts`) and the `sample(rate=…)` retention are rejected with a targeted
//! message rather than accepted and treated as `series` (D152).

use core::fmt;

/// How a collector field records tapped values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectorMode {
    /// Every tapped value, in tap order (the default).
    Series,
    /// Distinct values only (a value equal to a recorded one is skipped).
    Set,
    /// Every tapped value of a structured type, in tap order. Same storage
    /// as `series`; the name documents that the channel holds records.
    Bag,
    /// Only the most recent value (a gauge).
    Last,
}

impl CollectorMode {
    /// Every implemented mode, for diagnostics.
    pub const ALL: [CollectorMode; 4] = [Self::Series, Self::Set, Self::Bag, Self::Last];

    /// The mode a word names, or why it is not one.
    pub fn parse(word: &str) -> Result<Self, String> {
        match word {
            "series" => Ok(Self::Series),
            "set" => Ok(Self::Set),
            "bag" => Ok(Self::Bag),
            "last" => Ok(Self::Last),
            "stack" | "histogram" | "counts" => Err(format!(
                "collector mode `{word}` is not implemented; the implemented modes are {}",
                Self::spellings()
            )),
            other => Err(format!(
                "unknown collector mode `{other}`; expected one of {}",
                Self::spellings()
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Series => "series",
            Self::Set => "set",
            Self::Bag => "bag",
            Self::Last => "last",
        }
    }

    fn spellings() -> String {
        Self::ALL
            .iter()
            .map(|mode| format!("`{}`", mode.as_str()))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl fmt::Display for CollectorMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How many tapped values a collector field keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retention {
    /// `ring(N)`: the most recent `N` values; older ones are evicted.
    Ring(u64),
    /// `limit(N)`: the first `N` values; later taps are dropped and counted.
    Limit(u64),
}

impl Retention {
    /// The retention a `kind(N)` spelling names, or why it is not one.
    pub fn parse(kind: &str, cap: u64) -> Result<Self, String> {
        if cap == 0 {
            return Err(format!(
                "`retention {kind}(0)` keeps nothing; the bound must be a positive integer"
            ));
        }
        match kind {
            "ring" => Ok(Self::Ring(cap)),
            "limit" => Ok(Self::Limit(cap)),
            "sample" => Err("retention `sample(...)` is not implemented; use `ring(N)` or `limit(N)`".to_string()),
            other => Err(format!(
                "unknown retention `{other}(...)`; expected `ring(N)` (keep the last N) or `limit(N)` (keep the first N)"
            )),
        }
    }
}

impl fmt::Display for Retention {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ring(cap) => write!(f, "ring({cap})"),
            Self::Limit(cap) => write!(f, "limit({cap})"),
        }
    }
}

/// A collector field's parsed `mode … retention …` tail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollectorSpec {
    pub mode: Option<CollectorMode>,
    pub retention: Option<Retention>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_round_trip_and_unimplemented_modes_say_so() {
        for mode in CollectorMode::ALL {
            assert_eq!(CollectorMode::parse(mode.as_str()), Ok(mode));
        }
        assert!(CollectorMode::parse("stack")
            .unwrap_err()
            .contains("not implemented"));
        assert!(CollectorMode::parse("banana")
            .unwrap_err()
            .contains("unknown collector mode"));
    }

    #[test]
    fn retention_bounds_are_positive_and_sampling_is_rejected() {
        assert_eq!(Retention::parse("ring", 3), Ok(Retention::Ring(3)));
        assert_eq!(Retention::parse("limit", 3), Ok(Retention::Limit(3)));
        assert!(Retention::parse("ring", 0).is_err());
        assert!(Retention::parse("sample", 5)
            .unwrap_err()
            .contains("not implemented"));
    }
}
