//! Regressions for D152/D153: every clause either acts or is rejected. Each
//! test fails on the pre-D152 runtime (where the clause parsed, checked
//! clean, and did nothing) and passes now.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(label: &str, manifest_extra: &str, main: &str) -> Self {
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("clause-{label}-{}-{unique}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        let package = root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace('-', "_");
        fs::write(
            root.join("sema.toml"),
            format!("[package]\nname = \"{package}\"\nedition = \"2026\"\nversion = \"0.1.0\"\n{manifest_extra}"),
        )
        .unwrap();
        let project = Self { root };
        project.write("src/main.sema", main);
        project
    }

    fn main(label: &str, main: &str) -> Self {
        Self::new(label, "", main)
    }

    fn write(&self, relative: impl AsRef<Path>, source: &str) {
        let path = self.root.join(relative.as_ref());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }

    fn run_error(&self) -> String {
        match sema_runtime::run_project(&self.root) {
            Err(error) => error,
            Ok(_) => panic!("project run unexpectedly succeeded"),
        }
    }

    fn result(&self) -> String {
        sema_runtime::run_project(&self.root)
            .unwrap_or_else(|error| panic!("run failed: {error}"))
            .main_result
            .display()
    }

    /// The check error messages (the same rule `run` enforces at load).
    fn check_errors(&self) -> Vec<String> {
        sema_runtime::check::check_project(&self.root)
            .unwrap_or_else(|error| vec_of(error))
            .into_iter()
            .map(|d| d.message)
            .collect()
    }
}

fn vec_of(error: String) -> Vec<sema_runtime::check::Diagnostic> {
    panic!("check failed to run: {error}")
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn assert_rejected(label: &str, source: &str, needle: &str) {
    let project = Project::main(label, source);
    let error = project.run_error();
    assert!(
        error.contains(needle),
        "run: expected `{needle}` in: {error}"
    );
    assert!(
        project.check_errors().iter().any(|m| m.contains(needle)),
        "check must report `{needle}` too"
    );
}

const MAIN: &str = "\ndef main() -> int !{}:\n    return 1\n";

#[test]
fn policy_deny_is_an_error_pointing_at_forbid() {
    assert_rejected(
        "deny",
        &format!("policy P:\n    deny fs.write\n{MAIN}"),
        "write `forbid`",
    );
}

#[test]
fn policy_where_predicates_are_rejected() {
    assert_rejected(
        "where",
        &format!("policy P:\n    allow fs.write where False\n{MAIN}"),
        "`where` predicates are not supported",
    );
}

#[test]
fn policy_budget_rules_are_rejected() {
    assert_rejected(
        "pbudget",
        &format!("policy P:\n    budget tokens <= 10\n{MAIN}"),
        "policy `budget` rules are not supported",
    );
}

#[test]
fn unknown_policy_word_suggests_the_real_one() {
    assert_rejected(
        "typo",
        &format!("policy P:\n    forbidd fs.write\n{MAIN}"),
        "did you mean `forbid`",
    );
}

#[test]
fn justification_is_quoted_in_the_denial() {
    let project = Project::main(
        "justify",
        "import io\n\npolicy NoWrites:\n    forbid cap:\n        fs.write\n    justification \"writes are frozen\"\n\n@NoWrites\ndef main() -> None !{fs.write}:\n    io.write_file(\"out.txt\", \"x\")\n",
    );
    assert!(project
        .run_error()
        .contains("justification: writes are frozen"));
}

#[test]
fn manifest_policy_root_attaches_program_wide() {
    let project = Project::new(
        "root",
        "[policy]\nroot = \"NoWrites\"\n",
        "import io\n\npolicy NoWrites:\n    forbid cap:\n        fs.write\n\ndef main() -> None !{fs.write}:\n    io.write_file(\"out.txt\", \"x\")\n",
    );
    let error = project.run_error();
    assert!(
        error.contains("Denied") && error.contains("NoWrites"),
        "{error}"
    );
}

#[test]
fn manifest_policy_root_must_name_a_policy_and_the_table_is_closed() {
    let unknown = Project::new("root-unknown", "[policy]\nroot = \"Nope\"\n", MAIN);
    assert!(unknown.run_error().contains("names no policy"));
    let extra = Project::new("root-extra", "[policy]\nregistry_trust = \"x\"\n", MAIN);
    assert!(extra
        .run_error()
        .contains("unknown security-critical sema.toml setting 'policy.registry_trust'"));
}

#[test]
fn policy_attach_confines_only_its_module() {
    let project = Project::main(
        "attach",
        "import io\nfrom helper import write_it\n\ndef main() -> None !{fs.write}:\n    write_it()\n",
    );
    project.write(
        "src/helper.sema",
        "import io\n\npolicy NoWrites:\n    forbid cap:\n        fs.write\n\npolicy attach NoWrites\n\npub def write_it() -> None !{fs.write}:\n    io.write_file(\"out.txt\", \"x\")\n",
    );
    assert!(project.run_error().contains("NoWrites"));
}

#[test]
fn worker_suites_are_rejected() {
    assert_rejected(
        "worker",
        &format!("worker W:\n    lane best_effort\n{MAIN}"),
        "`worker` profiles are not implemented",
    );
}

#[test]
fn parallel_literal_list_takes_the_op_form() {
    let project = Project::main(
        "plist",
        "def main() -> list[int] !{}:\n    return parallel [1, 2, 3] map x => x * 2\n",
    );
    assert_eq!(project.result(), "[2, 4, 6]");
}

#[test]
fn parallel_by_profile_is_rejected() {
    let project = Project::main(
        "pby",
        "def main() -> list[int] !{}:\n    return parallel [1] map x => x by Pool\n",
    );
    assert!(project
        .run_error()
        .contains("worker profiles are not implemented"));
}

#[test]
fn parallel_on_error_modes_act() {
    let skip = Project::main("pskip", "def main() -> int !{}:\n    return len(parallel [1, 0, 2] map x => 10 // x on_error skip)\n");
    assert_eq!(skip.result(), "2");
    let collect = Project::main("pcollect", "def main() -> int !{}:\n    return len(parallel [1, 0, 2] map x => 10 // x on_error collect)\n");
    assert_eq!(collect.result(), "3");
    let fail = Project::main(
        "pfail",
        "def main() -> list[int] !{}:\n    return parallel [1, 0] map x => 10 // x\n",
    );
    assert!(fail.run_error().contains("ParallelError"));
    let mode = Project::main(
        "pmode",
        "def main() -> list[int] !{}:\n    return parallel [1] map x => x on_error whatever\n",
    );
    assert!(mode.run_error().contains("unknown `on_error` mode"));
}

#[test]
fn parallel_limit_must_be_a_positive_integer() {
    let project = Project::main(
        "plimit",
        "def main() -> list[int] !{}:\n    return parallel [1] map x => x limit \"lots\"\n",
    );
    assert!(project.run_error().contains("takes a positive integer"));
}

#[test]
fn custom_infix_operators_are_rejected() {
    let project = Project::main("infix", &format!("operator infix \"<~>\" precedence additive (a: str, b: str) -> str !{{}}:\n    return a + b\n{MAIN}"));
    assert!(project.run_error().contains("custom infix operators"));
}

#[test]
fn singleton_provider_runs_once_and_rejects_other_arguments() {
    let once = Project::main(
        "single",
        "provide counter(x: int) -> int lifetime singleton:\n    return x\n\ndef main() -> int !{}:\n    return counter(1) + counter(1)\n",
    );
    assert_eq!(once.result(), "2");
    let conflict = Project::main(
        "single-conflict",
        "provide counter(x: int) -> int lifetime singleton:\n    return x\n\ndef main() -> int !{}:\n    return counter(1) + counter(2)\n",
    );
    assert!(conflict.run_error().contains("SingletonConflict"));
    let scoped = Project::main(
        "scoped",
        &format!("provide p() -> int lifetime scoped(run):\n    return 1\n{MAIN}"),
    );
    assert!(scoped.run_error().contains("unknown provider lifetime"));
}

#[test]
fn collector_modes_and_retentions_are_typed() {
    let mode = Project::main(
        "cmode",
        &format!("collector C:\n    x: int mode banana\n{MAIN}"),
    );
    assert!(mode.run_error().contains("unknown collector mode `banana`"));
    let ring = Project::main(
        "cring",
        &format!("collector C:\n    x: int retention ring(abc)\n{MAIN}"),
    );
    assert!(ring.run_error().contains("positive integer literal"));
    let export = Project::main(
        "cexport",
        &format!("collector C:\n    x: int\n    export wandb\n{MAIN}"),
    );
    assert!(export.run_error().contains("`export local`"));
}

#[test]
fn monitor_clauses_are_validated() {
    let base = "def f(x: int) -> int !{}:\n    return x\n\n";
    assert_rejected(
        "mbaseline",
        &format!("{base}monitor m on f:\n    baseline from assure\n{MAIN}"),
        "monitor `baseline` is not implemented",
    );
    assert_rejected(
        "mon",
        &format!("{base}monitor m on f:\n    on banana: pass\n{MAIN}"),
        "no other verdict exists",
    );
    assert_rejected(
        "mtest",
        &format!("{base}monitor m on f:\n    test anything(alpha=0.1)\n{MAIN}"),
        "conformal_martingale",
    );
}

#[test]
fn monitor_struct_result_needs_capture() {
    assert_rejected(
        "mstruct",
        &format!("struct R:\n    a: int\n\ndef f(x: int) -> R !{{}}:\n    return R(a=x)\n\nmonitor m on f:\n    test conformal_martingale(alpha=0.1)\n{MAIN}"),
        "declare `capture` channels",
    );
}

#[test]
fn monitor_capture_channels_are_evaluated() {
    let project = Project::main(
        "mcapture",
        "struct R:\n    a: int\n\ndef f(x: int) -> R !{}:\n    return R(a=x)\n\nmonitor m on f:\n    capture missing_field\n\ndef main() -> int !{}:\n    return f(1).a\n",
    );
    assert!(project.run_error().contains("missing_field"));
}

#[test]
fn model_only_clauses_in_a_plain_def_are_rejected() {
    assert_rejected(
        "dbudget",
        "def main() -> int !{}:\n    budget model_calls=1\n    return 1\n",
        "in a plain def nothing reads it",
    );
    assert_rejected(
        "drepair",
        "def main() -> int !{}:\n    repair retries=2\n    return 1\n",
        "`repair` is not implemented",
    );
    assert_rejected(
        "dsem",
        &format!("def f(x: str) -> str:\n    sem \"summarize\"\n{MAIN}"),
        "has no executable statement",
    );
    assert_rejected(
        "dtypo",
        "def main() -> int !{}:\n    verfiy 1\n    return 1\n",
        "unknown statement `verfiy`",
    );
}

#[test]
fn subscriber_queue_is_rejected_and_handler_rows_confine() {
    assert_rejected(
        "squeue",
        &format!("event E:\n    n: int\n\nsubscriber s on E:\n    queue ring(4)\n    handle event:\n        pass\n{MAIN}"),
        "subscriber `queue` is not implemented",
    );
    let confined = Project::main(
        "srow",
        "import io\n\nevent E:\n    n: int\n\nsubscriber s on E:\n    handle event !{clock}:\n        io.write_file(\"out.txt\", \"x\")\n\ndef main() -> int !{event.emit, fs.write, clock}:\n    emit E(n=1)\n    return 1\n",
    );
    confined.result();
    assert!(
        !confined.root.join("out.txt").exists(),
        "the handler's row must deny fs.write"
    );
}

#[test]
fn emit_is_checked_against_the_declared_event() {
    let project = Project::main(
        "emit",
        "event E:\n    n: int\n\ndef main() -> int !{event.emit}:\n    emit E(m=1)\n    return 1\n",
    );
    assert!(project.run_error().contains("declares no field `m`"));
}

// ---- review advisories (D152 follow-up) --------------------------------

#[test]
fn parameter_defaults_run_under_the_callee_module_policies() {
    // A default is evaluated on the callee's behalf: a `policy attach` in the
    // callee's module must govern it even when the caller holds the effect.
    let project = Project::main(
        "pdefault",
        "from helper import write_it\n\ndef main() -> None !{fs.write}:\n    write_it()\n",
    );
    project.write(
        "src/helper.sema",
        "import io\n\npolicy NoWrites:\n    forbid cap:\n        fs.write\n\npolicy attach NoWrites\n\npub def write_it(done: None = io.write_file(\"out.txt\", \"x\")) -> None !{fs.write}:\n    pass\n",
    );
    let error = project.run_error();
    assert!(error.contains("NoWrites"), "{error}");
    assert!(
        !project.root.join("out.txt").exists(),
        "the default must not have written"
    );
}

#[test]
fn decorated_parameter_defaults_run_under_the_callee_module_policies() {
    let project = Project::main(
        "pdecorated",
        "from helper import write_it\n\ndef main() -> None !{fs.write}:\n    write_it()\n",
    );
    project.write(
        "src/helper.sema",
        "import io\n\npolicy NoWrites:\n    forbid cap:\n        fs.write\n\npolicy attach NoWrites\n\ndef passthrough(f, args) -> any !{*}:\n    return call(f, args)\n\n@passthrough\npub def write_it(done: None = io.write_file(\"out.txt\", \"x\")) -> None !{fs.write}:\n    pass\n",
    );
    let error = project.run_error();
    assert!(error.contains("NoWrites"), "{error}");
    assert!(
        !project.root.join("out.txt").exists(),
        "the default must not have written"
    );
}

#[test]
fn handler_rows_keep_purity_and_scopes() {
    // `!{}` confines the handler to pure code.
    let pure = Project::main(
        "hpure",
        "import io\n\nevent E:\n    n: int\n\nsubscriber s on E:\n    handle event !{}:\n        io.write_file(\"out.txt\", \"x\")\n\ndef main() -> int !{event.emit, fs.write}:\n    emit E(n=1)\n    return 1\n",
    );
    pure.result();
    assert!(
        !pure.root.join("out.txt").exists(),
        "`!{{}}` must deny fs.write"
    );
    // A scoped entry admits its scope and nothing wider.
    let scoped = Project::main(
        "hscoped",
        "import io\n\nevent E:\n    n: int\n\nsubscriber s on E:\n    handle event !{fs.write(\"allowed/**\")}:\n        io.write_file(\"allowed/a.txt\", \"x\")\n        io.write_file(\"out.txt\", \"x\")\n\ndef main() -> int !{event.emit, fs.write}:\n    emit E(n=1)\n    return 1\n",
    );
    fs::create_dir_all(scoped.root.join("allowed")).unwrap();
    scoped.result();
    assert!(
        scoped.root.join("allowed/a.txt").exists(),
        "the scoped write is admitted"
    );
    assert!(
        !scoped.root.join("out.txt").exists(),
        "a write outside the scope is denied"
    );
}

#[test]
fn inline_rows_outside_a_handler_and_keyword_scopes_are_rejected() {
    assert_rejected(
        "rowelse",
        "def main() -> int !{}:\n    supervise s !{fs.write}:\n        return 1\n    return 0\n",
        "an inline effect row is read only on a subscriber's `handle",
    );
    // A keyword argument would be dropped, leaving the effect unscoped.
    let keyword = Project::main(
        "rowkw",
        "event E:\n    n: int\n\nsubscriber s on E:\n    handle event !{fs.write(path=\"out/**\")}:\n        pass\n\ndef main() -> int !{event.emit}:\n    emit E(n=1)\n    return 1\n",
    );
    assert!(keyword
        .run_error()
        .contains("takes positional scope arguments only"));
}

#[test]
fn event_field_defaults_and_refinements_act_at_emit() {
    let project = Project::main(
        "edefault",
        "event E:\n    n: int where value > 0\n    tag: str = \"fallback\"\n\nsubscriber s on E:\n    handle event:\n        memory.set(\"tag\", event.tag)\n\ndef main() -> str !{event.emit, memory.read, memory.write}:\n    emit E(n=1)\n    return memory.get(\"tag\")\n",
    );
    assert_eq!(project.result(), "fallback");
    let refined = Project::main(
        "ewhere",
        "event E:\n    n: int where value > 0\n\ndef main() -> int !{event.emit}:\n    emit E(n=0)\n    return 1\n",
    );
    assert!(refined
        .run_error()
        .contains("field `n` failed its where-clause"));
}

#[test]
fn ported_defs_are_validated() {
    let project = Project::main(
        "ported",
        &format!("ported def imported(value: int) -> int from \"vendor/source.py\":\n    differential against source\n    ensure result >= 0\n{MAIN}"),
    );
    assert!(project
        .check_errors()
        .iter()
        .any(|m| m.contains("`differential` is not implemented")));
}

#[test]
fn role_and_text_outside_a_template_are_rejected() {
    assert_rejected(
        "role",
        "def main() -> int !{}:\n    role user:\n        text \"hi\"\n    return 1\n",
        "outside a template body nothing reads it",
    );
    // Inside a template they build its messages.
    let template = Project::main(
        "tmpl",
        "template greet(name: str) -> Prompt:\n    role user:\n        if name != \"\":\n            text f\"hi {name}\"\n\ndef main() -> str !{}:\n    return str(greet(\"ada\"))\n",
    );
    assert!(
        template.check_errors().is_empty(),
        "{:?}",
        template.check_errors()
    );
}

#[test]
fn validate_blocks_are_walked() {
    assert_rejected(
        "validate",
        "def main() -> int !{}:\n    y = 1\n    x = validate y:\n        verfiy value > 0\n    return x\n",
        "unknown statement `verfiy`",
    );
    // Supervise clause values inside a validate body are validated too.
    assert_rejected(
        "validateheal",
        "def main() -> int !{}:\n    y = 1\n    x = validate y:\n        supervise s:\n            heal scope=patch:\n                require true\n            fallback 0\n            pass\n    return x\n",
        "`heal scope=` is not implemented",
    );
}

#[test]
fn monitor_capture_aliases_nested_field_names() {
    let project = Project::main(
        "mnested",
        "struct R:\n    findings: list[int]\n\ndef f(x: int) -> R !{}:\n    return R(findings=[x, x])\n\nmonitor m on f:\n    capture len(findings)\n    test conformal_martingale(alpha=0.1)\n\ndef main() -> int !{}:\n    return len(f(1).findings)\n",
    );
    assert_eq!(project.result(), "2");
    // Collision: a parameter with a result field's name is ambiguous.
    let clash = Project::main(
        "mclash",
        "struct R:\n    x: int\n\ndef f(x: int) -> R !{}:\n    return R(x=x)\n\nmonitor m on f:\n    capture x\n    test conformal_martingale(alpha=0.1)\n\ndef main() -> int !{}:\n    return f(1).x\n",
    );
    // Rejected statically (check and load) since the target is local.
    let error = clash.run_error();
    assert!(
        error.contains("ClauseError") && error.contains("write `result.x`"),
        "{error}"
    );
}

#[test]
fn type_body_directive_lines_are_rejected() {
    assert_rejected(
        "structdir",
        &format!("struct S:\n    a: int\n    lane fast\n{MAIN}"),
        "in a `struct` body is read by nothing",
    );
    assert_rejected(
        "structlaw",
        &format!("struct S:\n    a: int\n    law same: a == a\n{MAIN}"),
        "`law` belongs to a `trait`",
    );
    assert_rejected(
        "traitdir",
        &format!("trait T:\n    def m(self) -> int\n    lane fast\n{MAIN}"),
        "in a `trait` body is read by nothing",
    );
}

#[test]
fn solve_and_heal_bodies_are_closed() {
    assert_rejected(
        "solvebody",
        "def main() -> int !{}:\n    solve:\n        var x in [1, 2, 3]\n        minimize(x)\n    return x\n",
        "a `solve:` block holds `var",
    );
    assert_rejected(
        "healbody",
        "def main() -> int !{}:\n    supervise s:\n        heal attempts=1:\n            require true\n            restart limit=1\n        fallback 0\n        return 1\n    return 0\n",
        "a `heal:` block holds `require <gate>`",
    );
    assert_rejected(
        "healkw",
        "def main() -> int !{}:\n    supervise s:\n        heal tries=1:\n            require true\n        fallback 0\n        return 1\n    return 0\n",
        "`heal` has no `tries=` option",
    );
    assert_rejected(
        "supkw",
        "def main() -> int !{}:\n    supervise restart=2:\n        return 1\n    return 0\n",
        "`supervise` takes only a label",
    );
    assert_rejected(
        "supnested",
        "def main() -> int !{}:\n    supervise s:\n        if true:\n            restart limit=1\n        return 1\n    return 0\n",
        "a direct line of it",
    );
}

#[test]
fn context_slot_role_words_are_rejected() {
    assert_rejected(
        "slotrole",
        &format!("def sys() -> str !{{}}:\n    return \"s\"\n\ncontext C:\n    state idle | done\n    slot base role system = sys()\n    transition idle -> done on go(x: int):\n        replace slot task = sys()\n{MAIN}"),
        "slot `role` is not read",
    );
    assert_rejected(
        "replacerole",
        &format!("def sys() -> str !{{}}:\n    return \"s\"\n\ncontext C:\n    state idle | done\n    slot base = sys()\n    transition idle -> done on go(x: int):\n        replace slot task role user = sys()\n{MAIN}"),
        "slot `role` is not read",
    );
}

#[test]
fn policy_rules_accept_only_effect_rows_and_except() {
    // A scope kwarg used to be dropped, leaving an unscoped grant.
    assert_rejected(
        "polkw",
        "import io\n\npolicy P:\n    allow fs.write path=\"out/**\"\n\n@P\ndef main() -> int !{fs.write}:\n    io.write_file(\"secret.txt\", \"x\")\n    return 0\n",
        "a policy rule has no `path=` option",
    );
    assert_rejected(
        "polwhen",
        &format!("policy P:\n    forbid fs.write when=\"always\"\n{MAIN}"),
        "no `when=` option",
    );
    assert_rejected(
        "polstr",
        &format!("policy P:\n    forbid:\n        \"fs.write\"\n{MAIN}"),
        "a policy rule row is an effect path",
    );
    assert_rejected(
        "polnum",
        &format!("policy P:\n    allow net.connect(443)\n{MAIN}"),
        "a policy rule row is an effect path",
    );
    assert_rejected(
        "polcap",
        &format!("policy P:\n    forbid cap\n{MAIN}"),
        "`cap` opens a block",
    );
    assert_rejected(
        "polexcept",
        &format!("policy P:\n    forbid net.connect except fs.read(\"x\")\n{MAIN}"),
        "an `except` item is a scope string or an instance",
    );
    let ok = Project::main(
        "polok",
        &format!("event Alert:\n    n: int\n\npolicy P:\n    allow fs.write(\"out/**\"), event.emit(Alert)\n    forbid cap:\n        net.connect except net.connect(\"api.internal:443\"), \"b:443\"\n        code.exec, proc.spawn\n{MAIN}"),
    );
    assert_eq!(ok.check_errors(), Vec::<String>::new());
    assert_eq!(ok.result(), "1");
}

#[test]
fn supervise_clause_shapes_are_closed() {
    let sup = |body: &str| {
        format!("def main() -> int !{{}}:\n    supervise s:\n{body}        x = 1\n    return 0\n")
    };
    assert_rejected(
        "rpos",
        &sup("        restart 3\n"),
        "`restart` takes only options",
    );
    assert_rejected(
        "rlimit",
        &sup("        restart window=10s\n"),
        "`restart` needs `limit=N`",
    );
    assert_rejected(
        "rblock",
        &sup("        restart limit=1:\n            pass\n"),
        "`restart` takes only options",
    );
    assert_rejected(
        "fbtwo",
        &sup("        fallback 1, 2\n"),
        "`fallback` takes exactly one expression",
    );
    assert_rejected(
        "fbblock",
        &sup("        fallback:\n            pass\n"),
        "`fallback` takes exactly one expression",
    );
    assert_rejected(
        "fbkw",
        &sup("        fallback value=1\n"),
        "`fallback` takes exactly one expression",
    );
    assert_rejected(
        "healpos",
        &sup("        heal 3:\n            require true\n"),
        "`heal` takes only options and a block",
    );
    assert_rejected(
        "twice",
        &sup("        restart limit=1\n        restart limit=2\n"),
        "declares `restart` once",
    );
    assert_rejected(
        "labels",
        "def main() -> int !{}:\n    supervise s t u:\n        x = 1\n    return 0\n",
        "at most one label",
    );
    assert_rejected(
        "nobody",
        "def main() -> int !{}:\n    supervise s\n    return 0\n",
        "`supervise` takes a block",
    );
    assert_rejected(
        "scopeargs",
        "def main() -> int !{}:\n    scope foo=1:\n        x = 1\n    return 0\n",
        "`scope` takes no arguments",
    );
    let bare = Project::main(
        "scopebody",
        "def main() -> int !{}:\n    scope x\n    return 0\n",
    );
    assert!(bare
        .check_errors()
        .iter()
        .any(|m| m.contains("`scope` takes a block")));
    assert!(bare.run_error().contains("ClauseError"));
    assert_rejected("solveword", "def main() -> int !{}:\n    solve banana:\n        var a in [1, 2]\n        constraint a > 1\n    return 0\n", "`solve all:`");
}

#[test]
fn restart_window_keeps_the_per_entry_limit() {
    // Each attempt outlasts the 1ms window, so the window alone would admit
    // a restart after every failure; `limit=1` still caps this entry at one.
    let project = Project::main(
        "rwindow",
        "import io\n\ndef step() -> int !{fs.read, fs.write}:\n    text = io.read_file(\"count.txt\")\n    io.write_file(\"count.txt\", text + \"x\")\n    for i in range(20000):\n        pass\n    if len(text) < 30:\n        return 1 // 0\n    return len(text)\n\ndef main() -> int !{fs.read, fs.write}:\n    io.write_file(\"count.txt\", \"\")\n    supervise s:\n        restart limit=1, window=1ms\n        fallback len(io.read_file(\"count.txt\"))\n        step()\n    return len(io.read_file(\"count.txt\"))\n",
    );
    assert_eq!(project.result(), "2");
}

#[test]
fn heal_attempts_resolve_as_a_clause_constant() {
    assert_rejected(
        "healcall",
        "def n() -> int !{}:\n    return 2\n\ndef main() -> int !{}:\n    supervise s:\n        heal attempts=n():\n            require true\n        x = 1\n    return 0\n",
        "`heal attempts=`",
    );
}

#[test]
fn use_clauses_resolve_their_template_context_and_tools() {
    let sim = |clause: &str| {
        format!("model m = model(\"x\")\n\nsimulate def f(x: str) -> str !{{model.invoke}} by m:\n    sem \"s\"\n    {clause}\n{MAIN}")
    };
    assert_rejected(
        "utpl",
        &sim("use template no_such_template(x)"),
        "no `template no_such_template` is declared or imported",
    );
    assert_rejected(
        "uctx",
        &sim("use context 42"),
        "`use context` drives a declared context's transition",
    );
    assert_rejected(
        "uctxname",
        &sim("use context Nope.go(x)"),
        "no context `Nope` is declared or imported",
    );
    assert_rejected(
        "utools",
        &sim("use tools"),
        "`use tools` takes a non-empty list",
    );
    let missing = Project::main("uundef", &sim("use tools [nope]"));
    assert!(missing
        .check_errors()
        .iter()
        .any(|m| m.contains("undefined name `nope`")));
    assert_rejected(
        "utransition",
        &format!("context C:\n    state idle | done\n    transition idle -> done on go(x: str):\n        ensure true\n\n{}", sim("use context C.stop(x)")),
        "context `C` has no transition `on stop(...)`",
    );
}

#[test]
fn use_template_renders_into_the_simulate_prompt() {
    let project = Project::main(
        "utplprompt",
        "@provides(\"generate\")\ndef echo(prompt: str, max_tokens: int) -> str !{}:\n    return \"[\\\"yes\\\"]\" if \"Summarize the brief\" in prompt else \"[\\\"no\\\"]\"\n\nmodel m = model(\"x\")\n\ntemplate brief(name: str) -> Prompt[list[str]]:\n    role user:\n        text f\"Summarize the {name}\"\n\nsimulate def f(x: str) -> list[str] !{model.invoke} by m:\n    sem \"s\"\n    use template brief(x)\n\ndef main() -> str !{model.invoke}:\n    return f(\"brief\")[0]\n",
    );
    assert_eq!(project.result(), "yes");
}

#[test]
fn monitor_and_subscriber_targets_resolve() {
    assert_rejected(
        "mnope",
        &format!("monitor m on nope:\n    test conformal_martingale(alpha=0.1)\n{MAIN}"),
        "monitor `m` watches `nope`, which is no function declared or imported here",
    );
    assert_rejected(
        "snope",
        &format!("subscriber s on Nope:\n    handle e:\n        pass\n{MAIN}"),
        "subscriber `s` watches `Nope`, which is no event declared or imported here",
    );
}

#[test]
fn monitor_capture_collision_is_a_static_error() {
    // `score = …; return Out(score=score)`: `score` is both a result field and
    // a local of the target; this used to check clean and fail every call.
    let project = Project::main(
        "mcollide",
        "struct Out:\n    score: float\n    label: str\n\ndef classify(x: float) -> Out !{}:\n    score = x * 2.0\n    return Out(score=score, label=\"a\")\n\nmonitor score_drift on classify:\n    capture score\n    test conformal_martingale(alpha=0.01)\n\ndef main() -> int !{}:\n    o = classify(1.0)\n    return 1\n",
    );
    let needle = "`score` in a capture channel is both a field of `classify`'s result";
    assert!(project.check_errors().iter().any(|m| m.contains(needle)));
    let error = project.run_error();
    assert!(
        error.contains("ClauseError") && error.contains(needle) && error.contains(":10:"),
        "{error}"
    );
}

#[test]
fn imported_monitor_target_collision_fails_with_a_location() {
    let project = Project::main(
        "mcollidex",
        "from lib import classify\n\nmonitor score_drift on classify:\n    capture score\n    test conformal_martingale(alpha=0.01)\n\ndef main() -> int !{}:\n    o = classify(1.0)\n    return 1\n",
    );
    project.write(
        "src/lib.sema",
        "pub struct Out:\n    score: float\n    label: str\n\npub def classify(x: float) -> Out !{}:\n    score = x * 2.0\n    return Out(score=score, label=\"a\")\n",
    );
    let error = project.run_error();
    assert!(
        error.contains("MonitorError") && error.contains("main.sema:4"),
        "{error}"
    );
}

#[test]
fn bodiless_solve_and_clauses_outside_their_construct_fail_at_run_time() {
    // The REPL and live patches run the same validation; the runtime fallback
    // still rejects a clause it is asked to execute.
    let project = Project::main(
        "solvebare",
        "def main() -> int !{}:\n    solve all\n    return 0\n",
    );
    assert!(project.run_error().contains("`solve` takes a block"));
}
