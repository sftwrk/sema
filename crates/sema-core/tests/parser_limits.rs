use sema_core::parser;

fn assert_bounded(source: String) {
    let error = parser::parse(&source).expect_err("adversarial nesting should be rejected");
    assert!(
        error.message.contains("parse nesting exceeds"),
        "unexpected error: {}",
        error.message
    );
}

#[test]
fn deeply_nested_expressions_and_types_fail_without_stack_overflow() {
    assert_bounded(format!(
        "def main() -> int:\n    return {}1\n",
        "-".repeat(300)
    ));
    assert_bounded(format!(
        "def main(value: {}) -> int:\n    return 1\n",
        format!("list[{}]", "list[".repeat(300)) + &"]".repeat(300)
    ));
}

#[test]
fn right_associative_power_chains_are_bounded() {
    assert_bounded(format!(
        "def main() -> int:\n    return {}\n",
        std::iter::repeat("2")
            .take(300)
            .collect::<Vec<_>>()
            .join(" ** ")
    ));
    assert_bounded(format!(
        "equation deep():\n    {}\n",
        std::iter::repeat("2")
            .take(300)
            .collect::<Vec<_>>()
            .join(" ^ ")
    ));
}
