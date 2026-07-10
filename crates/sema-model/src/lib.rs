//! Real local model inference for Sema (LANGUAGE §5.33): loads a quantized
//! GGUF language model and generates text on the GPU (Apple Metal) when
//! available, else CPU. This is the non-mock model engine — the honest backend
//! behind `simulate`/`~=`/`semantic.*` once a model is configured. Built on
//! `candle` (pure-Rust tensors + kernels), no Python.

use anyhow::{Context, Result};
use candle_core::quantized::gguf_file;
use candle_core::Device;
use candle_transformers::generation::{LogitsProcessor, Sampling};
use candle_transformers::models::quantized_llama::ModelWeights;
use tokenizers::Tokenizer;

mod embed;
mod ocr;
mod stt;
mod vision;
mod vqa;
pub use embed::LocalEmbedder;
pub use ocr::LocalOcr;
pub use stt::LocalTranscriber;
pub use vision::LocalCaptioner;
pub use vqa::LocalVqa;

/// A loaded GGUF model ready for generation, pinned to a device.
pub struct LocalModel {
    model: ModelWeights,
    tokenizer: Tokenizer,
    device: Device,
    eos: u32,
    pub device_kind: &'static str,
}

/// Fetch a file from a HuggingFace repo. Uses hf-hub (cached), with a `curl`
/// fallback for large LFS files that hf-hub 0.3 mishandles (a
/// `RelativeUrlWithoutBase` on the LFS redirect) — the fallback caches under
/// `~/.cache/sema/models/<repo>/`.
pub fn hf_file(repo_id: &str, file: &str) -> Result<std::path::PathBuf> {
    let api = hf_hub::api::sync::Api::new()?;
    let repo = api.repo(hf_hub::Repo::new(
        repo_id.to_string(),
        hf_hub::RepoType::Model,
    ));
    if let Ok(p) = repo.get(file) {
        return Ok(p);
    }
    // Fallback: curl the resolve URL (follows the LFS redirect).
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let dir = std::path::Path::new(&home)
        .join(".cache/sema/models")
        .join(repo_id.replace('/', "_"));
    std::fs::create_dir_all(&dir).ok();
    let dest = dir.join(file.rsplit('/').next().unwrap_or(file));
    if !dest.exists() {
        let url = format!("https://huggingface.co/{repo_id}/resolve/main/{file}");
        let ok = std::process::Command::new("curl")
            .args(["-fsSL", "-o", &dest.to_string_lossy(), &url])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            anyhow::bail!("failed to download {file} from {repo_id}");
        }
    }
    Ok(dest)
}

/// Choose the best available device: Metal GPU, else CPU.
pub fn best_device() -> (Device, &'static str) {
    match Device::new_metal(0) {
        Ok(d) => (d, "metal-gpu"),
        Err(_) => (Device::Cpu, "cpu"),
    }
}

impl LocalModel {
    /// Load a llama-architecture GGUF plus its tokenizer.
    pub fn load(gguf_path: &str, tokenizer_path: &str) -> Result<LocalModel> {
        let (device, device_kind) = best_device();
        let mut file =
            std::fs::File::open(gguf_path).with_context(|| format!("open {gguf_path}"))?;
        let content = gguf_file::Content::read(&mut file)
            .with_context(|| format!("read gguf {gguf_path}"))?;
        let model = ModelWeights::from_gguf(content, &mut file, &device)
            .context("build model from gguf")?;
        let tokenizer = Tokenizer::from_file(tokenizer_path)
            .map_err(|e| anyhow::anyhow!("load tokenizer {tokenizer_path}: {e}"))?;
        let eos = tokenizer
            .token_to_id("</s>")
            .or_else(|| tokenizer.token_to_id("<|endoftext|>"))
            .unwrap_or(2);
        Ok(LocalModel {
            model,
            tokenizer,
            device,
            eos,
            device_kind,
        })
    }

    /// Generate up to `max_tokens` of continuation for `prompt` (greedy by
    /// default; `temperature > 0` samples). Deterministic given a fixed seed.
    pub fn generate(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f64,
        seed: u64,
    ) -> Result<String> {
        self.generate_stream(prompt, max_tokens, temperature, seed, |_| {})
    }

    /// Streaming generation: identical to `generate`, but `on_token` is called
    /// with each newly-decoded piece of text as it is produced (LANGUAGE §5.25) —
    /// so callers can show partial output live instead of waiting for the whole
    /// completion. Returns the full text. Tokens are decoded incrementally so
    /// multi-token characters emit correctly.
    pub fn generate_stream(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f64,
        seed: u64,
        mut on_token: impl FnMut(&str),
    ) -> Result<String> {
        let tokens = self
            .tokenizer
            .encode(prompt, true)
            .map_err(|e| anyhow::anyhow!("tokenize: {e}"))?;
        let mut all: Vec<u32> = tokens.get_ids().to_vec();

        let sampling = if temperature <= 0.0 {
            Sampling::ArgMax
        } else {
            Sampling::All { temperature }
        };
        let mut logits_proc = LogitsProcessor::from_sampling(seed, sampling);

        let mut out_tokens: Vec<u32> = Vec::new();
        let mut next = self.forward(&all, 0)?;
        let mut sampled = logits_proc.sample(&next)?;
        let start = all.len();
        // Incremental decode: emit the delta in the decoded string as each token
        // arrives (decoding token-by-token can split multibyte glyphs, so decode
        // the growing suffix and diff).
        let mut emitted = String::new();
        for index in 0..max_tokens {
            if sampled == self.eos {
                break;
            }
            out_tokens.push(sampled);
            all.push(sampled);
            if let Ok(piece) = self.tokenizer.decode(&out_tokens, true) {
                if piece.len() > emitted.len() && piece.is_char_boundary(emitted.len()) {
                    on_token(&piece[emitted.len()..]);
                    emitted = piece;
                }
            }
            next = self.forward(&[sampled], start + index)?;
            sampled = logits_proc.sample(&next)?;
        }
        let text = self
            .tokenizer
            .decode(&out_tokens, true)
            .map_err(|e| anyhow::anyhow!("decode: {e}"))?;
        Ok(text)
    }

    /// One forward step over `tokens` starting at position `pos`. `quantized_llama`
    /// returns only the last position's logits (`[1, vocab]`); squeeze the batch
    /// to a 1-D `[vocab]` distribution for sampling.
    fn forward(&mut self, tokens: &[u32], pos: usize) -> Result<candle_core::Tensor> {
        let input = candle_core::Tensor::new(tokens, &self.device)?.unsqueeze(0)?;
        let logits = self.model.forward(&input, pos)?;
        let logits = logits.squeeze(0)?;
        Ok(logits.to_dtype(candle_core::DType::F32)?)
    }
}
