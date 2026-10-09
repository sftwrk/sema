//! Module-private-by-default visibility (LANGUAGE §5.18).
//!
//! Declarations are private unless marked `pub`. These tests pin the rule at
//! both surfaces that enforce it — `check_project` (static diagnostics) and
//! `Interp::load` via `run_project` (import resolution) — and pin the two
//! failure modes as *distinguishable*: reaching for a private name is a
//! visibility mistake, reaching for a name that does not exist is a typo.

use std::fs;
use std::path::{Path, PathBuf};

use sema_runtime::check::check_project;

mod common;

/// Materialize a throwaway project from `(module stem, source)` pairs.
fn project(name: &str, modules: &[(&str, &str)]) -> PathBuf {
    let root = common::fixture_root("module-visibility").join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    for (stem, src) in modules {
        fs::write(root.join("src").join(format!("{stem}.sema")), src).unwrap();
    }
    root
}

fn errors(name: &str, modules: &[(&str, &str)]) -> Vec<String> {
    let root = project(name, modules);
    check_project(&root)
        .expect("check runs")
        .into_iter()
        .map(|d| d.message)
        .collect()
}

/// The load-time error, or `Ok(())` when the project loads and runs.
fn load(root: &Path) -> Result<(), String> {
    sema_runtime::run_project(root).map(|_| ())
}

const MAIN: &str = "def main() -> None !{}:\n    return\n";

// ---------------------------------------------------------------------------
// The core rule: private is not importable, `pub` is.
// ---------------------------------------------------------------------------

#[test]
fn private_symbol_imported_across_modules_is_rejected_with_a_visibility_error() {
    let found = errors(
        "vis_private_import",
        &[
            ("domain", "def secret() -> int !{}:\n    return 1\n"),
            (
                "main",
                "from domain import secret\ndef main() -> None !{}:\n    return\n",
            ),
        ],
    );
    let hit = found
        .iter()
        .find(|m| m.contains("secret"))
        .unwrap_or_else(|| panic!("expected a diagnostic about `secret`: {found:?}"));
    // Names the symbol, the defining module, and the fix.
    assert!(hit.contains("module-private"), "{hit}");
    assert!(hit.contains("`domain`"), "{hit}");
    assert!(hit.contains("mark it `pub`"), "{hit}");
}

#[test]
fn pub_symbol_imports_cleanly() {
    let found = errors(
        "vis_pub_import",
        &[
            ("domain", "pub def shared() -> int !{}:\n    return 1\n"),
            (
                "main",
                "from domain import shared\ndef main() -> int !{}:\n    return shared()\n",
            ),
        ],
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn nonexistent_symbol_still_reports_not_found_not_a_visibility_error() {
    let found = errors(
        "vis_missing_import",
        &[
            ("domain", "pub def shared() -> int !{}:\n    return 1\n"),
            (
                "main",
                "from domain import shraed\ndef main() -> None !{}:\n    return\n",
            ),
        ],
    );
    let hit = found
        .iter()
        .find(|m| m.contains("shraed"))
        .unwrap_or_else(|| panic!("expected a diagnostic about `shraed`: {found:?}"));
    assert!(hit.contains("is not exported by"), "{hit}");
    // A typo must never be dressed up as a visibility problem.
    assert!(!hit.contains("module-private"), "{hit}");
}

#[test]
fn private_symbol_is_freely_usable_within_its_own_module() {
    let found = errors(
        "vis_private_local",
        &[(
            "main",
            "def helper() -> int !{}:\n    return 2\n\
             pub def main() -> int !{}:\n    return helper()\n",
        )],
    );
    assert!(found.is_empty(), "{found:?}");
}

// ---------------------------------------------------------------------------
// Members follow their container; re-export is explicit.
// ---------------------------------------------------------------------------

#[test]
fn enum_variants_follow_the_enum() {
    // A `pub enum` exports its variants: there is no per-variant marker.
    let found = errors(
        "vis_enum_pub",
        &[
            ("domain", "pub enum Grade:\n    Bronze\n    Gold\n"),
            (
                "main",
                "from domain import Grade\ndef main() -> None !{}:\n    g = Grade.Gold\n    return\n",
            ),
        ],
    );
    assert!(found.is_empty(), "{found:?}");

    // A private enum takes its variants down with it.
    let found = errors(
        "vis_enum_private",
        &[
            ("domain", "enum Grade:\n    Bronze\n    Gold\n"),
            (
                "main",
                "from domain import Grade\ndef main() -> None !{}:\n    return\n",
            ),
        ],
    );
    assert!(
        found
            .iter()
            .any(|m| m.contains("Grade") && m.contains("module-private")),
        "{found:?}"
    );
}

#[test]
fn pub_from_import_re_exports_the_name() {
    // `facade` re-exports `Money`, so `main` may import it from `facade` even
    // though `facade` declares nothing of its own.
    let modules = &[
        ("domain", "pub struct Money:\n    cents: int\n"),
        ("facade", "pub from domain import Money\n"),
        (
            "main",
            "from facade import Money\ndef main() -> None !{}:\n    m = Money(cents=1)\n    return\n",
        ),
    ];
    assert!(errors("vis_reexport", modules).is_empty());
    // The re-export must also bind at load time, not just satisfy the checker.
    load(&project("vis_reexport_run", &[modules[0], modules[1], ("main", "from facade import Money\ndef main() -> None !{}:\n    m = Money(cents=1)\n    return\n")]))
        .expect("re-exported name binds at load time");
}

#[test]
fn a_plain_import_does_not_re_export() {
    // Without `pub`, `facade`'s local binding stays private — implicit
    // re-export is a rejected alternative in §5.18.
    let found = errors(
        "vis_no_implicit_reexport",
        &[
            ("domain", "pub struct Money:\n    cents: int\n"),
            ("facade", "from domain import Money\n"),
            (
                "main",
                "from facade import Money\ndef main() -> None !{}:\n    return\n",
            ),
        ],
    );
    assert!(
        found
            .iter()
            .any(|m| m.contains("Money") && m.contains("module-private")),
        "{found:?}"
    );
}

// ---------------------------------------------------------------------------
// Namespace handles and the package graph.
// ---------------------------------------------------------------------------

#[test]
fn namespace_member_access_enforces_the_same_rule() {
    let found = errors(
        "vis_namespace_member",
        &[
            (
                "domain",
                "pub def shared() -> int !{}:\n    return 1\ndef hidden() -> int !{}:\n    return 2\n",
            ),
            (
                "main",
                "import domain as d\n\
                 def main() -> int !{}:\n    return d.hidden()\n",
            ),
        ],
    );
    assert!(
        found
            .iter()
            .any(|m| m.contains("d.hidden") && m.contains("module-private")),
        "{found:?}"
    );

    // The public member through the same handle is fine, and a local variable
    // shadowing the alias must not draw a visibility error.
    let found = errors(
        "vis_namespace_ok",
        &[
            (
                "domain",
                "pub def shared() -> int !{}:\n    return 1\ndef hidden() -> int !{}:\n    return 2\n",
            ),
            (
                "main",
                "import domain as d\n\
                 pub struct Box:\n    hidden: int\n\
                 def shadowed() -> int !{}:\n    d = Box(hidden=3)\n    return d.hidden\n\
                 def main() -> int !{}:\n    return d.shared()\n",
            ),
        ],
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn cyclic_imports_are_a_compile_error_naming_the_cycle() {
    let modules: &[(&str, &str)] = &[
        (
            "a",
            "pub def fa() -> int !{}:\n    return 1\nfrom b import fb\n",
        ),
        (
            "b",
            "pub def fb() -> int !{}:\n    return 2\nfrom a import fa\n",
        ),
        ("main", MAIN),
    ];
    let found = errors("vis_cycle", modules);
    let hit = found
        .iter()
        .find(|m| m.contains("cyclic import"))
        .unwrap_or_else(|| panic!("expected a cycle diagnostic: {found:?}"));
    assert!(hit.contains("a") && hit.contains("b"), "{hit}");
    // The loader rejects it too, so a cycle can never reach execution.
    let error = load(&project("vis_cycle_run", modules)).expect_err("cycle must not load");
    assert!(error.contains("cyclic import"), "{error}");
}

// ---------------------------------------------------------------------------
// The loader enforces independently of the static checker.
// ---------------------------------------------------------------------------

#[test]
fn loader_rejects_a_private_import_with_the_same_message() {
    let error = load(&project(
        "vis_loader_private",
        &[
            ("domain", "def secret() -> int !{}:\n    return 1\n"),
            (
                "main",
                "from domain import secret\ndef main() -> None !{}:\n    return\n",
            ),
        ],
    ))
    .expect_err("a private import must not load");
    assert!(error.contains("module-private"), "{error}");
    assert!(error.contains("`domain`"), "{error}");
}

#[test]
fn loader_hides_private_names_from_a_namespace_handle() {
    // The handle carries only the public surface, so a private member is
    // absent rather than reachable by spelling it out.
    let error = load(&project(
        "vis_loader_namespace",
        &[
            ("domain", "def hidden() -> int !{}:\n    return 2\n"),
            (
                "main",
                "import domain as d\ndef main() -> int !{}:\n    return d.hidden()\n",
            ),
        ],
    ))
    .expect_err("a private member must not be reachable through the handle");
    assert!(!error.is_empty(), "{error}");
}

#[test]
fn stdlib_public_surface_covers_what_it_documents() {
    // The stdlib loads through the same path as user modules, so a shipped
    // module that forgot `pub` would break every importer. This pins the
    // loader; the checker enforces the same rule against the same embedded
    // surface — see `check_rejects_a_private_stdlib_import`.
    load(&project(
        "vis_stdlib_surface",
        &[(
            "main",
            "from std.collections import join_str, dedup_ints\n\
             from std.usage import Usage, zero\n\
             from std.world_model import State, world_tree\n\
             from std.json import encode\n\
             from std.quantities import Dimension, Quantity, Unit\n\
             from std.quantities import quantity, convert, display_value, meters, seconds\n\
             from std.quantities import same_dimension, multiply_dimensions, divide_dimensions\n\
             from std.quantities import derivative_compatible\n\
             from std.inference import SamplingOptions, GenerationLimits, InferenceTask\n\
             from std.inference import valid_sampling, greedy_sampling, valid_generation_limits\n\
             from std.inference import valid_task, render_task, strip_outer_fence, contains_all\n\
             def main() -> None !{}:\n    return\n",
        )],
    ))
    .expect("documented stdlib names are importable");
}

// ---------------------------------------------------------------------------
// The embedded stdlib is a checked import target, not a hole in `check`.
//
// `check_project` used to resolve project modules only, so `from std.X import
// <private>` fell through import resolution entirely: the program passed
// `sema check` and then died under `run`/`assure` with `private_import_error`.
// The public surface of every imported `std` module now joins the checker's
// lookup table. The *surface* only — stdlib bodies are never checked, so a
// diagnostic about shipped code can never land in a user's output.
// ---------------------------------------------------------------------------

/// `world_model.leaks_hidden` is an internal invariant helper: `transition` and
/// `advance` call it from their `ensure` clauses and nothing exports it. If it
/// ever becomes part of the contract, mark it `pub` and pick another private
/// name here — do not delete the test.
const PRIVATE_STDLIB: &str = "from std.world_model import leaks_hidden\n";

#[test]
fn check_rejects_a_private_stdlib_import() {
    let source = format!("{PRIVATE_STDLIB}{MAIN}");
    let modules: &[(&str, &str)] = &[("main", &source)];
    let found = errors("vis_stdlib_private_check", modules);
    let hit = found
        .iter()
        .find(|m| m.contains("leaks_hidden"))
        .unwrap_or_else(|| panic!("expected a diagnostic about `leaks_hidden`: {found:?}"));
    // Same symbol, same defining module, same fix-it as a project-local import.
    assert!(hit.contains("module-private"), "{hit}");
    assert!(hit.contains("`world_model`"), "{hit}");
    assert!(hit.contains("mark it `pub`"), "{hit}");
    // The load-time error this used to be the only witness to still fires, so
    // the two surfaces agree instead of one covering for the other.
    let error = load(&project("vis_stdlib_private_load", modules))
        .expect_err("a private stdlib import must not load");
    assert!(error.contains("module-private"), "{error}");
}

#[test]
fn a_nonexistent_stdlib_name_is_a_typo_not_a_visibility_error() {
    let source = format!("from std.world_model import leaks_hiden\n{MAIN}");
    let found = errors("vis_stdlib_missing_check", &[("main", &source)]);
    let hit = found
        .iter()
        .find(|m| m.contains("leaks_hiden"))
        .unwrap_or_else(|| panic!("expected a diagnostic about `leaks_hiden`: {found:?}"));
    assert!(hit.contains("not exported"), "{hit}");
    assert!(!hit.contains("module-private"), "{hit}");
}

#[test]
fn public_stdlib_imports_check_clean() {
    // The guard against over-rejection: resolving `std.…` must reject exactly
    // what the loader rejects and nothing more. Covers both import forms, since
    // a namespace handle obeys the same rule at each use site.
    let found = errors(
        "vis_stdlib_public_check",
        &[(
            "main",
            "from std.collections import join_str, dedup_ints\n\
             from std.usage import Usage, zero\n\
             from std.world_model import State, world_tree, advance\n\
             import std.json as j\n\
             def main() -> None !{}:\n    j.encode(zero())\n    return\n",
        )],
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn no_diagnostic_is_reported_from_inside_a_stdlib_module() {
    // Resolving stdlib imports must not drag stdlib bodies into the per-file
    // passes: the stdlib is shipped code the user cannot edit, and its own
    // internal state is not their problem. Non-vacuous — the private import
    // guarantees at least one diagnostic whose provenance can be checked.
    let source = format!("{PRIVATE_STDLIB}{MAIN}");
    let root = project("vis_stdlib_no_leak", &[("main", &source)]);
    let found = check_project(&root).expect("check runs");
    assert!(
        !found.is_empty(),
        "expected the private import to be reported"
    );
    // Compare against the root the fixture actually used, so this stays true
    // however fixture directories are named or made unique. `check_project`
    // canonicalizes, so the expected path must be canonical too.
    let mine = root
        .canonicalize()
        .expect("fixture root exists")
        .join("src");
    for diagnostic in &found {
        assert_eq!(
            Path::new(&diagnostic.file).parent(),
            Some(mine.as_path()),
            "diagnostic escaped the project: {}: {}",
            diagnostic.file,
            diagnostic.message
        );
    }
}
