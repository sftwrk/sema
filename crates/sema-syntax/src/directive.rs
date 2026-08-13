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
//! [`Directive::Custom`] keeps the escape hatch: an unknown word still parses
//! exactly as before and still reaches `sema check`'s unrecognized-directive
//! lint. The point of the enum is not to close the vocabulary — the surface is
//! deliberately open — it is that the *decisions* about known words are made in
//! one place instead of four.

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
    /// `config` group inside a `config` suite.
    Config,
    /// `constraint <expr>` inside a `solve:` block.
    Constraint,
    /// `deny eff` — policy denial.
    Deny,
    /// `differential "path"` — preamble clause pinning a ported reference.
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
    /// `fallback <expr>` — supervise clause.
    Fallback,
    /// `forbid eff` — policy prohibition (stronger than `deny`).
    Forbid,
    /// `handle X: block` — container/service handler.
    Handle,
    /// `heal: block` — supervise repair gauntlet.
    Heal,
    /// `inject T` — dependency injection request.
    Inject,
    /// `law <name>: block` — trait property obligation.
    Law,
    /// `lifetime <mode>` — provider lifetime.
    Lifetime,
    /// `link "..."` — bridge link directive.
    Link,
    /// `on <event>: block` — monitor/event/template reaction.
    On,
    /// `on_error <expr>` — supervise clause.
    OnError,
    /// `open ...` — protocol session opener.
    Open,
    /// `queue ...` — worker queue configuration.
    Queue,
    /// `repair <expr>` — preamble repair clause.
    Repair,
    /// `replace <name>` — container override.
    Replace,
    /// `restart <kwargs>` — supervise clause.
    Restart,
    /// `role user: block` — template role.
    Role,
    /// `rollout <kwargs>` — heal-block clause.
    Rollout,
    /// `scope: block` — nested supervision/assurance scope.
    Scope,
    /// `slot <name>` — component slot.
    Slot,
    /// `solve: block` — constraint-solver block.
    Solve,
    /// `source yaml|json|env|cli ...` — config overlay source.
    Source,
    /// `supervise: block` — supervision scope.
    Supervise,
    /// `symbol <name>` — bridge C-ABI symbol / preamble symbol clause.
    Symbol,
    /// `test <expr>` — collector/monitor conformance test clause.
    Test,
    /// `text f"..."` — template body text.
    Text,
    /// `timeout_ms <n>` — bridge call timeout.
    TimeoutMs,
    /// `transition A -> B` — protocol session type.
    Transition,
    /// `use <name>` / `use tools [...]` — preamble import of a template,
    /// protocol, context, or tool set.
    Use,
    /// `var <name>` inside a `solve:` block.
    Var,
    /// The parser/engine-synthesized marker that an `agent` body is a runtime
    /// agent loop rather than a hand-written body; never written in source.
    AgentRuntime,
    /// Any other statement-leading word (LANGUAGE §5.9). Unknown directives
    /// parse, journal, and get flagged by `sema check` exactly as they always
    /// have; this arm is the escape hatch, not a fallback for known words.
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
    /// Classify a statement-leading word. Total: an unrecognized word becomes
    /// [`Directive::Custom`] rather than an error, preserving the tier-0 escape.
    #[allow(clippy::should_implement_trait)] // total, so `FromStr` would carry an uninhabited error
    pub fn from_str(name: &str) -> Self {
        match name {
            "allow" => Self::Allow,
            "args" => Self::Args,
            "bind" => Self::Bind,
            "budget" => Self::Budget,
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
            "law" => Self::Law,
            "lifetime" => Self::Lifetime,
            "link" => Self::Link,
            "on" => Self::On,
            "on_error" => Self::OnError,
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
            "supervise" => Self::Supervise,
            "symbol" => Self::Symbol,
            "test" => Self::Test,
            "text" => Self::Text,
            "timeout_ms" => Self::TimeoutMs,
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
            Self::Law => "law",
            Self::Lifetime => "lifetime",
            Self::Link => "link",
            Self::On => "on",
            Self::OnError => "on_error",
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
            Self::Supervise => "supervise",
            Self::Symbol => "symbol",
            Self::Test => "test",
            Self::Text => "text",
            Self::TimeoutMs => "timeout_ms",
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
            // event/template bodies read `on`/`handle`.
            Self::Var
            | Self::Constraint
            | Self::Budget
            | Self::Use
            | Self::Repair
            | Self::Differential
            | Self::Heal
            | Self::Restart
            | Self::Fallback
            | Self::Rollout
            | Self::On
            | Self::Handle => Clause,
            // Declarative elsewhere (suite, policy, config, protocol bodies).
            // In an executable body nothing reads them, so the lint reports
            // them rather than letting them look effective.
            Self::Allow
            | Self::Args
            | Self::Bind
            | Self::Config
            | Self::Deny
            | Self::EffectItem
            | Self::Examples
            | Self::Export
            | Self::Expose
            | Self::Forbid
            | Self::Inject
            | Self::Law
            | Self::Lifetime
            | Self::Link
            | Self::OnError
            | Self::Open
            | Self::Queue
            | Self::Replace
            | Self::Slot
            | Self::Source
            | Self::Symbol
            | Self::Test
            | Self::TimeoutMs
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
    /// `lane` and `enter` are deliberately inert (LANGUAGE D128): the runtime
    /// only journals them in a def body, so accepting them silently *was* the
    /// footgun. `lane` remains a real clause in `worker` profiles, and suite
    /// bodies are never walked by that lint.
    pub fn in_def_body(&self) -> bool {
        !matches!(self.handling(), DirectiveHandling::Inert)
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

    /// Every variant, so the round-trip and table-equivalence tests below are
    /// exhaustive rather than a sample. `Custom` stands in for the open tail.
    const ALL: &[Directive] = &[
        Directive::Allow,
        Directive::Args,
        Directive::Bind,
        Directive::Budget,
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
        Directive::Law,
        Directive::Lifetime,
        Directive::Link,
        Directive::On,
        Directive::OnError,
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
        Directive::Supervise,
        Directive::Symbol,
        Directive::Test,
        Directive::Text,
        Directive::TimeoutMs,
        Directive::Transition,
        Directive::Use,
        Directive::Var,
        Directive::AgentRuntime,
    ];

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

    /// The four predicates must answer exactly what the four deleted tables
    /// answered — this phase is a representation change, not a behaviour change.
    /// Each expected set below is the historical table verbatim.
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
                "repair",
                "differential",
                "heal",
                "restart",
                "fallback",
                "rollout",
                "role",
                "text",
                "on",
                "handle",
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
    }
}
