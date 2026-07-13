//! `sema-model` — real local GGUF inference on GPU/CPU.

use std::process::ExitCode;

use sema_model::InferenceOptions;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let options = match InferenceOptions::parse(&args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("{error}");
            eprintln!("usage: sema-model --gguf <path> --tokenizer <path> --prompt \"...\" [--max N] [--temp T]");
            return ExitCode::from(2);
        }
    };
    let artifacts = match sema_model::validate_artifacts(&options.gguf, &options.tokenizer) {
        Ok(artifacts) => artifacts,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let load_started = std::time::Instant::now();
    let mut model = match sema_model::LocalModel::load(&options.gguf, &options.tokenizer) {
        Ok(model) => model,
        Err(error) => {
            eprintln!("ModelLoadError: {error:#}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!(
        "[sema-model] GGUF v{} ({} bytes), tokenizer {} bytes, loaded on {} in {:.1}s",
        artifacts.gguf_version,
        artifacts.gguf_bytes,
        artifacts.tokenizer_bytes,
        model.device_kind,
        load_started.elapsed().as_secs_f64()
    );
    let started = std::time::Instant::now();
    match model.generate(
        &options.prompt,
        options.max_tokens,
        options.temperature,
        options.seed,
    ) {
        Ok(text) => {
            let seconds = started.elapsed().as_secs_f64();
            println!("{text}");
            eprintln!(
                "[sema-model] generated ~{} tokens in {:.2}s ({:.1} tok/s)",
                options.max_tokens,
                seconds,
                options.max_tokens as f64 / seconds.max(1e-6)
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("ModelGenerationError: {error:#}");
            ExitCode::FAILURE
        }
    }
}
