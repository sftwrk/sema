//! The statement-position soft-keyword vocabulary.
//!
//! Sema's tier-0 declarative-config escape (LANGUAGE §5.9) lets any
//! statement-leading identifier parse as `word args [kwargs] [: block]`. That
//! keeps suite bodies extensible, but it also means the AST used to carry the
//! *source spelling* of every such line as a `String`, and four hand-maintained
//! `&[&str]` tables decided what each spelling meant:
//!
//! | table | crate | replaced by |
//! |---|---|---|
//! | `BLOCK_DIRECTIVES` | `sema-core::parser` | [`Directive::takes_block`] |
//! | `KNOWN_DEF_DIRECTIVES` | `sema-runtime::check` | [`Directive::in_def_body`] |
//! | `GROUP_EXCLUDES` | `sema-runtime::calls` | [`Directive::is_config_group`] |
//! | the preamble word list | `sema-core::ast` | [`Directive::in_preamble`] |
//!
//! [`Directive::Custom`] keeps the *parse* open: an unknown word still parses
//! as a directive, so a typo is reported against the construct it sits in
//! rather than as a confusing syntax error. It does not keep the *semantics*
//! open: every body and every suite has a closed vocabulary
//! ([`Directive::handling`] for executable bodies, [`Directive::read_in_suite`]
//! for declaration suites), and a word outside it — `Custom` included — is a
//! `sema check` error and a load error (LANGUAGE §3.6, D152). The one place an
//! unknown word means something is a user-named `config`/`args` group, which
//! [`Directive::is_config_group`] admits only with a `: block`.

use core::fmt;

/// A statement-position directive word.
///
/// Round-trips: `Directive::from_str(d.as_str()) == d` for every value,
/// including [`Directive::Custom`] (asserted by `round_trips_through_as_str`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Directive {
    /// `allow eff [except ...] [where e]` — policy grant.
    Allow,
    /// `args` group inside a `config` suite.
    Args,
    /// `bind T = expr` — container binding.
    Bind,
    /// `budget tokens=..., time=...` — callable-signature preamble clause.
    Budget,
    /// `capture expr, ...` — monitor channel list.
    Capture,
    /// `config` group inside a `config` suite; `config C` in a container.
    Config,
    /// `constraint <expr>` inside a `solve:` block.
    Constraint,
    /// `deny eff` — not a policy rule (the rule is `forbid`); `deny:` is legal
    /// only as the denied-example block inside `examples:`.
    Deny,
    /// `differential "path"` — not implemented: nothing reads it, so every
    /// body rejects it (D152).
    Differential,
    /// The parser-synthesized carrier for one entry of a policy `allow:`/`deny:`
    /// block; never written in source.
    EffectItem,
    /// `examples:` — policy example block.
    Examples,
    /// `export <dest> [path=...]` — collector export sink.
    Export,
    /// `expose ...` — bridge/service surface.
    Expose,
    /// `fallback <expr>` — supervise clause: exactly one expression.
    Fallback,
    /// `forbid eff` — policy prohibition.
    Forbid,
    /// `handle X [!{row}]: block` — subscriber handler.
    Handle,
    /// `heal: block` — supervise repair gauntlet.
    Heal,
    /// `inject T` — dependency injection request.
    Inject,
    /// `justification "..."` — a policy's reason, quoted in every denial.
    Justification,
    /// `law <name>: block` — trait property obligation.
    Law,
    /// `lifetime <mode>` — component lifetime (`singleton`).
    Lifetime,
    /// `link "..."` — bridge link directive.
    Link,
    /// `on drifted: block` — monitor reaction.
    On,
    /// `open ...` — protocol session opener.
    Open,
    /// `queue ...` — read by nothing: subscriber `queue` is rejected (D152).
    Queue,
    /// `repair <expr>` — not implemented: nothing reads it, so every body
    /// rejects it (D152).
    Repair,
    /// `replace slot <name> = <expr>` — rebinds a context slot inside a
    /// context `transition` body.
    Replace,
    /// `restart limit=N[, window=D]` — supervise clause: options only.
    Restart,
    /// `role user: block` — template role.
    Role,
    /// `rollout a -> b -> c` — the stage list of a `heal:` block.
    Rollout,
    /// `scope:` — a nested block executed in the enclosing frame.
    Scope,
    /// `slot <name> = <expr>` — a context slot.
    Slot,
    /// `solve: block` — constraint-solver block.
    Solve,
    /// `source yaml|json|env|cli ...` — config overlay source.
    Source,
    /// `state a | b | c` — a context's declared states (the first is initial).
    State,
    /// `supervise: block` — supervision scope.
    Supervise,
    /// `symbol <name>` — bridge C-ABI symbol / preamble symbol clause.
    Symbol,
    /// `test <expr>` — collector/monitor conformance test clause.
    Test,
    /// `text f"..."` — template body text.
    Text,
    /// `timeout <duration>` — bridge call timeout (`timeout 5s`).
    Timeout,
    /// `transition A -> B` — protocol session type.
    Transition,
    /// `use tools [...]` / `use context C.t(...)` / `use template t(...)` —
    /// a model-backed callable's clause (`use protocol` is rejected).
    Use,
    /// `var <name>` inside a `solve:` block.
    Var,
    /// The parser/engine-synthesized marker that an `agent` body is a runtime
    /// agent loop rather than a hand-written body; never written in source.
    AgentRuntime,
    /// Any other statement-leading word (LANGUAGE §5.9). It parses, so the
    /// error names the construct it sits in; `sema check` and the loader then
    /// reject it everywhere except as a user-named `config`/`args` group
    /// with a `: block` (D152).
    Custom(String),
}

/// Source spelling of the synthesized agent-runtime marker. Double-underscored
/// so it cannot collide with a user-written clause word.
const AGENT_RUNTIME: &str = "__agent_runtime";
/// Source spelling of the synthesized policy effect-row entry carrier.
const EFFECT_ITEM: &str = "effect_item";

/// How the runtime treats a directive inside an executable body.
///
/// One table, two consumers: the `check` lint and `exec_directive`. Adding a
/// [`Directive`] variant fails to compile until it is classified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectiveHandling {
    /// `exec_directive` runs it.
    Executed,
    /// A parent construct reads it (`solve:`, `supervise:`, `heal:`, events).
    Clause,
    /// Nothing reads it in an executable body.
    Inert,
}

impl Directive {
    /// Every known directive — each variant except the open
    /// [`Directive::Custom`] tail. The clause vocabularies offered in
    /// diagnostics are derived from it (`sema-runtime::clauses`), so they
    /// cannot drift from [`Directive::handling`] / [`Directive::read_in_suite`];
    /// `round_trips_through_as_str` and `spellings_are_unique` iterate it.
    pub const ALL: &'static [Directive] = &[
        Directive::Allow,
        Directive::Args,
        Directive::Bind,
        Directive::Budget,
        Directive::Capture,
        Directive::Config,
        Directive::Constraint,
        Directive::Deny,
        Directive::Differential,
        Directive::EffectItem,
        Directive::Examples,
        Directive::Export,
        Directive::Expose,
        Directive::Fallback,
        Directive::Forbid,
        Directive::Handle,
        Directive::Heal,
        Directive::Inject,
        Directive::Justification,
        Directive::Law,
        Directive::Lifetime,
        Directive::Link,
        Directive::On,
        Directive::Open,
        Directive::Queue,
        Directive::Repair,
        Directive::Replace,
        Directive::Restart,
        Directive::Role,
        Directive::Rollout,
        Directive::Scope,
        Directive::Slot,
        Directive::Solve,
        Directive::Source,
        Directive::State,
        Directive::Supervise,
        Directive::Symbol,
        Directive::Test,
        Directive::Text,
        Directive::Timeout,
        Directive::Transition,
        Directive::Use,
        Directive::Var,
        Directive::AgentRuntime,
    ];

    /// Classify a statement-leading word. Total: an unrecognized word becomes
    /// [`Directive::Custom`] rather than an error, preserving the tier-0 escape.
    #[allow(clippy::should_implement_trait)] // total, so `FromStr` would carry an uninhabited error
    pub fn from_str(name: &str) -> Self {
        match name {
            "allow" => Self::Allow,
            "args" => Self::Args,
            "bind" => Self::Bind,
            "budget" => Self::Budget,
            "capture" => Self::Capture,
            "config" => Self::Config,
            "constraint" => Self::Constraint,
            "deny" => Self::Deny,
            "differential" => Self::Differential,
            EFFECT_ITEM => Self::EffectItem,
            "examples" => Self::Examples,
            "export" => Self::Export,
            "expose" => Self::Expose,
            "fallback" => Self::Fallback,
            "forbid" => Self::Forbid,
            "handle" => Self::Handle,
            "heal" => Self::Heal,
            "inject" => Self::Inject,
            "justification" => Self::Justification,
            "law" => Self::Law,
            "lifetime" => Self::Lifetime,
            "link" => Self::Link,
            "on" => Self::On,
            "open" => Self::Open,
            "queue" => Self::Queue,
            "repair" => Self::Repair,
            "replace" => Self::Replace,
            "restart" => Self::Restart,
            "role" => Self::Role,
            "rollout" => Self::Rollout,
            "scope" => Self::Scope,
            "slot" => Self::Slot,
            "solve" => Self::Solve,
            "source" => Self::Source,
            "state" => Self::State,
            "supervise" => Self::Supervise,
            "symbol" => Self::Symbol,
            "test" => Self::Test,
            "text" => Self::Text,
            "timeout" => Self::Timeout,
            "transition" => Self::Transition,
            "use" => Self::Use,
            "var" => Self::Var,
            AGENT_RUNTIME => Self::AgentRuntime,
            other => Self::Custom(other.to_string()),
        }
    }

    /// The source spelling, for diagnostics, journals, and reflection.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Allow => "allow",
            Self::Args => "args",
            Self::Bind => "bind",
            Self::Budget => "budget",
            Self::Capture => "capture",
            Self::Config => "config",
            Self::Constraint => "constraint",
            Self::Deny => "deny",
            Self::Differential => "differential",
            Self::EffectItem => EFFECT_ITEM,
            Self::Examples => "examples",
            Self::Export => "export",
            Self::Expose => "expose",
            Self::Fallback => "fallback",
            Self::Forbid => "forbid",
            Self::Handle => "handle",
            Self::Heal => "heal",
            Self::Inject => "inject",
            Self::Justification => "justification",
            Self::Law => "law",
            Self::Lifetime => "lifetime",
            Self::Link => "link",
            Self::On => "on",
            Self::Open => "open",
            Self::Queue => "queue",
            Self::Repair => "repair",
            Self::Replace => "replace",
            Self::Restart => "restart",
            Self::Role => "role",
            Self::Rollout => "rollout",
            Self::Scope => "scope",
            Self::Slot => "slot",
            Self::Solve => "solve",
            Self::Source => "source",
            Self::State => "state",
            Self::Supervise => "supervise",
            Self::Symbol => "symbol",
            Self::Test => "test",
            Self::Text => "text",
            Self::Timeout => "timeout",
            Self::Transition => "transition",
            Self::Use => "use",
            Self::Var => "var",
            Self::AgentRuntime => AGENT_RUNTIME,
            Self::Custom(name) => name,
        }
    }

    /// Whether `word:` at statement position opens a `: block` suite.
    ///
    /// Was `BLOCK_DIRECTIVES` in `sema-core::parser`. This is a *grammar* fact
    /// and the set is closed: a word outside it followed by `:` is not a block
    /// directive, so widening this changes what parses.
    ///
    /// NOTE, carried over verbatim from the table: this rule is currently
    /// UNREACHABLE. Its only consumer is the second disjunct of
    /// `Parser::is_directive_shape`, which needs `peek_at(1) == Colon` — and
    /// `ident_led_stmt` already returns into `annotated_binding_or_field` for
    /// every `word:` before that check runs. Every block-bearing directive,
    /// listed here or not (`supervise:`, `solve:`), therefore reaches the AST
    /// through the nested-named-block path instead. Kept because it is the only
    /// written statement of which words the grammar *intends* to admit with a
    /// bare `:`; making it load-bearing again is a parser change, not a
    /// representation change.
    pub fn takes_block(&self) -> bool {
        matches!(
            self,
            Self::On
                | Self::Role
                | Self::Heal
                | Self::Handle
                | Self::Expose
                | Self::Inject
                | Self::Examples
                | Self::Allow
                | Self::Deny
                | Self::Transition
        )
    }

    /// How the runtime handles a directive that appears in an executable body.
    ///
    /// This is the single authority behind both gates that must agree: the
    /// `check` lint (via [`Directive::in_def_body`]) and `exec_directive`. The
    /// two used to be hand-maintained in different crates and had drifted, so
    /// `check` accepted directives the runtime silently journalled and ignored.
    /// The match below is deliberately exhaustive: a new variant fails to
    /// compile until it is classified here.
    pub fn handling(&self) -> DirectiveHandling {
        use DirectiveHandling::{Clause, Executed, Inert};
        match self {
            // `exec_directive` implements these directly.
            Self::Supervise | Self::Scope | Self::Solve | Self::Role | Self::Text => Executed,
            // Consumed by the construct that owns them: `solve:` reads var and
            // constraint, `supervise:`/`heal:` read the recovery clauses, and
            // model-backed callables read `budget`/`use`. Where each is legal
            // is decided by the body walker (`clauses.rs`), which knows the
            // owning construct.
            Self::Var
            | Self::Constraint
            | Self::Budget
            | Self::Use
            | Self::Heal
            | Self::Restart
            | Self::Fallback
            | Self::Rollout => Clause,
            // Declarative elsewhere (suite, policy, config, protocol bodies) or
            // read by nothing at all: `repair` and `differential` were
            // documented generation/translation knobs that no runtime path
            // ever consumed (D152). In an executable body nothing reads them,
            // so `sema check` and the loader reject them.
            Self::Allow
            | Self::Args
            | Self::Bind
            | Self::Capture
            | Self::Config
            | Self::Deny
            | Self::Differential
            | Self::EffectItem
            | Self::Examples
            | Self::Export
            | Self::Expose
            | Self::Forbid
            | Self::Inject
            | Self::Handle
            | Self::Justification
            | Self::Law
            | Self::Lifetime
            | Self::Link
            | Self::On
            | Self::Open
            | Self::Queue
            | Self::Repair
            | Self::Replace
            | Self::Slot
            | Self::Source
            | Self::State
            | Self::Symbol
            | Self::Test
            | Self::Timeout
            | Self::Transition
            | Self::AgentRuntime
            | Self::Custom(_) => Inert,
        }
    }

    /// Whether this directive is legitimately reachable inside an executable
    /// `def`/`simulate def`/`agent`/`circuit`/`test` body — directly or nested
    /// under `supervise:`/`scope:`/`solve:`.
    ///
    /// Derived from [`Directive::handling`] so it cannot drift from what the
    /// runtime implements. Anything inert in that position parses into a
    /// directive with no runtime effect, which is the §5.9 silent-no-op
    /// footgun the lint exists to surface.
    ///
    /// `lane` and `enter` are deliberately inert (LANGUAGE D128), as are
    /// `repair` and `differential` (D152): nothing reads them, so accepting
    /// them silently *was* the footgun.
    pub fn in_def_body(&self) -> bool {
        !matches!(self.handling(), DirectiveHandling::Inert)
    }

    /// Whether the runtime consumer of a `kind` suite reads this directive as
    /// a top-level clause of the suite body (LANGUAGE §3.6 "closed clause
    /// vocabularies", D152).
    ///
    /// The companion of [`Directive::handling`] for declaration suites, and
    /// like it exhaustive over the suite kinds: a new kind fails to compile
    /// until its vocabulary is decided here. A `true` answer says only that
    /// the word is *read*; the per-construct argument shape (a `capture` list,
    /// `test conformal_martingale(alpha=…)`, `lifetime singleton`, …) is
    /// validated by `sema-runtime::clauses`, which owns the AST. Kinds whose
    /// body nothing reads at all answer `false` for every word and are
    /// rejected wholesale by [`SuiteKind::unread_reason`](crate::SuiteKind).
    ///
    /// `config`/`args` groups are user-named, so a [`Directive::Custom`] with
    /// a `: block` is read there; that decision needs the body and is made by
    /// [`Directive::is_config_group`] at the call site.
    pub fn read_in_suite(&self, kind: crate::SuiteKind) -> bool {
        use crate::SuiteKind as K;
        match kind {
            K::Policy => matches!(
                self,
                Self::Allow | Self::Forbid | Self::Examples | Self::Justification
            ),
            K::Monitor => matches!(self, Self::Capture | Self::Test | Self::On),
            K::Subscriber => matches!(self, Self::Handle),
            K::Context => matches!(self, Self::Slot | Self::State | Self::Transition),
            K::Config => matches!(self, Self::Source),
            K::Container => matches!(self, Self::Bind | Self::Args | Self::Config),
            K::Component => matches!(self, Self::Inject | Self::Lifetime),
            K::Collector => matches!(self, Self::Export),
            K::Protocol => matches!(self, Self::Transition),
            K::Service => matches!(self, Self::Budget),
            // A template body is *executed* (`eval_template`), so it follows
            // the executable-body vocabulary instead of a suite vocabulary.
            K::Template => self.in_def_body(),
            // Declarations whose only content is fields, or whose body nothing
            // reads at all.
            K::Event | K::Args | K::Worker | K::Supervise | K::Scope | K::Trait => false,
        }
    }

    /// Whether a directive carrying a `: block` inside a `config` suite declares
    /// a nested *config group* rather than a reserved clause.
    ///
    /// Was the negated `GROUP_EXCLUDES` in `sema-runtime::calls`. The rule is
    /// inherently open-by-default — config groups are user-named — so the ten
    /// reserved words are enumerated and everything else, including
    /// [`Directive::Custom`], is a group.
    pub fn is_config_group(&self) -> bool {
        !matches!(
            self,
            Self::Source
                | Self::Lifetime
                | Self::Inject
                | Self::Expose
                | Self::Bind
                | Self::Args
                | Self::Config
                | Self::Export
                | Self::Queue
                | Self::Handle
        )
    }

    /// Whether this directive may appear in a callable's *signature preamble* —
    /// the leading run of clauses that are boundary contracts rather than
    /// path-local assertions (LANGUAGE §5.4).
    ///
    /// Was an inline `matches!` on string literals in `sema-core::ast`.
    pub fn in_preamble(&self) -> bool {
        matches!(
            self,
            Self::Budget | Self::Differential | Self::Repair | Self::Symbol | Self::Use
        )
    }
}

impl fmt::Display for Directive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &[Directive] = Directive::ALL;

    #[test]
    fn round_trips_through_as_str() {
        for directive in ALL {
            assert_eq!(&Directive::from_str(directive.as_str()), directive);
        }
        let custom = Directive::from_str("esnure");
        assert_eq!(custom, Directive::Custom("esnure".to_string()));
        assert_eq!(Directive::from_str(custom.as_str()), custom);
    }

    #[test]
    fn spellings_are_unique() {
        // Two variants sharing a spelling would make `from_str` silently pick
        // one and strand the other, which no consumer could then reach.
        for (index, directive) in ALL.iter().enumerate() {
            for other in &ALL[index + 1..] {
                assert_ne!(
                    directive.as_str(),
                    other.as_str(),
                    "{directive:?} and {other:?} share a spelling"
                );
            }
        }
    }

    /// The predicates must answer what the deleted tables answered, except
    /// where a decision deliberately changed it (each such change is named
    /// next to its table).
    #[test]
    fn predicates_match_the_historical_tables() {
        fn check(name: &str, expected: &[&str], predicate: fn(&Directive) -> bool) {
            for word in expected {
                assert!(
                    predicate(&Directive::from_str(word)),
                    "{name} lost `{word}`"
                );
            }
            for directive in ALL {
                assert_eq!(
                    predicate(directive),
                    expected.contains(&directive.as_str()),
                    "{name} disagrees with the historical table on `{directive}`"
                );
            }
        }

        check(
            "BLOCK_DIRECTIVES",
            &[
                "on",
                "role",
                "heal",
                "handle",
                "expose",
                "inject",
                "examples",
                "allow",
                "deny",
                "transition",
            ],
            Directive::takes_block,
        );
        // Historical table minus `repair` and `differential`, which nothing
        // ever read and which D152 rejects in every body, and minus `on` and
        // `handle`: they are monitor/subscriber clauses that no executable
        // body reads (D152 follow-up).
        check(
            "KNOWN_DEF_DIRECTIVES",
            &[
                "supervise",
                "scope",
                "solve",
                "var",
                "constraint",
                "budget",
                "use",
                "heal",
                "restart",
                "fallback",
                "rollout",
                "role",
                "text",
            ],
            Directive::in_def_body,
        );
        check(
            "ast::callable_signature_preamble",
            &["budget", "differential", "repair", "symbol", "use"],
            Directive::in_preamble,
        );

        // `GROUP_EXCLUDES` was consumed negated, so assert the negation.
        let excludes = [
            "source", "lifetime", "inject", "expose", "bind", "args", "config", "export", "queue",
            "handle",
        ];
        for directive in ALL {
            assert_eq!(
                directive.is_config_group(),
                !excludes.contains(&directive.as_str()),
                "GROUP_EXCLUDES disagrees on `{directive}`"
            );
        }
    }

    #[test]
    fn unknown_words_are_open_config_groups_but_nothing_else() {
        // A user-named `config` group is exactly an unknown word with a body;
        // the same word must not become a block directive, a legal def-body
        // clause, or a preamble clause by accident.
        let custom = Directive::from_str("retries");
        assert!(custom.is_config_group());
        assert!(!custom.takes_block());
        assert!(!custom.in_def_body());
        assert!(!custom.in_preamble());
        for kind in crate::SuiteKind::ALL {
            assert!(
                !custom.read_in_suite(kind),
                "an unknown word is never a `{kind}` clause"
            );
        }
    }

    #[test]
    fn unread_suites_read_nothing_and_read_suites_have_a_reason_to_exist() {
        for kind in crate::SuiteKind::ALL {
            if kind.unread_reason().is_some() {
                assert!(
                    ALL.iter().all(|directive| !directive.read_in_suite(kind)),
                    "`{kind}` is rejected wholesale, so it must read no clause"
                );
            }
        }
        assert!(Directive::Justification.read_in_suite(crate::SuiteKind::Policy));
        assert!(!Directive::Deny.read_in_suite(crate::SuiteKind::Policy));
        assert!(!Directive::Queue.read_in_suite(crate::SuiteKind::Subscriber));
    }
}
