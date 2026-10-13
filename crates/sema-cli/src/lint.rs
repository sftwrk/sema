//! The compiler-owned lint frontend; analysis and safe edits stay in the shared backend.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use sema_runtime::lint::LintOptions;
use sema_runtime::{RunOutcome, Value};

const USAGE: &str = "usage: sema lint <project-or-workspace> [--json] [--fix] [--select CODE,...] [--ignore CODE,...] [--deny-warnings]\n       sema lint --rules [--json]";

pub fn command(args: &[String]) -> ExitCode {
    let mut root = None;
    let mut json = false;
    let mut fix = false;
    let mut rules = false;
    let mut deny_warnings = false;
    let mut select = None;
    let mut ignore = None;
    let mut arguments = args.iter();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--json" => json = true,
            "--fix" => fix = true,
            "--rules" => rules = true,
            "--deny-warnings" => deny_warnings = true,
            "--select" | "--ignore" => {
                let Some(value) = arguments.next() else {
                    return usage_error();
                };
                let destination = if argument == "--select" {
                    &mut select
                } else {
                    &mut ignore
                };
                if destination.is_some() {
                    return usage_error();
                }
                *destination = Some(if value.trim().is_empty() {
                    Vec::new()
                } else {
                    value
                        .split(',')
                        .map(|code| code.trim().to_owned())
                        .collect::<Vec<_>>()
                });
            }
            option if option.starts_with('-') => return usage_error(),
            _ if root.is_none() => root = Some(argument),
            _ => return usage_error(),
        }
    }
    if rules {
        if root.is_some() || fix || deny_warnings || select.is_some() || ignore.is_some() {
            return usage_error();
        }
        let report = sema_lsp::lint_rules();
        if json {
            println!("{report}");
        } else {
            for rule in report["rules"]
                .as_array()
                .expect("lint registry returns its rule array")
            {
                println!(
                    "{} [{}; {}] {}",
                    rule["code"].as_str().expect("rule code"),
                    rule["phase"].as_str().expect("rule phase"),
                    rule["severity"].as_str().expect("rule severity"),
                    rule["summary"].as_str().expect("rule summary")
                );
            }
        }
        return ExitCode::SUCCESS;
    }
    let Some(root) = root else {
        return usage_error();
    };
    let report = match sema_lsp::lint_project(
        Path::new(root),
        fix,
        select.as_deref(),
        ignore.as_deref(),
        deny_warnings,
    ) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("[sema] lint: {error}");
            return ExitCode::FAILURE;
        }
    };
    if json {
        println!("{report}");
    } else {
        for diagnostic in report["diagnostics"]
            .as_array()
            .expect("lint report returns diagnostics")
        {
            let severity = match diagnostic["severity"].as_u64() {
                Some(1) => "error",
                Some(2) => "warning",
                _ => "advice",
            };
            let code = diagnostic["code"].as_str().unwrap_or("compiler");
            let line = diagnostic["range"]["start"]["line"].as_u64().unwrap_or(0) + 1;
            let column = diagnostic["range"]["start"]["character"]
                .as_u64()
                .unwrap_or(0)
                + 1;
            println!(
                "{}:{line}:{column}: {severity} {code}: {}",
                diagnostic["uri"].as_str().expect("diagnostic URI"),
                diagnostic["message"].as_str().expect("diagnostic message")
            );
            if let Some(help) = diagnostic["help"].as_str() {
                println!("  {help}");
            }
        }
        for path in report["fixedFiles"]
            .as_array()
            .expect("lint report returns fixed files")
        {
            println!("[sema] fixed {}", path.as_str().expect("fixed file path"));
        }
        for path in report["recoveryFiles"]
            .as_array()
            .expect("lint report returns preserved originals")
        {
            println!(
                "[sema] original retained {}",
                path.as_str().expect("recovery file path")
            );
        }
        if report["fixRefused"].as_bool() == Some(true) {
            println!("[sema] fix refused: workspace prerequisites failed; no source files changed");
        }
        println!("[sema] lint complete={} valid={}; dynamic rules require an explicit run with --guidance", report["complete"], report["valid"]);
    }
    if report["complete"].as_bool() == Some(true) && report["valid"].as_bool() == Some(true) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

pub fn runtime_report(outcome: &RunOutcome, options: &LintOptions) -> Result<String, String> {
    let findings = sema_runtime::guidance::analyze_execution(
        &outcome.execution_coverage,
        options.runtime_call_threshold as u64,
    );
    let diagnostics = findings
        .into_iter()
        .filter(|finding| options.selected(finding.code))
        .map(|finding| {
            Value::dict(BTreeMap::from([
                ("code".into(), Value::str(finding.code)),
                ("module".into(), Value::str(finding.module)),
                ("function".into(), Value::str(finding.function)),
                (
                    "observed_dispatches".into(),
                    Value::str(finding.observed_dispatches.to_string()),
                ),
                ("evidence".into(), Value::str(finding.evidence)),
                (
                    "interpreter_only_reason".into(),
                    finding
                        .interpreter_only_reason
                        .map(Value::str)
                        .unwrap_or(Value::None),
                ),
                ("message".into(), Value::str(finding.message)),
            ]))
        })
        .collect();
    sema_runtime::encode_json(&Value::dict(BTreeMap::from([
        ("schema".into(), Value::str("sema.runtime-guidance/v1")),
        ("project".into(), Value::str(&outcome.project)),
        ("evidence_origin".into(), Value::str("current_completed_run")),
        ("minimum_dispatches".into(), Value::Int(options.runtime_call_threshold as i64)),
        ("vm_requested".into(), Value::Bool(outcome.execution_coverage.vm_requested)),
        ("source_locations_available".into(), Value::Bool(false)),
        ("diagnostics".into(), Value::list(diagnostics)),
        ("limitations".into(), Value::str("Dispatch attempts can include handled failures. Counts are not latency, completed provider requests, token usage, duplicate work or a proven optimization. Labels do not identify source spans; direct builtins and isolated child sessions are not established coverage.")),
    ]))).map_err(|error| error.to_string())
}

fn usage_error() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
