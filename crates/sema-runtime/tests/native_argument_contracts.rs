//! D169 call-shape closure through actual dispatch, including stored values.
use sema_runtime::native_registry::{self as registry, KeywordPolicy, NativeModule};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
mod common;

fn project(source: &str) -> PathBuf {
    let root = common::fixture_root("native-argument-contracts");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}
fn run(root: &Path, vm: bool) -> Result<String, String> {
    sema_runtime::run_project_vm(root, vm).map(|outcome| outcome.main_result.display())
}
fn rejected(source: &str, vm: bool, message: &str) {
    let root = project(source);
    let error = run(&root, vm).unwrap_err();
    assert!(error.contains(message), "{source}\n{error}");
    assert!(!root.join("unexpected.txt").exists());
}

#[test]
fn all_actual_builtins_have_one_schema_and_reject_before_dispatch() {
    let actual = registry::runtime_builtin_names()
        .iter()
        .copied()
        .collect::<BTreeSet<_>>();
    assert_eq!(
        actual.len(),
        registry::runtime_builtin_names().len(),
        "dispatch names must not repeat"
    );
    let declared = registry::members(NativeModule::Builtin)
        .map(|row| row.name)
        .collect::<BTreeSet<_>>();
    assert_eq!(actual, declared);
    for name in actual {
        let row = registry::builtin_member(name).unwrap();
        for vm in [false, true] {
            let args = std::iter::repeat_n("None", row.arity.min)
                .collect::<Vec<_>>()
                .join(", ");
            let comma = if args.is_empty() { "" } else { ", " };
            rejected(&format!("def main() -> any !{{*}}:\n    alias = {name}\n    return alias({args}{comma}unknown_option=true)\n"), vm, "TypeError");
            if row.arity.min > 0 {
                rejected(
                    &format!("def main() -> any !{{*}}:\n    alias = {name}\n    return alias()\n"),
                    vm,
                    "TypeError",
                );
            }
            if let Some(maximum) = row.arity.max {
                let args = std::iter::repeat_n("None", maximum + 1)
                    .collect::<Vec<_>>()
                    .join(", ");
                rejected(
                    &format!(
                        "def main() -> any !{{*}}:\n    alias = {name}\n    return alias({args})\n"
                    ),
                    vm,
                    "TypeError",
                );
            }
        }
    }
}

#[test]
fn every_closed_native_namespace_rejects_unknown_options_before_work() {
    for row in registry::all().filter(|row| {
        matches!(
            row.module,
            NativeModule::Namespace(_) | NativeModule::Python
        )
    }) {
        if row.keywords == KeywordPolicy::Any {
            continue;
        }
        let namespace = row.module.label();
        let import = if registry::ambient_namespace_names().contains(&namespace) {
            String::new()
        } else {
            format!("import {namespace}\n")
        };
        let args = std::iter::repeat_n("None", row.arity.min)
            .collect::<Vec<_>>()
            .join(", ");
        let comma = if args.is_empty() { "" } else { ", " };
        for vm in [false, true] {
            let source = format!("{import}def main() -> any !{{*}}:\n    alias = {namespace}.{}\n    return alias({args}{comma}unknown_option=true)\n", row.name);
            rejected(&source, vm, "TypeError");
        }
    }
}

#[test]
fn physics_attribute_enumeration_and_tensor_forwarding_have_exact_schema_parity() {
    for kind in ["network", "field", "particles", "group"] {
        let actual = registry::runtime_physics_method_names(kind).collect::<BTreeSet<_>>();
        let declared = registry::all().filter(|row| matches!(row.module, NativeModule::Receiver(prefix) if prefix.strip_prefix("physics.").is_some_and(|tail| tail.trim_end_matches('.') == kind)))
            .map(|row| row.name).collect::<BTreeSet<_>>();
        assert_eq!(actual, declared, "physics.{kind}");
    }
    let actual = registry::runtime_tensor_methods()
        .iter()
        .map(|(name, _)| *name)
        .collect::<BTreeSet<_>>();
    let declared = registry::members(NativeModule::Receiver("Tensor."))
        .map(|row| row.name)
        .collect::<BTreeSet<_>>();
    assert_eq!(actual, declared);
    let all = registry::all()
        .map(|row| (row.module, row.name))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        all.len(),
        registry::all().count(),
        "one row per native member"
    );
}

#[test]
fn meaningful_keywords_and_positional_only_contracts_cross_both_engines() {
    let source = r#"import stream
import tools
def main() -> any !{ffi.call}:
    ensure sorted([3, 1, 2], key=lambda x: 0 - x, reverse=true) == [1, 2, 3]
    ensure sum([1, 2], start=4) == 7
    ensure dtype(tensor([true, false], dtype="bool")) == "bool"
    ensure shape(sum(tensor([[1.0, 2.0], [3.0, 4.0]]), axis=0, keepdims=true)) == [1, 2]
    ensure stream.windows("one two three four", window=2) == ["one two three", "four"]
    ensure stream.windows("one two three four", window=20) == ["one two three four"]
    return [sorted([3, 1, 2], key=lambda x: 0 - x, reverse=true), sum([1, 2], start=4),
            dtype(tensor([true, false], dtype="bool")), sum(tensor([[1.0, 2.0], [3.0, 4.0]]), axis=0, keepdims=true),
            stream.windows("one two three four", window=2), tools.schema([]), range(1, 4), int(), str(), Some(None)]
"#;
    for vm in [false, true] {
        let root = project(source);
        let value = run(&root, vm).unwrap();
        assert!(
            value.contains("[1, 2, 3]")
                && value.contains("7")
                && value.contains("bool")
                && value.contains("Some(None)"),
            "{value}"
        );
        for call in [
            "len([1], 2)",
            "range(1, 5, 2)",
            "print(1, sep=\"x\")",
            "sorted([1], unknown=true)",
            "sum([1], 2, start=3)",
            "tensor([1], dtype=\"f64\", unexpected=1)",
            "stream.search(\"text\", \"query\", query=\"other\")",
            "stream.search(\"text\", k=1, top_k=2)",
            "stream.windows(\"text\", window=\"bad\")",
            "tools.run(\"request\", [], max_steps=\"bad\")",
            "semantic.filter([\"one\"], \"one\", by=\"two\")",
            "semantic.filter([], by=\"one\", question=\"two\")",
            "semantic.filter([], to=\"en\")",
            "semantic.cluster([], threshold=\"bad\")",
            "semantic.unique([], by=\"unused\")",
        ] {
            rejected(
                &format!(
                    "import stream\nimport tools\ndef main() -> any !{{*}}:\n    return {call}\n"
                ),
                vm,
                "TypeError",
            );
        }
    }
}

#[test]
fn aliases_reject_without_receiver_mutation_or_provider_spend() {
    let source = r#"@provides("generate")
def provider(prompt: str, max_tokens: int) -> str !{memory.read, memory.write}:
    memory.set("calls", memory.get("calls") + 1)
    return "generated"
def work() -> int !{fs.write}:
    fs.append("unexpected.txt", "x")
    return 1
def main() -> any !{*}:
    memory.set("calls", 0)
    values = [1]
    append = values.append
    expect ignored = append(2, unknown=true):
        return "bad"
    except TypeError:
        pass
    generate_alias = generate
    with budget(model_calls=0):
        expect ignored = generate_alias("prompt", unknown=true):
            return "bad"
        except TypeError:
            pass
    child = spawn work()
    cancel = child.cancel
    expect ignored = cancel(1):
        return "bad"
    except TypeError:
        pass
    ensure child.status() == "pending"
    child.cancel()
    return [values, memory.get("calls"), generate_alias("prompt"), memory.get("calls")]
"#;
    for vm in [false, true] {
        let root = project(source);
        assert_eq!(run(&root, vm).unwrap(), "[[1], 0, \"generated\", 1]");
        assert!(!root.join("unexpected.txt").exists());
    }
}

#[test]
fn static_contracts_follow_known_values_but_not_shadows_or_branch_rebindings() {
    for source in [
        "def main() -> any !{}:\n    alias = len\n    return alias([1], extra=2)\n",
        "def main() -> any !{}:\n    values = []\n    alias = values.append\n    return alias(1, 2)\n",
        "import physics\ndef main() -> any !{}:\n    value = physics.particles(box=physics.periodic(10nm, 10nm, 10nm), dynamics=physics.brownian(310K, 1ns))\n    return value.pause(1)\n",
        "import math as m\ndef main() -> any !{}:\n    alias = m.sin\n    return alias(1, bad=2)\n",
    ] {
        let root = project(source);
        let findings = sema_runtime::check::check_project(&root).unwrap();
        assert!(!findings.is_empty(), "{source}");
    }
    for source in [
        "def len(left: int, right: int) -> int !{}:\n    return left + right\ndef main() -> int !{}:\n    return len(2, 3)\n",
        "import math\ndef use(math: any) -> any !{}:\n    return math.custom(1, custom=true)\ndef main() -> None !{}:\n    return None\n",
        "def main() -> any !{}:\n    len = lambda left, right: left + right\n    return len(2, 3)\n",
    ] {
        let root = project(source);
        let findings = sema_runtime::check::check_project(&root).unwrap();
        assert!(findings.is_empty(), "{source}\n{:?}", findings.iter().map(|finding| &finding.message).collect::<Vec<_>>());
    }
}

#[test]
fn duplicate_keywords_are_syntax_errors_and_removed_quantity_spellings_are_not_exports() {
    for call in [
        "sorted([1], reverse=true, reverse=false)",
        "log.info(\"text\", field=1, field=2)",
        "physics.periodic(lx=1nm, lx=2nm, ly=1nm, lz=1nm)",
    ] {
        for vm in [false, true] {
            rejected(
                &format!("import physics\ndef main() -> any !{{*}}:\n    return {call}\n"),
                vm,
                "duplicate keyword",
            );
        }
    }
    for name in [
        "quantity",
        "to_quantity",
        "convert_unit",
        "to_unit",
        "equivalent_unit",
    ] {
        assert!(registry::builtin_member(name).is_none());
        assert!(!registry::runtime_builtin_names().contains(&name));
    }
    for vm in [false, true] {
        let root = project("def main() -> any !{}:\n    distance = Quantity(2.5, \"km\")\n    return [distance.to(\"m\").value_in(\"km\"), dimension_check(distance, \"m\"), 310K.to_celsius()]\n");
        let value = run(&root, vm).unwrap();
        assert!(value.starts_with("[2.5, true, 36.85"), "{value}");
    }
}

const PHYSICS_FIXTURE: &str = r#"import physics
equation rhs(t: f64, y: Vec[f64], drive: f64) -> Vec[f64]:
    return [drive - y[0]]
def fixture() -> any !{}:
    p = physics.particles(box=physics.sphere(10nm), dynamics=physics.brownian(310K, 1ns))
    p.species("A", 1nm, diffusion=Quantity(1e-12, "m^2/s"))
    n = physics.network(rhs=rhs, count=2, state=[0.0], params={"drive": 0.0}, names=["v"], dt=1ns)
    f = physics.field(shape=[2, 2, 2], spacing=1nm, species={"A": Quantity(1e-12, "m^2/s")}, dt=1ns)
    g = physics.group({"p": p, "n": n, "f": f}, dt_sync=1ns)
    return [p, n, f, g]
"#;

#[test]
fn every_actual_physics_bound_method_rejects_before_runner_work() {
    for (kind, index) in [("particles", 0), ("network", 1), ("field", 2), ("group", 3)] {
        for method in registry::runtime_physics_method_names(kind) {
            let row = registry::physics_member(kind, method).unwrap();
            let args = std::iter::repeat_n("None", row.arity.min)
                .collect::<Vec<_>>()
                .join(", ");
            let comma = if args.is_empty() { "" } else { ", " };
            for vm in [false, true] {
                let source = format!("{PHYSICS_FIXTURE}def probe(value: any) -> any !{{}}:\n    alias = value.{method}\n    return alias({args}{comma}unknown_option=true)\ndef main() -> any !{{}}:\n    values = fixture()\n    before = [values[0].status(), values[1].status(), values[2].status(), values[3].status(), len(values[0].journal()), len(values[1].journal()), len(values[2].journal())]\n    expect ignored = probe(values[{index}]):\n        return \"bad\"\n    except TypeError:\n        pass\n    after = [values[0].status(), values[1].status(), values[2].status(), values[3].status(), len(values[0].journal()), len(values[1].journal()), len(values[2].journal())]\n    ensure before == after\n    return true\n");
                let root = project(&source);
                assert_eq!(run(&root, vm).unwrap(), "true", "{kind}.{method}");
            }
        }
    }
}

#[test]
fn physics_applies_keyword_slots_and_rejects_rebinding_and_ignored_wall_options() {
    for vm in [false, true] {
        let source = format!("{PHYSICS_FIXTURE}def main() -> any !{{}}:\n    p = fixture()[0]\n    p.reaction_placement(policy=\"nonoverlap\")\n    p.exclude_sphere(species=\"A\", center=[0nm, 0nm, 0nm], radius=1nm)\n    p.step(n=1)\n    return [p.status(), len(physics.decode(physics.bundle([p.snapshot(stream_id=1, entity_id=2, generation=3)])))]\n");
        let root = project(&source);
        assert!(run(&root, vm).unwrap().ends_with(", 1]"));
        for call in [
            "p.step(1, n=2)", "p.pause(1)", "p.reaction_placement(\"ideal\", policy=\"nonoverlap\")",
            "p.species(\"B\", 1nm, name=\"C\", diffusion=Quantity(1e-12, \"m^2/s\"))",
            "physics.periodic(1nm, lx=2nm, ly=1nm, lz=1nm)",
            "physics.sphere(1nm, wall=\"reflect\", wall_shift=true)",
            "physics.doi_rate(Quantity(1e-22, \"m^3/s\"), Quantity(1e-12, \"m^2/s\"), Quantity(1e-12, \"m^2/s\"), 1nm, 2)",
        ] {
            rejected(&format!("{PHYSICS_FIXTURE}def main() -> any !{{}}:\n    p = fixture()[0]\n    return {call}\n"), vm, "TypeError");
        }
    }
}

#[test]
fn uncertainty_bounds_keep_quantity_dimensions_and_inferred_purity() {
    let source = "assure silver\n\ndef bounds():\n    interval = quantity_uncertainty(10m, 1m)\n    return [interval[0].value_in(\"m\"), interval[1].to(\"cm\").value_in(\"m\")]\ndef main() -> any !{}:\n    return bounds()\n";
    let root = project(source);
    assert!(sema_runtime::check::check_project(&root)
        .unwrap()
        .is_empty());
    for vm in [false, true] {
        assert_eq!(run(&root, vm).unwrap(), "[9.0, 11.0]");
    }
    let invalid = project("def main() -> any !{}:\n    interval = quantity_uncertainty(10m, 1m)\n    return interval[0].to(\"s\")\n");
    let findings = sema_runtime::check::check_project(&invalid).unwrap();
    assert!(
        findings
            .iter()
            .any(|finding| finding.message.contains("cannot convert length")
                && finding.message.contains("time")),
        "{:?}",
        findings
            .iter()
            .map(|finding| &finding.message)
            .collect::<Vec<_>>()
    );
}

#[test]
fn truth_constants_and_journal_detail_evidence_are_real_native_values() {
    let source = "def main() -> any !{observe.record}:\n    quarantine({\"subject\": \"packet\", \"evidence\": \"proof\"})\n    return [Truth.true, Truth.false]\n";
    for vm in [false, true] {
        let root = project(source);
        assert!(sema_runtime::check::check_project(&root)
            .unwrap()
            .is_empty());
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        let sema_runtime::Value::List(values) = outcome.main_result else {
            panic!("expected native Truth values")
        };
        assert!(values
            .borrow()
            .iter()
            .all(|value| matches!(value, sema_runtime::Value::Truth(_))));
        let journal = fs::read_to_string(outcome.journal_path).unwrap();
        let detail = journal
            .lines()
            .find(|line| line.contains("\"kind\":\"quarantine\""))
            .expect("journaled quarantine action");
        assert!(
            detail.contains("\"detail\":")
                && detail.contains("packet")
                && detail.contains("evidence")
                && detail.contains("proof"),
            "{detail}"
        );
    }
}

#[test]
fn stored_native_calls_keep_receiver_shape_and_quantity_semantics() {
    let source = r#"import math
def require_tensor(value: Tensor) -> Tensor !{}:
    return value
def require_length(value: Quantity[m]) -> Quantity[m] !{}:
    return value
def main() -> any !{}:
    mut m = tensor([[1.0, 2.0], [3.0, 4.0]])
    reduction = m.sum
    m = tensor([20.0, 30.0])
    reduced = require_tensor(reduction(axis=0))
    kept = require_tensor(reduction(axis=0, keepdims=true))
    root = math.sqrt
    length = require_length(root(4m^2))
    duration = 2s
    converted = duration.to
    ensure shape(reduced) == [2]
    ensure shape(kept) == [1, 2]
    ensure reduction() == 10.0
    ensure length.value_in("m") == 2.0
    ensure converted("ms").value_in("s") == 2.0
    return [shape(reduced), shape(kept), length.value_in("m")]
"#;
    for vm in [false, true] {
        let root = project(source);
        assert!(sema_runtime::check::check_project(&root)
            .unwrap()
            .is_empty());
        assert_eq!(run(&root, vm).unwrap(), "[[2], [1, 2], 2.0]");
    }
    for source in [
        "import math\ndef area(value: Quantity[m^2]) -> any !{}:\n    return value\ndef main() -> any !{}:\n    root = math.sqrt\n    return area(root(4m^2))\n",
        "def main() -> any !{}:\n    duration = 2s\n    converted = duration.to\n    return converted(\"m\")\n",
    ] {
        let findings = sema_runtime::check::check_project(&project(source)).unwrap();
        assert!(findings.iter().any(|finding| finding.message.contains("length") && finding.message.contains("time") || finding.message.contains("area") && finding.message.contains("length")));
    }
}

#[test]
fn possibly_bound_shadows_do_not_resurrect_native_calls() {
    for source in [
        "def main() -> int !{}:\n    if true:\n        len = lambda left, right: left + right\n    return len(2, 3)\n",
        "def main() -> int !{}:\n    for item in [1]:\n        len = lambda left, right: left + right\n    return len(2, 3)\n",
    ] {
        let root = project(source);
        assert!(sema_runtime::check::check_project(&root).unwrap().is_empty());
        for vm in [false, true] { assert_eq!(run(&root, vm).unwrap(), "5"); }
    }
}

#[test]
fn executed_native_callback_slots_preserve_declared_and_inferred_authority() {
    let key = "def key(value: int) -> int !{fs.write}:\n    fs.append(\"effect.txt\", \"x\")\n    return value\n";
    for expression in ["sorted([2, 1], key=key)", "alias([2, 1], key=key)"] {
        let root = project(&format!(
            "{key}def main() -> any !{{}}:\n    alias = sorted\n    return {expression}\n"
        ));
        let findings = sema_runtime::check::check_project(&root).unwrap();
        assert!(
            findings
                .iter()
                .any(|finding| finding.message.contains("fs.write")),
            "{:?}",
            findings
                .iter()
                .map(|finding| &finding.message)
                .collect::<Vec<_>>()
        );
        assert!(!root.join("effect.txt").exists());
    }
    let inferred = project(&format!("{key}def ordered():\n    return sorted([2, 1], key=key)\ndef main() -> any !{{}}:\n    return ordered()\n"));
    assert!(sema_runtime::check::check_project(&inferred)
        .unwrap()
        .iter()
        .any(|finding| finding.message.contains("fs.write")));
    let stream = project("import stream\ndef callback(text: str) -> str !{fs.write}:\n    fs.append(\"effect.txt\", \"x\")\n    return text\ndef main() -> any !{}:\n    return stream.map(\"one two\", callback)\n");
    assert!(sema_runtime::check::check_project(&stream)
        .unwrap()
        .iter()
        .any(|finding| finding.message.contains("fs.write")));
    for vm in [false, true] {
        let root = project(&format!("{key}def main() -> any !{{fs.write}}:\n    alias = sorted\n    return alias([2, 1], key=key)\n"));
        assert!(sema_runtime::check::check_project(&root)
            .unwrap()
            .is_empty());
        assert_eq!(run(&root, vm).unwrap(), "[1, 2]");
        assert_eq!(fs::read_to_string(root.join("effect.txt")).unwrap(), "xx");
    }
}
