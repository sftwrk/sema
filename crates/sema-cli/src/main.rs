//! The `sema` command. Subcommands grow with the milestones:
//! tokens (M-A), ast/check (M-B/M-C), run (M-D).

use std::path::Path;
use std::process::ExitCode;

use sema_core::lexer;
use sema_core::span::SourceMap;

mod doc;
mod pkg;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("tokens") => cmd_tokens(&args[1..]),
        Some("parse") => cmd_parse(&args[1..]),
        Some("run") => cmd_run(&args[1..]),
        Some("check") => cmd_check(&args[1..]),
        Some("infer") => cmd_infer(&args[1..]),
        Some("doc") => doc::cmd_doc(&args[1..]),
        Some("assure") => cmd_assure(&args[1..]),
        Some("circuit") => cmd_circuit(&args[1..]),
        Some("debug") => cmd_debug(&args[1..]),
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
        Some("lsp") => {
            // `sema lsp [--stdio]` — the editor-facing language server.
            sema_lsp::run();
            ExitCode::SUCCESS
        }
        Some("--version") | Some("-V") => {
            println!("sema {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: sema <tokens|parse|check|run|circuit|debug|infer|doc|assure|repl|dap|add|remove|list|lsp> <args>");
            ExitCode::from(2)
        }
    }
}

const DEBUG_USAGE: &str = "usage: sema debug serve <run-dir|project-dir> [--latest] [--port N]\n       sema debug run <project-dir> [--port N]\n       sema debug replay <project-dir> --against <run-dir>";

/// Post-mortem serving, live run + serve, and deterministic replay
/// verification for one run store.
fn cmd_debug(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("serve") => cmd_debug_serve(&args[1..]),
        Some("run") => cmd_debug_run(&args[1..]),
        Some("replay") => cmd_debug_replay(&args[1..]),
        _ => {
            eprintln!("{DEBUG_USAGE}");
            ExitCode::from(2)
        }
    }
}

/// Serve one completed or active run's manifest and journal over loopback.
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
        eprintln!("usage: sema circuit <run|resume|list|show|cancel> ...");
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
            eprintln!("usage: sema circuit <run|resume|list|show|cancel> ...");
            ExitCode::from(2)
        }
    }
}

/// `sema infer --gguf <path> --tokenizer <path> --prompt "..."` — real local
/// GGUF inference on the GPU (Metal) / CPU. Requires the `real-model` feature
/// (candle backend, §5.33); a default build prints how to enable it.
#[cfg(feature = "real-model")]
fn cmd_infer(args: &[String]) -> ExitCode {
    fn opt(args: &[String], flag: &str, default: &str) -> String {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
            .unwrap_or_else(|| default.to_string())
    }
    let gguf = opt(args, "--gguf", "");
    let tok = opt(args, "--tokenizer", "");
    let prompt = opt(args, "--prompt", "Hello");
    let max: usize = opt(args, "--max", "64").parse().unwrap_or(64);
    let temp: f64 = opt(args, "--temp", "0.0").parse().unwrap_or(0.0);
    let seed: u64 = opt(args, "--seed", "42").parse().unwrap_or(42);
    if gguf.is_empty() || tok.is_empty() {
        eprintln!("usage: sema infer --gguf <path> --tokenizer <path> --prompt \"...\" [--max N] [--temp T]");
        return ExitCode::from(2);
    }
    let mut model = match sema_model::LocalModel::load(&gguf, &tok) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("[sema] model load failed: {e:?}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!("[sema] model on {}", model.device_kind);
    match model.generate(&prompt, max, temp, seed) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("[sema] generation failed: {e:?}");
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

fn cmd_run(args: &[String]) -> ExitCode {
    // Governance flags map to the env vars the runtime reads at load (governor.rs).
    // The Cortex launcher may set the same env vars directly instead.
    fn opt(args: &[String], flag: &str) -> Option<String> {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    }
    if let Some(v) = opt(args, "--policy-snapshot") {
        std::env::set_var("SEMA_POLICY_SNAPSHOT", v);
    }
    if let Some(v) = opt(args, "--posture") {
        std::env::set_var("SEMA_POSTURE", v);
    }
    if let Some(v) = opt(args, "--policy-endpoint") {
        std::env::set_var("SEMA_POLICY_ENDPOINT", v);
    }
    // Positional project dir: skip flags AND their consumed values.
    const FLAGS_WITH_VALUE: &[&str] = &["--policy-snapshot", "--posture", "--policy-endpoint"];
    let mut dir: Option<&String> = None;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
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
        eprintln!("usage: sema run <project-dir> [--posture <id>] [--policy-snapshot <file>] [--policy-endpoint <sock>]");
        return ExitCode::from(2);
    };
    match sema_runtime::run_project(Path::new(dir)) {
        Ok(outcome) => {
            eprintln!(
                "\n[sema] {} completed; journal at {}",
                outcome.project,
                outcome.journal_path.display()
            );
            ExitCode::SUCCESS
        }
        Err(msg) => {
            eprintln!("[sema] run failed: {msg}");
            ExitCode::FAILURE
        }
    }
}

/// `sema assure <project> [--grade bronze|silver|gold]` — the verification engine:
/// runs `test` blocks, fuzzes `ensure` properties, and (at gold) mutation-tests.
fn cmd_assure(args: &[String]) -> ExitCode {
    let Some(dir) = args.iter().find(|a| !a.starts_with("--")) else {
        eprintln!("usage: sema assure <project-dir> [--grade bronze|silver|gold]");
        return ExitCode::from(2);
    };
    let grade = args
        .iter()
        .position(|a| a == "--grade")
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
        .unwrap_or("silver");
    match sema_runtime::run_assure(Path::new(dir), grade) {
        Ok(report) => {
            let tp = report.tests.iter().filter(|(_, ok, _)| *ok).count();
            println!("[sema assure] grade: {}", report.grade);
            println!("  tests: {}/{} passed", tp, report.tests.len());
            for (name, ok, detail) in &report.tests {
                if !ok {
                    println!("    ✗ {name}: {detail}");
                }
            }
            let pp = report
                .properties
                .iter()
                .filter(|(_, _, cx)| cx.is_none())
                .count();
            println!("  properties: {}/{} held", pp, report.properties.len());
            for (f, cases, cx) in &report.properties {
                match cx {
                    Some(c) => println!("    ✗ {f}: falsified — {c}"),
                    None => println!("    ✓ {f}: {cases} cases"),
                }
            }
            if let Some((killed, total)) = report.mutation {
                let pct = if total == 0 {
                    100.0
                } else {
                    killed as f64 / total as f64 * 100.0
                };
                println!("  mutation adequacy: {killed}/{total} mutants killed ({pct:.0}%)");
            }
            if report.pass {
                println!("[sema assure] PASS ({})", report.grade);
                ExitCode::SUCCESS
            } else {
                println!("[sema assure] FAIL ({})", report.grade);
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("[sema assure] error: {e}");
            ExitCode::FAILURE
        }
    }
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
    if diags.is_empty() {
        eprintln!("[sema] check: no problems found");
        return ExitCode::SUCCESS;
    }
    use sema_runtime::check::Severity;
    let mut errors = 0usize;
    for d in &diags {
        if d.severity == Severity::Error {
            errors += 1;
        }
        eprintln!(
            "{}:{}:{}: {}: {}",
            d.file,
            d.line,
            d.col,
            d.severity.label(),
            d.message
        );
    }
    // Warnings alone (e.g. a bronze `!{*}` escape hatch) do not fail the check.
    if errors == 0 {
        eprintln!("[sema] check: {} warning(s), no errors", diags.len());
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
