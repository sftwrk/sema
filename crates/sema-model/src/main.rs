//! `sema-model` — real local GGUF inference on GPU/CPU. Proves the non-mock
//! model backend (LANGUAGE §5.33). Usage:
//!   sema-model --gguf <path> --tokenizer <path> --prompt "..." [--max N] [--temp T]

use std::process::ExitCode;

fn arg(args: &[String], flag: &str, default: &str) -> String {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
        .unwrap_or_else(|| default.to_string())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let gguf = arg(&args, "--gguf", "");
    let tok = arg(&args, "--tokenizer", "");
    let prompt = arg(&args, "--prompt", "Hello");
    let max: usize = arg(&args, "--max", "64").parse().unwrap_or(64);
    let temp: f64 = arg(&args, "--temp", "0.0").parse().unwrap_or(0.0);
    let seed: u64 = arg(&args, "--seed", "42").parse().unwrap_or(42);

    if gguf.is_empty() || tok.is_empty() {
        eprintln!("usage: sema-model --gguf <path> --tokenizer <path> --prompt \"...\" [--max N] [--temp T]");
        return ExitCode::from(2);
    }

    let t0 = std::time::Instant::now();
    let mut model = match sema_model::LocalModel::load(&gguf, &tok) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("load failed: {e:?}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!(
        "[sema-model] loaded on {} in {:.1}s",
        model.device_kind,
        t0.elapsed().as_secs_f64()
    );

    let g0 = std::time::Instant::now();
    match model.generate(&prompt, max, temp, seed) {
        Ok(text) => {
            let secs = g0.elapsed().as_secs_f64();
            println!("{text}");
            eprintln!(
                "[sema-model] generated ~{} tokens in {:.2}s ({:.1} tok/s)",
                max,
                secs,
                max as f64 / secs.max(1e-6)
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("generation failed: {e:?}");
            ExitCode::FAILURE
        }
    }
}
