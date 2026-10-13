//! D-2/D-3/D-4 regressions (LANGUAGE §5.54 Budgets, §5.55 quantity literals,
//! D149–D151): one validated budget vocabulary, pre-flight accounting, nested
//! caps, the one token unit, duration clauses, and `by` resolution.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sema_runtime::check::check_project;
use sema_runtime::Value;

static NEXT_PROJECT: AtomicU64 = AtomicU64::new(0);

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(label: &str, source: &str) -> Self {
        let unique = NEXT_PROJECT.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("budgets-{label}-{}-{unique}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        let package = format!("budgets_{}_{unique}", label.replace('-', "_"));
        fs::write(
            root.join("sema.toml"),
            format!("[package]\nname = \"{package}\"\nversion = \"0.1.0\"\n\n[engine]\nseed = 42\ndeterministic = true\n"),
        )
        .unwrap();
        fs::write(root.join("src/main.sema"), source).unwrap();
        Self { root }
    }

    /// Another module of the project, `src/<name>.sema`.
    fn with_module(self, name: &str, source: &str) -> Self {
        fs::write(self.root.join(format!("src/{name}.sema")), source).unwrap();
        self
    }

    /// Extra `sema.toml` text (a table such as `[models]`).
    fn with_config(self, extra: &str) -> Self {
        let path = self.root.join("sema.toml");
        let mut manifest = fs::read_to_string(&path).unwrap();
        manifest.push_str(extra);
        fs::write(path, manifest).unwrap();
        self
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn check_errors(&self) -> Vec<String> {
        check_project(&self.root)
            .unwrap()
            .into_iter()
            .filter(|d| d.severity == sema_runtime::check::Severity::Error)
            .map(|d| d.message)
            .collect()
    }

    fn assert_check_error(&self, needle: &str) {
        let errors = self.check_errors();
        assert!(
            errors.iter().any(|message| message.contains(needle)),
            "expected a check error containing {needle:?}, got {errors:#?}"
        );
    }

    fn run_error(&self) -> String {
        match sema_runtime::run_project(&self.root) {
            Err(error) => error,
            Ok(_) => panic!("run unexpectedly succeeded"),
        }
    }

    fn run_value(&self) -> Value {
        match sema_runtime::run_project(&self.root) {
            Ok(outcome) => outcome.main_result,
            Err(error) => panic!("run failed: {error}"),
        }
    }

    fn journal_count(&self, needle: &str) -> usize {
        let outcome = sema_runtime::run_project(&self.root).expect("run");
        let text = fs::read_to_string(&outcome.journal_path).unwrap_or_default();
        text.lines().filter(|line| line.contains(needle)).count()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

const MODEL: &str = "model m = model(\"m-id\", rev=\"sha256:abc\")\n\n";

fn agent(name: &str, budget: &str) -> String {
    format!(
        "agent {name}(task: str) -> str by m:\n    sem \"Answer the task\"\n    budget {budget}\n\n"
    )
}

// ---------------------------------------------------------------- validation

#[test]
fn unknown_duplicate_second_line_and_non_constant_budget_keys_are_check_errors() {
    for (label, budget, needle) in [
        ("unknown", "budget tokenz=10", "unknown budget key `tokenz`"),
        (
            "duplicate",
            "budget model_calls=1, model_calls=2",
            "budget repeats `model_calls`",
        ),
        (
            "second-line",
            "budget model_calls=1\n    budget tokens=10",
            "second `budget` line",
        ),
        (
            "non-const",
            "budget model_calls=len(\"ab\")",
            "not a constant expression",
        ),
        ("negative", "budget model_calls=-1", "non-negative"),
        (
            "bare-time",
            "budget time=5",
            "takes a duration, not a bare number",
        ),
    ] {
        let source = format!(
            "{MODEL}agent a(task: str) -> str by m:\n    sem \"Answer\"\n    {budget}\n\ndef main() -> str !{{model.invoke}}:\n    return a(\"x\")\n"
        );
        let project = Project::new(label, &source);
        project.assert_check_error(needle);
        // Without `sema check`, the same budget is a load error.
        let error = project.run_error();
        assert!(error.contains("BudgetError"), "{label}: {error}");
    }
}

#[test]
fn retired_spellings_get_targeted_fix_its() {
    let circuit = format!(
        "{MODEL}{}circuit c() -> str !{{model.invoke}}:\n    budget agents=2, model_calls=4\n    return a(\"x\")\n\ndef main() -> str !{{model.invoke}}:\n    return c()\n",
        agent("a", "model_calls=1")
    );
    Project::new("agents", &circuit).assert_check_error("write `agent_calls=`");

    let scope = "def main() -> int !{model.invoke}:\n    with budget(calls=1) as b:\n        x = generate(\"hi\")\n    return 0\n";
    Project::new("calls", scope).assert_check_error("write `model_calls=`");

    let string_time = format!(
        "{MODEL}simulate def s(x: str) -> str by m:\n    sem \"echo\"\n    budget tokens=200, time=\"2s\"\n\ndef main() -> str !{{model.invoke}}:\n    return s(\"x\")\n"
    );
    Project::new("string-time", &string_time).assert_check_error("write `2s`, not `\"2s\"`");

    let heal = "def main() -> int !{model.invoke, code.patch, observe.record}:\n    supervise work:\n        restart limit=1\n        heal budget=1:\n            require true\n        fallback 0\n        return 1\n    return 0\n";
    Project::new("heal-budget", heal).assert_check_error("write `heal attempts=N`");

    let window = "def main() -> int !{model.invoke, code.patch, observe.record}:\n    supervise work:\n        restart limit=1, window=\"60s\"\n        return 1\n    return 0\n";
    Project::new("string-window", window).assert_check_error("write `60s`");

    let bridge = "bridge python.inline Py:\n    timeout_ms 5000\n    def double(x: int) -> int\n\ndef main() -> int !{}:\n    return 0\n";
    Project::new("timeout-ms", bridge)
        .assert_check_error("`timeout_ms` was renamed: write `timeout 5000ms`");

    let service = "service Ranker at endpoints.ranker:\n    def score(value: int) -> int\n    budget deadline=\"250ms\", retries=1\n\ndef main() -> int !{}:\n    return 0\n";
    let errors = Project::new("deadline", service).check_errors();
    assert!(
        errors
            .iter()
            .any(|m| m.contains("`deadline=` was renamed: write `time=`")),
        "{errors:#?}"
    );
}

#[test]
fn simulate_rejects_keys_it_can_never_consume() {
    let source = format!(
        "{MODEL}simulate def s(x: str) -> str by m:\n    sem \"echo\"\n    budget model_calls=1, agent_calls=1\n\ndef main() -> str !{{model.invoke}}:\n    return s(\"x\")\n"
    );
    Project::new("simulate-agent-calls", &source).assert_check_error("can never be consumed");
}

#[test]
fn silver_requires_exactly_the_caps_a_construct_can_consume() {
    let source = format!(
        "assure silver\n\n{MODEL}{}circuit fan() -> list[str] !{{model.invoke, agent.spawn}}:\n    budget model_calls=4\n    t = spawn a(\"x\")\n    return [a(\"y\"), t.join()?]\n\ncircuit pure_c() -> int !{{}}:\n    # a comment about how we never spawn anything\n    return 1\n\ndef main() -> list[str] !{{model.invoke, agent.spawn}}:\n    return fan()\n",
        agent("a", "model_calls=1")
    );
    let errors = Project::new("silver", &source).check_errors();
    assert!(
        errors
            .iter()
            .any(|m| m.contains("circuit `fan` needs `budget agent_calls=")),
        "{errors:#?}"
    );
    assert!(
        errors
            .iter()
            .any(|m| m.contains("circuit `fan` needs `budget spawn_depth=")),
        "{errors:#?}"
    );
    assert!(
        !errors.iter().any(|m| m.contains("`pure_c`")),
        "{errors:#?}"
    );
}

// ---------------------------------------------------------------- accounting

#[test]
fn agent_calls_from_a_module_constant_is_enforced() {
    let source = format!(
        "{MODEL}MAX_AGENTS = 1\n\n{}circuit c() -> str !{{model.invoke}}:\n    budget agent_calls=MAX_AGENTS, model_calls=10\n    first = a(\"x\")\n    return a(\"y\")\n\ndef main() -> str !{{model.invoke}}:\n    return c()\n",
        agent("a", "model_calls=1")
    );
    let error = Project::new("agent-calls-const", &source).run_error();
    assert!(error.contains("BudgetExceeded"), "{error}");
    assert!(error.contains("`agent_calls=1`"), "{error}");
    assert!(
        error.contains("main.sema:"),
        "breach must be located: {error}"
    );
}

#[test]
fn nested_circuit_caps_are_enforced() {
    let source = format!(
        "{MODEL}{}circuit inner() -> str !{{model.invoke}}:\n    budget agent_calls=1, model_calls=10\n    first = a(\"x\")\n    return a(\"y\")\n\ncircuit outer() -> str !{{model.invoke}}:\n    budget agent_calls=10, model_calls=10\n    return inner()\n\ndef main() -> str !{{model.invoke}}:\n    return outer()\n",
        agent("a", "model_calls=1")
    );
    let error = Project::new("nested", &source).run_error();
    assert!(
        error.contains("circuit `inner` budget `agent_calls=1`"),
        "{error}"
    );
}

#[test]
fn model_calls_zero_makes_zero_calls() {
    let source = "def main() -> list[any] !{model.invoke}:\n    mut seen = \"none\"\n    mut calls = -1\n    with budget(model_calls=0) as b:\n        expect out = generate(\"hello\"):\n            seen = out\n        except BudgetExceeded as e:\n            seen = e.dimension\n        calls = b.total_calls\n    return [seen, calls]\n";
    let value = Project::new("zero-calls", source).run_value();
    assert_eq!(value.display(), "[\"model_calls\", 0]");
}

#[test]
fn one_token_unit_for_meters_budgets_and_tokens() {
    let source = "def main() -> list[int] !{model.invoke}:\n    with meter as u:\n        out = generate(\"hello world\", 64)\n        return [tokens(\"\"), tokens(\"abcdefgh\"), u.prompt_tokens - tokens(\"hello world\"), u.completion_tokens - tokens(out)]\n";
    let value = Project::new("token-unit", source).run_value();
    assert_eq!(value.display(), "[0, 2, 0, 0]");
}

#[test]
fn simulate_tokens_budget_sets_the_completion_ceiling() {
    let source = "@provides(\"generate\")\ndef gen(prompt: str, max_tokens: int) -> str !{}:\n    return \"[\" + str(max_tokens) + \"]\"\n\nmodel m = model(\"m-id\")\n\nsimulate def capped(x: str) -> list[int] by m:\n    sem \"echo\"\n    budget tokens=300\n\nsimulate def free(x: str) -> list[int] by m:\n    sem \"echo\"\n\ndef main() -> list[int] !{model.invoke}:\n    return [capped(\"x\")[0], free(\"x\")[0]]\n";
    let value = Project::new("simulate-ceiling", source).run_value();
    let text = value.display();
    let numbers: Vec<i64> = text
        .trim_matches(|c| c == '[' || c == ']')
        .split(", ")
        .map(|n| n.parse().unwrap())
        .collect();
    assert!(numbers[0] > 0 && numbers[0] < 300, "{text}");
    assert_eq!(numbers[1], 512, "{text}");
}

#[test]
fn spawn_depth_counts_from_the_declaring_construct() {
    let source = format!(
        "{MODEL}{}circuit c() -> str !{{model.invoke, agent.spawn}}:\n    budget spawn_depth=0, agent_calls=4, model_calls=4\n    t = spawn a(\"x\")\n    return t.join()?\n\ndef main() -> str !{{model.invoke, agent.spawn}}:\n    return c()\n",
        agent("a", "model_calls=1")
    );
    let error = Project::new("spawn-depth", &source).run_error();
    assert!(error.contains("`spawn_depth=0`"), "{error}");
}

#[test]
fn budget_usage_view_cannot_reset_enforced_spend() {
    // `b` is a read-only view: a field write is refused, and the enforced
    // counters live outside the record either way.
    let source = "def main() -> list[any] !{model.invoke}:\n    mut made = 0\n    mut refused = \"none\"\n    with budget(model_calls=1) as b:\n        for i in range(3):\n            expect x = generate(\"hi\"):\n                made = made + 1\n            except BudgetExceeded as e:\n                made = made + 100\n            expect reset = assign_zero(b):\n                refused = \"no\"\n            except TypeError as e:\n                refused = \"yes\"\n    return [made, refused]\n\ndef assign_zero(u: any) -> int !{}:\n    u.total_calls = 0\n    return 0\n";
    let value = Project::new("usage-view", source).run_value();
    assert_eq!(value.display(), "[201, \"yes\"]");
}

#[test]
fn spawned_task_runs_under_its_spawners_budget_after_the_scope_ends() {
    let source = "def work(x: str) -> str !{model.invoke}:\n    return generate(x)\n\ndef main() -> str !{model.invoke, agent.spawn}:\n    mut ts = []\n    with budget(model_calls=0) as b:\n        ts = [spawn work(\"hi\")]\n    expect v = ts[0].join():\n        return \"uncharged\"\n    except TaskError as e:\n        return e.cause.dimension\n";
    let value = Project::new("spawn-budget", source).run_value();
    assert_eq!(value.display(), "model_calls");
}

#[test]
fn spawned_task_runs_under_its_spawners_effect_row() {
    // Both captured and current authority constrain a deferred task.
    let wider = "def work() -> int:\n    print(\"working\")\n    return 1\n\ndef collect(t: any) -> any !{}:\n    return t.join()\n\ndef main() -> str !{*}:\n    t = spawn work()\n    expect value = collect(t):\n        return \"wrong\"\n    except TaskError as e:\n        return e.cause.kind\n";
    assert_eq!(
        Project::new("spawn-row-wide", wider).run_value().display(),
        "Denied"
    );
    // A returning owner drains the child under its captured narrow row.
    let narrower = "def work() -> int:\n    print(\"working\")\n    return 1\n\ndef starter() -> any !{agent.spawn}:\n    return spawn work()\n\ndef main() -> int !{*}:\n    t = starter()\n    return t.join()?\n";
    let error = Project::new("spawn-row-narrow", narrower).run_error();
    assert!(
        error.contains("TaskError") && error.contains("observe.record"),
        "{error}"
    );
}

// ---------------------------------------------------------------- quantities

#[test]
fn quantity_literals_and_dimension_checks() {
    let source = "def main() -> list[any] !{}:\n    a = 250ms\n    b = 1.5s + a\n    return [str(a), str(b), b > a, b / a, a.value_in(\"us\"), str(a.to(\"us\")), str(5min), str(2 * 1s)]\n";
    let value = Project::new("quantity", source).run_value();
    assert_eq!(
        value.display(),
        "[\"250 ms\", \"1.75 s\", true, 7.0, 250000.0, \"250000 us\", \"5 min\", \"2 s\"]"
    );
    let error =
        Project::new("dimension", "def main() -> any !{}:\n    return 1s + 1\n").run_error();
    assert!(error.contains("DimensionError"), "{error}");
    let lex = Project::new("unknown-unit", "def main() -> any !{}:\n    return 5x\n");
    lex.assert_check_error("unknown unit `x` after number `5`");
}

// ---------------------------------------------------------------- windows

#[test]
fn restart_window_counts_across_entries() {
    let body = |window: &str| {
        format!(
            "def flaky() -> int !{{}}:\n    return 1 // 0\n\ndef once() -> int !{{model.invoke, code.patch, observe.record}}:\n    supervise work:\n        restart limit=1{window}\n        fallback 0\n        flaky()\n    return 0\n\ndef main() -> int !{{model.invoke, code.patch, observe.record}}:\n    once()\n    return once()\n"
        )
    };
    // Per entry: each of the two entries restarts once.
    let per_entry = Project::new("restart-entry", &body(""));
    assert_eq!(per_entry.journal_count("\"restart\""), 2);
    // Windowed: one restart in any hour across both entries.
    let windowed = Project::new("restart-window", &body(", window=1h"));
    assert_eq!(windowed.journal_count("\"restart\""), 1);
}

// ---------------------------------------------------------------- by (D-4)

#[test]
fn by_must_resolve_and_circuits_cannot_bind_a_model() {
    let undeclared = "model writer_m = model(\"w\")\n\nsimulate def s(x: str) -> str by writer_mm:\n    sem \"echo\"\n\ndef main() -> str !{model.invoke}:\n    return s(\"x\")\n";
    let project = Project::new("by-undeclared", undeclared);
    project.assert_check_error("`writer_mm` is not a declared model");
    project.assert_check_error("did you mean `writer_m`");

    let seam = "simulate def s(x: str) -> str by models.writer:\n    sem \"echo\"\n\ndef main() -> str !{model.invoke}:\n    return s(\"x\")\n";
    // A seam names a capability `[models]` configures (or a built-in one).
    let configured = Project::new("by-seam", seam).with_config("\n[models]\nwriter = \"w-id\"\n");
    assert!(configured.check_errors().is_empty());

    let reordered = format!("{MODEL}simulate def s(x: str) -> str by m !{{}}:\n    sem \"echo\"\n\ndef main() -> str !{{model.invoke}}:\n    return s(\"x\")\n");
    assert!(Project::new("by-order", &reordered)
        .check_errors()
        .is_empty());

    let circuit = format!(
        "{MODEL}circuit c() -> int by m:\n    return 1\n\ndef main() -> int !{{}}:\n    return 0\n"
    );
    Project::new("circuit-by", &circuit)
        .assert_check_error("a circuit cannot bind a model with `by`");
}

#[test]
fn bound_model_identity_is_journaled() {
    let source = format!("{MODEL}simulate def s(x: str) -> str by m:\n    sem \"echo\"\n\ndef main() -> str !{{model.invoke}}:\n    return s(\"x\")\n");
    let project = Project::new("by-identity", &source);
    assert!(project.journal_count("sha256:abc") >= 1);
    let _ = project.root();
}

#[test]
fn heal_window_counts_attempts_across_entries() {
    let body = |window: &str| {
        format!(
            "def flaky() -> int !{{}}:\n    return 1 // 0\n\ndef once() -> int !{{model.invoke, code.patch, observe.record}}:\n    supervise work:\n        heal attempts=1{window}:\n            require true\n        fallback 0\n        flaky()\n    return 0\n\ndef main() -> int !{{model.invoke, code.patch, observe.record}}:\n    once()\n    return once()\n"
        )
    };
    let per_entry = Project::new("heal-entry", &body(""));
    assert_eq!(per_entry.journal_count("\"verdict\":\"attempt\""), 2);
    let windowed = Project::new("heal-window", &body(", window=1h"));
    assert_eq!(windowed.journal_count("\"verdict\":\"attempt\""), 1);
}

#[test]
fn time_budget_is_checked_at_effect_operations() {
    let source = "def main() -> str !{observe.record}:\n    with budget(time=0ms):\n        expect v = log.info(\"tick\"):\n            return \"ran\"\n        except BudgetExceeded as e:\n            return e.dimension\n    return \"none\"\n";
    let value = Project::new("time-budget", source).run_value();
    assert_eq!(value.display(), "time");
}

#[test]
fn isolated_parallel_fan_out_is_reserved_before_launch() {
    let source = format!(
        "{MODEL}{}circuit fan() -> list[str] !{{model.invoke}}:\n    budget agent_calls=1, model_calls=4\n    return parallel [a(item) for item in [\"x\", \"y\"]]\n\ndef main() -> list[str] !{{model.invoke}}:\n    return fan()\n",
        agent("a", "model_calls=1, tokens=400")
    );
    let error = Project::new("parallel-reserve", &source).run_error();
    assert!(
        error.contains("`agent_calls=1` exhausted before this parallel fan-out"),
        "{error}"
    );
}

// ---------------------------------------------------------------- review fixes

#[test]
fn constant_folding_overflow_is_an_error_not_a_panic() {
    for (label, value) in [
        ("neg-min", "-((-2) ** 127)"),
        ("floordiv-min", "((-2) ** 127) // -1"),
        ("mod-min", "((-2) ** 127) % -1"),
    ] {
        let source = format!(
            "def main() -> int !{{model.invoke}}:\n    with budget(model_calls={value}) as b:\n        x = 1\n    return 0\n"
        );
        let project = Project::new(label, &source);
        project.assert_check_error("constant arithmetic overflowed");
        let error = project.run_error();
        assert!(error.contains("BudgetError"), "{label}: {error}");
    }
}

#[test]
fn budget_constant_message_nits() {
    for (label, value, needle) in [
        ("string-count", "N", "found the string \"5\""),
        ("negative-exponent", "2 ** -1", "negative exponent"),
        (
            "duration-floordiv",
            "0 + 10s // 3",
            "divide a duration with `/`",
        ),
    ] {
        let source = format!(
            "N = \"5\"\n\ndef main() -> int !{{model.invoke}}:\n    with budget(model_calls={value}) as b:\n        x = 1\n    return 0\n"
        );
        Project::new(label, &source).assert_check_error(needle);
    }
    let imported = Project::new(
        "imported-limit",
        "from limits import LIMIT\n\ndef main() -> int !{model.invoke}:\n    with budget(model_calls=LIMIT) as b:\n        x = 1\n    return 0\n",
    )
    .with_module("limits", "pub LIMIT = 2\n");
    imported.assert_check_error("imports are excluded");
}

#[test]
fn impl_methods_and_nested_defs_are_budget_and_by_validated() {
    let mutable = format!(
        "{MODEL}mut LIMIT = 0\n\nstruct Foo:\n    n: int\n\nimpl Foo:\n    simulate def s(self, x: str) -> str by m:\n        sem \"echo\"\n        budget model_calls=LIMIT\n\ndef main() -> str !{{model.invoke}}:\n    return Foo(n=1).s(\"x\")\n"
    );
    let project = Project::new("impl-mut", &mutable);
    project.assert_check_error("`LIMIT` is a `mut` binding");
    assert!(project.run_error().contains("BudgetError"));

    let unknown = format!(
        "{MODEL}struct Foo:\n    n: int\n\nimpl Foo:\n    simulate def s(self, x: str) -> str by m:\n        sem \"echo\"\n        budget model_calls=1, tokenz=5\n\ndef main() -> str !{{model.invoke}}:\n    return Foo(n=1).s(\"x\")\n"
    );
    Project::new("impl-unknown", &unknown).assert_check_error("unknown budget key `tokenz`");

    let by = "struct Foo:\n    n: int\n\nimpl Foo:\n    simulate def s(self, x: str) -> str by no_such_model:\n        sem \"echo\"\n\ndef main() -> str !{model.invoke}:\n    return Foo(n=1).s(\"x\")\n";
    let project = Project::new("impl-by", by);
    project.assert_check_error("`no_such_model` is not a declared model");
    assert!(project.run_error().contains("ModelBindingError"));

    let nested = format!(
        "{MODEL}def outer() -> str !{{model.invoke}}:\n    simulate def inner(x: str) -> str by m:\n        sem \"echo\"\n        budget agent_calls=1\n    return inner(\"x\")\n\ndef main() -> str !{{model.invoke}}:\n    return outer()\n"
    );
    Project::new("nested-def", &nested).assert_check_error("can never be consumed");
}

#[test]
fn budget_names_shadowed_by_parameters_are_refused() {
    let source = "N = 1\n\ndef work(N: int) -> int !{model.invoke}:\n    with budget(model_calls=N) as b:\n        x = generate(\"x\")\n    return 0\n\ndef main() -> int !{model.invoke}:\n    return work(5)\n";
    let project = Project::new("shadowed", source);
    project.assert_check_error("`N` is shadowed by a parameter or local binding");
    let error = project.run_error();
    assert!(
        error.contains("BudgetError") && error.contains("shadowed"),
        "{error}"
    );
}

#[test]
fn static_agents_resolve_by_at_load_and_journal_identity() {
    let undeclared = "agent a(task: str) -> str by nosuch:\n    sem \"Answer\"\n\ndef main() -> str !{model.invoke}:\n    return a(\"x\")\n";
    let error = Project::new("agent-by-undeclared", undeclared).run_error();
    assert!(error.contains("ModelBindingError"), "{error}");

    let declared = format!(
        "{MODEL}{}def main() -> str !{{model.invoke}}:\n    return a(\"x\")\n",
        agent("a", "model_calls=1")
    );
    let project = Project::new("agent-by-identity", &declared);
    assert!(project.journal_count("sha256:abc") >= 1);
    assert_eq!(project.journal_count("\"model_admission\":\"envelope\""), 0);
}

#[test]
fn by_resolves_in_module_scope() {
    let models = "pub model m = model(\"m-id\")\n";
    let simulate = |head: &str, by: &str| {
        format!("{head}simulate def s(x: str) -> str by {by}:\n    sem \"echo\"\n\ndef main() -> str !{{model.invoke}}:\n    return s(\"x\")\n")
    };
    let unimported =
        Project::new("by-unimported", &simulate("", "m")).with_module("models", models);
    unimported.assert_check_error("import it");
    assert!(unimported.run_error().contains("ModelBindingError"));

    let imported = Project::new("by-imported", &simulate("from models import m\n\n", "m"))
        .with_module("models", models);
    assert!(
        imported.check_errors().is_empty(),
        "{:#?}",
        imported.check_errors()
    );
    // An imported model resolves at load and at the call.
    imported.run_value();

    let shadowed =
        Project::new("by-shadowed", &simulate("m = 5\n\n", "m")).with_module("models", models);
    shadowed.assert_check_error("`m` is a module binding in this module, not a declared model");

    let param = format!("{MODEL}simulate def s(m: str) -> str by m:\n    sem \"echo\"\n\ndef main() -> str !{{model.invoke}}:\n    return s(\"x\")\n");
    Project::new("by-param", &param).assert_check_error("`m` is a parameter here");

    let unknown_seam = Project::new(
        "by-unknown-seam",
        &simulate("", "models.nonexistent_capability"),
    );
    unknown_seam.assert_check_error("`nonexistent_capability` is not a model capability");
    assert!(unknown_seam.run_error().contains("ModelBindingError"));
}

#[test]
fn silver_cap_demands_follow_resolved_callees() {
    let header = "assure silver\n\nmodel m = model(\"m-id\")\n\n";
    let a = "agent a(task: str) -> str by m:\n    sem \"Answer the task\"\n    budget model_calls=1\n\n";
    let main_tail = "def main() -> str !{model.invoke, agent.spawn}:\n    return c()\n";
    let demands = |project: &Project, key: &str| {
        project
            .check_errors()
            .iter()
            .any(|message| message.contains(&format!("circuit `c` needs `budget {key}=")))
    };
    // A callable bound to a local, passed as a value, imported under an
    // alias, or reached as `module.f` is still consumed.
    let alias = Project::new(
        "consume-alias",
        &format!("{header}{a}circuit c() -> str !{{model.invoke}}:\n    budget model_calls=4\n    f = a\n    return f(\"x\")\n\n{main_tail}"),
    );
    assert!(demands(&alias, "agent_calls"));
    let passed = Project::new(
        "consume-passed",
        &format!("{header}{a}def apply(f: any, x: str) -> str !{{model.invoke}}:\n    return f(x)\n\ncircuit c() -> str !{{model.invoke}}:\n    budget model_calls=4\n    return apply(a, \"x\")\n\n{main_tail}"),
    );
    assert!(demands(&passed, "agent_calls"));
    let helpers = format!(
        "{header}{a}pub def run_agent(x: str) -> str !{{model.invoke}}:\n    return a(x)\n"
    );
    let renamed = Project::new(
        "consume-import-alias",
        &format!("assure silver\n\nfrom helpers import run_agent as ra\n\ncircuit c() -> str !{{model.invoke}}:\n    budget model_calls=4\n    return ra(\"x\")\n\n{main_tail}"),
    )
    .with_module("helpers", &helpers);
    assert!(demands(&renamed, "agent_calls"));
    let qualified = Project::new(
        "consume-module-attr",
        &format!("assure silver\n\nimport helpers\n\ncircuit c() -> str !{{model.invoke}}:\n    budget model_calls=4\n    return helpers.run_agent(\"x\")\n\n{main_tail}"),
    )
    .with_module("helpers", &helpers);
    assert!(demands(&qualified, "agent_calls"));
    // A row that declares `agent.spawn` can spawn.
    let row = Project::new(
        "consume-row-spawn",
        &format!("{header}circuit c() -> str !{{model.invoke, agent.spawn}}:\n    budget model_calls=4\n    return \"x\"\n\n{main_tail}"),
    );
    assert!(demands(&row, "spawn_depth"));
    // A local `helper` is not an unrelated module's spawning `helper`.
    let unrelated = Project::new(
        "consume-local-helper",
        &format!("assure silver\n\nimport other\n\ndef helper(x: str) -> str !{{}}:\n    return x\n\ncircuit c() -> str !{{}}:\n    return helper(\"x\")\n\n{main_tail}"),
    )
    .with_module(
        "other",
        &format!("{header}{a}pub def helper(x: str) -> str !{{model.invoke, agent.spawn}}:\n    t = spawn a(x)\n    return t.join()?\n"),
    );
    assert!(
        !unrelated
            .check_errors()
            .iter()
            .any(|m| m.contains("circuit `c` needs")),
        "{:#?}",
        unrelated.check_errors()
    );
}

#[test]
fn budget_record_rejects_unknown_and_retired_fields() {
    let source = "from std.agents import Budget\n\ndef main() -> str !{}:\n    return str(Budget(agents=2))\n";
    let error = Project::new("record-retired", source).run_error();
    assert!(
        error.contains("BudgetError") && error.contains("write `agent_calls=`"),
        "{error}"
    );
    let source =
        "from std.agents import Budget\n\ndef main() -> str !{}:\n    return str(Budget(cost=2))\n";
    let error = Project::new("record-unknown", source).run_error();
    assert!(error.contains("unknown budget key `cost`"), "{error}");
}

#[test]
fn deterministic_fill_is_refused_before_charging_past_a_token_cap() {
    let source = format!(
        "{MODEL}struct Report:\n    title: str\n    summary: str\n    items: list[str]\n\nsimulate def s(task: str) -> Report by m:\n    sem \"Write a report\"\n\ndef main() -> list[int] !{{model.invoke}}:\n    with budget(tokens=45) as b:\n        expect r = s(\"a task\"):\n            return [0, 0, b.total_tokens]\n        except BudgetExceeded as e:\n            return [e.limit, e.spent, b.total_tokens]\n    return []\n"
    );
    let value = Project::new("fill-cap", &source).run_value();
    assert_eq!(value.display(), "[45, 0, 0]");
}

#[test]
fn bridge_timeout_and_service_time_share_one_millisecond_rule() {
    // `timeout 1.4ms` used to round to 1ms while `time=1.4ms` was rejected.
    let bridge = "bridge python.inline Py:\n    timeout 1.4ms\n    def double(x: int) -> int\n\ndef main() -> int !{}:\n    return 0\n";
    Project::new("timeout-frac", bridge)
        .assert_check_error("`timeout` must be a whole number of milliseconds");
    let service = "service Ranker at endpoints.ranker:\n    def score(value: int) -> int\n    budget time=1.4ms, retries=1\n\ndef main() -> int !{}:\n    return 0\n";
    Project::new("time-frac", service)
        .assert_check_error("budget `time=` must be a whole number of milliseconds");
}
