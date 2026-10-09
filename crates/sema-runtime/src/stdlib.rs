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
    (
        "algebra",
        include_str!("../assets/stdlib/sema/algebra.sema"),
    ),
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
    (
        "inference",
        include_str!("../assets/stdlib/sema/inference.sema"),
    ),
    ("web", include_str!("../assets/stdlib/sema/web.sema")),
    (
        "world_model",
        include_str!("../assets/stdlib/sema/world_model.sema"),
    ),
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use super::*;

    /// Module sources, relative to the crate root. The `include_str!` paths above
    /// resolve from `src/` and so carry a `../` prefix that this runtime path,
    /// anchored at `CARGO_MANIFEST_DIR`, must not repeat.
    const STDLIB_ASSET_DIR: &str = "assets/stdlib/sema";

    fn asset_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(STDLIB_ASSET_DIR)
    }

    /// `STDLIB` is hand-maintained while the sources are separate files, so a new
    /// module can land in the asset directory and never become importable. Compare
    /// both directions: an unregistered file and a stale entry each fail here.
    #[test]
    fn stdlib_registry_matches_asset_dir() {
        let on_disk: BTreeSet<String> = std::fs::read_dir(asset_dir())
            .expect("read stdlib asset directory")
            .map(|entry| entry.expect("read stdlib asset entry").path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "sema"))
            .map(|path| {
                path.file_stem()
                    .expect("stdlib module file stem")
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        let registered: BTreeSet<String> =
            STDLIB.iter().map(|(stem, _)| (*stem).to_owned()).collect();
        assert_eq!(
            registered, on_disk,
            "STDLIB and {STDLIB_ASSET_DIR} disagree; register new modules in STDLIB"
        );
        // Two entries sharing a stem collapse into one set member above, yet at
        // resolution time one would silently shadow the other — so count as well.
        assert_eq!(STDLIB.len(), registered.len(), "duplicate stem in STDLIB");
    }

    /// A copy-paste slip can pair one stem with another module's `include_str!`.
    /// The set comparison cannot see that, because both names still exist.
    #[test]
    fn stdlib_entries_embed_their_own_source() {
        let dir = asset_dir();
        for (stem, source) in STDLIB {
            let path = dir.join(format!("{stem}.sema"));
            let disk = std::fs::read_to_string(&path)
                .unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
            assert_eq!(*source, disk, "{stem} embeds a different module's source");
        }
    }
}
