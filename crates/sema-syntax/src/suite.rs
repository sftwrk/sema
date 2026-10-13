//! The soft-keyword suite constructs: `kw [name] <head>: body`.
//!
//! Unlike [`crate::Directive`] this vocabulary is CLOSED. A word outside it at
//! declaration position is not a suite — it falls through to an ordinary
//! statement — so there is no escape hatch and no `Custom` arm, and every
//! consumer that dispatches on a suite kind can be an exhaustive `match` the
//! compiler checks. Adding a kind here is therefore a guided edit: the build
//! breaks at each place that has to decide what the new kind means.
//!
//! Was `SUITE_KWS` in `sema-core::parser` plus `SuiteDecl.kw: String`.

use core::fmt;

/// A soft-keyword suite construct.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SuiteKind {
    /// `policy Name:` — capability grants, denials, and examples (§3.6).
    Policy,
    /// `monitor Name on <target>:` — drift detection.
    Monitor,
    /// `worker Name:` — queue/lane execution profile.
    Worker,
    /// `event Name:` — event payload declaration.
    Event,
    /// `subscriber Name on <event>:` — event reaction.
    Subscriber,
    /// `template Name(...) -> Prompt[T]:` — a typed prompt builder with a callable head.
    Template,
    /// `context Name:` — a session-typed conversational context.
    Context,
    /// `args Name:` — CLI argument schema.
    Args,
    /// `config Name:` — layered configuration with sources and groups.
    Config,
    /// `container Name:` — dependency-injection container.
    Container,
    /// `component Name:` — a composable unit installed into a container.
    Component,
    /// `collector Name:` — telemetry collection and export.
    Collector,
    /// `protocol Name:` — session-type transitions.
    Protocol,
    /// `supervise Name:` — a named supervision scope.
    Supervise,
    /// `service Name at <expr>:` — a served surface.
    Service,
    /// `scope Name:` — a named assurance/effect scope.
    Scope,
    /// `trait Name:` — a trait declaration with method signatures and laws.
    Trait,
}

impl SuiteKind {
    /// Every kind, declaration order. Used by the parser's keyword recognition
    /// test and by the exhaustiveness assertions in consumers' tests.
    pub const ALL: [SuiteKind; 17] = [
        SuiteKind::Policy,
        SuiteKind::Monitor,
        SuiteKind::Worker,
        SuiteKind::Event,
        SuiteKind::Subscriber,
        SuiteKind::Template,
        SuiteKind::Context,
        SuiteKind::Args,
        SuiteKind::Config,
        SuiteKind::Container,
        SuiteKind::Component,
        SuiteKind::Collector,
        SuiteKind::Protocol,
        SuiteKind::Supervise,
        SuiteKind::Service,
        SuiteKind::Scope,
        SuiteKind::Trait,
    ];

    /// The suite kind a declaration-position word introduces, if any. `None`
    /// means "not a suite keyword", which is how the parser falls through to an
    /// ordinary statement — the behaviour of the old `SUITE_KWS.contains`.
    #[allow(clippy::should_implement_trait)] // `Option`, not `Result`: absence is not an error here
    pub fn from_str(word: &str) -> Option<Self> {
        let kind = match word {
            "policy" => Self::Policy,
            "monitor" => Self::Monitor,
            "worker" => Self::Worker,
            "event" => Self::Event,
            "subscriber" => Self::Subscriber,
            "template" => Self::Template,
            "context" => Self::Context,
            "args" => Self::Args,
            "config" => Self::Config,
            "container" => Self::Container,
            "component" => Self::Component,
            "collector" => Self::Collector,
            "protocol" => Self::Protocol,
            "supervise" => Self::Supervise,
            "service" => Self::Service,
            "scope" => Self::Scope,
            "trait" => Self::Trait,
            _ => return None,
        };
        Some(kind)
    }

    /// The source spelling, for diagnostics, journals, and reflection.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Policy => "policy",
            Self::Monitor => "monitor",
            Self::Worker => "worker",
            Self::Event => "event",
            Self::Subscriber => "subscriber",
            Self::Template => "template",
            Self::Context => "context",
            Self::Args => "args",
            Self::Config => "config",
            Self::Container => "container",
            Self::Component => "component",
            Self::Collector => "collector",
            Self::Protocol => "protocol",
            Self::Supervise => "supervise",
            Self::Service => "service",
            Self::Scope => "scope",
            Self::Trait => "trait",
        }
    }

    /// Why a suite of this kind is rejected wholesale, when nothing reads its
    /// body at all (LANGUAGE §3.6, D152). `None` for every kind with a real
    /// consumer; the per-clause vocabulary of those is
    /// [`Directive::read_in_suite`](crate::Directive::read_in_suite).
    pub fn unread_reason(self) -> Option<&'static str> {
        match self {
            Self::Worker => Some(
                "`worker` profiles are not implemented: the reference executor runs `parallel` sequentially, and the only real concurrency (the isolated agent fan-out of `parallel [agent(x) for x in xs]`) is sized by `[scheduler] max_agent_parallel` in sema.toml",
            ),
            Self::Supervise => Some(
                "a top-level `supervise Name:` suite is never executed; write `supervise Name:` inside the def whose work it supervises (§5.11)",
            ),
            Self::Scope => Some(
                "a top-level `scope:` suite is never executed; write `scope:` inside the def body that runs it",
            ),
            Self::Policy
            | Self::Monitor
            | Self::Event
            | Self::Subscriber
            | Self::Template
            | Self::Context
            | Self::Args
            | Self::Config
            | Self::Container
            | Self::Component
            | Self::Collector
            | Self::Protocol
            | Self::Service
            | Self::Trait => None,
        }
    }
}

impl fmt::Display for SuiteKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_matches_the_historical_keyword_table() {
        // The deleted `SUITE_KWS` table from `sema-core::parser`, verbatim, kept
        // here as the equivalence oracle for this enum.
        const HISTORICAL_SUITE_KEYWORDS: [&str; 17] = [
            "policy",
            "monitor",
            "worker",
            "event",
            "subscriber",
            "template",
            "context",
            "args",
            "config",
            "container",
            "component",
            "collector",
            "protocol",
            "supervise",
            "service",
            "scope",
            "trait",
        ];
        for word in HISTORICAL_SUITE_KEYWORDS {
            let kind = SuiteKind::from_str(word).expect("historical suite keyword");
            assert_eq!(kind.as_str(), word);
        }
        for kind in SuiteKind::ALL {
            assert!(
                HISTORICAL_SUITE_KEYWORDS.contains(&kind.as_str()),
                "`{kind}` is not a historical suite keyword"
            );
        }
        assert_eq!(SuiteKind::from_str("def"), None);
        assert_eq!(SuiteKind::from_str("retries"), None);
    }
}
