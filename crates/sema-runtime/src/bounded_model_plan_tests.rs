//! Protocol tests. Providers here are explicitly TEST DOUBLES, not real models,
//! calibration evidence, semantic acceptance or a substitute for external lanes.
use crate::bounded_model_plan::CompletePlan;
use crate::budget::BudgetSpec;
use crate::errors::Flow;
use crate::interp::{Ctx, Interp};
use crate::value::Value;
use sema_core::ast::FnDef;
use std::fs;
use std::rc::Rc;

const SOURCE: &str = r#"
struct Chapter:
    body: str
    claims: list[str]
struct Book:
    title: str
    chapters: list[Chapter]
    invariant len(title) > 0
    invariant len(chapters) >= 1
model editor = model("protocol-test-double", max_tokens=128)
template stable() -> Prompt[Book]:
    role system:
        text "SYSTEM-CONTENT"
    role developer:
        text "DEVELOPER-CONTENT"
    ensure prompt.tokens > 0
template task(book: Book) -> Prompt[Book]:
    role user:
        text "TASK-CONTENT"
        text json.stringify(book)
    ensure prompt.tokens > 0
context Editing:
    state idle | ready
    slot base = stable()
    transition idle -> ready on edit(book: Book):
        replace slot task = task(book)
        ensure tokens(self) > 0
simulate def edit(book: Book) -> Book !{model.invoke, fs.write} by editor:
    sem "Return one complete Book"
    use context Editing.edit(book)
    budget tokens=4096
    ensure result.title == book.title

def persist(book: Book) -> Book !{model.invoke, fs.write}:
    result = edit(book)
    fs.write("draft.json", json.stringify(result))
    return result

def main() -> None !{}:
    pass
"#;

fn project(source: &str) -> (tempfile::TempDir, Interp) {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("src")).unwrap();
    fs::write(
        root.path().join("sema.toml"),
        "[engine]\ndeterministic = true\nseed = 42\n",
    )
    .unwrap();
    fs::write(root.path().join("src/main.sema"), source).unwrap();
    let interp = Interp::load(root.path()).unwrap();
    (root, interp)
}

fn input(interp: &Interp, text: &str) -> (Value, Rc<FnDef>, Ctx, Value) {
    let module = interp.ctx("main");
    let callee = module.env.get("edit").unwrap();
    let Value::Fn(function) = &callee else {
        panic!("plain simulate function");
    };
    let def = function.def.clone();
    let raw = crate::json::parse(text).unwrap();
    let value = interp
        .coerce_to_type(raw, def.params[0].ty.as_ref().unwrap())
        .unwrap();
    let scope = Ctx {
        module: "main".into(),
        env: module.env.child(),
    };
    scope.env.declare("book", value.clone());
    (callee, def, scope, value)
}

const BOOK: &str =
    r#"{"title":"Unicode π📚","chapters":[{"body":"café 雪","claims":["nested α","nested β"]}]}"#;

fn error_kind<T>(result: Result<T, Flow>) -> String {
    match result {
        Err(Flow::Error(error)) => error.kind(),
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("expected rejection"),
    }
}

fn provider(response: &str) -> String {
    let literal = crate::json::try_to_json(&Value::str(response)).unwrap();
    format!("\n# Protocol test double: no actual inference.\n@provides(\"generate\")\ndef generate_double(prompt: str, max_tokens: int) -> str !{{fs.write}}:\n    fs.write(\"provider-prompt.txt\", prompt)\n    fs.write(\"provider-cap.txt\", str(max_tokens))\n    return {literal}\n")
}

#[test]
fn bounded_context_keeps_general_state_and_only_composes_prompt_slots() {
    let source = SOURCE
        .replace("template task(book: Book) -> Prompt[Book]:", "template task(book: Book, progress: int) -> Prompt[Book]:")
        .replace("        text \"TASK-CONTENT\"", "        text \"TASK-CONTENT\"\n        text f\"STEP-{progress}\"")
        .replace("    slot base = stable()", "    slot base = stable()\n    slot progress = 0")
        .replace("        replace slot task = task(book)", "        replace slot progress = 1\n        ensure self.slot_progress == 1\n        replace slot task = task(book, self.slot_progress)");
    let (root, mut interp) = project(&(source + &provider(BOOK)));
    let (callee, def, _, value) = input(&interp, BOOK);
    interp
        .call_value(
            &interp.ctx("main"),
            &callee,
            vec![value],
            Vec::new(),
            def.span,
        )
        .unwrap();
    let prompt = fs::read_to_string(root.path().join("provider-prompt.txt")).unwrap();
    assert!(prompt.contains("STEP-1"));
    assert!(!prompt.contains("STEP-0"));
    assert!(!prompt.contains("slot_progress"));
}

#[test]
fn canonical_plan_execution_byte_identity_cap_and_complete_unicode_output() {
    let (root, mut interp) = project(&(SOURCE.to_string() + &provider(BOOK)));
    let (callee, def, scope, value) = input(&interp, BOOK);
    let before = crate::json::try_to_json(&value).unwrap();
    let plan = CompletePlan::build(&interp, &scope, &def).unwrap().unwrap();
    let needed = plan.prompt_tokens() as u64 + plan.completion_tokens() as u64;
    assert!(plan.prompt().find("SYSTEM-CONTENT") < plan.prompt().find("DEVELOPER-CONTENT"));
    assert!(plan.prompt().find("DEVELOPER-CONTENT") < plan.prompt().find("TASK-CONTENT"));
    assert_eq!(plan.prompt().matches("TASK-CONTENT").count(), 1);
    assert!(plan.prompt().contains("café 雪"));
    assert!(!root.path().join("provider-prompt.txt").exists());
    interp.push_budget(
        BudgetSpec {
            tokens: Some(needed),
            model_calls: Some(1),
            ..BudgetSpec::default()
        },
        "exact boundary".into(),
        None,
    );
    let result = interp
        .call_value(
            &interp.ctx("main"),
            &callee,
            vec![value.clone()],
            Vec::new(),
            def.span,
        )
        .unwrap();
    assert_eq!(
        fs::read_to_string(root.path().join("provider-prompt.txt")).unwrap(),
        plan.prompt()
    );
    assert_eq!(
        fs::read_to_string(root.path().join("provider-cap.txt")).unwrap(),
        "128"
    );
    assert_eq!(crate::json::try_to_json(&result).unwrap(), before);
    assert_eq!(crate::json::try_to_json(&value).unwrap(), before);
    assert_eq!(
        interp.budget_stack.last().unwrap().spend.model_calls.get(),
        1
    );
}

#[test]
fn one_token_over_every_nested_budget_refuses_before_provider_context_or_draft() {
    for constrain_outer in [false, true] {
        let (root, mut interp) = project(&(SOURCE.to_string() + &provider(BOOK)));
        let (_, def, scope, value) = input(&interp, BOOK);
        let plan = CompletePlan::build(&interp, &scope, &def).unwrap().unwrap();
        let needed = plan.prompt_tokens() as u64 + plan.completion_tokens() as u64;
        for (index, tight) in [constrain_outer, !constrain_outer].into_iter().enumerate() {
            interp.push_budget(
                BudgetSpec {
                    tokens: Some(if tight { needed - 1 } else { needed + 50 }),
                    ..BudgetSpec::default()
                },
                format!("frame-{index}"),
                None,
            );
        }
        let journal_before = fs::read_dir(root.path().join(".sema/runs"))
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|entry| fs::read_to_string(entry.path().join("journal.jsonl")).ok())
            .collect::<String>();
        let writer = interp.ctx("main").env.get("persist").unwrap();
        assert_eq!(
            error_kind(interp.call_value(
                &interp.ctx("main"),
                &writer,
                vec![value],
                Vec::new(),
                def.span
            )),
            "ResourceAdmissionRejected"
        );
        assert!(!root.path().join("provider-prompt.txt").exists());
        assert!(!root.path().join("draft.json").exists());
        for frame in &interp.budget_stack {
            assert_eq!(frame.spend.model_calls.get(), 0);
            assert_eq!(frame.spend.tokens.get(), 0);
        }
        let journal_after = fs::read_dir(root.path().join(".sema/runs"))
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|entry| fs::read_to_string(entry.path().join("journal.jsonl")).ok())
            .collect::<String>();
        assert_eq!(
            journal_after.matches("context.transition").count(),
            journal_before.matches("context.transition").count()
        );
        assert_eq!(
            journal_after.matches("\"kind\":\"template\"").count(),
            journal_before.matches("\"kind\":\"template\"").count()
        );
    }
}

#[test]
fn prior_spend_model_call_and_time_caps_are_not_replaced_by_child_budget() {
    for spec in [
        BudgetSpec {
            model_calls: Some(0),
            ..BudgetSpec::default()
        },
        BudgetSpec {
            time: Some(0.0),
            ..BudgetSpec::default()
        },
    ] {
        let (_root, mut interp) = project(SOURCE);
        let (_, def, scope, _) = input(&interp, BOOK);
        interp.push_budget(spec, "outer".into(), None);
        let plan = CompletePlan::build(&interp, &scope, &def).unwrap().unwrap();
        assert_eq!(
            error_kind(plan.admit(&interp, &def)),
            "ResourceAdmissionRejected"
        );
    }
    let (_root, mut interp) = project(SOURCE);
    let (_, def, scope, _) = input(&interp, BOOK);
    let baseline = CompletePlan::build(&interp, &scope, &def).unwrap().unwrap();
    let needed = baseline.prompt_tokens() as u64 + baseline.completion_tokens() as u64;
    interp.push_budget(
        BudgetSpec {
            tokens: Some(needed),
            ..BudgetSpec::default()
        },
        "spent".into(),
        None,
    );
    interp.budget_stack.last().unwrap().spend.charge_model(0, 1);
    let plan = CompletePlan::build(&interp, &scope, &def).unwrap().unwrap();
    assert_eq!(
        error_kind(plan.admit(&interp, &def)),
        "ResourceAdmissionRejected"
    );
}

#[test]
fn provider_violation_is_charged_and_never_treated_as_resource_precondition() {
    let oversized = format!(
        "{{\"title\":\"Unicode π📚\",\"chapters\":[{{\"body\":\"{}\",\"claims\":[]}}]}}",
        "雪".repeat(300)
    );
    let (root, mut interp) = project(&(SOURCE.to_string() + &provider(&oversized)));
    let (callee, def, _, value) = input(&interp, BOOK);
    interp.push_budget(BudgetSpec::default(), "meter".into(), None);
    assert_eq!(
        error_kind(interp.call_value(
            &interp.ctx("main"),
            &callee,
            vec![value],
            Vec::new(),
            def.span
        )),
        "ModelCompletionCapExceeded"
    );
    assert_eq!(
        fs::read_to_string(root.path().join("provider-cap.txt")).unwrap(),
        "128"
    );
    let spend = &interp.budget_stack.last().unwrap().spend;
    assert_eq!(spend.model_calls.get(), 1);
    assert!(spend.tokens.get() > 128);
}

#[test]
fn incomplete_fenced_trailing_or_missing_field_json_is_not_salvaged() {
    for response in [
        "{",
        "{\"title\":\"ok\"}",
        "{} trailing",
        "```json\n{}\n```",
        "{} {}",
        "[]",
    ] {
        let (_root, mut interp) = project(&(SOURCE.to_string() + &provider(response)));
        let (callee, def, _, value) = input(&interp, BOOK);
        assert_eq!(
            error_kind(interp.call_value(
                &interp.ctx("main"),
                &callee,
                vec![value],
                Vec::new(),
                def.span
            )),
            "SimulationFailed",
            "{response}"
        );
    }
}

#[test]
fn opaque_judge_or_effectful_interpolation_fails_closed_without_invocation() {
    let opaque = SOURCE.replace("    ensure result.title == book.title", "    ensure result.title == book.title\n    check semantics(\"preserved\", book, result)")
        + "\n@provides(\"judge\")\ndef judge_double(claim: str, book: Book, result: Book) -> str !{fs.write}:\n    fs.write(\"judge-called.txt\", \"bad\")\n    return \"true\"\n";
    let effectful = SOURCE.replace("text json.stringify(book)", "text render_effect(book)")
        + "\ndef render_effect(book: Book) -> str !{fs.write}:\n    fs.write(\"render-called.txt\", \"bad\")\n    return json.stringify(book)\n";
    for (source, expected) in [
        (opaque, "VerifierEnvelopeUnavailable"),
        (effectful, "RequestPlanningUnavailable"),
    ] {
        let (root, mut interp) = project(&(source + &provider(BOOK)));
        let (callee, def, _, value) = input(&interp, BOOK);
        assert_eq!(
            error_kind(interp.call_value(
                &interp.ctx("main"),
                &callee,
                vec![value],
                Vec::new(),
                def.span
            )),
            expected
        );
        for path in [
            "judge-called.txt",
            "render-called.txt",
            "provider-prompt.txt",
        ] {
            assert!(!root.path().join(path).exists());
        }
    }
}

#[test]
fn explicit_deterministic_engine_preserves_complete_value_or_rejects_never_truncates() {
    let (_root, mut interp) = project(SOURCE);
    let (callee, def, _, value) = input(&interp, BOOK);
    let before = crate::json::try_to_json(&value).unwrap();
    let result = interp
        .call_value(
            &interp.ctx("main"),
            &callee,
            vec![value.clone()],
            Vec::new(),
            def.span,
        )
        .unwrap();
    assert_eq!(crate::json::try_to_json(&result).unwrap(), before);
    assert_eq!(crate::json::try_to_json(&value).unwrap(), before);
    // Only the exact native same-typed fill is knowable before effects.
    let (_root, mut interp) = project(&SOURCE.replace("max_tokens=128", "max_tokens=16"));
    let (callee, def, _, value) = input(&interp, BOOK);
    assert_eq!(
        error_kind(interp.call_value(
            &interp.ctx("main"),
            &callee,
            vec![value],
            Vec::new(),
            def.span
        )),
        "ResourceAdmissionRejected"
    );
}

#[test]
fn signature_resource_admission_completes_sixty_four_cases_without_lowering_attempts() {
    // Explicit deterministic ENGINE evidence, with no provider mock and no claim
    // about real semantic quality. All 64 admitted executions must complete.
    let source = SOURCE.replace("max_tokens=128", "max_tokens=1024");
    let (root, _interp) = project(&source);
    let report = crate::run_assure(root.path(), Some(crate::Grade::Silver)).unwrap();
    let property = report
        .properties
        .iter()
        .find(|(name, _, _)| name == "edit")
        .expect("edit property");
    assert_eq!(property.1, 64, "{property:?}");
    assert!(property.2.is_none(), "{property:?}");
}

#[test]
fn sparse_admission_and_post_effect_protocol_failures_are_not_successful_properties() {
    let sparse = SOURCE.replace("budget tokens=4096", "budget tokens=1");
    let (root, _interp) = project(&sparse);
    let report = crate::run_assure(root.path(), Some(crate::Grade::Silver)).unwrap();
    assert!(!report.pass);
    assert!(report
        .inadequacies
        .iter()
        .any(|(_, reason)| reason.contains("0/64") && reason.contains("1024")));
    let violating = SOURCE.replace("max_tokens=128", "max_tokens=1") + &provider(BOOK);
    let (root, _interp) = project(&violating);
    let report = crate::run_assure(root.path(), Some(crate::Grade::Silver)).unwrap();
    let property = report
        .properties
        .iter()
        .find(|(name, _, _)| name == "edit")
        .unwrap();
    assert!(
        property
            .2
            .as_deref()
            .unwrap_or_default()
            .contains("ModelCompletionCapExceeded"),
        "{property:?}"
    );
}

#[test]
fn active_budget_identity_is_not_reusable_in_a_different_scope() {
    let (_root, mut interp) = project(SOURCE);
    let (_, def, scope, _) = input(&interp, BOOK);
    interp.push_budget(BudgetSpec::default(), "first".into(), None);
    let plan = CompletePlan::build(&interp, &scope, &def).unwrap().unwrap();
    interp.budget_stack.pop();
    interp.push_budget(BudgetSpec::default(), "different".into(), None);
    assert_eq!(
        error_kind(plan.admit(&interp, &def)),
        "RequestPlanningUnavailable"
    );
}

#[test]
fn composition_counts_explicit_repetition_and_keeps_post_admission_contracts() {
    let duplicate = SOURCE.replace(
        "    use context Editing.edit(book)",
        "    use context Editing.edit(book)\n    use template task(book)",
    );
    let (_root, interp) = project(&duplicate);
    let (_, def, scope, _) = input(&interp, BOOK);
    let plan = CompletePlan::build(&interp, &scope, &def).unwrap().unwrap();
    assert_eq!(plan.prompt().matches("TASK-CONTENT").count(), 2);
    assert_eq!(
        interp.complete_tokenizer_identity().unwrap(),
        "utf8-byte-ceil-four:v1"
    );
    assert_eq!(plan.prompt_tokens(), interp.count_tokens(plan.prompt()));
    assert_eq!(
        plan.prompt_tokens() as usize,
        plan.prompt().len().div_ceil(4)
    );

    let failing = SOURCE.replace("    ensure prompt.tokens > 0", "    ensure false");
    let (root, mut interp) = project(&(failing + &provider(BOOK)));
    let (callee, def, _, value) = input(&interp, BOOK);
    assert_eq!(
        error_kind(interp.call_value(
            &interp.ctx("main"),
            &callee,
            vec![value],
            Vec::new(),
            def.span
        )),
        "ContractViolation"
    );
    assert!(!root.path().join("provider-prompt.txt").exists());
}

#[test]
fn complete_provider_cannot_hide_an_unreserved_nested_capability() {
    let source = SOURCE.to_string()
        + r#"
# Protocol-denial double, never a real-model adapter.
@provides("generate")
def recursive_double(prompt: str, max_tokens: int) -> str !{model.invoke}:
    return generate(prompt, max_tokens)
"#;
    let (_root, mut interp) = project(&source);
    let (callee, def, _, value) = input(&interp, BOOK);
    let error = interp.call_value(
        &interp.ctx("main"),
        &callee,
        vec![value],
        Vec::new(),
        def.span,
    );
    let Err(Flow::Error(error)) = error else {
        panic!("recursive provider must fail");
    };
    assert!(
        error.message().contains("unreserved nested"),
        "{}",
        error.message()
    );
    assert!(
        !interp.complete_provider_boundary,
        "protocol state must restore on failure"
    );
}

#[test]
fn post_effect_budget_failure_is_a_counterexample_not_a_rejected_input() {
    let source = r#"
def broken(input: str) -> str !{model.invoke}:
    ensure result == input
    with budget(model_calls=1):
        first = generate("first", 8)
        second = generate("second", 8)
    return input
def main() -> None !{}:
    pass
"#;
    let (root, _interp) = project(source);
    let report = crate::run_assure(root.path(), Some(crate::Grade::Silver)).unwrap();
    let property = report
        .properties
        .iter()
        .find(|(name, _, _)| name == "broken")
        .unwrap();
    assert!(
        property
            .2
            .as_deref()
            .unwrap_or_default()
            .contains("BudgetExceeded"),
        "{property:?}"
    );
    assert!(!report.pass);
}

#[test]
fn semantic_library_keeps_gold_and_all_six_complete_property_runs() {
    if let Some(project) = std::env::var_os("SEMA_INTERNAL_LIBRARY_GOLD_PROBE") {
        assert_library_gold(std::path::Path::new(&project));
        return;
    }
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let inventory = serde_json::from_slice::<serde_json::Value>(
        &fs::read(repository.join("scripts/examples-manifest.json")).unwrap(),
    )
    .unwrap();
    let admitted = inventory["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "semantic-library")
        .unwrap();
    let source =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/semantic-library");
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("semantic-library");
    // Reuse the canonical admitted input list, not a recursive copy of library/
    // that could accidentally include an operator's model cache or drafts.
    for group in ["source", "metadata", "data"] {
        for name in admitted[group].as_array().unwrap() {
            let relative = name.as_str().unwrap();
            let destination = project.join(relative);
            fs::create_dir_all(destination.parent().unwrap()).unwrap();
            fs::copy(source.join(relative), destination).unwrap();
        }
    }
    // Select the actual manifest environment in a separate process. Changing a
    // global environment variable inside the parallel libtest runner is unsafe,
    // and rewriting only engine.deterministic does not model env.var consumers.
    let profile = admitted["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|profile| profile["id"] == "consumer-fixture")
        .unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "bounded_model_plan_tests::semantic_library_keeps_gold_and_all_six_complete_property_runs", "--nocapture"])
        .env("SEMA_INTERNAL_LIBRARY_GOLD_PROBE", &project)
        .env("SEMA_VM", "0")
        .envs(profile["env"].as_object().unwrap().iter().map(|(key, value)| (key, value.as_str().unwrap())))
        .spawn().unwrap();
    let started = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "isolated canonical library Gold failed");
            assert_eq!(
                fs::read(project.join(".gold-probe-passed")).unwrap(),
                b"passed"
            );
            break;
        }
        if started.elapsed() >= std::time::Duration::from_secs(300) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("isolated canonical library Gold exceeded its 300-second deadline");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn assert_library_gold(project: &std::path::Path) {
    let report = crate::run_assure(project, None).unwrap();
    assert_eq!(report.grade, "gold");
    for name in [
        "operator +",
        "operator -",
        "parse_age",
        "template library_editor_system",
        "template integrate_book_task",
        "template redact_book_task",
    ] {
        let property = report
            .properties
            .iter()
            .find(|(actual, _, _)| actual == name)
            .unwrap_or_else(|| panic!("missing {name}: {:?}", report.inadequacies));
        assert_eq!(property.1, 64, "{name}: {property:?}");
        assert!(property.2.is_none(), "{name}: {property:?}");
    }
    assert!(
        report.pass,
        "properties={:?}; inadequacies={:?}; mutations={:?}",
        report.properties, report.inadequacies, report.mutation_targets
    );
    fs::write(project.join(".gold-probe-passed"), b"passed").unwrap();
}

#[test]
fn cyclic_internal_values_fail_rendering_instead_of_admitting_error_markers() {
    let (root, interp) = project(&(SOURCE.to_string() + &provider(BOOK)));
    let (_, def, scope, value) = input(&interp, BOOK);
    // Deliberately malformed internal representation: this is a serializer
    // denial test, not a generated valid Book or an inference substitute.
    let Value::Struct(book) = &value else {
        panic!("Book");
    };
    let chapters = book.fields.borrow().get("chapters").cloned().unwrap();
    let Value::List(chapters) = chapters else {
        panic!("chapters");
    };
    chapters.borrow_mut().push(Value::List(chapters.clone()));
    assert_eq!(
        error_kind(CompletePlan::build(&interp, &scope, &def)),
        "ValueEncodingError"
    );
    assert!(!root.path().join("provider-prompt.txt").exists());
}

#[test]
fn a_canonical_one_token_larger_input_crosses_the_exact_boundary() {
    let (root, mut interp) = project(&(SOURCE.to_string() + &provider(BOOK)));
    let (_, def, scope, _) = input(&interp, BOOK);
    let baseline = CompletePlan::build(&interp, &scope, &def).unwrap().unwrap();
    let cost = baseline.prompt_tokens() as u64 + baseline.completion_tokens() as u64;
    interp.push_budget(
        BudgetSpec {
            tokens: Some(cost),
            ..BudgetSpec::default()
        },
        "input boundary".into(),
        None,
    );
    CompletePlan::build(&interp, &scope, &def)
        .unwrap()
        .unwrap()
        .admit(&interp, &def)
        .unwrap();
    let mut one_over = None;
    for extra in 1..=4 {
        let document = BOOK.replace("Unicode π📚", &format!("Unicode π📚{}", "x".repeat(extra)));
        let (callee, candidate_def, candidate_scope, value) = input(&interp, &document);
        let candidate = CompletePlan::build(&interp, &candidate_scope, &candidate_def)
            .unwrap()
            .unwrap();
        if candidate.prompt_tokens() == baseline.prompt_tokens() + 1 {
            one_over = Some((callee, candidate_def, value));
            break;
        }
    }
    let (callee, def, value) =
        one_over.expect("one-token delta under the canonical UTF-8 estimator");
    assert_eq!(
        error_kind(interp.call_value(
            &interp.ctx("main"),
            &callee,
            vec![value],
            Vec::new(),
            def.span
        )),
        "ResourceAdmissionRejected"
    );
    assert!(!root.path().join("provider-prompt.txt").exists());
    assert_eq!(
        interp.budget_stack.last().unwrap().spend.model_calls.get(),
        0
    );
}

fn bounded_checks_source() -> String {
    SOURCE.replace("model editor = model(\"protocol-test-double\", max_tokens=128)",
        "model editor = model(\"protocol-test-double\", max_tokens=128)\nmodel verifier = model(\"protocol-verifier-double\", role=verifier, request_tokens=512, max_tokens=16)")
        .replace("        text json.stringify(book)\n    ensure prompt.tokens > 0",
            "        text json.stringify(book)\n    ensure prompt.tokens > 0\n    check semantics(\"task check\", prompt, judge=verifier)")
        .replace("        ensure tokens(self) > 0",
            "        ensure tokens(self) > 0\n        check semantics(\"context check\", self, book, judge=verifier)")
        .replace("    ensure result.title == book.title",
            "    ensure result.title == book.title\n    check semantics(\"grounding\", book, result, judge=verifier)\n    check semantics(\"coherence\", result, judge=verifier)")
}

fn non_hash_project(source: &str) -> (tempfile::TempDir, Interp) {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("src")).unwrap();
    fs::write(
        root.path().join("sema.toml"),
        "[engine]\ndeterministic = false\nseed = 42\n",
    )
    .unwrap();
    fs::write(root.path().join("src/main.sema"), source).unwrap();
    let interp = Interp::load(root.path()).unwrap();
    assert!(
        !interp.config.deterministic,
        "this is protocol-double execution, not hash-verifier fallback"
    );
    (root, interp)
}

fn judge_double(response: &str, delegated: bool) -> String {
    let body = if delegated {
        "generate(prompt, max_tokens)".into()
    } else {
        crate::json::try_to_json(&Value::str(response)).unwrap()
    };
    format!(
        r#"
# Explicit protocol test double. No real inference/calibration claim.
@provides("judge.bounded")
def verifier_double(prompt: str, max_tokens: int) -> str !{{model.invoke, fs.write}}:
    fs.append("verifier-requests.jsonl", json.stringify({{"prompt": prompt, "cap": max_tokens}}) + "\n")
    return {body}
"#
    )
}

fn generation_router() -> String {
    let book = crate::json::try_to_json(&Value::str(BOOK)).unwrap();
    format!(
        r#"
# Explicit protocol test double, including the delegated generation route.
@provides("generate")
def generator_double(prompt: str, max_tokens: int) -> str !{{fs.write}}:
    fs.append("actual-generate-requests.jsonl", json.stringify({{"prompt": prompt, "cap": max_tokens}}) + "\n")
    if prompt.startswith("[sema:verifier]"):
        return "{{\"score\":0.99}}"
    return {book}
"#
    )
}

#[test]
fn non_hash_verifiers_complete_under_the_aggregate_envelope_and_charge_once() {
    for delegated in [false, true] {
        let source = bounded_checks_source()
            + &generation_router()
            + &judge_double("{\"score\":0.99}", delegated);
        let (root, mut interp) = non_hash_project(&source);
        let (callee, def, scope, value) = input(&interp, BOOK);
        let plan = CompletePlan::build(&interp, &scope, &def).unwrap().unwrap();
        assert_eq!(plan.model_calls(), 5); // generation + template/context/two postchecks
        let reserve = plan.reserved_tokens();
        interp.push_budget(
            BudgetSpec {
                tokens: Some(reserve),
                model_calls: Some(5),
                ..BudgetSpec::default()
            },
            "exact operation envelope".into(),
            None,
        );
        let output = interp
            .call_value(
                &interp.ctx("main"),
                &callee,
                vec![value.clone()],
                Vec::new(),
                def.span,
            )
            .unwrap();
        assert_eq!(
            crate::json::try_to_json(&output).unwrap(),
            crate::json::try_to_json(&value).unwrap()
        );
        let verifier_requests =
            fs::read_to_string(root.path().join("verifier-requests.jsonl")).unwrap();
        assert_eq!(verifier_requests.lines().count(), 4);
        let generation_requests =
            fs::read_to_string(root.path().join("actual-generate-requests.jsonl")).unwrap();
        assert_eq!(
            generation_requests.lines().count(),
            if delegated { 5 } else { 1 }
        );
        let mut actual_tokens = plan.prompt_tokens() + interp.count_tokens(BOOK);
        for line in verifier_requests.lines() {
            let Value::Dict(entry) = crate::json::parse(line).unwrap() else {
                panic!("request receipt");
            };
            let entry = entry.borrow();
            assert_eq!(entry.get("cap").unwrap().as_f64(), Some(16.0));
            let prompt = entry.get("prompt").unwrap().text();
            assert!(prompt.starts_with("[sema:verifier]"));
            assert!(prompt.contains("protocol-verifier-double"));
            actual_tokens += interp.count_tokens(&prompt) + interp.count_tokens("{\"score\":0.99}");
            if delegated {
                let matching = generation_requests
                    .lines()
                    .filter(|line| {
                        let Value::Dict(entry) = crate::json::parse(line).unwrap() else {
                            return false;
                        };
                        let entry = entry.borrow();
                        entry.get("prompt").unwrap().text() == prompt
                            && entry.get("cap").unwrap().as_f64() == Some(16.0)
                    })
                    .count();
                assert_eq!(
                    matching, 1,
                    "delegate must reuse exact admitted request/cap once"
                );
            }
        }
        let frame = interp.budget_stack.last().unwrap();
        assert_eq!(
            frame.spend.model_calls.get(),
            5,
            "no delegated double charge"
        );
        assert_eq!(frame.spend.tokens.get(), actual_tokens as u64);
        assert!(frame.spend.tokens.get() <= reserve);
        assert!(interp.complete_verifiers.is_none());
        assert!(interp.complete_verifier_turn.is_none());
    }
}

#[test]
fn all_verifier_reservations_participate_in_each_outer_budget_before_effects() {
    for token_shortage in [false, true] {
        let source = bounded_checks_source()
            + &generation_router()
            + &judge_double("{\"score\":0.99}", false);
        let (root, mut interp) = non_hash_project(&source);
        let (callee, def, scope, value) = input(&interp, BOOK);
        let plan = CompletePlan::build(&interp, &scope, &def).unwrap().unwrap();
        interp.push_budget(
            BudgetSpec {
                tokens: Some(plan.reserved_tokens() - u64::from(token_shortage)),
                model_calls: Some(if token_shortage { 5 } else { 4 }),
                ..BudgetSpec::default()
            },
            "outer reservation".into(),
            None,
        );
        assert_eq!(
            error_kind(interp.call_value(
                &interp.ctx("main"),
                &callee,
                vec![value],
                Vec::new(),
                def.span
            )),
            "ResourceAdmissionRejected"
        );
        assert!(!root.path().join("actual-generate-requests.jsonl").exists());
        assert!(!root.path().join("verifier-requests.jsonl").exists());
        assert_eq!(
            interp.budget_stack.last().unwrap().spend.model_calls.get(),
            0
        );
    }
}

#[test]
fn known_verifier_request_overflow_is_refused_before_context_or_provider_work() {
    let source = bounded_checks_source().replace("request_tokens=512", "request_tokens=1")
        + &generation_router()
        + &judge_double("{\"score\":0.99}", false);
    let (root, mut interp) = non_hash_project(&source);
    let (callee, def, _, value) = input(&interp, BOOK);
    assert_eq!(
        error_kind(interp.call_value(
            &interp.ctx("main"),
            &callee,
            vec![value],
            Vec::new(),
            def.span
        )),
        "ResourceAdmissionRejected"
    );
    assert!(!root.path().join("actual-generate-requests.jsonl").exists());
    assert!(!root.path().join("verifier-requests.jsonl").exists());
}

#[test]
fn verifier_malformed_or_over_cap_results_fail_without_generation_or_persistence() {
    for (response, expected) in [
        ("true".to_string(), "JudgeError"),
        ("{\"score\":2}".to_string(), "JudgeError"),
        ("{\"score\":true}".to_string(), "JudgeError"),
        ("{\"score\":0.99} trailing".to_string(), "JudgeError"),
        ("{\"score\":0.99,\"other\":0}".to_string(), "JudgeError"),
        (
            format!("{}{{\"score\":0.99}}", " ".repeat(100)),
            "VerifierEnvelopeExceeded",
        ),
    ] {
        let source =
            bounded_checks_source() + &generation_router() + &judge_double(&response, false);
        let (root, mut interp) = non_hash_project(&source);
        let (_, def, _, value) = input(&interp, BOOK);
        let writer = interp.ctx("main").env.get("persist").unwrap();
        interp.push_budget(BudgetSpec::default(), "meter".into(), None);
        assert_eq!(
            error_kind(interp.call_value(
                &interp.ctx("main"),
                &writer,
                vec![value],
                Vec::new(),
                def.span
            )),
            expected
        );
        assert_eq!(
            fs::read_to_string(root.path().join("verifier-requests.jsonl"))
                .unwrap()
                .lines()
                .count(),
            1
        );
        assert!(!root.path().join("actual-generate-requests.jsonl").exists());
        assert!(!root.path().join("draft.json").exists());
        assert_eq!(
            interp.budget_stack.last().unwrap().spend.model_calls.get(),
            1
        );
    }
}

#[test]
fn real_protocol_negative_scores_are_not_replaced_by_hash_verdicts() {
    let source =
        bounded_checks_source() + &generation_router() + &judge_double("{\"score\":0}", false);
    let (_root, mut interp) = non_hash_project(&source);
    let (callee, def, _, value) = input(&interp, BOOK);
    interp
        .call_value(
            &interp.ctx("main"),
            &callee,
            vec![value],
            Vec::new(),
            def.span,
        )
        .unwrap();
    assert_eq!(
        interp.contract_failures.len(),
        4,
        "all original soft checks remain negative"
    );
}

#[test]
fn delegated_verifier_cannot_change_bytes_cap_or_invoke_a_second_generation() {
    for body in [
        "return generate(prompt + \"extra\", max_tokens)",
        "return generate(prompt, max_tokens + 1)",
        "first = generate(prompt, max_tokens)\n    return generate(prompt, max_tokens)",
        "first = generate(prompt, max_tokens)\n    return \"{\\\"score\\\":1}\"",
        "return \"\".join(generate_batch([prompt], max_tokens))",
    ] {
        let adapter = format!("\n@provides(\"judge.bounded\")\ndef bad_adapter(prompt: str, max_tokens: int) -> str !{{model.invoke}}:\n    {body}\n");
        let source = bounded_checks_source() + &generation_router() + &adapter;
        let (root, mut interp) = non_hash_project(&source);
        let (callee, def, _, value) = input(&interp, BOOK);
        let result = interp.call_value(
            &interp.ctx("main"),
            &callee,
            vec![value],
            Vec::new(),
            def.span,
        );
        assert!(result.is_err(), "invalid adapter: {body}");
        let actual = fs::read_to_string(root.path().join("actual-generate-requests.jsonl"))
            .unwrap_or_default();
        assert!(
            actual.lines().count() <= 1,
            "no unreserved extra physical provider call"
        );
        assert!(interp.complete_verifier_turn.is_none());
    }
}

#[test]
fn deterministic_non_copy_fill_still_enforces_the_real_completion_boundary() {
    let source = r#"
struct Document:
    body: str
model editor = model("explicit-deterministic-engine", max_tokens=1)
simulate def fill(seed: str) -> Document !{model.invoke} by editor:
    sem "Fill the document"
    budget tokens=512
def main() -> None !{}:
    pass
"#;
    let (_root, mut interp) = project(source);
    let ctx = interp.ctx("main");
    let callee = ctx.env.get("fill").unwrap();
    interp.push_budget(BudgetSpec::default(), "meter".into(), None);
    assert_eq!(
        error_kind(interp.call_value(
            &ctx,
            &callee,
            vec![Value::str("seed")],
            Vec::new(),
            sema_core::span::Span::dummy()
        )),
        "ModelCompletionCapExceeded"
    );
    assert_eq!(
        interp.budget_stack.last().unwrap().spend.model_calls.get(),
        1
    );
}

#[cfg(feature = "real-model")]
#[test]
fn first_native_oversize_refusal_reads_only_tokenizer_without_loading_weights() {
    const TOKENIZER: &str = r#"{"version":"1.0","truncation":null,"padding":null,"added_tokens":[],"normalizer":null,"pre_tokenizer":{"type":"Whitespace"},"post_processor":null,"decoder":null,"model":{"type":"WordLevel","vocab":{"<unk>":0,"hello":1,"world":2},"unk_token":"<unk>"}}"#;
    let source = SOURCE
        .replace(
            "!{model.invoke, fs.write}",
            "!{model.invoke, model.load, fs.read, fs.write}",
        )
        .replace("budget tokens=4096", "budget tokens=0");
    let (root, mut interp) = project(&source);
    fs::write(
        root.path().join("model.gguf"),
        b"invalid weights: admission must not attempt parsing/inference",
    )
    .unwrap();
    fs::write(root.path().join("tokenizer.json"), TOKENIZER).unwrap();
    interp.config.deterministic = false;
    interp.config.legacy_model_paths = Some(("model.gguf".into(), "tokenizer.json".into()));
    for (key, value) in [("generate", "model.gguf"), ("tokenizer", "tokenizer.json")] {
        interp.config.models.insert(key.into(), value.into());
        interp
            .config
            .values
            .insert(format!("models.{key}"), value.into());
    }
    assert!(!interp.real.complete_model_is_loaded());
    let (callee, def, _, value) = input(&interp, BOOK);
    assert_eq!(
        error_kind(interp.call_value(
            &interp.ctx("main"),
            &callee,
            vec![value],
            Vec::new(),
            def.span
        )),
        "ResourceAdmissionRejected"
    );
    assert!(
        !interp.real.complete_model_is_loaded(),
        "actual backend state, not a synthetic call counter"
    );
    assert_eq!(interp.count_complete_tokens("hello world").unwrap(), 2);
    assert!(!root.path().join("provider-prompt.txt").exists());
    assert!(!root.path().join("draft.json").exists());
    #[cfg(not(feature = "no-journal"))]
    {
        interp.journal.finish("error").unwrap();
        let journals = fs::read_dir(root.path().join(".sema/runs"))
            .unwrap()
            .map(|entry| {
                fs::read_to_string(entry.unwrap().path().join("journal.jsonl")).unwrap_or_default()
            })
            .collect::<String>();
        let events = journals
            .lines()
            .map(|line| crate::json::parse(line).unwrap())
            .collect::<Vec<_>>();
        let actual_effect = |path: &str| {
            events.iter().any(|event| {
                let Value::Dict(fields) = event else {
                    return false;
                };
                let fields = fields.borrow();
                fields
                    .get("kind")
                    .is_some_and(|value| value.text() == "effect")
                    && fields.get("path").is_some_and(|value| value.text() == path)
                    && fields.get("fn").is_none() // not a declared-row authority record
            })
        };
        assert!(
            actual_effect("fs.read"),
            "actual authorized tokenizer access"
        );
        assert!(!actual_effect("model.load"));
        assert!(!actual_effect("model.invoke"));
        for forbidden in [
            "complete.generate",
            "complete.verifier",
            "context.transition",
            "\"kind\":\"template\"",
        ] {
            assert!(
                !journals.contains(forbidden),
                "refusal executed {forbidden}"
            );
        }
    }
}

#[test]
fn delegated_usage_is_settled_inside_delegate_local_budget_frames() {
    let adapter = r#"
@provides("judge.bounded")
def local_budget_verifier(prompt: str, max_tokens: int) -> str !{model.invoke, fs.write}:
    with budget(model_calls=1, tokens=528) as usage:
        response = generate(prompt, max_tokens)
        fs.append("delegate-calls.txt", str(usage.total_calls) + "\n")
        return response
"#;
    let source = bounded_checks_source() + &generation_router() + adapter;
    let (root, mut interp) = non_hash_project(&source);
    let (callee, def, _, value) = input(&interp, BOOK);
    interp.push_budget(BudgetSpec::default(), "outer".into(), None);
    interp
        .call_value(
            &interp.ctx("main"),
            &callee,
            vec![value],
            Vec::new(),
            def.span,
        )
        .unwrap();
    assert_eq!(
        fs::read_to_string(root.path().join("delegate-calls.txt")).unwrap(),
        "1\n1\n1\n1\n"
    );
    assert_eq!(
        interp.budget_stack.last().unwrap().spend.model_calls.get(),
        5
    );
}

#[test]
fn helper_defaults_cannot_hide_unreserved_generation_or_io() {
    for (default, row) in [
        ("generate(\"extra\", 1)", "model.invoke"),
        ("fs.read(\"secret.txt\")", "fs.read"),
    ] {
        let helper = format!(
            "\ndef harmless_body(extra: str = {default}) -> bool !{{{row}}}:\n    return true\n"
        );
        let source = SOURCE.replace(
            "    sem \"Return one complete Book\"",
            "    sem \"Return one complete Book\"\n    require harmless_body()",
        ) + &helper
            + &provider(BOOK);
        let (root, mut interp) = project(&source);
        let (callee, def, _, value) = input(&interp, BOOK);
        interp.push_budget(
            BudgetSpec {
                model_calls: Some(1),
                ..BudgetSpec::default()
            },
            "one call".into(),
            None,
        );
        assert_eq!(
            error_kind(interp.call_value(
                &interp.ctx("main"),
                &callee,
                vec![value],
                Vec::new(),
                def.span
            )),
            "RequestPlanningUnavailable"
        );
        assert!(!root.path().join("provider-prompt.txt").exists());
        assert_eq!(
            interp.budget_stack.last().unwrap().spend.model_calls.get(),
            0
        );
        assert_eq!(interp.budget_stack.last().unwrap().spend.tokens.get(), 0);
    }
}

#[test]
fn pure_helper_defaults_still_admit_and_return_the_complete_document() {
    let source = SOURCE.replace(
        "    sem \"Return one complete Book\"",
        "    sem \"Return one complete Book\"\n    require harmless_body()",
    )
        + "\ndef harmless_body(extra: str = \"pure\") -> bool !{}:\n    return len(extra) > 0\n"
        + &provider(BOOK);
    let (root, mut interp) = project(&source);
    let (callee, def, _, value) = input(&interp, BOOK);
    let result = interp
        .call_value(
            &interp.ctx("main"),
            &callee,
            vec![value.clone()],
            Vec::new(),
            def.span,
        )
        .unwrap();
    assert_eq!(
        crate::json::try_to_json(&result).unwrap(),
        crate::json::try_to_json(&value).unwrap()
    );
    assert_eq!(
        fs::read_to_string(root.path().join("provider-cap.txt")).unwrap(),
        "128"
    );
}

#[test]
fn assurance_admission_restores_authority_on_success_refusal_and_binding_error() {
    for mode in ["success", "refusal", "binding"] {
        let source = if mode == "refusal" {
            SOURCE.replace("budget tokens=4096", "budget tokens=0")
        } else {
            SOURCE.into()
        };
        let (_root, mut interp) = project(&source);
        let (_, def, _, value) = input(&interp, BOOK);
        interp.effect_stack.push(vec!["*".into()]);
        interp
            .effect_scope_stack
            .push(vec![("*".into(), Vec::new())]);
        interp.frame_taint.push(false);
        interp.active_container = Some("unentered-parent-container".into());
        interp.push_budget(BudgetSpec::default(), "parent".into(), None);
        let parent_budget = interp.budget_stack.last().unwrap().clone();
        let rows = interp.effect_stack.clone();
        let scopes = interp.effect_scope_stack.clone();
        let taints = interp.frame_taint.clone();
        let policies = interp.policies.len();
        let args = if mode == "binding" {
            Vec::new()
        } else {
            vec![value]
        };
        let result =
            crate::bounded_model_plan::signature_admitted(&mut interp, "main", &def, &args);
        match mode {
            "success" => assert!(result.unwrap()),
            "refusal" => assert!(!result.unwrap()),
            _ => assert_eq!(error_kind(result), "TypeError"),
        }
        assert_eq!(interp.effect_stack, rows);
        assert_eq!(interp.effect_scope_stack, scopes);
        assert_eq!(interp.frame_taint, taints);
        assert_eq!(interp.policies.len(), policies);
        assert_eq!(
            interp.active_container.as_deref(),
            Some("unentered-parent-container")
        );
        assert_eq!(interp.budget_stack.len(), 1);
        assert!(Rc::ptr_eq(&parent_budget, &interp.budget_stack[0]));
    }
}

#[test]
fn assurance_default_binding_obeys_callee_read_scope_for_functions_and_methods() {
    let source = SOURCE
        .replace(
            "simulate def edit(book: Book)",
            "simulate def edit(book: Book, secret: str = fs.read(\"secret.txt\"))",
        )
        .replace(
            "!{model.invoke, fs.write}",
            "!{model.invoke, fs.read(\"allowed.txt\")}",
        );
    for method in [false, true] {
        let (root, mut interp) = project(&source);
        fs::write(root.path().join("secret.txt"), "must not be read").unwrap();
        let (_, def, _, value) = input(&interp, BOOK);
        let result = if method {
            crate::bounded_model_plan::signature_method_admitted(
                &mut interp,
                "main",
                &def,
                &value,
                &[value.clone()],
            )
        } else {
            crate::bounded_model_plan::signature_admitted(&mut interp, "main", &def, &[value])
        };
        assert_eq!(error_kind(result), "Denied");
        assert!(interp.effect_stack.is_empty());
        assert!(interp.effect_scope_stack.is_empty());
        assert!(interp.policies.is_empty());
        assert!(interp.budget_stack.is_empty());
    }
}

#[test]
fn assurance_method_receiver_is_bound_inside_the_method_authority() {
    let source = SOURCE.replace("    invariant len(chapters) >= 1", r#"    invariant len(chapters) >= 1
    simulate def method_edit(self: Book, secret: str = fs.read("secret.txt")) -> Book !{model.invoke, fs.read("allowed.txt")} by editor:
        sem "Return the complete receiver"
        budget tokens=4096
        ensure result.title == self.title"#);
    let (root, mut interp) = project(&source);
    fs::write(
        root.path().join("secret.txt"),
        "not authorized for the method",
    )
    .unwrap();
    let (_, _, _, receiver) = input(&interp, BOOK);
    let def = interp
        .structs
        .get("Book")
        .unwrap()
        .decl
        .items
        .iter()
        .find_map(|statement| {
            if let sema_core::ast::StmtKind::Def(def) = &statement.kind {
                (def.name == "method_edit").then(|| (**def).clone())
            } else {
                None
            }
        })
        .unwrap();
    let result = crate::bounded_model_plan::signature_method_admitted(
        &mut interp,
        "main",
        &def,
        &receiver,
        &[],
    );
    assert_eq!(error_kind(result), "Denied");
    assert!(interp.effect_stack.is_empty());
    assert!(interp.effect_scope_stack.is_empty());
    assert!(interp.policies.is_empty());
    assert!(interp.budget_stack.is_empty());
}

#[cfg(feature = "real-model")]
const ADMISSION_TOKENIZER: &str = r#"{"version":"1.0","truncation":null,"padding":null,"added_tokens":[],"normalizer":null,"pre_tokenizer":{"type":"Whitespace"},"post_processor":null,"decoder":null,"model":{"type":"WordLevel","vocab":{"<unk>":0,"hello":1,"world":2},"unk_token":"<unk>"}}"#;

#[cfg(feature = "real-model")]
fn configure_admission_native(root: &std::path::Path, interp: &mut Interp, tokenizer: &str) {
    // Invalid weight bytes are deliberate: any attempt to load before rejection
    // produces a different error. These are not an actual-model qualification.
    fs::write(
        root.join("model.gguf"),
        b"invalid weights: never open before admission",
    )
    .unwrap();
    fs::write(root.join("tokenizer.json"), tokenizer).unwrap();
    interp.config.deterministic = false;
    interp.config.legacy_model_paths = Some(("model.gguf".into(), "tokenizer.json".into()));
    for (key, value) in [("generate", "model.gguf"), ("tokenizer", "tokenizer.json")] {
        interp.config.models.insert(key.into(), value.into());
        interp
            .config
            .values
            .insert(format!("models.{key}"), value.into());
    }
}

#[cfg(feature = "real-model")]
#[test]
fn assurance_native_preparation_obeys_module_decorator_and_effect_scope_denials() {
    for restriction in ["module", "decorator", "scope"] {
        let mut source = SOURCE.replace(
            "!{model.invoke, fs.write}",
            "!{model.invoke, model.load, fs.read, fs.write}",
        );
        let policy = "policy NoTokenizer:\n    forbid:\n        fs.read\n";
        match restriction {
            "module" => source = format!("{policy}\npolicy attach NoTokenizer\n{source}"),
            "decorator" => {
                source = format!(
                    "{policy}\n{}",
                    source.replace("simulate def edit", "@NoTokenizer\nsimulate def edit")
                )
            }
            _ => source = source.replace("fs.read,", "fs.read(\"model.gguf\"),"),
        }
        let (root, mut interp) = project(&source);
        configure_admission_native(root.path(), &mut interp, ADMISSION_TOKENIZER);
        // No tokenizer exists: an unauthorized read must report Denied, not I/O.
        fs::remove_file(root.path().join("tokenizer.json")).unwrap();
        let (_, def, _, value) = input(&interp, BOOK);
        for method in [false, true] {
            let result = if method {
                crate::bounded_model_plan::signature_method_admitted(
                    &mut interp,
                    "main",
                    &def,
                    &value,
                    &[value.clone()],
                )
            } else {
                crate::bounded_model_plan::signature_admitted(
                    &mut interp,
                    "main",
                    &def,
                    &[value.clone()],
                )
            };
            assert_eq!(error_kind(result), "Denied", "{restriction}");
            assert!(!interp.real.complete_model_is_loaded());
            assert!(interp.effect_stack.is_empty());
            assert!(interp.effect_scope_stack.is_empty());
            assert!(interp.policies.is_empty());
            assert!(interp.budget_stack.is_empty());
        }
    }
}

#[cfg(feature = "real-model")]
#[test]
fn cached_native_preparation_is_reauthorized_for_a_different_callee() {
    let source = SOURCE.replace("!{model.invoke, fs.write}", "!{model.invoke, model.load, fs.read, fs.write}")
        + "\nsimulate def restricted(book: Book) -> Book !{model.invoke, model.load, fs.read(\"model.gguf\")} by editor:\n    sem \"Return complete book\"\n    budget tokens=4096\n";
    let (root, mut interp) = project(&source);
    configure_admission_native(root.path(), &mut interp, ADMISSION_TOKENIZER);
    let (_, def, _, value) = input(&interp, BOOK);
    assert!(crate::bounded_model_plan::signature_admitted(
        &mut interp,
        "main",
        &def,
        &[value.clone()]
    )
    .unwrap());
    let Value::Fn(restricted) = interp.ctx("main").env.get("restricted").unwrap() else {
        panic!("function");
    };
    let result = crate::bounded_model_plan::signature_admitted(
        &mut interp,
        "main",
        &restricted.def,
        &[value],
    );
    assert_eq!(error_kind(result), "Denied");
    assert!(!interp.real.complete_model_is_loaded());
    assert!(interp.effect_stack.is_empty());
    assert!(interp.policies.is_empty());
    assert!(interp.budget_stack.is_empty());
}

#[cfg(feature = "real-model")]
#[test]
fn truncating_tokenizer_refuses_before_native_or_independent_provider_execution() {
    let tokenizer = ADMISSION_TOKENIZER.replace("\"truncation\":null", "\"truncation\":{\"direction\":\"Right\",\"max_length\":1,\"strategy\":\"LongestFirst\",\"stride\":0}");
    for independent_provider in [false, true] {
        let mut source = SOURCE.replace(
            "!{model.invoke, fs.write}",
            "!{model.invoke, model.load, fs.read, fs.write}",
        );
        if independent_provider {
            source += &provider(BOOK);
        }
        let (root, mut interp) = project(&source);
        configure_admission_native(root.path(), &mut interp, &tokenizer);
        let (callee, def, _, value) = input(&interp, BOOK);
        let result = interp.call_value(
            &interp.ctx("main"),
            &callee,
            vec![value],
            Vec::new(),
            def.span,
        );
        let Err(Flow::Error(error)) = result else {
            panic!("truncating tokenizer must be rejected");
        };
        assert!(
            error.message().contains("truncating tokenizers"),
            "{error:?}"
        );
        assert!(!interp.real.complete_model_is_loaded());
        assert!(!root.path().join("provider-prompt.txt").exists());
        assert!(!root.path().join("draft.json").exists());
    }
}

#[cfg(feature = "real-model")]
#[test]
fn native_context_uses_request_plus_own_output_cap_not_aggregate_budget() {
    let source = SOURCE.replace(
        "!{model.invoke, fs.write}",
        "!{model.invoke, model.load, fs.read, fs.write}",
    );
    let (root, mut interp) = project(&source);
    configure_admission_native(root.path(), &mut interp, ADMISSION_TOKENIZER);
    let (_, def, scope, _) = input(&interp, BOOK);
    interp.prepare_complete_backend(&scope, def.span).unwrap();
    // More than the native ceiling in aggregate is allowed: each turn must fit.
    interp.push_budget(
        BudgetSpec {
            tokens: Some(4096),
            ..BudgetSpec::default()
        },
        "aggregate".into(),
        None,
    );
    let plan = CompletePlan::build(&interp, &scope, &def).unwrap().unwrap();
    plan.admit(&interp, &def).unwrap();
    let ceiling = sema_model::MAX_LOCAL_CONTEXT_TOKENS as u64;
    assert!(interp
        .admit_complete_native_context(ceiling - 128, 128)
        .is_ok());
    assert_eq!(
        error_kind(interp.admit_complete_native_context(ceiling - 127, 128)),
        "ResourceAdmissionRejected"
    );
    assert_eq!(
        error_kind(interp.admit_complete_native_context(u64::MAX, 1)),
        "ResourceAdmissionRejected"
    );
    assert!(!interp.real.complete_model_is_loaded());
}

#[cfg(feature = "real-model")]
#[test]
fn impossible_native_request_refuses_before_context_model_load_and_provider_effects() {
    for oversized_prompt in [false, true] {
        let mut source = SOURCE
            .replace(
                "!{model.invoke, fs.write}",
                "!{model.invoke, model.load, fs.read, fs.write}",
            )
            .replace("budget tokens=4096", "budget tokens=16384");
        if !oversized_prompt {
            source = source.replace("max_tokens=128", "max_tokens=2048");
        }
        let (root, mut interp) = project(&source);
        configure_admission_native(root.path(), &mut interp, ADMISSION_TOKENIZER);
        let book = if oversized_prompt {
            BOOK.replace("café 雪", &"hello ".repeat(2100))
        } else {
            BOOK.into()
        };
        let (callee, def, _, value) = input(&interp, &book);
        interp.push_budget(BudgetSpec::default(), "meter".into(), None);
        assert_eq!(
            error_kind(interp.call_value(
                &interp.ctx("main"),
                &callee,
                vec![value],
                Vec::new(),
                def.span
            )),
            "ResourceAdmissionRejected"
        );
        assert!(!interp.real.complete_model_is_loaded());
        assert_eq!(
            interp.budget_stack.last().unwrap().spend.model_calls.get(),
            0
        );
        assert_eq!(interp.budget_stack.last().unwrap().spend.tokens.get(), 0);
        assert!(!root.path().join("provider-prompt.txt").exists());
        assert!(!root.path().join("draft.json").exists());
        #[cfg(not(feature = "no-journal"))]
        {
            interp.journal.finish("error").unwrap();
            let journals = fs::read_dir(root.path().join(".sema/runs"))
                .unwrap()
                .map(|entry| {
                    fs::read_to_string(entry.unwrap().path().join("journal.jsonl"))
                        .unwrap_or_default()
                })
                .collect::<String>();
            for forbidden in [
                "complete.generate",
                "complete.verifier",
                "context.transition",
                "\"kind\":\"template\"",
            ] {
                assert!(
                    !journals.contains(forbidden),
                    "refusal executed {forbidden}"
                );
            }
        }
    }
}

#[cfg(feature = "real-model")]
#[test]
fn independent_generation_provider_does_not_inherit_native_context_ceiling() {
    let source = SOURCE
        .replace(
            "!{model.invoke, fs.write}",
            "!{model.invoke, model.load, fs.read, fs.write}",
        )
        .replace("max_tokens=128", "max_tokens=4096")
        .replace("budget tokens=4096", "budget tokens=16384")
        + &provider(BOOK);
    let (root, mut interp) = project(&source);
    configure_admission_native(root.path(), &mut interp, ADMISSION_TOKENIZER);
    let (callee, def, _, value) = input(&interp, BOOK);
    let result = interp
        .call_value(
            &interp.ctx("main"),
            &callee,
            vec![value.clone()],
            Vec::new(),
            def.span,
        )
        .unwrap();
    assert_eq!(
        crate::json::try_to_json(&result).unwrap(),
        crate::json::try_to_json(&value).unwrap()
    );
    assert_eq!(
        fs::read_to_string(root.path().join("provider-cap.txt")).unwrap(),
        "4096"
    );
    assert!(!interp.real.complete_model_is_loaded());
}

#[cfg(feature = "real-model")]
#[test]
fn native_verifier_turns_are_admitted_before_context_or_adapter_execution() {
    for future_envelope in [false, true] {
        let mut source = bounded_checks_source()
            .replace(
                "!{model.invoke, fs.write}",
                "!{model.invoke, model.load, fs.read, fs.write}",
            )
            .replace("budget tokens=4096", "budget tokens=16384");
        source = if future_envelope {
            source.replace("request_tokens=512", "request_tokens=2048")
        } else {
            source.replace(
                "request_tokens=512, max_tokens=16",
                "request_tokens=512, max_tokens=2048",
            )
        };
        source += &judge_double("{\"score\":0.99}", true);
        let (root, mut interp) = project(&source);
        configure_admission_native(root.path(), &mut interp, ADMISSION_TOKENIZER);
        let (callee, def, _, value) = input(&interp, BOOK);
        interp.push_budget(BudgetSpec::default(), "meter".into(), None);
        assert_eq!(
            error_kind(interp.call_value(
                &interp.ctx("main"),
                &callee,
                vec![value],
                Vec::new(),
                def.span
            )),
            "ResourceAdmissionRejected"
        );
        assert!(!root.path().join("verifier-requests.jsonl").exists());
        assert!(!interp.real.complete_model_is_loaded());
        assert_eq!(
            interp.budget_stack.last().unwrap().spend.model_calls.get(),
            0
        );
        assert_eq!(interp.budget_stack.last().unwrap().spend.tokens.get(), 0);
        assert!(interp.complete_verifiers.is_none());
        assert!(interp.complete_verifier_turn.is_none());
    }
}

#[cfg(not(feature = "no-journal"))]
#[test]
fn settled_decisions_bind_actual_request_response_and_usage_not_recipe_echoes() {
    let source =
        bounded_checks_source() + &generation_router() + &judge_double("{\"score\":0.99}", true);
    let (root, mut interp) = non_hash_project(&source);
    let (callee, def, _, value) = input(&interp, BOOK);
    interp
        .call_value(
            &interp.ctx("main"),
            &callee,
            vec![value],
            Vec::new(),
            def.span,
        )
        .unwrap();
    interp.journal.finish("ok").unwrap();
    let actual = fs::read_to_string(root.path().join("actual-generate-requests.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    let journals = fs::read_dir(root.path().join(".sema/runs"))
        .unwrap()
        .map(|entry| {
            fs::read_to_string(entry.unwrap().path().join("journal.jsonl")).unwrap_or_default()
        })
        .collect::<String>();
    let events = journals
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|event| {
            event["decision"] == "complete.generate" || event["decision"] == "complete.verifier"
        })
        .collect::<Vec<_>>();
    assert_eq!(events.len(), 5);
    assert_eq!(
        events
            .iter()
            .filter(|event| event["decision"] == "complete.generate")
            .count(),
        1
    );
    for event in events {
        let verifier = event["decision"] == "complete.verifier";
        let response = if verifier { "{\"score\":0.99}" } else { BOOK };
        assert_eq!(event["outcome"], "returned");
        assert_eq!(event["model_calls"], "1");
        assert_eq!(event["tokenizer_identity"], "utf8-byte-ceil-four:v1");
        assert_eq!(
            event["response_sha256"],
            crate::observation::sha256_hex(response.as_bytes())
        );
        assert_eq!(
            event["completion_tokens"]
                .as_str()
                .unwrap()
                .parse::<i64>()
                .unwrap(),
            interp.count_tokens(response)
        );
        let matching = actual
            .iter()
            .filter(|request| {
                crate::observation::sha256_hex(request["prompt"].as_str().unwrap().as_bytes())
                    == event["request_sha256"]
            })
            .collect::<Vec<_>>();
        assert_eq!(matching.len(), 1);
        assert_eq!(
            event["prompt_tokens"]
                .as_str()
                .unwrap()
                .parse::<i64>()
                .unwrap(),
            interp.count_tokens(matching[0]["prompt"].as_str().unwrap())
        );
        assert_eq!(
            event["max_tokens"]
                .as_str()
                .unwrap()
                .parse::<i64>()
                .unwrap(),
            matching[0]["cap"].as_i64().unwrap()
        );
        assert!(event["backend_identity"]
            .as_str()
            .unwrap()
            .ends_with(".generator_double"));
        if verifier {
            assert_eq!(event["score"], "0.99");
            assert_eq!(event["verdict"], "true");
            assert_eq!(event["delegated"], "true");
        }
    }
}
