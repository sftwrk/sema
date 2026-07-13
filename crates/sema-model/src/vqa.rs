//! Native visual question answering via candle moondream (LANGUAGE §5.43) — a
//! small vision-language model, zero Python. Uses the quantized (GGUF) moondream2
//! (SigLIP-style vision encoder + a Phi/MixFormer text decoder). The image is
//! encoded to visual tokens, prepended to the question, and the answer is decoded
//! autoregressively.

use anyhow::{Context, Result};
use candle_core::{DType, Device, Tensor};
use candle_transformers::models::moondream;
use candle_transformers::models::quantized_moondream;
use candle_transformers::quantized_var_builder::VarBuilder;
use tokenizers::Tokenizer;

pub struct LocalVqa {
    model: quantized_moondream::Model,
    tokenizer: Tokenizer,
    device: Device,
    pub device_kind: &'static str,
}

impl LocalVqa {
    /// Load quantized moondream. `repo_id` should hold a `model-q4_0.gguf` +
    /// `tokenizer.json` (default: santiagomed/candle-moondream).
    pub fn load(repo_id: &str) -> Result<LocalVqa> {
        let (device, device_kind) = crate::best_device();
        let gguf = crate::hf_file(repo_id, "model-q4_0.gguf").context("model-q4_0.gguf")?;
        let tokenizer = Tokenizer::from_file(crate::hf_file(repo_id, "tokenizer.json")?)
            .map_err(|e| anyhow::anyhow!("tokenizer: {e}"))?;
        let vb = VarBuilder::from_gguf(&gguf, &device)?;
        let model = quantized_moondream::Model::new(&moondream::Config::v2(), vb)?;
        Ok(LocalVqa {
            model,
            tokenizer,
            device,
            device_kind,
        })
    }

    /// Answer `question` about the image at `image_path` (greedy decode).
    pub fn answer(&mut self, image_path: &str, question: &str) -> Result<String> {
        if question.len() > crate::MAX_MODEL_TEXT_BYTES {
            anyhow::bail!(
                "ModelResourceError: VQA question is {} bytes; maximum is {}",
                question.len(),
                crate::MAX_MODEL_TEXT_BYTES
            );
        }
        let image = load_image_378(image_path, &self.device)?
            .unsqueeze(0)?
            .to_dtype(DType::F32)?;
        let img_embed = image.apply(self.model.vision_encoder())?;

        let prompt = format!("\n\nQuestion: {question}\n\nAnswer:");
        let tokens = self
            .tokenizer
            .encode(prompt, true)
            .map_err(|e| anyhow::anyhow!("encode: {e}"))?;
        if tokens.get_ids().len() > crate::MAX_MODEL_TEXT_TOKENS {
            anyhow::bail!(
                "ModelResourceError: VQA prompt is {} tokens; maximum is {}",
                tokens.get_ids().len(),
                crate::MAX_MODEL_TEXT_TOKENS
            );
        }
        let tokens = tokens.get_ids();
        let bos = self.tokenizer.token_to_id("<|endoftext|>").unwrap_or(50256);
        let eos = bos; // moondream ends on <|endoftext|>

        self.model.text_model.clear_kv_cache();
        let mut out: Vec<u32> = Vec::new();

        // First step: bos + image tokens + the question prompt.
        let bos_t = Tensor::new(&[bos], &self.device)?.unsqueeze(0)?;
        let prompt_t = Tensor::new(tokens, &self.device)?.unsqueeze(0)?;
        let mut logits = self
            .model
            .text_model
            .forward_with_img(&bos_t, &prompt_t, &img_embed)?;
        for _ in 0..128 {
            let next = logits.squeeze(0)?.argmax(0)?.to_scalar::<u32>()?;
            if next == eos {
                break;
            }
            out.push(next);
            let t = Tensor::new(&[next], &self.device)?.unsqueeze(0)?;
            logits = self.model.text_model.forward(&t)?;
        }
        let text = self
            .tokenizer
            .decode(&out, true)
            .map_err(|e| anyhow::anyhow!("decode: {e}"))?;
        Ok(text.trim().to_string())
    }
}

/// Load an image as a moondream-normalized [3, 378, 378] tensor (resize + 0.5).
fn load_image_378(path: &str, device: &Device) -> Result<Tensor> {
    crate::validate_image_dimensions(path)?;
    let img = image::ImageReader::open(path)
        .with_context(|| format!("open image {path}"))?
        .decode()?
        .resize_exact(378, 378, image::imageops::FilterType::CatmullRom)
        .to_rgb8();
    let data = Tensor::from_vec(img.into_raw(), (378, 378, 3), device)?.permute((2, 0, 1))?;
    let data = (data.to_dtype(DType::F32)? / 255.0)?;
    let mean = Tensor::new(&[0.5f32, 0.5, 0.5], device)?.reshape((3, 1, 1))?;
    let std = Tensor::new(&[0.5f32, 0.5, 0.5], device)?.reshape((3, 1, 1))?;
    Ok(data.broadcast_sub(&mean)?.broadcast_div(&std)?)
}
