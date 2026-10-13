use sema_core::{lexer::lex, parser::parse, span::Span};
use sema_runtime::lint::{
    apply_safe_fixes, lint_module, lint_module_with_facts, rules, BindingKind, BindingUseFact,
    DocumentationProfile, LintDiagnostic, LintEdit, LintFix, LintOptions, LintPreset, LintSeverity,
    RulePhase,
};

fn analyze(source: &str, options: &LintOptions) -> Vec<LintDiagnostic> {
    let module = parse(source)
        .unwrap_or_else(|error| panic!("real parser rejected test source: {error:?}\n{source}"));
    lint_module(source, &module, options)
}
fn only(codes: &[&str]) -> LintOptions {
    LintOptions {
        select: Some(codes.iter().map(|code| (*code).to_owned()).collect()),
        ..LintOptions::default()
    }
}
fn strict(codes: &[&str]) -> LintOptions {
    LintOptions {
        documentation_profile: DocumentationProfile::Strict,
        ..only(codes)
    }
}
fn count(items: &[LintDiagnostic], code: &str) -> usize {
    items.iter().filter(|item| item.code == code).count()
}

#[test]
fn standard_profile_does_not_force_boilerplate_on_trivial_code() {
    assert!(analyze(
        "pub def identity(x):\n    return x\n",
        &only(&["DOC001", "DOC002", "DOC003"])
    )
    .is_empty());
    assert!(analyze("answer = 42\n", &only(&["DOC001"])).is_empty());
    assert!(analyze("", &strict(&["DOC001"])).is_empty());
}

#[test]
fn strict_profile_requires_public_docs_and_module_header() {
    let items = analyze(
        "pub def identity(x):\n    return x\n",
        &strict(&["DOC001", "DOC002"]),
    );
    assert_eq!(count(&items, "DOC001"), 1);
    assert_eq!(count(&items, "DOC002"), 1);
}

#[test]
fn standard_profile_documents_nontrivial_public_functions() {
    let source = "pub def choose(x):\n    if x:\n        return 1\n    return 2\n";
    assert_eq!(count(&analyze(source, &only(&["DOC002"])), "DOC002"), 1);
    assert!(analyze(&source.replace("pub def", "def"), &only(&["DOC002"])).is_empty());
}

#[test]
fn initial_sem_docstring_and_header_comments_are_module_docs() {
    for header in [
        "sem \"Responsible for choosing values\"\n",
        "\"\"\"Responsible for choosing values\"\"\"\n",
        "# Responsible for choosing values\n",
        "#!/usr/bin/env sema\n# Responsible for choosing values\n",
    ] {
        assert!(
            analyze(
                &format!("{header}def f():\n    pass\n"),
                &strict(&["DOC001"])
            )
            .is_empty(),
            "{header}"
        );
    }
}

#[test]
fn shebang_tool_directives_empty_and_late_strings_are_not_headers() {
    for source in [
        "#!/usr/bin/env sema\ndef f():\n    pass\n",
        "# fmt: skip this entire file\ndef f():\n    pass\n",
        "# type: ignore all diagnostics\ndef f():\n    pass\n",
        "\"x\"\ndef f():\n    pass\n",
        "answer = 1\n\"Late documentation is a value\"\n",
    ] {
        assert_eq!(
            count(&analyze(source, &strict(&["DOC001"])), "DOC001"),
            1,
            "{source}"
        );
    }
}

#[test]
fn function_sem_and_signature_docstrings_count_without_extra_boilerplate() {
    for body in [
        "    sem \"Return the unchanged value\"\n    return x\n",
        "    \"Return the unchanged value\"\n    return x\n",
        "    require x != None\n    sem \"Return a present value\"\n    return x\n",
    ] {
        assert!(analyze(&format!("pub def f(x):\n{body}"), &strict(&["DOC002"])).is_empty());
    }
}

#[test]
fn ordinary_strings_and_targeted_sem_descriptors_are_not_callable_docs() {
    for body in [
        "    y = x\n    \"Unrelated trailing text\"\n    return y\n",
        "    sem x = \"Describe only the parameter\"\n    return x\n",
        "    \"\"\n    return x\n",
    ] {
        assert_eq!(
            count(
                &analyze(&format!("pub def f(x):\n{body}"), &strict(&["DOC002"])),
                "DOC002"
            ),
            1
        );
    }
}

#[test]
fn complex_private_function_requires_docs_and_real_comment_presence() {
    let options = LintOptions {
        max_complexity: 1,
        ..only(&["DOC002", "DOC003"])
    };
    let source = "def f(x):\n    if x:\n        return 1\n    return 2\n";
    let items = analyze(source, &options);
    assert_eq!(count(&items, "DOC002"), 1);
    assert_eq!(count(&items, "DOC003"), 1);
    let documented = "def f(x):\n    sem \"Choose based on the input\"\n    # Preserve the caller fallback behavior.\n    if x:\n        return 1\n    return 2\n";
    assert!(analyze(documented, &options).is_empty());
}

#[test]
fn leading_body_comment_counts_but_empty_comment_and_literal_hash_do_not() {
    let options = LintOptions {
        max_complexity: 1,
        ..only(&["DOC003"])
    };
    let positive = "def f(x):\n    # Preserve the caller fallback behavior.\n    if x:\n        return 1\n    return 2\n";
    assert!(analyze(positive, &options).is_empty());
    for comment in [
        "    #\n",
        "    # x\n",
        "    note = \"# Preserve the caller fallback behavior\"\n",
        "    note = r\"# Preserve the caller fallback behavior\"\n",
        "    # fmt: preserve the caller fallback\n",
    ] {
        let source = format!("def f(x):\n{comment}    if x:\n        return 1\n    return 2\n");
        assert_eq!(count(&analyze(&source, &options), "DOC003"), 1, "{comment}");
    }
}

#[test]
fn complexity_counts_real_control_flow_and_short_circuits() {
    let source = "def f(x, y, values):\n    if x and y:\n        return 1\n    elif x or y:\n        return 2\n    for value in values:\n        while value:\n            break\n    return 3 if x else 4\n";
    let options = LintOptions {
        max_complexity: 7,
        ..only(&["CPL001"])
    };
    let items = analyze(source, &options);
    assert_eq!(items.len(), 1);
    assert!(
        items[0].message.contains("complexity 8 (maximum 7)"),
        "{:?}",
        items[0]
    );
}

#[test]
fn match_guards_comprehensions_and_exception_handlers_are_decisions() {
    let source = "def f(x, xs):\n    expect value = work():\n        pass\n    except Failure:\n        pass\n    match x:\n        case \"ready\" if x:\n            pass\n        case _:\n            pass\n    return [v for v in xs if v]\n";
    let items = analyze(
        source,
        &LintOptions {
            max_complexity: 5,
            ..only(&["CPL001"])
        },
    );
    assert_eq!(items.len(), 1);
    assert!(items[0].message.contains("complexity 6"), "{:?}", items[0]);
}

#[test]
fn nested_functions_are_measured_independently() {
    let source = "def outer(x):\n    def inner(y):\n        if y:\n            return 1\n        if y:\n            return 2\n        return 0\n    return inner(x)\n";
    let items = analyze(
        source,
        &LintOptions {
            max_complexity: 2,
            max_function_lines: 3,
            ..only(&["CPL001", "CPL002"])
        },
    );
    assert_eq!(count(&items, "CPL001"), 1);
    assert_eq!(count(&items, "CPL002"), 1);
    assert!(
        items.iter().all(|item| item.message.contains("'inner'")),
        "{items:?}"
    );
}

#[test]
fn nested_comments_do_not_document_complex_parent() {
    let source = "def outer(x):\n    def inner(y):\n        # Explain only the nested operation.\n        return y\n    if x:\n        return inner(x)\n    return 0\n";
    let items = analyze(
        source,
        &LintOptions {
            max_complexity: 1,
            ..only(&["DOC003"])
        },
    );
    assert_eq!(items.len(), 1);
    assert!(items[0].message.contains("'outer'"));
}

#[test]
fn nested_function_loop_reconstruction_does_not_inherit_outer_loop() {
    let source = "def f(xs):\n    for x in xs:\n        def g(ys):\n            ys = ys + [x]\n            return ys\n        g(xs)\n";
    assert!(analyze(source, &only(&["PERF001"])).is_empty());
}

#[test]
fn function_lines_exclude_comments_and_multiline_literal_interiors() {
    let source = "def f():\n    # Header explaining this operation.\n    message = \"\"\"if fake:\n        for fake in text:\n            this is data\n            not program lines\n    \"\"\"\n    return message\n";
    assert!(analyze(
        source,
        &LintOptions {
            max_function_lines: 3,
            max_complexity: 1,
            ..only(&["CPL001", "CPL002"])
        }
    )
    .is_empty());
    let items = analyze(
        source,
        &LintOptions {
            max_function_lines: 2,
            ..only(&["CPL002"])
        },
    );
    assert!(items[0].message.contains("3 code lines"), "{items:?}");
}

#[test]
fn parameters_have_measured_evidence_and_equal_threshold_is_allowed() {
    let source = "def f(a, b, c):\n    pass\n";
    assert!(analyze(
        source,
        &LintOptions {
            max_parameters: 3,
            ..only(&["CPL003"])
        }
    )
    .is_empty());
    let items = analyze(
        source,
        &LintOptions {
            max_parameters: 2,
            ..only(&["CPL003"])
        },
    );
    assert!(items[0].message.contains("3 parameters (maximum 2)"));
}

#[test]
fn repeated_comparison_discriminants_are_advice_without_rewrites() {
    let source = "def f(x, y):\n    if x == \"ready\":\n        pass\n    if \"ready\" != y:\n        pass\n    return x == \"ready\"\n";
    let items = analyze(source, &only(&["DES001"]));
    assert_eq!(items.len(), 1);
    assert!(items[0].message.contains("recurs 3 times"));
    assert_eq!(items[0].severity, LintSeverity::Advice);
    assert!(items[0].fix.is_none());
    assert_eq!(
        &source[items[0].span.start as usize..items[0].span.end as usize],
        "\"ready\""
    );
}

#[test]
fn repeated_match_patterns_are_counted_with_comparisons() {
    let source = "def f(x):\n    match x:\n        case \"ready\":\n            pass\n        case \"ready\":\n            pass\n    return x == \"ready\"\n";
    assert_eq!(analyze(source, &only(&["DES001"])).len(), 1);
}

#[test]
fn dictionary_keys_messages_comments_and_literal_comparisons_are_not_discriminants() {
    let source = "def f():\n    values = {\"ready\": 1, \"ready\": 2, \"ready\": 3}\n    print(\"ready\", \"ready\", \"ready\")\n    # x == ready x == ready x == ready\n    return \"ready\" == \"ready\"\n";
    assert!(analyze(source, &only(&["DES001"])).is_empty());
}

#[test]
fn observer_broadcast_has_narrow_structural_evidence() {
    let source =
        "def notify(observers, event):\n    for callback in observers:\n        callback(event)\n";
    let items = analyze(source, &only(&["DES002"]));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].severity, LintSeverity::Advice);
    assert!(items[0].help.as_ref().unwrap().contains("emit"));
    assert!(items[0].fix.is_none());
    let attribute = "def notify(self, event):\n    for callback in self.event_listeners:\n        callback(event)\n";
    assert_eq!(analyze(attribute, &only(&["DES002"])).len(), 1);
}

#[test]
fn ordinary_iteration_and_callback_result_consumption_are_not_broadcasts() {
    for source in ["def f(items):\n    for item in items:\n        item()\n", "def f(callbacks):\n    for callback in callbacks:\n        result = callback()\n", "def f(observers):\n    for callback in observers:\n        other(callback)\n", "def f(observers):\n    for callback in observers:\n        callback()\n        record(callback)\n"] {
        assert!(analyze(source, &only(&["DES002"])).is_empty(), "{source}");
    }
}

#[test]
fn list_and_string_reconstruction_in_loops_is_advice_only() {
    let source = "def f(values):\n    mut xs = []\n    mut text = \"\"\n    for x in values:\n        xs = xs + [x]\n        text += \"part\"\n    while values:\n        xs = [1] + xs\n        break\n    return xs\n";
    let items = analyze(source, &only(&["PERF001"]));
    assert_eq!(items.len(), 3, "{items:?}");
    assert!(items
        .iter()
        .all(|item| item.severity == LintSeverity::Advice && item.fix.is_none()));
}

#[test]
fn numeric_accumulation_other_target_and_outside_loop_are_not_reconstruction() {
    let source = "def f(xs):\n    xs = xs + [1]\n    for x in xs:\n        n = n + 1\n        ys = xs + [x]\n        xs.append(x)\n";
    assert!(analyze(source, &only(&["PERF001"])).is_empty());
}

#[test]
fn actual_wildcard_effect_rows_are_advice_and_narrow_rows_are_not() {
    let source = "def broad() !{*}:\n    pass\ndef narrow() !{fs.read}:\n    pass\ndef inferred():\n    value = \"!{*}\"\n";
    let items = analyze(source, &only(&["EFF001"]));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].severity, LintSeverity::Advice);
    assert!(items[0].message.contains("'broad'"));
    assert!(items[0].fix.is_none());
    assert!(source[items[0].span.start as usize..items[0].span.end as usize].contains('*'));
}

#[test]
fn generic_and_function_typed_combinators_are_exempt_from_wildcard_advice() {
    for source in [
        "def apply[T](x: T) !{*}:\n    return x\n",
        "def apply(f: (i64) -> i64 !{*}, x: i64) !{*}:\n    return f(x)\n",
    ] {
        assert!(analyze(source, &only(&["EFF001"])).is_empty(), "{source}");
    }
}

#[test]
fn whitespace_fixes_preserve_tokens_utf8_crlf_and_comment_hard_breaks() {
    let source = "# Document this sample module.  \r\ndef café():  \r\n    text = \"hello  \"  \r\n    # Markdown hard break.  \r\n    return text  \r\n";
    let items = analyze(source, &only(&["FMT001"]));
    assert_eq!(items.len(), 3, "{items:?}");
    let fixed = apply_safe_fixes(source, &items).unwrap();
    assert!(fixed.starts_with("# Document this sample module.  \r\n"));
    assert!(fixed.contains("# Markdown hard break.  \r\n"));
    assert!(fixed.contains("\"hello  \"\r\n"));
    assert_eq!(
        lex(source)
            .unwrap()
            .into_iter()
            .map(|item| item.tok)
            .collect::<Vec<_>>(),
        lex(&fixed)
            .unwrap()
            .into_iter()
            .map(|item| item.tok)
            .collect::<Vec<_>>()
    );
    assert!(analyze(&fixed, &only(&["FMT001"])).is_empty());
}

#[test]
fn raw_triple_sql_regex_and_fstring_contents_are_never_trimmed() {
    let source = "def f(x):\n    raw = r\"# sema: ignore[BOGUS] -- fake reason  \"  \n    triple = \"\"\"literal line  \n# literal hash line  \ntrailing literal content  \n\"\"\"  \n    sql = sql\"\"\"select value  \nfrom records  \n\"\"\"  \n    pattern = re\"a  \"  \n    message = f\"value {x}  \"  \n    return raw\n";
    let items = analyze(source, &only(&["FMT001"]));
    assert_eq!(items.len(), 5, "{items:?}");
    assert_eq!(count(&items, "LINT001"), 0);
    let fixed = apply_safe_fixes(source, &items).unwrap();
    for content in [
        "literal line  \n",
        "# literal hash line  \n",
        "trailing literal content  \n",
        "select value  \n",
        "from records  \n",
        "value {x}  \"",
    ] {
        assert!(fixed.contains(content), "{content}");
    }
}

#[test]
fn foreign_bodies_are_not_linted_as_sema_or_modified() {
    let source = "bridge python.isolated foreign_code:\n    begin python\n        # sema: ignore[BOGUS] -- fake reason  \n        if x == 'ready':  \n            xs = xs + [1]  \n        if x == 'ready':  \n            callback()  \n        if x == 'ready':  \n            pass  \n    end python\n";
    let items = analyze(
        source,
        &only(&["FMT001", "DES001", "DES002", "PERF001", "CPL001", "DOC003"]),
    );
    assert!(items.is_empty(), "{items:?}");
    assert_eq!(apply_safe_fixes(source, &items).unwrap(), source);
}

#[test]
fn fixes_reject_overlaps_invalid_ranges_fabricated_edits_and_literal_changes() {
    let source = "x = \"a  \"  \n";
    let items = analyze(source, &only(&["FMT001"]));
    assert_eq!(items.len(), 1);
    assert!(apply_safe_fixes(source, &[items[0].clone(), items[0].clone()]).is_err());
    let mut altered = items[0].clone();
    altered.fix.as_mut().unwrap().edits[0].span = Span::new(7, 9);
    assert!(apply_safe_fixes(source, &[altered]).is_err());
    let mut altered = items[0].clone();
    altered.fix.as_mut().unwrap().edits[0].span = Span::new(99, 100);
    assert!(apply_safe_fixes(source, &[altered]).is_err());
    let mut altered = items[0].clone();
    altered.fix.as_mut().unwrap().edits[0].replacement = "dangerous()".into();
    assert!(apply_safe_fixes(source, &[altered]).is_err());
    let mut altered = items[0].clone();
    altered.code = "DOC002";
    assert!(apply_safe_fixes(source, &[altered]).is_err());
}

#[test]
fn fixes_reject_comment_trimming_even_when_lexer_tokens_would_match() {
    let source = "x = 1 # Markdown hard break.  \n";
    let item = LintDiagnostic {
        code: "FMT001",
        span: Span::new(27, 29),
        message: String::new(),
        severity: LintSeverity::Warning,
        help: None,
        fix: Some(LintFix {
            title: "Unsafe forged fix".into(),
            edits: vec![LintEdit {
                span: Span::new((source.len() - 3) as u32, (source.len() - 1) as u32),
                replacement: String::new(),
            }],
        }),
    };
    assert!(apply_safe_fixes(source, &[item]).is_err());
}

#[test]
fn inline_suppression_is_exact_code_and_line_scoped() {
    let source = "pub def first(): # sema: ignore[DOC002] -- external protocol contract\n    pass\npub def second():\n    pass\n";
    let items = analyze(source, &strict(&["DOC002"]));
    assert_eq!(items.len(), 1, "{items:?}");
    assert!(items[0].message.contains("'second'"));
}

#[test]
fn standalone_suppression_targets_only_immediate_diagnostic_line() {
    let source = "# sema: ignore[DOC001,DOC002] -- external protocol contract\npub def first():\n    pass\npub def second():\n    pass\n";
    let items = analyze(source, &strict(&["DOC001", "DOC002"]));
    assert_eq!(items.len(), 1, "{items:?}");
    assert!(items[0].message.contains("'second'"));
    let blank_line =
        "# sema: ignore[DOC002] -- external protocol contract\n\npub def first():\n    pass\n";
    let items = analyze(blank_line, &strict(&["DOC002"]));
    assert_eq!(count(&items, "LINT001"), 1);
    assert_eq!(count(&items, "DOC002"), 1);
}

#[test]
fn malformed_unknown_wildcard_reasonless_and_duplicate_suppressions_are_errors() {
    for text in [
        "sema: ignore[DOC002]",
        "sema: ignore[DOC002] --",
        "sema: ignore[DOC002] -- x",
        "sema: ignore[UNKNOWN] -- external protocol contract",
        "sema: ignore[DOC] -- external protocol contract",
        "sema: ignore[*] -- external protocol contract",
        "sema: ignore[DOC002,DOC002] -- external protocol contract",
        "sema: ignore[DOC002 -- external protocol contract",
        "sema: ignore[LINT001] -- external protocol contract",
        "sema: ignore DOC002 -- external protocol contract",
        "sema:ignore[DOC002] -- external protocol contract",
    ] {
        let source = format!("pub def first(): # {text}\n    pass\n");
        let items = analyze(&source, &strict(&["DOC002"]));
        assert_eq!(count(&items, "LINT001"), 1, "{text}: {items:?}");
        assert_eq!(count(&items, "DOC002"), 1, "{text}: {items:?}");
    }
}

#[test]
fn suppression_text_in_strings_does_not_disable_diagnostics() {
    let source = "pub def first():\n    text = \"# sema: ignore[DOC002] -- external protocol contract\"\n    pass\n";
    let items = analyze(source, &strict(&["DOC002"]));
    assert_eq!(count(&items, "DOC002"), 1);
    assert_eq!(count(&items, "LINT001"), 0);
}

#[test]
fn valid_configuration_has_explicit_thresholds_presets_selection_and_enforcement() {
    let options = LintOptions::from_toml("name = 'sample'\n[lint]\npreset = 'strict'\nenabled = true\nenforce = true\nselect = ['DOC001', 'PERF001']\nignore = ['DOC001']\nmax_complexity = 4\nmax_function_lines = 20\nmax_parameters = 3\nrepeated_strings = 4\n").unwrap();
    assert_eq!(options.preset, LintPreset::Strict);
    assert_eq!(options.documentation_profile, DocumentationProfile::Strict);
    assert!(!options.selected("DOC001"));
    assert!(options.selected("PERF001"));
    assert!(!options.selected("CPL001"));
    assert_eq!(
        (
            options.max_complexity,
            options.max_function_lines,
            options.max_parameters,
            options.repeated_strings
        ),
        (4, 20, 3, 4)
    );
    assert!(options.enforce);
    assert_eq!(
        LintOptions::from_toml("[lint]\npreset='minimal'\n")
            .unwrap()
            .selected("FMT001"),
        true
    );
    assert!(!LintOptions::from_toml("[lint]\npreset='minimal'\n")
        .unwrap()
        .selected("DOC001"));
    assert!(!LintOptions::from_toml("[lint]\nselect=[]\n")
        .unwrap()
        .selected("FMT001"));
    assert_eq!(
        LintOptions::from_toml("[lint]\npreset='strict'\ndocumentation_profile='standard'\n")
            .unwrap()
            .documentation_profile,
        DocumentationProfile::Standard
    );
}

#[test]
fn configuration_rejects_unknown_keys_codes_types_and_out_of_range_thresholds() {
    for option in [
        "unknown=true",
        "select=['DOC']",
        "ignore=['BOGUS']",
        "ignore=['LINT001']",
        "select='DOC001'",
        "select=[2]",
        "enabled='true'",
        "enforce=1",
        "preset='aggressive'",
        "documentation_profile='all'",
        "max_complexity=0",
        "max_complexity=-1",
        "max_complexity=1.5",
        "max_function_lines=0",
        "max_parameters=0",
        "repeated_strings=1",
        "max_complexity=1000001",
    ] {
        assert!(
            LintOptions::from_toml(&format!("[lint]\n{option}\n")).is_err(),
            "{option}"
        );
    }
    assert!(LintOptions::from_toml("lint=1\n").is_err());
    assert!(LintOptions::from_toml("[lint\n").is_err());
    assert!(LintOptions::from_toml("[other]\nunknown=true\n").is_ok());
}

#[test]
fn direct_options_validation_never_silently_accepts_invalid_config() {
    let options = LintOptions {
        max_complexity: 0,
        ..LintOptions::default()
    };
    let items = analyze("x = 1\n", &options);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].code, "LINT001");
    assert!(items[0].message.contains("max_complexity"));
}

#[test]
fn enabled_and_enforce_do_not_turn_heuristic_advice_into_failure() {
    let source = "def f(xs) !{*}:\n    for x in xs:\n        xs = xs + [x]\n";
    let options = LintOptions {
        enforce: true,
        ..LintOptions::default()
    };
    let items = analyze(source, &options);
    assert!(items
        .iter()
        .filter(|item| item.severity == LintSeverity::Advice)
        .all(|item| !options.enforces(item)));
    assert!(items.iter().any(|item| options.enforces(item)));
    let disabled = LintOptions {
        enabled: false,
        ..options
    };
    assert!(analyze(source, &disabled).is_empty());
}

#[test]
fn output_is_deterministic_and_never_infers_unused_bindings_from_name_text() {
    let source = "def f(unused):\n    value = 1\n    def inner(value):\n        return value\n    return inner(2)\n";
    let options = LintOptions::default();
    assert_eq!(analyze(source, &options), analyze(source, &options));
    assert!(analyze(source, &options)
        .iter()
        .all(|item| !item.message.contains("unused")));
}

#[test]
fn runtime_rules_share_registry_but_are_not_evaluated_by_source_lint() {
    let options = LintOptions::from_toml(
        "[lint]\nselect=['RUN001','RUN002','RUN003']\nruntime_call_threshold=25\n",
    )
    .unwrap();
    assert_eq!(options.runtime_call_threshold, 25);
    assert_eq!(LintOptions::default().runtime_call_threshold, 100);
    assert!(options.selected("RUN001"));
    assert!(analyze("def f() !{*}:\n    pass\n", &options).is_empty());
    assert_eq!(
        rules()
            .iter()
            .filter(|rule| rule.phase == RulePhase::Dynamic)
            .count(),
        3
    );
    for rule in rules()
        .iter()
        .filter(|rule| rule.phase == RulePhase::Dynamic)
    {
        assert_eq!(rule.default_severity, LintSeverity::Advice);
        assert!(!rule.fixable);
    }
    for threshold in ["0", "-1", "1.5", "'100'", "1000001"] {
        assert!(
            LintOptions::from_toml(&format!("[lint]\nruntime_call_threshold={threshold}\n"))
                .is_err()
        );
    }
}

#[test]
fn signature_parameter_comments_do_not_count_as_body_explanations() {
    let source = "def f(\n    # This describes a signature parameter only.\n    x\n):\n    if x:\n        return 1\n    return 2\n";
    let options = LintOptions {
        max_complexity: 1,
        ..only(&["DOC003"])
    };
    assert_eq!(count(&analyze(source, &options), "DOC003"), 1);
}

#[test]
fn dynamic_source_suppression_is_rejected_in_favor_of_explicit_project_policy() {
    let source = "def f(): # sema: ignore[RUN001] -- external protocol contract\n    pass\n";
    let items = analyze(source, &only(&["RUN001"]));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].code, "LINT001");
    assert!(items[0].message.contains("[lint]"));
}

#[test]
fn comparison_chain_clones_do_not_inflate_written_occurrence_count() {
    let source = "def f(x, y):\n    return x == \"ready\" == y\n";
    assert!(analyze(
        source,
        &LintOptions {
            repeated_strings: 2,
            ..only(&["DES001"])
        }
    )
    .is_empty());
}

#[test]
fn multiline_lambda_lines_and_comments_are_independent_of_parent() {
    let source = "def outer(flag):\n    choose = (\n        x => (\n            # Explain only this lambda implementation.\n            x + 1\n            + 2\n            + 3\n        )\n    )\n    if flag:\n        return choose(flag)\n    return 0\n";
    let options = LintOptions {
        max_complexity: 1,
        max_function_lines: 6,
        ..only(&["CPL002", "DOC003"])
    };
    let items = analyze(source, &options);
    assert_eq!(count(&items, "CPL002"), 0, "{items:?}");
    assert_eq!(count(&items, "DOC003"), 1, "{items:?}");
    assert!(items[0].message.contains("'outer'"));
}

fn fact_at(source: &str, name: &str, occurrence: usize, kind: BindingKind) -> BindingUseFact {
    let token = lex(source)
        .unwrap()
        .into_iter()
        .filter(|token| token.is_ident(name))
        .nth(occurrence)
        .unwrap();
    BindingUseFact {
        name: name.into(),
        span: token.span,
        kind,
        read: false,
        public: false,
        complete: true,
    }
}

#[test]
fn canonical_unused_facts_emit_advice_for_import_local_and_parameter_without_fixes() {
    let source = "import helper\npub def f(argument):\n    value = side_effect()\n    pass\n";
    let module = parse(source).unwrap();
    let facts = [
        fact_at(source, "helper", 0, BindingKind::Import),
        fact_at(source, "argument", 0, BindingKind::Parameter),
        fact_at(source, "value", 0, BindingKind::Local),
    ];
    let options = LintOptions {
        enforce: true,
        ..only(&["UNU001", "UNU002"])
    };
    let items = lint_module_with_facts(source, &module, &options, &facts);
    assert_eq!(count(&items, "UNU001"), 1);
    assert_eq!(count(&items, "UNU002"), 2);
    for (item, fact) in items.iter().zip(&facts) {
        assert_eq!(item.span, fact.span);
        assert!(item.message.contains(&fact.name));
        assert!(item.message.contains("no static read"));
        assert_eq!(item.severity, LintSeverity::Advice);
        assert!(item.fix.is_none());
        assert!(!options.enforces(item));
        assert!(item.help.as_ref().unwrap().contains("side effects"));
    }
    assert!(lint_module(source, &module, &options).is_empty());
}

#[test]
fn canonical_fact_filters_require_complete_unread_nonpublic_nonignored_bindings() {
    let source = "import dependency\ndef f(parameter):\n    local = effect()\n    _ignored = effect()\n    pass\n";
    let module = parse(source).unwrap();
    let base = fact_at(source, "local", 0, BindingKind::Local);
    let options = only(&["UNU001", "UNU002"]);
    for fact in [
        BindingUseFact {
            read: true,
            ..base.clone()
        },
        BindingUseFact {
            public: true,
            ..base.clone()
        },
        BindingUseFact {
            complete: false,
            ..base.clone()
        },
        fact_at(source, "_ignored", 0, BindingKind::Local),
        BindingUseFact {
            read: true,
            ..fact_at(source, "dependency", 0, BindingKind::Import)
        },
        BindingUseFact {
            complete: false,
            ..fact_at(source, "parameter", 0, BindingKind::Parameter)
        },
    ] {
        assert!(lint_module_with_facts(source, &module, &options, &[fact]).is_empty());
    }
    let disabled = LintOptions {
        enabled: false,
        ..options.clone()
    };
    assert!(lint_module_with_facts(source, &module, &disabled, &[base.clone()]).is_empty());
    let ignored = LintOptions {
        ignore: vec!["UNU002".into()],
        ..options
    };
    assert!(lint_module_with_facts(source, &module, &ignored, &[base.clone()]).is_empty());
    assert!(lint_module_with_facts(source, &module, &only(&["UNU001"]), &[base]).is_empty());
}

#[test]
fn shadowed_binding_facts_are_not_recomputed_from_identifier_text() {
    let source = "def outer(value):\n    def inner(value):\n        pass\n    return value\n";
    let module = parse(source).unwrap();
    let facts = [
        BindingUseFact {
            read: true,
            ..fact_at(source, "value", 0, BindingKind::Parameter)
        },
        fact_at(source, "value", 1, BindingKind::Parameter),
    ];
    let items = lint_module_with_facts(source, &module, &only(&["UNU002"]), &facts);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].span, facts[1].span);
}

#[test]
fn fact_guidance_uses_same_exact_code_and_line_suppression_as_ast_guidance() {
    let source = "# sema: ignore[UNU001] -- import installs required hooks\nimport helper\npub def f(argument): # sema: ignore[UNU002,DOC002] -- retain external callable signature\n    first = effect() # sema: ignore[UNU001] -- preserve required module hooks\n    second = effect() # sema: ignore[UNU002] -- preserve required initialization effects\n    third = effect()\n";
    let module = parse(source).unwrap();
    let facts = [
        fact_at(source, "helper", 0, BindingKind::Import),
        fact_at(source, "argument", 0, BindingKind::Parameter),
        fact_at(source, "first", 0, BindingKind::Local),
        fact_at(source, "second", 0, BindingKind::Local),
        fact_at(source, "third", 0, BindingKind::Local),
    ];
    let options = strict(&["UNU001", "UNU002", "DOC002"]);
    let items = lint_module_with_facts(source, &module, &options, &facts);
    assert_eq!(items.len(), 2, "{items:?}");
    assert_eq!(items[0].span, facts[2].span);
    assert_eq!(items[1].span, facts[4].span);
    assert!(items.iter().all(|item| item.code == "UNU002"));
}

#[test]
fn fact_suppressions_reject_missing_reasons_and_do_not_skip_blank_lines() {
    for directive in [
        "# sema: ignore[UNU002]\n",
        "# sema: ignore[UNU002] -- preserve initialization side effects\n\n",
    ] {
        let source = format!("{directive}value = effect()\n");
        let module = parse(&source).unwrap();
        let fact = fact_at(&source, "value", 0, BindingKind::Local);
        let items = lint_module_with_facts(&source, &module, &only(&["UNU002"]), &[fact]);
        assert_eq!(count(&items, "LINT001"), 1);
        assert_eq!(count(&items, "UNU002"), 1);
    }
}

#[test]
fn malformed_manifest_errors_do_not_echo_secret_source_values() {
    let sentinel = "SYNTHETIC_SECRET_MUST_NOT_APPEAR_83921";
    for source in [
        format!("api_key = \"{sentinel}\" invalid_suffix\n[lint]\nenabled=true\n"),
        format!("api_key = \"{sentinel}\n[lint]\nenabled=true\n"),
    ] {
        let error = LintOptions::from_toml(&source).unwrap_err();
        assert!(!error.contains(sentinel), "{error}");
        assert!(!error.contains("api_key"), "{error}");
        assert!(error.starts_with("invalid TOML at bytes "), "{error}");
        assert!(
            error
                .split_once(": ")
                .is_some_and(|(_, message)| !message.is_empty()),
            "{error}"
        );
        assert!(!error.contains(" | "), "{error}");
    }
}

#[test]
fn complex_lambda_body_comments_use_expression_delimiters_not_block_newlines() {
    let options = LintOptions {
        max_complexity: 1,
        ..only(&["DOC003"])
    };
    for head in ["x =>", "lambda x:", "(x: i64) =>"] {
        let source = format!("choose = (\n    {head} (\n        # Preserve the fallback for zero input.\n        x if x else 0\n    )\n)\n");
        assert!(analyze(&source, &options).is_empty(), "{head}");
        let missing_comment =
            source.replace("        # Preserve the fallback for zero input.\n", "");
        let items = analyze(&missing_comment, &options);
        assert_eq!(items.len(), 1, "{head}: {items:?}");
        assert!(items[0].message.contains("'<lambda>'"));
    }
}

#[test]
fn lambda_parameter_comments_do_not_substitute_for_body_explanations() {
    let source = "choose = (\n    (\n        # This documents the parameter contract only.\n        x\n    ) => (\n        x if x else 0\n    )\n)\n";
    let items = analyze(
        source,
        &LintOptions {
            max_complexity: 1,
            ..only(&["DOC003"])
        },
    );
    assert_eq!(items.len(), 1, "{items:?}");
}

#[test]
fn nested_lambda_body_comment_cannot_document_enclosing_lambda() {
    let source = "choose = x => (\n    (y => (\n        # Preserve only the nested lambda fallback.\n        y if y else 0\n    )) if x else x\n)\n";
    let items = analyze(
        source,
        &LintOptions {
            max_complexity: 1,
            ..only(&["DOC003"])
        },
    );
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].span.start, source.find("x =>").unwrap() as u32);
}

#[test]
fn dedented_parent_comment_after_nested_definition_belongs_to_parent() {
    let source = "def outer(flag):\n    def inner():\n        return 1\n    # Preserve the caller fallback behavior.\n    if flag:\n        return inner()\n    return 0\n";
    assert!(analyze(
        source,
        &LintOptions {
            max_complexity: 1,
            ..only(&["DOC003"])
        }
    )
    .is_empty());
}

#[test]
fn dedented_parent_comment_does_not_document_complex_child() {
    let source = "def outer(flag):\n    def inner(value):\n        if value:\n            return 1\n        return 0\n    # Preserve the caller fallback behavior.\n    if flag:\n        return inner(flag)\n    return 0\n";
    let items = analyze(
        source,
        &LintOptions {
            max_complexity: 1,
            ..only(&["DOC003"])
        },
    );
    assert_eq!(items.len(), 1, "{items:?}");
    assert!(items[0].message.contains("'inner'"));
}

#[test]
fn nested_signature_comment_still_belongs_to_child_at_parent_indentation() {
    let source = "def outer(flag):\n    def inner(\n    # This describes the nested parameter contract.\n        value\n    ):\n        return value\n    if flag:\n        return inner(flag)\n    return 0\n";
    let items = analyze(
        source,
        &LintOptions {
            max_complexity: 1,
            ..only(&["DOC003"])
        },
    );
    assert_eq!(items.len(), 1, "{items:?}");
    assert!(items[0].message.contains("'outer'"));
}

#[test]
fn documented_template_signature_uses_real_suite_body_name_and_span() {
    let source = "template render(a, b, c, d, e, f, g) -> Prompt[str]:\n    sem \"Render a message using caller parameters\"\n    # Preserve the requested prompt field ordering.\n    text \"A rendered message\"\n";
    let items = analyze(source, &only(&["DOC002", "DOC003", "CPL003"]));
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].code, "CPL003");
    assert!(items[0].message.contains("'render'"));
    assert_eq!(items[0].span.start, 0);
    assert!(!items[0].message.contains("__head"));
}

#[test]
fn undocumented_template_guidance_and_body_metrics_remain_authored_findings() {
    let source = "pub template render(a, b, c, d, e, f, g) -> Prompt[str]:\n    if a:\n        text \"Choose the first branch\"\n    else:\n        text \"Choose the fallback branch\"\n";
    let options = LintOptions {
        max_complexity: 1,
        max_function_lines: 3,
        ..strict(&["DOC002", "DOC003", "CPL001", "CPL002", "CPL003"])
    };
    let items = analyze(source, &options);
    for code in ["DOC002", "DOC003", "CPL001", "CPL002", "CPL003"] {
        assert_eq!(count(&items, code), 1, "{items:?}");
    }
    for item in &items {
        assert!(item.message.contains("'render'"), "{item:?}");
        assert_eq!(item.span.start, 0);
        assert!(!item.message.contains("__head"));
    }
}

#[test]
fn abstract_signature_preserves_parameter_metrics_without_impossible_body_docs() {
    for source in [
        "trait Service:\n    def execute(a, b, c, d, e, f, g) -> i64\n",
        "pub def execute(a, b, c, d, e, f, g) -> i64\n",
    ] {
        let items = analyze(source, &strict(&["DOC002", "DOC003", "CPL003"]));
        assert_eq!(items.len(), 1, "{source}: {items:?}");
        assert_eq!(items[0].code, "CPL003");
        assert!(items[0].message.contains("'execute'"));
    }
}

#[test]
fn authored_abstract_function_named_head_is_not_a_synthetic_suite_signature() {
    let source = "trait Service:\n    def __head(a, b, c, d, e, f, g) -> i64\n";
    let items = analyze(source, &only(&["CPL003", "DOC002", "DOC003"]));
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].code, "CPL003");
    assert!(items[0].message.contains("'__head'"));
    assert_eq!(items[0].span.start, source.find("def").unwrap() as u32);
}

#[test]
fn transition_signature_marker_uses_authored_directive_body_and_span() {
    let source = "context Workflow:\n    transition idle -> ready on invoke(a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64):\n        sem \"Advance workflow with validated caller parameters\"\n        # Preserve the transition invariant before advancing state.\n        pass\n";
    let items = analyze(source, &only(&["DOC002", "DOC003", "CPL003"]));
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].code, "CPL003");
    assert!(items[0].message.contains("'transition'"));
    assert_eq!(
        items[0].span.start,
        source.find("transition").unwrap() as u32
    );
}
