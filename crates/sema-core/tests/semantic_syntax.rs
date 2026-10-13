//! Parse-level coverage for the §5.30 semantic sigil and §5.29 ergonomics.

use sema_core::ast::DeclKind;
use sema_core::parser::parse;

fn ok(src: &str) {
    if let Err(e) = parse(src) {
        panic!("failed to parse:\n{src}\n  error: {}", e.message);
    }
}

#[test]
fn semantic_subscript_and_ordering() {
    ok("def f(xs: list[int]) -> int !{model.invoke}:\n    return xs ~[\"the biggest\"]\n");
    ok("def g(a: int, b: int) -> bool !{model.invoke}:\n    return a ~< b\n");
    ok("def h(a: int, b: int) -> bool !{model.invoke}:\n    return a ~> b or a ~= b\n");
}

#[test]
fn full_semantic_operator_family() {
    ok("def f(a: str, b: str) -> str !{model.invoke}:\n    return a ~+ b\n");
    ok("def g(a: str, b: str) -> str !{model.invoke}:\n    return a ~- b\n");
    ok("def h(a: str, xs: list[str]) -> bool !{model.invoke}:\n    return a ~in xs\n");
    ok("def i(a: int, b: int) -> bool !{model.invoke}:\n    return (a ~<= b) or (a ~>= b) or (a ~!= b)\n");
    ok("def j(a: bool, b: bool) -> bool !{model.invoke}:\n    return (a ~and b) or (a ~or b) or (a ~xor b) or (~not a)\n");
}

#[test]
fn logic_hygiene_strict_bitwise_semantic() {
    // strict xor + bitwise NOT (`bitnot`, since `~` is the semantic sigil).
    ok("def f(a: bool, b: bool) -> bool !{}:\n    return a xor b\n");
    ok("def g(x: int) -> int !{}:\n    return bitnot x\n");
    ok("def h(x: int) -> int !{}:\n    return (x & 3) | (x ^ 1)\n");
}

#[test]
fn templates_declare_parameters_and_prompt_result_type() {
    ok("template brief(name: str) -> Prompt[str]:\n    role user:\n        text f\"Summarize {name}\"\n");
    ok("template stable() -> Prompt[str]:\n    role system:\n        text \"fixed\"\n");
    for source in [
        "template brief(name: str):\n    role user:\n        text name\n",
        "template brief:\n    role user:\n        text \"x\"\n",
    ] {
        let error = parse(source).expect_err("an untyped template head must not parse");
        assert!(
            error.message.contains("template declares its"),
            "{}",
            error.message
        );
    }
}

#[test]
fn coercion_protocol_methods() {
    ok(concat!(
        "struct Image:\n",
        "    caption: str\n",
        "    def embed(self) -> Embedding !{model.embed}:\n",
        "        return caption.embedding\n",
    ));
}

#[test]
fn strict_index_still_parses() {
    // The strict subscript must remain unaffected by the semantic one.
    ok("def f(xs: list[int]) -> int !{}:\n    return xs[0]\n");
}

#[test]
fn with_pipeline_block() {
    ok(concat!(
        "def run(doc: str) -> str !{model.invoke}:\n",
        "    with pipeline(pre=[transcribe], post=[strip]):\n",
        "        return semantic.query(doc, \"what is this\")\n",
    ));
}

#[test]
fn ergonomics_parse() {
    ok("def total(*nums) -> int !{}:\n    return 0\n");
    ok("def opts(**kw) -> int !{}:\n    return 0\n");
    ok("def id[T](x: T) -> T !{}:\n    return x\n");
    ok("def use() -> None !{}:\n    f = lambda x, y: x + y\n    xs = [1, ...rest, 9]\n");
    ok("def use(xs: list[int]) -> any !{}:\n    return total(...xs, 9)\n");
}

#[test]
fn native_agent_and_circuit_declarations() {
    let module = parse(concat!(
        "agent researcher(brief: str) -> str by models.researcher:\n",
        "    sem \"Collect attributable evidence\"\n",
        "    use tools [search, fetch]\n",
        "    budget model_calls=12, tokens=16_000\n",
        "    ensure len(result) >= 1\n",
        "circuit publish(goal: str) -> str !{agent.spawn, model.invoke}:\n",
        "    budget agent_calls=4, spawn_depth=2, model_calls=16\n",
        "    task = spawn researcher(goal)\n",
        "    return task.join()?\n",
    ))
    .expect("agentic declarations parse");
    assert!(matches!(module.decls[0].kind, DeclKind::Agent(_)));
    assert!(matches!(module.decls[1].kind, DeclKind::Circuit(_)));
}

#[test]
fn agent_and_circuit_remain_soft_identifiers() {
    ok("agent = 1\ncircuit = agent + 1\n");
}

#[test]
fn native_and_ported_remain_soft_identifiers() {
    ok("native = 1\nported = 2\ntotal = native + ported\n");
}

#[test]
fn typed_enum_payloads_preserve_parameters() {
    let module =
        parse("enum Tree[T]:\n    Leaf(value: T)\n    Node(left: Tree[T], right: Tree[T])\n")
            .expect("typed enum payloads parse");
    let DeclKind::Enum(tree) = &module.decls[0].kind else {
        panic!("expected enum declaration");
    };
    assert_eq!(tree.variants[0].params.len(), 1);
    assert_eq!(tree.variants[1].params.len(), 2);
    assert!(tree
        .variants
        .iter()
        .flat_map(|variant| &variant.params)
        .all(|param| param.ty.is_some()));
}

#[test]
fn parallel_comprehension_replaces_par_without_reserving_it() {
    ok("def fan(xs: list[int]) -> list[int] !{}:\n    return parallel [x + 1 for x in xs]\n");
    ok("def f() -> int !{}:\n    par = 1\n    return par\n");
}
