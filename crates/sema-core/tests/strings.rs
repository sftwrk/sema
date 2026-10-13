//! String literals: quote parity, the Python-oriented escape set, raw
//! prefixes (`r`/`rf`/`fr`), raw regex literals, and f-string interpolation
//! across raw and non-raw forms (LANGUAGE §5.13). Unknown escapes and
//! malformed hex escapes are loud errors, never silently kept.

use sema_core::ast::{DeclKind, ExprKind, FStringPart, Lit, StmtKind};
use sema_core::lexer::lex;
use sema_core::parser::parse;
use sema_core::token::Tok;

fn returned(source: &str) -> ExprKind {
    let module = parse(source).unwrap();
    let DeclKind::Def(function) = &module.decls[0].kind else {
        panic!("expected function declaration");
    };
    let StmtKind::Return(Some(value)) = &function.body[0].kind else {
        panic!("expected returned expression");
    };
    value.kind.clone()
}

fn returned_str(source: &str) -> String {
    match returned(source) {
        ExprKind::Lit(Lit::Str(s)) => s,
        other => panic!("expected string literal, got {other:?}"),
    }
}

fn ret(body: &str) -> String {
    format!("def f() -> str !{{}}:\n    return {body}\n")
}

fn lex_error(source: &str) -> String {
    match lex(source) {
        Err(error) => error.message,
        Ok(tokens) => panic!("expected lex error, got {tokens:?}"),
    }
}

#[test]
fn single_and_double_quotes_are_interchangeable() {
    assert_eq!(returned_str(&ret("'hi'")), "hi");
    assert_eq!(returned_str(&ret("\"hi\"")), "hi");
    // Each quote form holds the other quote unescaped.
    assert_eq!(returned_str(&ret("'say \"hi\"'")), "say \"hi\"");
    assert_eq!(returned_str(&ret("\"don't\"")), "don't");
    // And its own quote escaped.
    assert_eq!(returned_str(&ret("'don\\'t'")), "don't");
    assert_eq!(returned_str(&ret("\"say \\\"hi\\\"\"")), "say \"hi\"");
}

#[test]
fn python_escape_set_resolves() {
    assert_eq!(returned_str(&ret("\"\\x41\"")), "A");
    assert_eq!(returned_str(&ret("\"\\u00e9\"")), "\u{e9}");
    assert_eq!(returned_str(&ret("\"\\U0001F600\"")), "\u{1F600}");
    assert_eq!(
        returned_str(&ret("\"\\a\\b\\f\\v\\0\"")),
        "\x07\x08\x0C\x0B\0"
    );
    assert_eq!(returned_str(&ret("\"a\\n\\t\\r\\\\b\"")), "a\n\t\r\\b");
}

#[test]
fn escaped_newline_is_a_line_continuation() {
    assert_eq!(
        returned_str("def f() -> str !{}:\n    return \"a \\\nb\"\n"),
        "a b"
    );
}

#[test]
fn bad_escapes_are_loud_errors() {
    assert!(lex_error("x = \"\\q\"\n").contains("unknown escape sequence '\\q'"));
    assert!(lex_error("x = \"\\x4\"\n").contains("hex digits"));
    assert!(lex_error("x = \"\\uZZZZ\"\n").contains("hex digits"));
    // A UTF-16 surrogate is not a Unicode scalar value.
    assert!(lex_error("x = \"\\ud800\"\n").contains("invalid Unicode scalar"));
    assert!(lex_error("x = \"unterminated\n").contains("newline inside string"));
}

#[test]
fn raw_strings_keep_backslashes_verbatim() {
    assert_eq!(returned_str(&ret("r\"\\n\"")), "\\n");
    assert_eq!(returned_str(&ret("r'\\d+'")), "\\d+");
    // Python's raw rule: a backslash keeps the delimiter from terminating,
    // and both characters stay in the value.
    assert_eq!(returned_str(&ret("r\"a\\\"b\"")), "a\\\"b");
    // Which is also why a raw string cannot end in a lone backslash.
    assert!(lex_error("x = r\"\\\"\n").contains("newline inside string"));
}

#[test]
fn regex_literals_are_raw() {
    let tokens = lex("x = re\"^\\d+$\"\n").unwrap();
    assert!(tokens
        .iter()
        .any(|t| matches!(&t.tok, Tok::ReStr(s) if s == "^\\d+$")));
    // Single-quoted regex literals lex identically.
    let tokens = lex("x = re'^\\w{2,4}$'\n").unwrap();
    assert!(tokens
        .iter()
        .any(|t| matches!(&t.tok, Tok::ReStr(s) if s == "^\\w{2,4}$")));
}

#[test]
fn fstring_forms_split_interpolation() {
    // Non-raw: escapes resolve, `\{`/`\}` (Sema extension) and `{{`/`}}`
    // spell literal braces.
    let ExprKind::FString(parts) = returned(&ret("f\"v={x}\\n\"")) else {
        panic!("expected f-string");
    };
    assert!(matches!(&parts[0], FStringPart::Lit(s) if s == "v="));
    assert!(matches!(&parts[1], FStringPart::Expr { .. }));
    assert!(matches!(&parts[2], FStringPart::Lit(s) if s == "\n"));

    let ExprKind::FString(parts) = returned(&ret("f\"\\{x\\}\"")) else {
        panic!("expected f-string");
    };
    assert!(matches!(&parts[..], [FStringPart::Lit(s)] if s == "{x}"));

    // Raw form: backslashes stay literal, interpolation still applies, and
    // `{{`/`}}` remain the literal-brace spelling.
    let ExprKind::FString(parts) = returned(&ret("rf\"\\n{x}{{ok}}\"")) else {
        panic!("expected raw f-string");
    };
    assert!(matches!(&parts[0], FStringPart::Lit(s) if s == "\\n"));
    assert!(matches!(&parts[1], FStringPart::Expr { .. }));
    assert!(matches!(&parts[2], FStringPart::Lit(s) if s == "{ok}"));

    // `fr` is the same token as `rf`; single quotes work on both.
    let ExprKind::FString(parts) = returned(&ret("fr'\\t{x}'")) else {
        panic!("expected raw f-string");
    };
    assert!(matches!(&parts[0], FStringPart::Lit(s) if s == "\\t"));

    // Format specs survive on every form.
    let ExprKind::FString(parts) = returned(&ret("rf'{x:>8.2f}'")) else {
        panic!("expected raw f-string");
    };
    let FStringPart::Expr { format, .. } = &parts[0] else {
        panic!("expected interpolation");
    };
    assert_eq!(format.as_deref(), Some(">8.2f"));
}

#[test]
fn triple_quoted_bodies_stay_raw_in_both_quote_forms() {
    assert_eq!(
        returned_str("def f() -> str !{}:\n    return \"\"\"a\\nb\"\"\"\n"),
        "a\\nb"
    );
    assert_eq!(
        returned_str("def f() -> str !{}:\n    return '''a\\nb'''\n"),
        "a\\nb"
    );
}

#[test]
fn sql_templates_take_either_quote() {
    let ExprKind::SqlString(body) = returned(&ret("sql'select 1 where a = {b}'")) else {
        panic!("expected sql template");
    };
    assert_eq!(body, "select 1 where a = {b}");
}

#[test]
fn prefixes_are_lowercase_and_adjacent_only() {
    // Uppercase prefixes are a deliberate divergence from Python: they lex
    // as an identifier followed by a string (a later parse error), never a
    // half-tokenized prefix.
    let tokens = lex("x = R\"a\"\n").unwrap();
    assert!(tokens
        .iter()
        .any(|t| matches!(&t.tok, Tok::Ident(i) if i == "R")));
    // A space breaks prefix adjacency.
    let tokens = lex("x = r (1)\n").unwrap();
    assert!(tokens
        .iter()
        .any(|t| matches!(&t.tok, Tok::Ident(i) if i == "r")));
}

#[test]
fn interpolation_tokens_retain_exact_original_source_spans() {
    let source = concat!(
        "def render(value: int, obj: any) -> str !{}:\n",
        "    a = f\"😀\\n\\u03bb {{literal}} { value } {obj.value}\"\n",
        "    b = rf\"\\n{value}\"\n",
        "    c = f\"{f'{value}'}\"\n",
        "    d = f\"{[value][0:1]}\"\n",
        "    e = f\"{len('}') + value}\"\n",
        "    return f\"{\\u0076alue}\"\n",
    );
    let (module, tokens) = sema_core::parser::parse_with_tokens(source).unwrap();
    let selected: Vec<_> = tokens
        .iter()
        .filter(|t| matches!(&t.tok,Tok::Ident(name) if name=="value"))
        .map(|t| &source[t.span.start as usize..t.span.end as usize])
        .collect();
    assert!(
        selected
            .iter()
            .all(|text| *text == "value" || *text == "\\u0076alue"),
        "{selected:?}"
    );
    for needle in [
        " value }",
        "obj.value",
        "\\n{value}",
        "f'{value}'",
        "[value][",
        " + value}",
        "\\u0076alue",
    ] {
        let start = source.find(needle).unwrap();
        assert!(
            tokens
                .iter()
                .any(|t| matches!(&t.tok,Tok::Ident(name) if name=="value")
                    && t.span.start as usize >= start
                    && (t.span.start as usize) < start + needle.len()),
            "unmapped {needle}"
        );
    }
    let DeclKind::Def(function) = &module.decls[0].kind else {
        panic!("function");
    };
    let StmtKind::Return(Some(returned)) = &function.body.last().unwrap().kind else {
        panic!("return");
    };
    let ExprKind::FString(parts) = &returned.kind else {
        panic!("fstring");
    };
    let FStringPart::Expr { expr, .. } = &parts[0] else {
        panic!("interpolation");
    };
    assert_eq!(
        &source[expr.span.start as usize..expr.span.end as usize],
        "\\u0076alue"
    );
}

#[test]
fn interpolation_termination_uses_canonical_raw_and_triple_rules() {
    for body in ["f\"\"\"{'''a\\'''}\"\"\"", "f\"\"\"{r\"\\\\\"end\"}\"\"\""] {
        let source = ret(body);
        assert!(
            parse(&source).is_ok(),
            "valid canonical string termination rejected: {source:?}"
        );
    }
}

#[test]
fn interpolation_comments_do_not_open_quoted_state() {
    let source="def render(value: int) -> str !{}:\n    return f\"\"\"{value # don't change this\n    }\"\"\"\n";
    let (_, tokens) = sema_core::parser::parse_with_tokens(source)
        .expect("comment apostrophe is not a string delimiter");
    let start = source.find("value #").unwrap() as u32;
    assert!(tokens.iter().any(
        |token| matches!(&token.tok,Tok::Ident(name) if name=="value") && token.span.start == start
    ));
}
