//! Effect rows: the shape a row can take, and the built-in vocabulary its
//! entries are drawn from (LANGUAGE §3.6).
//!
//! # Row shape
//!
//! [`EffectRow`] replaces `Option<Vec<Effect>>`, which conflated three states
//! into two and made the load-bearing one invisible: `None` (no row written —
//! the set is *inferred*, fail-closed), `Some(vec![])` (the explicit pure row
//! `!{}`), and a row containing a magic single-star path entry (the all-effects
//! wildcard). Five semantic sites depended on telling `None` from
//! `Some(vec![])`, and six more open-coded that star-path sentinel check. All of
//! them are now exhaustive matches.
//!
//! # Vocabulary
//!
//! The vocabulary moved here from `sema-runtime::effects` so the row and the
//! names its entries may use live together. Before *that* module the same
//! nineteen namespaces were spelled out three times and the copies had drifted,
//! producing two reproducible false positives: `!{random}` reported itself as a
//! one-edit typo of `random`, and `!{event.subscribe}` — an effect the governor
//! *auto-grants* — was reported as an unknown operation. Both were consistency
//! bugs between duplicated lists, so the fix is one table plus the assertions in
//! `mod tests` that keep it honest.
//!
//! Effect rows are OPEN vocabulary: `!{mysql.query}` is a supported custom
//! capability (§3.6 "Custom capabilities"), checker-contained at call sites and
//! deniable by path. This table is therefore *not* a whitelist. It exists to (a)
//! name the capabilities the runtime actually derives and policies actually
//! match on, and (b) catch near-miss typos of those names, which would otherwise
//! become silently inert custom markers granting authority nothing checks.
//!
//! A namespace comes in one of two shapes ([`Shape`]), and the distinction is
//! the whole point: "enumerates operations" and "is the entire capability" are
//! different facts, and collapsing them is what produced the `random` defect.

use crate::span::Span;

/// A callable's declared effect row.
///
/// Generic over the effect entry because an entry carries argument expressions
/// (`fs.read("assets/**")`) and expressions are AST, which cannot live in a
/// vocabulary crate. `sema-core` instantiates it as `EffectRow<ast::Effect>` and
/// re-exports the alias, so consumers write the bare name.
#[derive(Debug, Clone, Default)]
pub enum EffectRow<E> {
    /// No row was written. The effect set is *inferred* and fail-closed —
    /// silence is never a grant (§3.6). This is the default for a callable that
    /// says nothing, and the state `sema check` rejects at `assure silver`+.
    #[default]
    Inferred,
    /// `!{...}` — exactly these effects and no others. `Declared(vec![])` is the
    /// explicit pure row `!{}`: a positive claim of purity, which is why
    /// `totality` accepts it and rejects [`EffectRow::Inferred`].
    Declared(Vec<E>),
    /// `!{*}` — every capability. A loud, graded escape hatch admissible only
    /// under an unrestricting policy stack (`assure bronze`), NOT the meaning of
    /// an omitted row. The span is the `*` token, for diagnostics.
    ///
    /// A mixed row (`!{*, fs.read}`) also lands here: the star already subsumes
    /// every named entry, and every consumer of the old star-path sentinel treated
    /// such a row as a wildcard via `row_is_wildcard`'s `.any()`. Collapsing
    /// makes that domination structural instead of a rule six sites had to
    /// remember.
    Wildcard(Span),
}

impl<E> EffectRow<E> {
    /// The effects this row enumerates, if it enumerates any.
    ///
    /// `None` for both [`EffectRow::Inferred`] (nothing was written) and
    /// [`EffectRow::Wildcard`] (everything was, by naming nothing). Callers that
    /// must distinguish those two — most of them — should match instead.
    pub fn declared(&self) -> Option<&[E]> {
        match self {
            Self::Declared(effects) => Some(effects),
            Self::Inferred | Self::Wildcard(_) => None,
        }
    }

    /// The enumerated effects, empty when there are none to enumerate. For loops
    /// that treat "inferred" and "all" alike because they only inspect entries.
    pub fn effects(&self) -> &[E] {
        match self {
            Self::Declared(effects) => effects,
            Self::Inferred | Self::Wildcard(_) => &[],
        }
    }

    /// Whether the callable declared no row at all.
    pub fn is_inferred(&self) -> bool {
        matches!(self, Self::Inferred)
    }

    /// Whether a row was written, whatever it said. The negation of
    /// [`EffectRow::is_inferred`], named positively for the sites that ask
    /// "did the author state a row".
    pub fn is_declared(&self) -> bool {
        !self.is_inferred()
    }

    /// Whether this is the all-effects row.
    pub fn is_wildcard(&self) -> bool {
        matches!(self, Self::Wildcard(_))
    }

    /// The span of the `*` token, for a diagnostic that must point at it.
    pub fn wildcard_span(&self) -> Option<Span> {
        match self {
            Self::Wildcard(span) => Some(*span),
            Self::Inferred | Self::Declared(_) => None,
        }
    }

    /// Whether this is the explicit pure row `!{}` — a positive claim that the
    /// callable performs no effect, as distinct from having claimed nothing.
    pub fn is_explicitly_pure(&self) -> bool {
        matches!(self, Self::Declared(effects) if effects.is_empty())
    }
}

// ----------------------------------------------------------------------------
// Built-in effect vocabulary
// ----------------------------------------------------------------------------

/// Levenshtein radius within which an unknown namespace is reported as a probable
/// typo of a built-in. Deliberately one: at two edits the two-letter namespaces
/// (`fs`, `ui`, `db`) sit within reach of most short custom names, and an open
/// vocabulary would drown in false accusations.
const TYPO_EDIT_RADIUS: usize = 1;

/// Separator between namespace and operation in a fully-qualified effect path.
const PATH_SEP: char = '.';

/// The row claiming every capability, as a *string*. [`EffectRow::Wildcard`] is
/// the row itself; this spelling is what policy capability sets and journal
/// records use, and `classify` passes it through untouched.
pub const WILDCARD_ROW: &str = "*";

/// What may legally follow a built-in namespace in an effect row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    /// The namespace splits into enumerated operations, and those operations —
    /// not the bare namespace — are what the runtime derives (the runtime's
    /// `effect_demand::required_effects`) and what policy allow/forbid sets
    /// match by exact string. A bare `!{fs}` stays warning-free as a coarse
    /// family grant, but it is not the same authority: see `is_benign`.
    Ops(&'static [&'static str]),
    /// The namespace *is* the whole capability; there is no operation to name.
    ///
    /// Modelled as its own shape rather than `Ops(&[])` on purpose. An empty op
    /// list reads as "has operations, none of them known", which would (a) turn
    /// every `!{random.x}` into an unknown-operation warning printing an empty
    /// canonical list, and (b) — the original defect — let a caller treat "no
    /// ops" as "not a built-in" and hand the name to the typo search, where it
    /// matches itself at distance zero.
    Atomic,
}

/// One built-in effect namespace and the shape of the paths that may name it.
pub struct Namespace {
    /// The namespace token as written in a row (`fs` in `!{fs.read}`).
    pub name: &'static str,
    pub shape: Shape,
}

const fn ns(name: &'static str, shape: Shape) -> Namespace {
    Namespace { name, shape }
}

/// Every built-in effect namespace, with the capability each one authorises.
///
/// Order is significant and matches the historical list: the typo search reports
/// the first entry within `TYPO_EDIT_RADIUS`. No two names are currently that
/// close (asserted by `namespace_names_are_unambiguous`), so the suggestion is
/// in fact order-independent — the test exists to keep it that way when a new
/// namespace is added here.
pub const NAMESPACES: &[Namespace] = &[
    // Project-confined file access; `write` also covers create/remove/move.
    ns("fs", Shape::Ops(&["read", "write"])),
    // Outbound connections (endpoint-scoped), inbound listeners, datagram sends.
    ns("net", Shape::Ops(&["connect", "listen", "send"])),
    // Executing, patching, or generating program text — a taint sink.
    ns("code", Shape::Ops(&["exec", "patch", "gen"])),
    // Launching operating-system processes.
    ns("proc", Shape::Ops(&["run", "spawn"])),
    // Telemetry: recording spans/metrics and exporting the collected batch.
    ns("observe", Shape::Ops(&["record", "export"])),
    // The in-process agent memory store.
    ns("memory", Shape::Ops(&["read", "write"])),
    // The in-process event bus: publishing events and subscribing to them.
    ns("event", Shape::Ops(&["emit", "subscribe"])),
    // Process environment variables.
    ns("env", Shape::Ops(&["read", "write"])),
    // Project configuration (`sema.toml` and the config registry).
    ns("config", Shape::Ops(&["read"])),
    // Installing packages into the project.
    ns("package", Shape::Ops(&["install"])),
    // Terminal/user-facing output: normal rendering versus alerting.
    ns("ui", Shape::Ops(&["render", "notify"])),
    // Model inference, embedding, and weight loading — all taint sources.
    ns("model", Shape::Ops(&["invoke", "embed", "load"])),
    // SQL backend access.
    ns("db", Shape::Ops(&["read", "write"])),
    // Mutating the policy stack itself; `policy.change` is the danger floor no
    // posture may grant (`governor::DANGER_FLOOR`).
    ns("policy", Shape::Ops(&["change"])),
    // Real wall time. The deterministic `clock.now`/`epoch_s` family is a fixed
    // epoch and derives no effect at all; `wall_*`/`mono_ms` read it and
    // `clock.sleep(duration)` blocks on it (one effect per call, never per tick).
    ns("clock", Shape::Ops(&["read", "sleep"])),
    // Nondeterminism. Atomic: no runtime operation derives a `random.*` effect
    // and the governance map grants none, so `!{random}` is the complete and
    // canonical spelling of this authority.
    ns("random", Shape::Atomic),
    // Calling foreign code across the C ABI / Python / Node bridges — a taint
    // source.
    ns("ffi", Shape::Ops(&["call"])),
    // Requesting human approval (fail-closed when headless).
    ns("human", Shape::Ops(&["approve"])),
    // Spawning sub-agents.
    ns("agent", Shape::Ops(&["spawn"])),
];

/// Host-free effects — journaled or purely in-process — auto-granted by the
/// governor under every non-admin posture, so ordinary programs (logging, clock,
/// in-process memory, terminal render, config, events) run without enumerating
/// each one.
///
/// Every entry must be a namespace+operation that `NAMESPACES` spells the same
/// way; `benign_effects_are_canonical_paths` asserts it. That invariant is the
/// one that broke: `event.subscribe` was granted here while the checker's copy
/// of the `event` operations listed only `emit`, so writing the very effect the
/// governor hands out for free warned that it was a typo.
pub const BENIGN_EFFECTS: &[&str] = &[
    "observe.record",  // write a span/metric into this run's own journal
    "observe.export",  // flush that journal's collected batch
    "clock.read",      // read real wall time (never settable)
    "clock.sleep",     // block this program for a duration of wall time
    "memory.read",     // query the in-process agent memory store
    "memory.write",    // retain into that same in-process store
    "config.read",     // read already-loaded project configuration
    "ui.render",       // print to this program's own terminal
    "ui.notify",       // print an alert to that same terminal
    "event.emit",      // publish on the in-process event bus
    "event.subscribe", // receive from that same in-process bus
];

/// The built-in namespace named `name`, if there is one.
fn lookup(name: &str) -> Option<&'static Namespace> {
    NAMESPACES.iter().find(|entry| entry.name == name)
}

/// Whether `name` is a built-in effect namespace, whatever its shape.
pub fn is_builtin_namespace(name: &str) -> bool {
    lookup(name).is_some()
}

/// The operations a built-in namespace enumerates.
///
/// `None` means "does not enumerate operations", which covers BOTH an unknown
/// namespace and an `Atomic` built-in. Deciding whether a path is a typo from
/// this answer alone is precisely the conflation that made `!{random}` warn:
/// use `classify`, or pair this with `is_builtin_namespace`.
pub fn canonical_ops(name: &str) -> Option<&'static [&'static str]> {
    match lookup(name)?.shape {
        Shape::Ops(ops) => Some(ops),
        Shape::Atomic => None,
    }
}

/// Whether a fully-qualified effect path is host-free and therefore auto-granted
/// under every non-admin posture. Matching is exact, mirroring the policy
/// allow-set check in `calls::deny_reason`: a bare `!{clock}` is NOT benign,
/// only `!{clock.read}` is.
pub fn is_benign(effect: &str) -> bool {
    BENIGN_EFFECTS.contains(&effect)
}

/// Whether `path` names a built-in capability family, i.e. an effect a policy
/// governs (§3.6). A policy `examples:` entry whose outer call is one of these
/// is a *direct effect* verifiable against the policy at load time; anything else
/// (a call to a user function) would need effect inference and is skipped.
pub fn is_effect_path(path: &str) -> bool {
    is_builtin_namespace(path.split(PATH_SEP).next().unwrap_or(""))
}

/// What the built-in vocabulary has to say about one effect-row path.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowVerdict {
    /// A canonical built-in path, a bare built-in family grant, the wildcard row,
    /// or a distinct custom capability. The vocabulary is open, so all four are
    /// legitimate and silent.
    Accepted,
    /// A built-in namespace qualified by an operation it does not have
    /// (`fs.raed`): the row declares authority nothing will ever check.
    UnknownOp {
        ns: &'static str,
        canonical: &'static [&'static str],
    },
    /// An `Atomic` built-in given an operation suffix (`random.sample`). Same
    /// inert-authority problem as `UnknownOp`, but there is no canonical
    /// operation list to suggest — the bare namespace is the whole capability.
    AtomicWithOp { ns: &'static str },
    /// An unknown namespace within one edit of `builtin` — a probable misspelling
    /// of a real capability rather than a deliberate custom one.
    NamespaceTypo { builtin: &'static str },
}

/// Classify one effect-row path (`"fs.read"`, `"random"`, `"mysql.query"`).
///
/// Only the first two segments are consulted, matching what the checker has
/// always inspected; a deeper path (`fs.read.extra`) is judged on `fs.read`.
pub fn classify(path: &str) -> RowVerdict {
    if path == WILDCARD_ROW {
        return RowVerdict::Accepted;
    }
    let mut segments = path.split(PATH_SEP);
    let name = segments.next().unwrap_or("");
    let op = segments.next();
    // Built-ins resolve FIRST. A namespace present in the table is never a
    // candidate for the typo search below, which would otherwise match it
    // against itself at distance zero.
    let Some(entry) = lookup(name) else {
        return match NAMESPACES
            .iter()
            .find(|entry| edit_distance(name, entry.name) <= TYPO_EDIT_RADIUS)
        {
            Some(entry) => RowVerdict::NamespaceTypo {
                builtin: entry.name,
            },
            None => RowVerdict::Accepted,
        };
    };
    match (entry.shape, op) {
        (Shape::Ops(ops), Some(op)) if !ops.contains(&op) => RowVerdict::UnknownOp {
            ns: entry.name,
            canonical: ops,
        },
        (Shape::Atomic, Some(_)) => RowVerdict::AtomicWithOp { ns: entry.name },
        _ => RowVerdict::Accepted,
    }
}

/// Levenshtein distance — used only to detect one-edit typos.
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            current[j + 1] = (prev[j + 1] + 1).min(current[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut current);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in effect entry: the row type is generic over the entry, and none
    /// of the row's own behaviour depends on what an entry is.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Entry(&'static str);

    #[test]
    fn the_three_row_states_stay_distinguishable() {
        // The distinction `Option<Vec<Effect>>` could not express: an omitted
        // row and an explicitly pure one are different claims.
        let inferred: EffectRow<Entry> = EffectRow::Inferred;
        let pure: EffectRow<Entry> = EffectRow::Declared(Vec::new());
        let declared = EffectRow::Declared(vec![Entry("fs.read")]);
        let wildcard: EffectRow<Entry> = EffectRow::Wildcard(Span::new(3, 4));

        assert!(inferred.is_inferred() && !inferred.is_explicitly_pure());
        assert!(pure.is_explicitly_pure() && !pure.is_inferred());
        assert!(!declared.is_explicitly_pure() && declared.is_declared());
        assert!(wildcard.is_wildcard() && wildcard.is_declared());

        assert_eq!(inferred.declared(), None);
        assert_eq!(pure.declared(), Some(&[][..]));
        assert_eq!(declared.declared(), Some(&[Entry("fs.read")][..]));
        assert_eq!(wildcard.declared(), None);
        assert_eq!(wildcard.wildcard_span(), Some(Span::new(3, 4)));
        assert!(wildcard.effects().is_empty());
    }

    #[test]
    fn default_is_the_inferred_row() {
        // A callable that says nothing infers, fail-closed; it never defaults to
        // pure (which would be an unearned purity claim) or to wildcard.
        assert!(EffectRow::<Entry>::default().is_inferred());
    }

    #[test]
    fn builtin_namespaces_are_never_typos_of_themselves() {
        // The `random` regression: it is a built-in that enumerates no
        // operations, and the old checker read "no operations" as "unknown
        // namespace", then found it one edit (zero, in fact) from itself.
        assert_eq!(classify("random"), RowVerdict::Accepted);
        // Bare mention of an operation-bearing namespace is a coarse family
        // grant, not a typo — the corpus writes `!{clock}` this way.
        assert_eq!(classify("clock"), RowVerdict::Accepted);
        for entry in NAMESPACES {
            assert_eq!(
                classify(entry.name),
                RowVerdict::Accepted,
                "bare built-in `{}` must not warn",
                entry.name
            );
        }
    }

    #[test]
    fn benign_effects_are_canonical_paths() {
        // The consistency assertion that would have caught `event.subscribe`:
        // an effect the governor auto-grants must be spelled exactly as this
        // table spells it, or the checker warns about free authority.
        for effect in BENIGN_EFFECTS {
            assert_eq!(
                classify(effect),
                RowVerdict::Accepted,
                "auto-granted `{effect}` must not warn"
            );
            let (name, op) = effect
                .split_once(PATH_SEP)
                .unwrap_or_else(|| panic!("benign effect `{effect}` must be fully qualified"));
            let ops = canonical_ops(name)
                .unwrap_or_else(|| panic!("benign effect `{effect}` names no known namespace"));
            assert!(
                ops.contains(&op),
                "benign effect `{effect}` is not a canonical operation of `{name}` ({ops:?})"
            );
        }
    }

    #[test]
    fn event_subscribe_is_canonical_and_benign() {
        assert_eq!(classify("event.subscribe"), RowVerdict::Accepted);
        assert!(is_benign("event.subscribe"));
        // Exact match, as the policy allow-set does it: the family is not the op.
        assert!(!is_benign("event"));
        assert!(!is_benign("clock"));
    }

    #[test]
    fn genuine_typos_still_warn() {
        assert_eq!(
            classify("fs.raed"),
            RowVerdict::UnknownOp {
                ns: "fs",
                canonical: &["read", "write"],
            }
        );
        assert_eq!(
            classify("fss.read"),
            RowVerdict::NamespaceTypo { builtin: "fs" }
        );
        // An atomic namespace still participates in the typo search.
        assert_eq!(
            classify("randon"),
            RowVerdict::NamespaceTypo { builtin: "random" }
        );
        assert_eq!(
            classify("clocs"),
            RowVerdict::NamespaceTypo { builtin: "clock" }
        );
        // ...but qualifying it is a different mistake, with a different message.
        assert_eq!(
            classify("random.sample"),
            RowVerdict::AtomicWithOp { ns: "random" }
        );
    }

    #[test]
    fn custom_capabilities_pass_silently() {
        // Open vocabulary (§3.6). `climate` is four edits from `clock`, well
        // outside the radius, so a distinct custom name is never accused.
        for custom in ["mysql.query", "climate.forecast", "stripe.charge", "kafka"] {
            assert_eq!(
                classify(custom),
                RowVerdict::Accepted,
                "custom capability `{custom}` must pass"
            );
        }
        assert_eq!(classify(WILDCARD_ROW), RowVerdict::Accepted);
    }

    #[test]
    fn namespace_names_are_unambiguous() {
        // Two built-ins within the typo radius would make the suggestion depend
        // on table order, and a bare mention of one could be reported as a
        // misspelling of the other.
        for (index, entry) in NAMESPACES.iter().enumerate() {
            for other in &NAMESPACES[index + 1..] {
                assert!(
                    edit_distance(entry.name, other.name) > TYPO_EDIT_RADIUS,
                    "`{}` and `{}` are within the typo radius",
                    entry.name,
                    other.name
                );
            }
        }
    }

    #[test]
    fn effect_paths_cover_every_namespace_and_nothing_else() {
        for entry in NAMESPACES {
            assert!(is_effect_path(entry.name));
            assert!(is_effect_path(&format!("{}{PATH_SEP}anything", entry.name)));
        }
        assert!(!is_effect_path("mysql.query"));
        assert!(!is_effect_path(""));
    }
}
