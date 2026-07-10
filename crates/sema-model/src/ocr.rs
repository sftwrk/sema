//! Native OCR via candle TrOCR (LANGUAGE §5.43) — printed/handwritten text
//! recognition with zero Python. TrOCR is a ViT encoder + autoregressive text
//! decoder; the HF config.json nests an `encoder` (ViT) config and a `decoder`
//! (TrOCR) config. Loads from the HF hub, encodes the 384×384 image, and greedily
//! decodes the transcription.

use anyhow::{Context, Result};
use candle_core::{DType, Device, IndexOp, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::trocr;
use candle_transformers::models::vit;
use tokenizers::Tokenizer;

pub struct LocalOcr {
    model: trocr::TrOCRModel,
    tokenizer: Tokenizer,
    eos: u32,
    decoder_start: u32,
    device: Device,
    pub device_kind: &'static str,
}

impl LocalOcr {
    pub fn load(repo_id: &str) -> Result<LocalOcr> {
        let (device, device_kind) = crate::best_device();
        let cfg_text = std::fs::read_to_string(crate::hf_file(repo_id, "config.json")?)?;
        let root: serde_json::Value = serde_json::from_str(&cfg_text)?;
        let enc_cfg: vit::Config =
            serde_json::from_value(root.get("encoder").cloned().context("config.encoder")?)?;
        let dec_cfg: trocr::TrOCRConfig =
            serde_json::from_value(root.get("decoder").cloned().context("config.decoder")?)?;
        let eos = dec_cfg.eos_token_id;
        let decoder_start = dec_cfg.decoder_start_token_id;

        // TrOCR's decoder uses the RoBERTa tokenizer (vocab 50265). Model repos
        // (e.g. microsoft/trocr-base-printed) often omit tokenizer.json, so fall
        // back to roberta-base, which publishes a compatible one.
        let tok_path = crate::hf_file(repo_id, "tokenizer.json")
            .or_else(|_| crate::hf_file("roberta-base", "tokenizer.json"))?;
        let tokenizer =
            Tokenizer::from_file(tok_path).map_err(|e| anyhow::anyhow!("tokenizer: {e}"))?;

        let weights = crate::hf_file(repo_id, "model.safetensors").context("model.safetensors")?;
        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[weights], DType::F32, &device)? };
        let model = trocr::TrOCRModel::new(&enc_cfg, &dec_cfg, vb)?;
        Ok(LocalOcr {
            model,
            tokenizer,
            eos,
            decoder_start,
            device,
            device_kind,
        })
    }

    /// Recognize the text in an image (greedy, incremental kv-cache decode).
    ///
    /// candle's TrOCR decoder reuses the self-attention causal mask for
    /// cross-attention (a `// TODO` in the model), so it only broadcasts when the
    /// query length is 1 — i.e. we must feed exactly one token per step with a
    /// growing kv-cache, never a whole prefix.
    pub fn recognize(&mut self, image_path: &str) -> Result<String> {
        let pixel = load_image_384(image_path, &self.device)?.unsqueeze(0)?;
        let encoder_xs = self.model.encoder().forward(&pixel)?;
        self.model.reset_kv_cache();

        let mut out: Vec<u32> = Vec::new();
        let mut last = self.decoder_start;
        for step in 0..128 {
            let input = Tensor::new(&[last], &self.device)?.unsqueeze(0)?; // [1, 1]
            let logits = self.model.decode(&input, &encoder_xs, step)?; // past_kv_len = step
            let seq = logits.dim(1)?;
            let next = logits.i((0, seq - 1))?.argmax(0)?.to_scalar::<u32>()?;
            if next == self.eos {
                break;
            }
            out.push(next);
            last = next;
        }
        let text = self
            .tokenizer
            .decode(&out, true)
            .map_err(|e| anyhow::anyhow!("decode: {e}"))?;
        Ok(text.trim().to_string())
    }
}

/// Load an image as a TrOCR-normalized [3, 384, 384] tensor (resize + mean/std 0.5).
fn load_image_384(path: &str, device: &Device) -> Result<Tensor> {
    let img = image::ImageReader::open(path)
        .with_context(|| format!("open image {path}"))?
        .decode()?
        .resize_exact(384, 384, image::imageops::FilterType::CatmullRom)
        .to_rgb8();
    let data = Tensor::from_vec(img.into_raw(), (384, 384, 3), device)?.permute((2, 0, 1))?;
    let data = (data.to_dtype(DType::F32)? / 255.0)?;
    let mean = Tensor::new(&[0.5f32, 0.5, 0.5], device)?.reshape((3, 1, 1))?;
    let std = Tensor::new(&[0.5f32, 0.5, 0.5], device)?.reshape((3, 1, 1))?;
    Ok(data.broadcast_sub(&mean)?.broadcast_div(&std)?)
}
