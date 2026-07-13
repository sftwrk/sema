//! Native image captioning via candle BLIP (LANGUAGE §5.43) — real vision→text
//! with zero Python. Loads blip-image-captioning-large from the HF hub, encodes
//! the image, and greedily decodes a caption.

use anyhow::{Context, Result};
use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::blip;
use tokenizers::Tokenizer;

const SEP: u32 = 102; // BLIP text decoder end-of-sequence
const BOS: u32 = 30522; // BLIP decoder start token ([DEC])

pub struct LocalCaptioner {
    model: blip::BlipForConditionalGeneration,
    tokenizer: Tokenizer,
    device: Device,
    pub device_kind: &'static str,
}

impl LocalCaptioner {
    pub fn load(repo_id: &str) -> Result<LocalCaptioner> {
        let (device, device_kind) = crate::best_device();
        let tokenizer = Tokenizer::from_file(crate::hf_file(repo_id, "tokenizer.json")?)
            .map_err(|e| anyhow::anyhow!("tokenizer: {e}"))?;
        let weights = crate::hf_file(repo_id, "model.safetensors").context("model.safetensors")?;
        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[weights], DType::F32, &device)? };
        let config = blip::Config::image_captioning_large();
        let model = blip::BlipForConditionalGeneration::new(&config, vb)?;
        Ok(LocalCaptioner {
            model,
            tokenizer,
            device,
            device_kind,
        })
    }

    pub fn caption(&mut self, image_path: &str) -> Result<String> {
        let image = load_image_384(image_path, &self.device)?.unsqueeze(0)?;
        let image_embeds = image.apply(self.model.vision_model())?;
        self.model.reset_kv_cache();
        let mut tokens: Vec<u32> = vec![BOS];
        for i in 0..64 {
            // Incremental kv-cache: full prefix on the first step, then one token.
            let start = if i > 0 { tokens.len() - 1 } else { 0 };
            let input = Tensor::new(&tokens[start..], &self.device)?.unsqueeze(0)?;
            let logits = self.model.text_decoder().forward(&input, &image_embeds)?;
            let logits = logits.squeeze(0)?;
            let logits = logits.get(logits.dim(0)? - 1)?;
            let next = logits.argmax(0)?.to_scalar::<u32>()?;
            if next == SEP {
                break;
            }
            tokens.push(next);
        }
        let text = self
            .tokenizer
            .decode(&tokens[1..], true)
            .map_err(|e| anyhow::anyhow!("decode: {e}"))?;
        Ok(text.trim().to_string())
    }
}

/// Load an image as a CLIP-normalized [3, 384, 384] tensor (BLIP preprocessing).
fn load_image_384(path: &str, device: &Device) -> Result<Tensor> {
    crate::validate_image_dimensions(path)?;
    let img = image::ImageReader::open(path)
        .with_context(|| format!("open image {path}"))?
        .decode()?
        .resize_exact(384, 384, image::imageops::FilterType::CatmullRom)
        .to_rgb8();
    let data = Tensor::from_vec(img.into_raw(), (384, 384, 3), device)?.permute((2, 0, 1))?;
    let data = (data.to_dtype(DType::F32)? / 255.0)?;
    let mean = Tensor::new(&[0.48145466f32, 0.4578275, 0.40821073], device)?.reshape((3, 1, 1))?;
    let std = Tensor::new(&[0.26862954f32, 0.261302565, 0.27577711], device)?.reshape((3, 1, 1))?;
    Ok(data.broadcast_sub(&mean)?.broadcast_div(&std)?)
}
