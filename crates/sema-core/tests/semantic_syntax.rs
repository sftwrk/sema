//! Parse-level coverage for the §5.30 semantic sigil and §5.29 ergonomics.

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
}
