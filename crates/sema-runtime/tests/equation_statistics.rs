//! Bounded finite-real statistics across the tree-walker and bytecode VM.

use std::fs;

mod common;

fn run(expression: &str, vm: bool) -> Result<String, String> {
    let root = common::fixture_root("equation-statistics");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        format!(
            "equation probe() -> any:\n    return {expression}\n\ndef main() -> any !{{}}:\n    return probe()\n"
        ),
    )
    .unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

#[test]
fn bounded_statistics_cross_both_runtime_engines_and_aliases() {
    let expression = "(expectation([1, 2, 3]), E([1, 2, 3]), mean([1, 2, 3]), variance([1, 2, 3]), Var([1, 2, 3]), std([1, 2, 3]), covariance([1, 2], [2, 4]), Cov([1, 2], [2, 4]), correlation([1, 2], [2, 4]), Corr([1, 2], [2, 4]), entropy([0.25, 0.75]), H([0.25, 0.75]), cross_entropy([0.25, 0.75], [0.5, 0.5]), kl_divergence([0.25, 0.75], [0.5, 0.5]), D_KL([0.25, 0.75], [0.5, 0.5]), js_divergence([0.25, 0.75], [0.5, 0.5]), JS([0.25, 0.75], [0.5, 0.5]))";
    let tree = run(expression, false).unwrap();
    let vm = run(expression, true).unwrap();
    assert_eq!(tree, vm);
    let fields = tree
        .trim_matches(['(', ')'])
        .split(", ")
        .collect::<Vec<_>>();
    assert_eq!(fields.len(), 17, "{tree}");
    assert_eq!(&fields[..3], &["2.0", "2.0", "2.0"]);
    assert_eq!(fields[3], fields[4]);
    assert_eq!(fields[6], fields[7]);
    assert_eq!(fields[8], fields[9]);
    assert_eq!(fields[10], fields[11]);
    assert_eq!(fields[13], fields[14]);
    assert_eq!(fields[15], fields[16]);
}

#[test]
fn probability_information_and_descriptive_extensions_cross_both_engines() {
    // `bayes_update` is a `ReturnKind::Vector` producer, so its result is a
    // dense vector and never equals a heterogeneous list literal (equation `==`
    // crosses representations only inside the scalar numeric tower). Pin the
    // exact posterior componentwise instead; `and` is excluded deliberately
    // because equation logic is strong-Kleene and yields `Truth`, not `bool`.
    let expression = "(abs(probability([1, 0, 1]) - 2.0 / 3.0) < 1e-15, P([1, 0, 1]) == probability([1, 0, 1]), conditional_probability([1, 0, 1], [1, 1, 0]) == 0.5, abs(moment([1, 2, 3], 2) - 14.0 / 3.0) < 1e-15, quantile([3, 1, 2], 0.5) == 2.0, abs(mutual_information([[0.5, 0.0], [0.0, 0.5]]) - 0.6931471805599453) < 1e-15, MI([[0.5, 0.0], [0.0, 0.5]]) == mutual_information([[0.5, 0.0], [0.0, 0.5]]), abs(bayes_update([0.5, 0.5], [0.2, 0.8])[0] - 0.2) + abs(bayes_update([0.5, 0.5], [0.2, 0.8])[1] - 0.8) == 0.0, regression([1, 2, 3], [2, 4, 5]) == linear_regression([1, 2, 3], [2, 4, 5]))";
    for vm in [false, true] {
        assert_eq!(
            run(expression, vm).unwrap(),
            "(true, true, true, true, true, true, true, true, true)",
            "vm={vm}"
        );
        assert_eq!(
            run("histogram([1, 1, 2], 2)", vm).unwrap(),
            "([2, 1], Tensor[3]([1, 1.5, 2]))",
            "vm={vm}"
        );
    }
}

#[test]
fn statistics_failures_are_typed_and_preflighted_without_panics() {
    let unary = [
        "expectation",
        "E",
        "mean",
        "variance",
        "Var",
        "std",
        "entropy",
        "H",
    ];
    let binary = [
        "covariance",
        "Cov",
        "correlation",
        "Corr",
        "cross_entropy",
        "kl_divergence",
        "D_KL",
        "js_divergence",
        "JS",
    ];
    for vm in [false, true] {
        for name in unary {
            let error = run(&format!("{name}()"), vm).unwrap_err();
            assert!(error.starts_with("ShapeError:"), "{name}, vm={vm}: {error}");
            let error = run(&format!("{name}([1], missing)"), vm).unwrap_err();
            assert!(error.starts_with("ShapeError:"), "{name}, vm={vm}: {error}");
            assert!(!error.contains("Undefined"), "{name}, vm={vm}: {error}");
        }
        for name in binary {
            let error = run(&format!("{name}([1])"), vm).unwrap_err();
            assert!(error.starts_with("ShapeError:"), "{name}, vm={vm}: {error}");
            let error = run(&format!("{name}([1], [1], missing)"), vm).unwrap_err();
            assert!(error.starts_with("ShapeError:"), "{name}, vm={vm}: {error}");
            assert!(!error.contains("Undefined"), "{name}, vm={vm}: {error}");
        }
        for (expression, kind) in [
            ("mean([])", "DomainError:"),
            ("mean([true])", "DTypeError:"),
            ("mean([inf])", "NonFinite:"),
            ("covariance([1], [1, 2])", "ShapeError:"),
            ("correlation([1, 1], [1, 2])", "DomainError:"),
            ("entropy([0.2, 0.2])", "DomainError:"),
            ("entropy([-0.1, 1.1])", "DomainError:"),
            ("cross_entropy([1, 0], [0, 1])", "DomainError:"),
            ("cross_entropy([1, 0], [1e308, 1e308])", "DomainError:"),
            ("kl_divergence([0.5, 0.5], [0.2, 0.2])", "DomainError:"),
            ("kl_divergence([1, 0], [1e308, 1e308])", "DomainError:"),
            ("js_divergence([0.5, 0.5], [0, 0.5])", "DomainError:"),
        ] {
            let error = run(expression, vm).unwrap_err();
            assert!(error.starts_with(kind), "{expression}, vm={vm}: {error}");
        }
    }
}
