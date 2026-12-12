//! Complete-result validation regressions. Generate providers are explicit
//! protocol test doubles; these tests are not real-model acceptance evidence.
use crate::errors::{Flow, RtError};
use crate::interp::{Ctx, Interp};
use crate::value::{Value, DEFAULT_VALUE_RENDER_LIMITS};
use sema_core::ast::FnDef;
use sema_core::span::Span;
use std::fs;
use std::rc::Rc;

const SOURCE: &str = r#"
struct Citation:
    title: str
    year: int where value >= 1400 and value <= 2200
struct Chapter:
    body: str
    citations: list[Citation]
struct Book:
    title: str
    chapters: list[Chapter]
    invariant len(title) > 0
    invariant len(chapters) >= 1
model editor = model("validation-test-double", max_tokens=1024)
simulate def edit(book: Book) -> Book !{model.invoke, fs.write} by editor:
    sem "Return one complete Book without dropping fields"
    budget tokens=4096
    ensure result.title == book.title

def persist(book: Book) -> Book !{model.invoke, fs.write}:
    result = edit(book)
    fs.write("draft.json", json.stringify(result))
    return result

def main() -> None !{}:
    pass
"#;
const BOOK: &str = r#"{"title":"Unicode π📚","chapters":[{"body":"café 雪","citations":[{"title":"First α","year":2000},{"title":"Second β","year":2025}]},{"body":"Final chapter","citations":[]}]}"#;
const EMPTY: &str = r#"{"title":"Unicode π📚","chapters":[]}"#;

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

fn function(interp: &Interp) -> Rc<FnDef> {
    let Value::Fn(function) = interp.ctx("main").env.get("edit").unwrap() else {
        panic!("simulate function")
    };
    function.def.clone()
}

fn decode(interp: &Interp, text: &str) -> Value {
    let def = function(interp);
    interp
        .coerce_to_type(crate::json::parse(text).unwrap(), def.ret.as_ref().unwrap())
        .unwrap()
}

fn error<T>(result: Result<T, Flow>) -> RtError {
    match result {
        Err(Flow::Error(error)) => error,
        Err(other) => panic!("unexpected control flow: {other:?}"),
        Ok(_) => panic!("expected denial"),
    }
}

fn provider(response: &str) -> String {
    let literal = crate::json::try_to_json(&Value::str(response)).unwrap();
    format!("\n# Protocol test double, not actual inference.\n@provides(\"generate\")\ndef generate_double(prompt: str, max_tokens: int) -> str !{{fs.write}}:\n    fs.write(\"provider-called.txt\", \"called\")\n    return {literal}\n")
}

/// The fixture's `persist` function value; panics when the project lacks it.
fn persist_callee(ctx: &Ctx) -> Value {
    ctx.env.get("persist").unwrap()
}

fn persist(interp: &mut Interp, book: Value) -> Result<Value, Flow> {
    let ctx = interp.ctx("main");
    let callee = persist_callee(&ctx);
    let span = function(interp).span;
    interp.call_value(&ctx, &callee, vec![book], Vec::new(), span)
}

#[test]
fn shape_admission_does_not_validate_book_invariants_or_nested_where_clauses() {
    for text in [EMPTY.to_string(), BOOK.replace("2025", "2300")] {
        let (_, mut interp) = project(SOURCE);
        let value = decode(&interp, &text);
        let before = crate::json::try_to_json(&value).unwrap();
        let ctx = interp.ctx("main");
        assert_eq!(
            error(interp.validate_complete_value(&ctx, &value, Span::dummy())).kind(),
            "ContractViolation"
        );
        assert_eq!(crate::json::try_to_json(&value).unwrap(), before);
    }
}

#[test]
fn empty_chapters_and_nested_invalid_year_never_reach_persistence() {
    for response in [EMPTY.to_string(), BOOK.replace("2025", "2300")] {
        // A chapters ensure could repair the first invalid output into valid
        // data. Pre-repair validation must still reject the provider's result.
        let source = SOURCE.replace(
            "ensure result.title == book.title",
            "ensure result.chapters == book.chapters",
        );
        let (root, mut interp) = project(&(source + &provider(&response)));
        let input = decode(&interp, BOOK);
        let before = crate::json::try_to_json(&input).unwrap();
        assert_eq!(
            error(persist(&mut interp, input.clone())).kind(),
            "ContractViolation"
        );
        assert!(root.path().join("provider-called.txt").exists());
        assert!(!root.path().join("draft.json").exists());
        assert_eq!(crate::json::try_to_json(&input).unwrap(), before);
    }
}

#[test]
fn complete_valid_output_retains_every_nested_field_and_persists() {
    let (root, mut interp) = project(&(SOURCE.to_string() + &provider(BOOK)));
    let input = decode(&interp, BOOK);
    let before = crate::json::try_to_json(&input).unwrap();
    let returned = persist(&mut interp, input.clone()).unwrap();
    assert_eq!(crate::json::try_to_json(&returned).unwrap(), before);
    assert_eq!(crate::json::try_to_json(&input).unwrap(), before);
    assert_eq!(
        fs::read_to_string(root.path().join("draft.json")).unwrap(),
        before
    );
}

#[test]
fn ensure_repair_cannot_publish_a_new_invariant_violation() {
    // Provider output is valid. The existing equality repair empties chapters
    // to satisfy the function ensure, violating the return type's invariant.
    let source = SOURCE.replace(
        "ensure result.title == book.title",
        "ensure result.chapters == []",
    );
    let (root, mut interp) = project(&(source + &provider(BOOK)));
    let input = decode(&interp, BOOK);
    let before = crate::json::try_to_json(&input).unwrap();
    assert_eq!(
        error(persist(&mut interp, input.clone())).kind(),
        "ContractViolation"
    );
    assert!(root.path().join("provider-called.txt").exists());
    assert!(!root.path().join("draft.json").exists());
    assert_eq!(crate::json::try_to_json(&input).unwrap(), before);
}

#[test]
fn nested_dict_tuple_and_enum_payloads_preserve_refinement_provenance() {
    let (_, mut interp) = project(SOURCE);
    let book = decode(&interp, &BOOK.replace("2025", "2300"));
    let mut values = crate::dict::DictVal::new();
    values
        .try_insert(Value::str("payload"), Value::tuple(vec![Value::some(book)]))
        .unwrap();
    let nested = Value::Dict(Rc::new(std::cell::RefCell::new(values)));
    let ctx = interp.ctx("main");
    let span = function(&interp).span;
    let error = error(interp.validate_complete_value(&ctx, &nested, span));
    assert_eq!(error.kind(), "ContractViolation");
    let payload = error.value;
    let Value::Error(payload) = payload else {
        panic!("typed error")
    };
    let field = |name: &str| {
        payload
            .fields
            .iter()
            .find(|(key, _)| key == name)
            .unwrap()
            .1
            .clone()
    };
    assert!(field("field_path").eq_val(&Value::str("Citation.year")));
    assert!(field("raw_value").eq_val(&Value::Int(2300)));
    assert!(field("normalized_value").eq_val(&Value::Int(2300)));
    assert!(field("blame").eq_val(&Value::str("model")));
    assert!(field("source_span").eq_val(&Value::tuple(vec![
        Value::Int(span.start as i64),
        Value::Int(span.end as i64)
    ])));
}

#[test]
fn validation_never_fills_defaults_or_discards_extra_fields() {
    for missing in [true, false] {
        let (_, mut interp) = project(SOURCE);
        let value = decode(&interp, BOOK);
        let Value::Struct(book) = &value else {
            unreachable!()
        };
        if missing {
            book.fields.borrow_mut().remove("chapters");
        } else {
            book.fields
                .borrow_mut()
                .insert("unexpected".into(), Value::str("retain me"));
        }
        let before = crate::json::try_to_json(&value).unwrap();
        let ctx = interp.ctx("main");
        assert_eq!(
            error(interp.validate_complete_value(&ctx, &value, Span::dummy())).kind(),
            "TypeError"
        );
        assert_eq!(crate::json::try_to_json(&value).unwrap(), before);
    }
}

#[test]
fn validation_rejects_cycles_depth_and_excess_work_but_accepts_shared_dags() {
    let (_, mut interp) = project(SOURCE);
    let ctx = interp.ctx("main");
    let cyclic = Value::list(Vec::new());
    let Value::List(items) = &cyclic else {
        unreachable!()
    };
    items.borrow_mut().push(cyclic.clone());
    assert_eq!(
        error(interp.validate_complete_value(&ctx, &cyclic, Span::dummy())).kind(),
        "ValueEncodingError"
    );
    items.borrow_mut().clear();
    let mut deep = Value::None;
    for _ in 0..=DEFAULT_VALUE_RENDER_LIMITS.depth {
        deep = Value::tuple(vec![deep]);
    }
    assert_eq!(
        error(interp.validate_complete_value(&ctx, &deep, Span::dummy())).kind(),
        "ResourceLimit"
    );
    let wide = Value::list(vec![Value::None; DEFAULT_VALUE_RENDER_LIMITS.nodes]);
    assert_eq!(
        error(interp.validate_complete_value(&ctx, &wide, Span::dummy())).kind(),
        "ResourceLimit"
    );
    let shared = decode(&interp, BOOK);
    let dag = Value::list(vec![shared.clone(), shared]);
    interp
        .validate_complete_value(&ctx, &dag, Span::dummy())
        .unwrap();
}

#[test]
fn check_clauses_run_and_keep_existing_soft_failure_semantics() {
    let source = SOURCE.replace(
        "invariant len(chapters) >= 1",
        "invariant len(chapters) >= 1\n    check false",
    );
    let (_, mut interp) = project(&source);
    let value = decode(&interp, BOOK);
    let ctx = interp.ctx("main");
    let before = interp.contract_failures.len();
    interp
        .validate_complete_value(&ctx, &value, Span::dummy())
        .unwrap();
    assert_eq!(interp.contract_failures.len(), before + 1);
}

#[test]
fn repaired_raw_dictionary_is_decoded_before_invariant_validation() {
    let source = SOURCE.replace(
        "ensure result.title == book.title",
        "ensure result == {\"title\": book.title, \"chapters\": []}",
    );
    let (root, mut interp) = project(&(source + &provider(BOOK)));
    let input = decode(&interp, BOOK);
    assert_eq!(
        error(persist(&mut interp, input)).kind(),
        "ContractViolation"
    );
    assert!(root.path().join("provider-called.txt").exists());
    assert!(!root.path().join("draft.json").exists());
}

#[test]
fn conjunctive_repair_cannot_alias_and_mutate_the_input_book() {
    let source = SOURCE.replace(
        "ensure result.title == book.title",
        "ensure result == book and len(result.chapters) >= 3",
    );
    let (root, mut interp) = project(&(source + &provider(BOOK)));
    let input = decode(&interp, BOOK);
    let before = crate::json::try_to_json(&input).unwrap();
    assert!(persist(&mut interp, input.clone()).is_err());
    assert!(root.path().join("provider-called.txt").exists());
    assert!(!root.path().join("draft.json").exists());
    assert_eq!(crate::json::try_to_json(&input).unwrap(), before);
}
