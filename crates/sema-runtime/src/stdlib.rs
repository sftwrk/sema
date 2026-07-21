//! The Sema standard library — written in Sema, embedded in the compiler.
//!
//! These modules are shipped with the runtime and made available to every project
//! under the `std` package, so any program can `from std.belief import Belief`
//! with no installation. They are the neurosymbolic components (belief, usage,
//! provenance, caching, the agent-loop combinator, document rendering) expressed
//! in Sema itself rather than hardcoded in Rust — so their parameters and logic
//! are changeable in the language. A user module with the same stem shadows the
//! stdlib one (packages lose to project source, §5.46).

/// (module stem, source). The stem is what `from std.<stem> import …` resolves to.
pub const STDLIB: &[(&str, &str)] = &[
    (
        "collections",
        include_str!("../assets/stdlib/sema/collections.sema"),
    ),
    ("json", include_str!("../assets/stdlib/sema/json.sema")),
    ("toml", include_str!("../assets/stdlib/sema/toml.sema")),
    ("crypto", include_str!("../assets/stdlib/sema/crypto.sema")),
    ("binary", include_str!("../assets/stdlib/sema/binary.sema")),
    ("files", include_str!("../assets/stdlib/sema/files.sema")),
    ("belief", include_str!("../assets/stdlib/sema/belief.sema")),
    (
        "epistemic",
        include_str!("../assets/stdlib/sema/epistemic.sema"),
    ),
    (
        "adaptive_dynamics",
        include_str!("../assets/stdlib/sema/adaptive_dynamics.sema"),
    ),
    (
        "quantities",
        include_str!("../assets/stdlib/sema/quantities.sema"),
    ),
    ("usage", include_str!("../assets/stdlib/sema/usage.sema")),
    (
        "provenance",
        include_str!("../assets/stdlib/sema/provenance.sema"),
    ),
    (
        "agent_loop",
        include_str!("../assets/stdlib/sema/agent_loop.sema"),
    ),
    (
        "document",
        include_str!("../assets/stdlib/sema/document.sema"),
    ),
    ("cache", include_str!("../assets/stdlib/sema/cache.sema")),
    ("agents", include_str!("../assets/stdlib/sema/agents.sema")),
    (
        "circuits",
        include_str!("../assets/stdlib/sema/circuits.sema"),
    ),
    (
        "completion",
        include_str!("../assets/stdlib/sema/completion.sema"),
    ),
    ("web", include_str!("../assets/stdlib/sema/web.sema")),
    (
        "world_model",
        include_str!("../assets/stdlib/sema/world_model.sema"),
    ),
];
