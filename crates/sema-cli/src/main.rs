//! The `sema` command. Subcommands grow with the milestones:
//! tokens (M-A), ast/check (M-B/M-C), run (M-D).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use sema_core::lexer;
use sema_core::span::SourceMap;

mod doc;
mod lint;
mod mascot;
mod pkg;
mod style;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("tokens") => cmd_tokens(&args[1..]),
        Some("parse") => cmd_parse(&args[1..]),
        Some("run") => cmd_run(&args[1..]),
        Some("check") => cmd_check(&args[1..]),
        Some("lint") => lint::command(&args[1..]),
        Some("infer") => cmd_infer(&args[1..]),
        Some("vm") => cmd_vm(&args[1..]),
        Some("doc") => doc::cmd_doc(&args[1..]),
        Some("assure") => cmd_assure(&args[1..]),
        Some("circuit") => cmd_circuit(&args[1..]),
        Some("debug") => cmd_debug(&args[1..]),
        Some("lean") => cmd_lean(&args[1..]),
        Some("dap") => {
            // The debug adapter (semad) — VS Code / any DAP client speaks to this
            // over stdio.
            match sema_runtime::run_dap() {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("[sema] dap: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("repl") => {
            let root = args.get(1).filter(|a| !a.starts_with("--")).map(Path::new);
            // Splash on an interactive session only; the REPL's own banner,
            // prompt, and evaluated-output bytes are untouched (piped runs
            // print nothing extra).
            if style::styled(style::Stream::Stdout) {
                for line in mascot::splash_lines(env!("CARGO_PKG_VERSION"), true) {
                    println!("{line}");
                }
                println!();
            }
            match sema_runtime::run_repl(root) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("[sema] repl: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("add") => pkg::cmd_add(&args[1..]),
        Some("remove") => pkg::cmd_remove(&args[1..]),
        Some("list") => pkg::cmd_list(&args[1..]),
        Some("lsp") => match &args[1..] {
            [] => {
                sema_lsp::run();
                ExitCode::SUCCESS
            }
            [flag] if flag == "--stdio" => {
                sema_lsp::run();
                ExitCode::SUCCESS
            }
            [action, root] if action == "index" => match sema_lsp::index_project(Path::new(root)) {
                Ok(graph) => {
                    println!("{graph}");
                    let has_errors = ["diagnostics", "lintDiagnostics"].iter().any(|key| {
                        graph[*key].as_array().is_some_and(|diagnostics| {
                            diagnostics
                                .iter()
                                .any(|diagnostic| diagnostic["severity"].as_u64() == Some(1))
                        })
                    });
                    if graph["complete"].as_bool() == Some(true) && !has_errors {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::FAILURE
                    }
                }
                Err(error) => {
                    eprintln!("[sema] lsp index: {error}");
                    ExitCode::FAILURE
                }
            },
            [action, root, uri] if action == "source" => {
                match sema_lsp::source_project(Path::new(root), uri) {
                    Ok(source) => {
                        println!("{source}");
                        ExitCode::SUCCESS
                    }
                    Err(error) => {
                        eprintln!("[sema] lsp source: {error}");
                        ExitCode::FAILURE
                    }
                }
            }
            _ => {
                eprintln!("usage: sema lsp [--stdio] | sema lsp index <workspace-or-project> | sema lsp source <workspace-or-project> <source-uri>");
                ExitCode::from(2)
            }
        },
        Some("--version") | Some("-V") => {
            println!("sema {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => print_usage(),
    }
}

const USAGE: &str = "usage: sema <tokens|parse|check|lint|run|vm|circuit|debug|lean|infer|doc|assure|repl|dap|add|remove|list|lsp> <args>";

/// Top-level usage on stderr (bare `sema`, `--help`, unknown subcommand).
/// Piped: today's exact bytes. TTY: the inline mascot header + the same
/// usage line, styled. The exit code is 2 either way.
fn print_usage() -> ExitCode {
    let styled = style::styled(style::Stream::Stderr);
    if styled {
        for line in mascot::usage_header(env!("CARGO_PKG_VERSION"), true) {
            eprintln!("{line}");
        }
        eprintln!();
        let synopsis = USAGE.strip_prefix("usage: ").unwrap_or(USAGE);
        eprintln!(
            "{} {}",
            style::paint("usage:", style::MUTED, false, true),
            style::paint(synopsis, style::TEXT, false, true)
        );
    } else {
        eprintln!("{USAGE}");
    }
    ExitCode::from(2)
}

const LEAN_USAGE: &str = "usage: sema lean manifest <canonical-toolchain-bin/lean>";

fn cmd_lean(args: &[String]) -> ExitCode {
    let [action, binary] = args else {
        eprintln!("{LEAN_USAGE}");
        return ExitCode::from(2);
    };
    if action != "manifest" {
        eprintln!("{LEAN_USAGE}");
        return ExitCode::from(2);
    }
    let report = match sema_runtime::inspect_lean_toolchain(Path::new(binary)) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("[sema] lean manifest: {error}");
            return ExitCode::FAILURE;
        }
    };
    let binary_path = report.binary_path.to_str().expect("validated UTF-8 path");
    let toolchain_root = report
        .toolchain_root
        .to_str()
        .expect("validated UTF-8 path");
    let value = sema_runtime::Value::dict(BTreeMap::from([
        (
            "SEMA_LEAN_BINARY".into(),
            sema_runtime::Value::str(binary_path),
        ),
        (
            "SEMA_LEAN_SHA256".into(),
            sema_runtime::Value::str(&report.binary_sha256),
        ),
        (
            "SEMA_LEAN_TOOLCHAIN_SHA256".into(),
            sema_runtime::Value::str(&report.toolchain_manifest_sha256),
        ),
        (
            "binary_bytes".into(),
            sema_runtime::Value::Int(report.binary_bytes as i64),
        ),
        (
            "schema".into(),
            sema_runtime::Value::str(report.toolchain_manifest_schema),
        ),
        (
            "toolchain_content_bytes".into(),
            sema_runtime::Value::Int(report.content_bytes as i64),
        ),
        (
            "toolchain_entries".into(),
            sema_runtime::Value::Int(report.entries as i64),
        ),
        (
            "toolchain_files".into(),
            sema_runtime::Value::Int(report.files as i64),
        ),
        (
            "toolchain_path_bytes".into(),
            sema_runtime::Value::Int(report.path_bytes as i64),
        ),
        (
            "toolchain_root".into(),
            sema_runtime::Value::str(toolchain_root),
        ),
    ]));
    match sema_runtime::encode_json(&value) {
        Ok(json) => {
            println!("{json}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("[sema] lean manifest: output encoding failed: {error}");
            ExitCode::FAILURE
        }
    }
}

const DEBUG_USAGE: &str = "usage: sema debug serve <run-dir|project-dir> [--latest] [--port N]\n       sema debug run <project-dir> [--port N]\n       sema debug replay <project-dir> --against <run-dir>\n       sema debug anchor <run-dir|project-dir> [--latest] --anchor-dir PATH --key-file PATH\n       sema debug lifecycle <project-dir> --anchor-dir PATH --key-file PATH [--apply] [--orphan-grace-seconds N] [--recovery-grace-seconds N]\n       sema debug recover <project-dir> <run-id> --key-file PATH";

/// Post-mortem serving, live run + serve, deterministic replay verification,
/// authenticated external anchoring, and bounded run retention.
fn cmd_debug(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("serve") => cmd_debug_serve(&args[1..]),
        Some("run") => cmd_debug_run(&args[1..]),
        Some("replay") => cmd_debug_replay(&args[1..]),
        Some("anchor") => cmd_debug_anchor(&args[1..]),
        Some("lifecycle") => cmd_debug_lifecycle(&args[1..]),
        Some("recover") => cmd_debug_recover(&args[1..]),
        _ => {
            eprintln!("{DEBUG_USAGE}");
            ExitCode::from(2)
        }
    }
}

/// Serve one run over loopback. An explicit unsealed target is visibly partial;
/// `--latest` selects only an atomically sealed completed run.
fn cmd_debug_serve(args: &[String]) -> ExitCode {
    let mut run_dir = None;
    let mut latest = false;
    let mut port = 0;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--latest" => {
                latest = true;
                index += 1;
            }
            "--port" => {
                let Some(value) = parse_port(args.get(index + 1)) else {
                    return ExitCode::from(2);
                };
                port = value;
                index += 2;
            }
            value if value.starts_with("--") => {
                eprintln!("[sema] debug: unsupported option {value:?}");
                return ExitCode::from(2);
            }
            value if run_dir.is_none() => {
                run_dir = Some(value);
                index += 1;
            }
            value => {
                eprintln!("[sema] debug: unexpected argument {value:?}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(run_dir) = run_dir else {
        eprintln!("{DEBUG_USAGE}");
        return ExitCode::from(2);
    };
    let run_dir = if latest {
        match sema_runtime::latest_debug_run(Path::new(run_dir)) {
            Ok(run_dir) => run_dir,
            Err(error) => {
                eprintln!("[sema] debug: {error}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        Path::new(run_dir).to_path_buf()
    };
    match sema_runtime::serve_debug_run(&run_dir, port) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("[sema] debug: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `sema debug run <project> [--port N]` — execute the project with a live
/// loopback-only inspector on its run directory (contract §W1). Read-only:
/// the service reuses the `debug serve` token/Host/Origin/path machinery.
fn cmd_debug_run(args: &[String]) -> ExitCode {
    let mut project = None;
    let mut port = 0;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--port" => {
                let Some(value) = parse_port(args.get(index + 1)) else {
                    return ExitCode::from(2);
                };
                port = value;
                index += 2;
            }
            value if value.starts_with("--") => {
                eprintln!("[sema] debug: unsupported option {value:?}");
                return ExitCode::from(2);
            }
            value if project.is_none() => {
                project = Some(value);
                index += 1;
            }
            value => {
                eprintln!("[sema] debug: unexpected argument {value:?}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(project) = project else {
        eprintln!("{DEBUG_USAGE}");
        return ExitCode::from(2);
    };
    match sema_runtime::debug_run_project(Path::new(project), port) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("[sema] debug: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `sema debug replay <project> --against <run-dir>` — re-run the project and
/// compare order-preserving replay digests (wall-time, chain, and run-identity
/// fields excluded; see sema-runtime's replay module contract). Exit 0 when
/// the digests match, 1 on divergence, 2 on usage or validation failure.
fn cmd_debug_replay(args: &[String]) -> ExitCode {
    let mut project = None;
    let mut against = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--against" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("[sema] debug: --against requires a run directory");
                    return ExitCode::from(2);
                };
                against = Some(value.clone());
                index += 2;
            }
            value if value.starts_with("--") => {
                eprintln!("[sema] debug: unsupported option {value:?}");
                return ExitCode::from(2);
            }
            value if project.is_none() => {
                project = Some(value);
                index += 1;
            }
            value => {
                eprintln!("[sema] debug: unexpected argument {value:?}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(project), Some(against)) = (project, against) else {
        eprintln!("{DEBUG_USAGE}");
        return ExitCode::from(2);
    };
    match sema_runtime::replay_project_against(Path::new(project), Path::new(&against)) {
        Ok(comparison) => {
            let source_note = |digest: &Option<String>| {
                digest
                    .as_deref()
                    .map(|value| format!("source-set {value}"))
                    .unwrap_or_else(|| "no immutable source snapshot".to_string())
            };
            eprintln!(
                "[sema] baseline: {} ({} events, {})",
                comparison.baseline.digest,
                comparison.baseline.event_count,
                source_note(&comparison.baseline.source_set_digest),
            );
            eprintln!(
                "[sema] replay:   {} ({} events, {}) at {}",
                comparison.replay.digest,
                comparison.replay.event_count,
                source_note(&comparison.replay.source_set_digest),
                comparison.replay_run_dir.display(),
            );
            if comparison.matches() {
                eprintln!("[sema] replay digests MATCH");
                ExitCode::SUCCESS
            } else {
                eprintln!("[sema] replay digests DIVERGE");
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            eprintln!("[sema] debug replay: {error}");
            ExitCode::from(2)
        }
    }
}

/// Authenticate the immutable terminal identity of one run into an
/// operator-owned create-only anchor outside the project.
fn cmd_debug_anchor(args: &[String]) -> ExitCode {
    let mut target = None;
    let mut anchor_dir = None;
    let mut key_file = None;
    let mut latest = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--latest" => {
                latest = true;
                index += 1;
            }
            "--anchor-dir" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("[sema] debug anchor: --anchor-dir requires a path");
                    return ExitCode::from(2);
                };
                anchor_dir = Some(value);
                index += 2;
            }
            "--key-file" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("[sema] debug anchor: --key-file requires a path");
                    return ExitCode::from(2);
                };
                key_file = Some(value);
                index += 2;
            }
            value if value.starts_with("--") => {
                eprintln!("[sema] debug anchor: unsupported option {value:?}");
                return ExitCode::from(2);
            }
            value if target.is_none() => {
                target = Some(value);
                index += 1;
            }
            value => {
                eprintln!("[sema] debug anchor: unexpected argument {value:?}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(target), Some(anchor_dir), Some(key_file)) = (target, anchor_dir, key_file) else {
        eprintln!("{DEBUG_USAGE}");
        return ExitCode::from(2);
    };
    let run_dir = if latest {
        match sema_runtime::latest_debug_run(Path::new(target)) {
            Ok(run_dir) => run_dir,
            Err(error) => {
                eprintln!("[sema] debug anchor: {error}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        Path::new(target).to_path_buf()
    };
    match sema_runtime::anchor_journal_run(&run_dir, Path::new(anchor_dir), Path::new(key_file)) {
        Ok(report) => {
            let disposition = if report.created {
                "created"
            } else {
                "verified existing"
            };
            println!(
                "{disposition} anchor {} for {} (sha256 {}, retain-until {})",
                report.anchor_path.display(),
                report.run_id,
                report.anchor_sha256,
                report.retention_until_epoch,
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("[sema] debug anchor: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Preview by default; `--apply` publishes authenticated recovery records and moves
/// eligible runs into quarantine before any later purge.
fn cmd_debug_lifecycle(args: &[String]) -> ExitCode {
    let mut project = None;
    let mut anchor_dir = None;
    let mut key_file = None;
    let mut apply = false;
    let mut orphan_grace_seconds = None;
    let mut recovery_grace_seconds = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--apply" => {
                apply = true;
                index += 1;
            }
            "--anchor-dir" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("[sema] debug lifecycle: --anchor-dir requires a path");
                    return ExitCode::from(2);
                };
                anchor_dir = Some(value);
                index += 2;
            }
            "--key-file" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("[sema] debug lifecycle: --key-file requires a path");
                    return ExitCode::from(2);
                };
                key_file = Some(value);
                index += 2;
            }
            "--orphan-grace-seconds" => {
                let Some(value) = parse_positive_u64(args.get(index + 1), "--orphan-grace-seconds")
                else {
                    return ExitCode::from(2);
                };
                orphan_grace_seconds = Some(value);
                index += 2;
            }
            "--recovery-grace-seconds" => {
                let Some(value) =
                    parse_positive_u64(args.get(index + 1), "--recovery-grace-seconds")
                else {
                    return ExitCode::from(2);
                };
                recovery_grace_seconds = Some(value);
                index += 2;
            }
            value if value.starts_with("--") => {
                eprintln!("[sema] debug lifecycle: unsupported option {value:?}");
                return ExitCode::from(2);
            }
            value if project.is_none() => {
                project = Some(value);
                index += 1;
            }
            value => {
                eprintln!("[sema] debug lifecycle: unexpected argument {value:?}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(project), Some(anchor_dir), Some(key_file)) = (project, anchor_dir, key_file) else {
        eprintln!("{DEBUG_USAGE}");
        return ExitCode::from(2);
    };
    let mut options = match sema_runtime::RunLifecycleOptions::current(apply) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("[sema] debug lifecycle: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(seconds) = orphan_grace_seconds {
        options.orphan_grace_seconds = seconds;
    }
    if let Some(seconds) = recovery_grace_seconds {
        options.recovery_grace_seconds = seconds;
    }
    match sema_runtime::maintain_journal_runs(
        Path::new(project),
        Path::new(anchor_dir),
        Path::new(key_file),
        options,
    ) {
        Ok(report) => {
            for action in &report.actions {
                println!("{action}");
            }
            println!(
                "{}: retained={}, unanchored={}, quarantine-planned={}, quarantined={}, purge-planned={}, purged={}",
                if report.apply { "applied" } else { "preview" },
                report.retained,
                report.unanchored,
                report.quarantine_planned,
                report.quarantined,
                report.purge_planned,
                report.purged,
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("[sema] debug lifecycle: {error}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_debug_recover(args: &[String]) -> ExitCode {
    let mut project = None;
    let mut run_id = None;
    let mut key_file = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--key-file" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("[sema] debug recover: --key-file requires a path");
                    return ExitCode::from(2);
                };
                key_file = Some(value);
                index += 2;
            }
            value if value.starts_with("--") => {
                eprintln!("[sema] debug recover: unsupported option {value:?}");
                return ExitCode::from(2);
            }
            value if project.is_none() => {
                project = Some(value);
                index += 1;
            }
            value if run_id.is_none() => {
                run_id = Some(value);
                index += 1;
            }
            value => {
                eprintln!("[sema] debug recover: unexpected argument {value:?}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(project), Some(run_id), Some(key_file)) = (project, run_id, key_file) else {
        eprintln!("{DEBUG_USAGE}");
        return ExitCode::from(2);
    };
    match sema_runtime::recover_quarantined_run(Path::new(project), Path::new(key_file), run_id) {
        Ok(path) => {
            println!("recovered {run_id} to {}", path.display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("[sema] debug recover: {error}");
            ExitCode::FAILURE
        }
    }
}

fn parse_positive_u64(value: Option<&String>, option: &str) -> Option<u64> {
    let Some(value) = value else {
        eprintln!("[sema] debug: {option} requires a positive integer");
        return None;
    };
    match value.parse::<u64>() {
        Ok(value) if value > 0 => Some(value),
        _ => {
            eprintln!("[sema] debug: invalid {option} value {value:?}");
            None
        }
    }
}

fn parse_port(value: Option<&String>) -> Option<u16> {
    let Some(value) = value else {
        eprintln!("[sema] debug: --port requires an integer from 0 to 65535");
        return None;
    };
    match value.parse::<u16>() {
        Ok(port) => Some(port),
        Err(_) => {
            eprintln!("[sema] debug: invalid port {value:?}");
            None
        }
    }
}

/// Durable orchestration control. A project's `main` remains the typed input
/// boundary; it calls the chosen circuit with ordinary SEMA values.
fn cmd_circuit(args: &[String]) -> ExitCode {
    let Some(action) = args.first().map(String::as_str) else {
        eprintln!("usage: sema circuit <run|resume|signal|checkpoints|fork|list|show|cancel> ...");
        return ExitCode::from(2);
    };
    match action {
        "run" => cmd_run(&args[1..]),
        "resume" => {
            let (Some(project), Some(run_id)) = (args.get(1), args.get(2)) else {
                eprintln!("usage: sema circuit resume <project-dir> <run-id>");
                return ExitCode::from(2);
            };
            match sema_runtime::resume_circuit_project(Path::new(project), run_id) {
                Ok(outcome) => {
                    println!("{}", outcome.main_result.display());
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("[sema] circuit resume: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        "signal" => {
            let (Some(project), Some(run_id), Some(signal_id), Some(value_json)) =
                (args.get(1), args.get(2), args.get(3), args.get(4))
            else {
                eprintln!(
                    "usage: sema circuit signal <project-dir> <run-id> <signal-id> <json-value> [--schema-sha256 <digest>]"
                );
                return ExitCode::from(2);
            };
            let expected_schema = match args.get(5).map(String::as_str) {
                None => None,
                Some("--schema-sha256") => {
                    let Some(digest) = args.get(6) else {
                        eprintln!("[sema] circuit signal: --schema-sha256 requires a digest");
                        return ExitCode::from(2);
                    };
                    if args.len() != 7 {
                        eprintln!("[sema] circuit signal: unexpected trailing arguments");
                        return ExitCode::from(2);
                    }
                    Some(digest.as_str())
                }
                Some(_) => {
                    eprintln!("[sema] circuit signal: unexpected trailing arguments");
                    return ExitCode::from(2);
                }
            };
            match sema_runtime::deliver_circuit_signal(
                Path::new(project),
                run_id,
                signal_id,
                value_json,
                expected_schema,
            ) {
                Ok(value_sha256) => {
                    println!("{value_sha256}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("[sema] circuit signal failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        "checkpoints" => {
            let (Some(project), Some(run_id)) = (args.get(1), args.get(2)) else {
                eprintln!("usage: sema circuit checkpoints <project-dir> <run-id>");
                return ExitCode::from(2);
            };
            match sema_runtime::list_circuit_checkpoints(Path::new(project), run_id) {
                Ok(checkpoints) => {
                    for checkpoint in checkpoints {
                        println!(
                            "{{\"ordinal\":{},\"key\":\"{}\",\"artifact_sha256\":\"{}\",\"value_bytes\":{}}}",
                            checkpoint.ordinal,
                            checkpoint.key,
                            checkpoint.artifact_sha256,
                            checkpoint.value_bytes,
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("[sema] circuit checkpoints failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        "fork" => {
            let (Some(project), Some(run_id), Some(checkpoint)) =
                (args.get(1), args.get(2), args.get(3))
            else {
                eprintln!("usage: sema circuit fork <project-dir> <run-id> <checkpoint-key>");
                return ExitCode::from(2);
            };
            match sema_runtime::fork_circuit_project(Path::new(project), run_id, checkpoint) {
                Ok(outcome) => {
                    println!("{}", outcome.main_result.display());
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("[sema] circuit fork failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        "list" => {
            let Some(project) = args.get(1) else {
                eprintln!("usage: sema circuit list <project-dir>");
                return ExitCode::from(2);
            };
            match sema_runtime::list_circuit_runs(Path::new(project)) {
                Ok(runs) => {
                    for run in runs {
                        println!("{run}");
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("[sema] circuit list failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        "show" | "cancel" => {
            let (Some(project), Some(run_id)) = (args.get(1), args.get(2)) else {
                eprintln!("usage: sema circuit {action} <project-dir> <run-id>");
                return ExitCode::from(2);
            };
            let result = if action == "show" {
                sema_runtime::show_circuit_run(Path::new(project), run_id).map(|state| {
                    print!("{state}");
                })
            } else {
                sema_runtime::cancel_circuit_run(Path::new(project), run_id)
            };
            match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("[sema] circuit {action} failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            eprintln!(
                "usage: sema circuit <run|resume|signal|checkpoints|fork|list|show|cancel> ..."
            );
            ExitCode::from(2)
        }
    }
}

/// `sema infer --gguf <path> --tokenizer <path> --prompt "..."` — real local
/// GGUF inference on the GPU (Metal) / CPU. Requires the `real-model` feature
/// (candle backend, §5.33); a default build prints how to enable it.
#[cfg(feature = "real-model")]
fn cmd_infer(args: &[String]) -> ExitCode {
    let options = match sema_model::InferenceOptions::parse(args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("[sema] {error}");
            eprintln!("usage: sema infer --gguf <path> --tokenizer <path> --prompt \"...\" [--max N] [--temp T]");
            return ExitCode::from(2);
        }
    };
    let artifacts = match sema_model::validate_artifacts(&options.gguf, &options.tokenizer) {
        Ok(artifacts) => artifacts,
        Err(error) => {
            eprintln!("[sema] {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut model = match sema_model::LocalModel::load(&options.gguf, &options.tokenizer) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("[sema] ModelLoadError: {e:#}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!(
        "[sema] GGUF v{} ({} bytes), tokenizer {} bytes, device {}",
        artifacts.gguf_version, artifacts.gguf_bytes, artifacts.tokenizer_bytes, model.device_kind
    );
    match model.generate(
        &options.prompt,
        options.max_tokens,
        options.temperature,
        options.seed,
    ) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("[sema] ModelGenerationError: {e:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(feature = "real-model"))]
fn cmd_infer(_args: &[String]) -> ExitCode {
    eprintln!(
        "sema infer needs the real-model backend. Rebuild with:\n  \
         cargo build --release -p sema-cli --features real-model\n\
         (links the candle GPU/CPU backend, §5.33)"
    );
    ExitCode::from(2)
}

fn cmd_vm(args: &[String]) -> ExitCode {
    if args != ["coverage"] {
        eprintln!("usage: sema vm coverage");
        return ExitCode::from(2);
    }
    println!("construct\texecution\tnote");
    for row in sema_runtime::vm_construct_coverage() {
        println!("{}\t{}\t{}", row.construct, row.execution, row.note);
    }
    ExitCode::SUCCESS
}

fn cmd_run(args: &[String]) -> ExitCode {
    let split = args.iter().position(|argument| argument == "--");
    let runner_args = split.map_or(args, |index| &args[..index]);
    let program_args = split.map_or(&[][..], |index| &args[index + 1..]);
    // Governance flags map to the env vars the runtime reads at load (governor.rs).
    // The Cortex launcher may set the same env vars directly instead.
    fn opt(args: &[String], flag: &str) -> Option<String> {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    }
    if let Some(v) = opt(runner_args, "--policy-snapshot") {
        std::env::set_var("SEMA_POLICY_SNAPSHOT", v);
    }
    if let Some(v) = opt(runner_args, "--posture") {
        std::env::set_var("SEMA_POSTURE", v);
    }
    if let Some(v) = opt(runner_args, "--policy-endpoint") {
        std::env::set_var("SEMA_POLICY_ENDPOINT", v);
    }
    // Positional project dir: skip flags AND their consumed values.
    const FLAGS_WITH_VALUE: &[&str] = &["--policy-snapshot", "--posture", "--policy-endpoint"];
    let mut dir: Option<&String> = None;
    let mut i = 0;
    while i < runner_args.len() {
        let a = &runner_args[i];
        if a.starts_with("--") {
            i += if FLAGS_WITH_VALUE.contains(&a.as_str()) {
                2
            } else {
                1
            };
            continue;
        }
        dir = Some(a);
        break;
    }
    let Some(dir) = dir else {
        eprintln!("usage: sema run <project-dir> [--vm] [--execution-report] [--guidance] [--posture <id>] [--policy-snapshot <file>] [--policy-endpoint <sock>] [-- <program-args...>]");
        return ExitCode::from(2);
    };
    let vm_requested = runner_args.iter().any(|argument| argument == "--vm");
    let execution_report = runner_args
        .iter()
        .any(|argument| argument == "--execution-report");
    let guidance = if runner_args.iter().any(|argument| argument == "--guidance") {
        match sema_runtime::loader::static_lint_options(Path::new(dir)) {
            Ok(mut options) => {
                options.enabled = true;
                Some(options)
            }
            Err(error) => {
                eprintln!("[sema] guidance configuration: {error}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    let result = if vm_requested {
        sema_runtime::run_project_vm_with_args(Path::new(dir), true, program_args)
    } else {
        sema_runtime::run_project_with_args(Path::new(dir), program_args)
    };
    match result {
        Ok(outcome) => {
            let styled = style::styled(style::Stream::Stderr);
            let plain = if sema_runtime::JOURNAL_AVAILABLE {
                let path = outcome
                    .journal_path()
                    .expect("journal availability and runtime outcome must agree");
                format!(
                    "[sema] {} completed; journal at {}",
                    outcome.project,
                    path.display()
                )
            } else {
                format!(
                    "[sema] {} completed; journaling disabled at compile time",
                    outcome.project
                )
            };
            eprintln!(
                "\n{}",
                style::status(style::GLYPH_OK, style::OK, &plain, styled)
            );
            if execution_report || outcome.execution_coverage.vm_requested {
                eprintln!("[sema] execution {}", outcome.execution_coverage.summary());
                for function in &outcome.execution_coverage.functions {
                    let reason = function.interpreter_only_reason.as_deref().unwrap_or("-");
                    eprintln!(
                        "[sema] execution {}.{} bytecode={} tree_walker={} vm_fallback={} model={} foreign={} interpreter_only={}",
                        function.module,
                        function.function,
                        function.bytecode_calls,
                        function.tree_walker_calls,
                        function.vm_fallback_calls,
                        function.model_calls,
                        function.foreign_calls,
                        reason
                    );
                }
            }
            if let Some(options) = &guidance {
                match lint::runtime_report(&outcome, options) {
                    Ok(report) => eprintln!("[sema] guidance {report}"),
                    Err(error) => {
                        eprintln!("[sema] program completed, but guidance reporting failed: {error}; do not rerun effects automatically");
                        return ExitCode::FAILURE;
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Err(msg) => {
            if let Some(help) = msg.strip_prefix("ArgParseHelp: ") {
                println!("{help}");
                return ExitCode::SUCCESS;
            }
            eprintln!(
                "{}",
                style::status(
                    style::GLYPH_ERROR,
                    style::ERROR,
                    &format!("[sema] run failed: {msg}"),
                    style::styled(style::Stream::Stderr)
                )
            );
            if guidance.is_some() {
                eprintln!("[sema] guidance unavailable: this failed run did not return complete per-callable execution coverage");
            }
            ExitCode::FAILURE
        }
    }
}

const ASSURE_USAGE: &str = "usage: sema assure <project-dir> [--grade bronze|silver|gold]";

/// `sema assure <project> [--grade bronze|silver|gold]` — the verification engine:
/// runs `test` blocks, fuzzes `ensure` properties, and (at gold) mutation-tests.
///
/// `--grade` is optional and stays optional all the way into the engine: its
/// absence means "the project decides" (manifest `[assurance] default` < module
/// `assure` < per-function `@assure`), and only an explicitly supplied flag
/// overrides those. Substituting a default here would make every run look like
/// an explicit request and silently outrank the manifest.
fn cmd_assure(args: &[String]) -> ExitCode {
    let mut grade = None;
    let mut dir = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            // Consume the flag's value here; otherwise `--grade gold <dir>`
            // reads `gold` as the project directory.
            "--grade" => {
                let Some(value) = rest.next() else {
                    eprintln!(
                        "[sema assure] --grade requires a grade; expected one of {}",
                        sema_runtime::GRADE_NAMES.join(", ")
                    );
                    eprintln!("{ASSURE_USAGE}");
                    return ExitCode::from(2);
                };
                match sema_runtime::Grade::parse_flag(value) {
                    Ok(parsed) => grade = Some(parsed),
                    Err(error) => {
                        eprintln!("[sema assure] {error}");
                        eprintln!("{ASSURE_USAGE}");
                        return ExitCode::from(2);
                    }
                }
            }
            other if other.starts_with("--") => {
                eprintln!("[sema assure] unknown option {other:?}");
                eprintln!("{ASSURE_USAGE}");
                return ExitCode::from(2);
            }
            other if dir.is_none() => dir = Some(other),
            other => {
                eprintln!("[sema assure] unexpected argument {other:?}");
                eprintln!("{ASSURE_USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(dir) = dir else {
        eprintln!("{ASSURE_USAGE}");
        return ExitCode::from(2);
    };
    match sema_runtime::run_assure(Path::new(dir), grade) {
        Ok(report) => {
            let styled = style::styled(style::Stream::Stdout);
            for line in assure_lines(&report, styled) {
                println!("{line}");
            }
            if report.pass {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("[sema assure] error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Human-facing assure report lines. Unstyled they are the exact historical
/// byte layout (fixture-tested); on a TTY the same content gains colour,
/// glyph accents, and a box drawn in the verdict colour.
fn assure_lines(report: &sema_runtime::AssureReport, styled: bool) -> Vec<String> {
    let tp = report
        .tests
        .iter()
        .filter(|test| test.outcome.passed())
        .count();
    let pp = report
        .properties
        .iter()
        .filter(|(_, _, cx)| cx.is_none())
        .count();
    // Trait laws ride the `properties` channel so they grade like `ensure`
    // postconditions; surface their own tally so a run says at a glance whether
    // any law ran. "No counterexample" is the whole claim — a property test
    // falsifies, it never proves.
    let laws: Vec<_> = report
        .properties
        .iter()
        .filter(|(name, _, _)| name.starts_with(sema_runtime::LAW_PROPERTY_PREFIX))
        .collect();
    let laws_held = laws.iter().filter(|(_, _, cx)| cx.is_none()).count();
    let law_summary = (!laws.is_empty()).then(|| {
        format!(
            "  trait laws: {laws_held}/{} with no counterexample found",
            laws.len()
        )
    });
    // A passing law row must never read as a proof: property testing looks for
    // a counterexample and reports not having found one.
    let held_detail = |name: &str, cases: usize| {
        if name.starts_with(sema_runtime::LAW_PROPERTY_PREFIX) {
            format!("{name}: no counterexample found in {cases} cases")
        } else {
            format!("{name}: {cases} cases")
        }
    };
    let mutation = report.mutation.map(|(killed, total)| {
        let pct = if total == 0 {
            0.0
        } else {
            killed as f64 / total as f64 * 100.0
        };
        (
            killed,
            total,
            report.mutation_eligible.unwrap_or(total),
            pct,
        )
    });
    let verdict = match report.status.as_str() {
        "green" => "PASS",
        "amber" => "INCOMPLETE",
        _ => "FAIL",
    };
    if !styled {
        let mut lines = vec![
            format!("[sema assure] grade: {}", report.grade),
            format!("  tests: {}/{} passed", tp, report.tests.len()),
        ];
        for test in &report.tests {
            if !test.outcome.passed() {
                lines.push(format!("    ✗ {}: {}", test.name, test.detail));
            }
        }
        lines.push(format!(
            "  properties: {}/{} held",
            pp,
            report.properties.len()
        ));
        for (f, cases, cx) in &report.properties {
            match cx {
                Some(c) => lines.push(format!("    ✗ {f}: falsified — {c}")),
                None => lines.push(format!("    ✓ {}", held_detail(f, *cases))),
            }
        }
        if let Some(summary) = &law_summary {
            lines.push(summary.clone());
        }
        if !report.inadequacies.is_empty() {
            lines.push(format!(
                "  inadequate evidence: {} item{}",
                report.inadequacies.len(),
                if report.inadequacies.len() == 1 {
                    ""
                } else {
                    "s"
                }
            ));
            for (subject, detail) in &report.inadequacies {
                lines.push(format!("    ⚠ {subject}: incomplete — {detail}"));
            }
        }
        if let Some((killed, total, eligible, pct)) = mutation {
            let sampled = if eligible > total {
                format!("; sampled {total}/{eligible} eligible")
            } else {
                String::new()
            };
            lines.push(format!(
                "  mutation adequacy: {killed}/{total} mutants killed ({pct:.0}%{sampled})"
            ));
        }
        for (name, killed, sampled, eligible) in &report.mutation_targets {
            let pct = if *sampled == 0 {
                0.0
            } else {
                *killed as f64 / *sampled as f64 * 100.0
            };
            lines.push(format!(
                "    target {name}: {killed}/{sampled} killed ({pct:.0}%; sampled {sampled}/{eligible} eligible)"
            ));
        }
        lines.push(format!("[sema assure] {verdict} ({})", report.grade));
        return lines;
    }
    let (color, glyph) = match report.status.as_str() {
        "green" => (style::OK, style::GLYPH_OK),
        "amber" => (style::WARN, style::GLYPH_WARN),
        _ => (style::ERROR, style::GLYPH_ERROR),
    };
    let ok_glyph = style::paint(style::GLYPH_OK, style::OK, true, true);
    let bad_glyph = style::paint(style::GLYPH_ERROR, style::ERROR, true, true);
    let mut inner = vec![
        style::paint(
            &format!("[sema assure] grade: {}", report.grade),
            style::MUTED,
            false,
            true,
        ),
        style::paint(
            &format!("  tests: {}/{} passed", tp, report.tests.len()),
            style::TEXT,
            false,
            true,
        ),
    ];
    for test in &report.tests {
        if !test.outcome.passed() {
            inner.push(format!(
                "    {bad_glyph} {}",
                style::paint(
                    &format!("{}: {}", test.name, test.detail),
                    style::ERROR,
                    false,
                    true
                )
            ));
        }
    }
    inner.push(style::paint(
        &format!("  properties: {}/{} held", pp, report.properties.len()),
        style::TEXT,
        false,
        true,
    ));
    for (f, cases, cx) in &report.properties {
        match cx {
            Some(c) => inner.push(format!(
                "    {bad_glyph} {}",
                style::paint(&format!("{f}: falsified — {c}"), style::ERROR, false, true)
            )),
            None => inner.push(format!(
                "    {ok_glyph} {}",
                style::paint(&held_detail(f, *cases), style::TEXT, false, true)
            )),
        }
    }
    if let Some(summary) = &law_summary {
        inner.push(style::paint(summary, style::TEXT, false, true));
    }
    if !report.inadequacies.is_empty() {
        inner.push(style::paint(
            &format!(
                "  inadequate evidence: {} item{}",
                report.inadequacies.len(),
                if report.inadequacies.len() == 1 {
                    ""
                } else {
                    "s"
                }
            ),
            style::WARN,
            false,
            true,
        ));
        let warn_glyph = style::paint(style::GLYPH_WARN, style::WARN, true, true);
        for (subject, detail) in &report.inadequacies {
            inner.push(format!(
                "    {warn_glyph} {}",
                style::paint(
                    &format!("{subject}: incomplete — {detail}"),
                    style::WARN,
                    false,
                    true,
                )
            ));
        }
    }
    if let Some((killed, total, eligible, pct)) = mutation {
        let sampled = if eligible > total {
            format!("; sampled {total}/{eligible} eligible")
        } else {
            String::new()
        };
        inner.push(style::paint(
            &format!("  mutation adequacy: {killed}/{total} mutants killed ({pct:.0}%{sampled})"),
            style::TEXT,
            false,
            true,
        ));
    }
    for (name, killed, sampled, eligible) in &report.mutation_targets {
        let pct = if *sampled == 0 {
            0.0
        } else {
            *killed as f64 / *sampled as f64 * 100.0
        };
        inner.push(style::paint(
            &format!(
                "    target {name}: {killed}/{sampled} killed ({pct:.0}%; sampled {sampled}/{eligible} eligible)"
            ),
            style::TEXT,
            false,
            true,
        ));
    }
    inner.push(style::status(
        glyph,
        color,
        &format!("[sema assure] {verdict} ({})", report.grade),
        true,
    ));
    style::boxed(&inner, color, true)
}

fn cmd_check(args: &[String]) -> ExitCode {
    let targets: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    if targets.is_empty() {
        eprintln!("usage: sema check <project-dir | files...>");
        return ExitCode::from(2);
    }
    let mut diags = Vec::new();
    for target in targets {
        let path = Path::new(target);
        if path.is_dir() {
            match sema_runtime::check::check_project(path) {
                Ok(d) => diags.extend(d),
                Err(e) => {
                    eprintln!("[sema] check error: {e}");
                    return ExitCode::FAILURE;
                }
            }
        } else {
            diags.extend(sema_runtime::check::check_file(path));
        }
    }
    let styled = style::styled(style::Stream::Stderr);
    if diags.is_empty() {
        eprintln!(
            "{}",
            style::status(
                style::GLYPH_OK,
                style::OK,
                "[sema] check: no problems found",
                styled
            )
        );
        return ExitCode::SUCCESS;
    }
    use sema_runtime::check::Severity;
    let mut errors = 0usize;
    for d in &diags {
        if d.severity == Severity::Error {
            errors += 1;
        }
        let color = match d.severity {
            Severity::Error => style::ERROR,
            Severity::Warning => style::WARN,
        };
        eprintln!(
            "{}:{}:{}: {}: {}",
            d.file,
            d.line,
            d.col,
            style::paint(d.severity.label(), color, true, styled),
            d.message
        );
    }
    // Warnings alone (e.g. a bronze `!{*}` escape hatch) do not fail the check.
    if errors == 0 {
        eprintln!(
            "{}",
            style::status(
                style::GLYPH_WARN,
                style::WARN,
                &format!("[sema] check: {} warning(s), no errors", diags.len()),
                styled
            )
        );
        return ExitCode::SUCCESS;
    }
    ExitCode::FAILURE
}

fn cmd_parse(files: &[String]) -> ExitCode {
    let mut failed = 0usize;
    let dump = files.iter().any(|f| f == "--ast");
    for file in files.iter().filter(|f| !f.starts_with("--")) {
        let src = match std::fs::read_to_string(Path::new(file)) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("{file}: read error: {e}");
                failed += 1;
                continue;
            }
        };
        match sema_core::parser::parse(&src) {
            Ok(module) => {
                if dump {
                    println!("{module:#?}");
                } else {
                    println!("{file}: OK ({} decls)", module.decls.len());
                }
            }
            Err(e) => {
                let map = SourceMap::new(&src);
                let (line, col) = map.locate(e.span.start);
                eprintln!("{file}:{line}:{col}: parse error: {}", e.message);
                eprintln!("    {}", map.line_text(&src, line));
                failed += 1;
            }
        }
    }
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn cmd_tokens(files: &[String]) -> ExitCode {
    let mut failed = 0usize;
    let quiet = files.iter().any(|f| f == "--quiet");
    for file in files.iter().filter(|f| !f.starts_with("--")) {
        let src = match std::fs::read_to_string(Path::new(file)) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("{file}: read error: {e}");
                failed += 1;
                continue;
            }
        };
        match lexer::lex(&src) {
            Ok(toks) => {
                if quiet {
                    println!("{file}: OK ({} tokens)", toks.len());
                } else {
                    for t in &toks {
                        println!("{:?}", t.tok);
                    }
                }
            }
            Err(e) => {
                let map = SourceMap::new(&src);
                let (line, col) = map.locate(e.span.start);
                eprintln!("{file}:{line}:{col}: lex error: {}", e.message);
                eprintln!("    {}", map.line_text(&src, line));
                failed += 1;
            }
        }
    }
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    //! Byte-stability fixtures: with styling OFF (every piped/non-TTY run),
    //! the human printers must produce the exact pre-styling strings. These
    //! fixtures were captured from the CLI before the Cortex restyle landed.

    use super::*;

    fn report(pass: bool) -> sema_runtime::AssureReport {
        sema_runtime::AssureReport {
            tests: vec![
                sema_runtime::TestReport {
                    name: "answer".into(),
                    outcome: sema_runtime::TestOutcome::Passed,
                    detail: "ok".into(),
                },
                sema_runtime::TestReport {
                    name: "broken".into(),
                    outcome: if pass {
                        sema_runtime::TestOutcome::Passed
                    } else {
                        sema_runtime::TestOutcome::Errored
                    },
                    detail: "assert failed".into(),
                },
            ],
            properties: vec![
                ("prop_total".into(), 64, None),
                (
                    "prop_bad".into(),
                    12,
                    if pass { None } else { Some("x = -1".into()) },
                ),
            ],
            mutation: Some((3, 4)),
            mutation_eligible: Some(4),
            mutation_targets: Vec::new(),
            inadequacies: Vec::new(),
            budget: sema_runtime::AssureBudgetReport {
                executions_used: 130,
                executions_max: 100_000,
                exhausted: false,
            },
            status: if pass { "green" } else { "red" }.into(),
            grade: "silver".into(),
            pass,
        }
    }

    #[test]
    fn usage_line_is_byte_stable() {
        assert_eq!(
            USAGE,
            "usage: sema <tokens|parse|check|lint|run|vm|circuit|debug|lean|infer|doc|assure|repl|dap|add|remove|list|lsp> <args>"
        );
    }

    #[test]
    fn check_summaries_are_byte_stable_unstyled() {
        assert_eq!(
            style::status(
                style::GLYPH_OK,
                style::OK,
                "[sema] check: no problems found",
                false
            ),
            "[sema] check: no problems found"
        );
        assert_eq!(
            style::status(
                style::GLYPH_WARN,
                style::WARN,
                &format!("[sema] check: {} warning(s), no errors", 3),
                false
            ),
            "[sema] check: 3 warning(s), no errors"
        );
        // The per-diagnostic severity label passes through untouched.
        assert_eq!(style::paint("warning", style::WARN, true, false), "warning");
        assert_eq!(style::paint("error", style::ERROR, true, false), "error");
    }

    #[test]
    fn run_summaries_are_byte_stable_unstyled() {
        assert_eq!(
            style::status(
                style::GLYPH_OK,
                style::OK,
                "[sema] proj completed; journal at /tmp/j.jsonl",
                false
            ),
            "[sema] proj completed; journal at /tmp/j.jsonl"
        );
        assert_eq!(
            style::status(
                style::GLYPH_ERROR,
                style::ERROR,
                "[sema] run failed: boom",
                false
            ),
            "[sema] run failed: boom"
        );
    }

    #[test]
    fn assure_pass_block_is_byte_stable_unstyled() {
        assert_eq!(
            assure_lines(&report(true), false),
            vec![
                "[sema assure] grade: silver".to_string(),
                "  tests: 2/2 passed".to_string(),
                "  properties: 2/2 held".to_string(),
                "    ✓ prop_total: 64 cases".to_string(),
                "    ✓ prop_bad: 12 cases".to_string(),
                "  mutation adequacy: 3/4 mutants killed (75%)".to_string(),
                "[sema assure] PASS (silver)".to_string(),
            ]
        );
    }

    #[test]
    fn assure_fail_block_is_byte_stable_unstyled() {
        assert_eq!(
            assure_lines(&report(false), false),
            vec![
                "[sema assure] grade: silver".to_string(),
                "  tests: 1/2 passed".to_string(),
                "    ✗ broken: assert failed".to_string(),
                "  properties: 1/2 held".to_string(),
                "    ✓ prop_total: 64 cases".to_string(),
                "    ✗ prop_bad: falsified — x = -1".to_string(),
                "  mutation adequacy: 3/4 mutants killed (75%)".to_string(),
                "[sema assure] FAIL (silver)".to_string(),
            ]
        );
    }

    #[test]
    fn assure_styled_block_is_boxed_in_verdict_colour() {
        let pass = assure_lines(&report(true), true);
        let first = style::strip_sgr(&pass[0]);
        let last = style::strip_sgr(pass.last().unwrap());
        assert!(first.starts_with('╭') && first.ends_with('╮'), "{first}");
        assert!(last.starts_with('╰') && last.ends_with('╯'), "{last}");
        let widths: Vec<usize> = pass.iter().map(|l| style::visible_len(l)).collect();
        assert!(widths.iter().all(|w| *w == widths[0]), "{widths:?}");
        let flat = pass.join("\n");
        assert!(flat.contains("[sema assure] PASS (silver)"));
        let fail = assure_lines(&report(false), true).join("\n");
        assert!(fail.contains("[sema assure] FAIL (silver)"));
        assert!(fail.contains("falsified — x = -1"));
    }

    #[test]
    fn assure_amber_is_reported_as_incomplete_not_falsified() {
        let mut incomplete = report(true);
        incomplete.pass = false;
        incomplete.status = "amber".into();
        incomplete.inadequacies = vec![(
            "identity".into(),
            "unsupported generated parameter domain".into(),
        )];

        let lines = assure_lines(&incomplete, false).join("\n");

        assert!(lines.contains("identity: incomplete"));
        assert!(lines.contains("[sema assure] INCOMPLETE (silver)"));
        assert!(!lines.contains("identity: falsified"));
    }
}
