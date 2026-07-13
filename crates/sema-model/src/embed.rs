//! Native sentence embeddings via candle BERT (LANGUAGE §5.43) — a real neural
//! embedder (e.g. all-MiniLM-L6-v2) with zero Python. Loaded from bounded,
//! pre-fetched HF cache snapshots; backs the `embed` capability when configured
//! so semantic ops (`~=`, similarity, retrieval) run on a real model.

use anyhow::{Context, Result};
use candle_core::{Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config, DTYPE};
use tokenizers::Tokenizer;

pub struct LocalEmbedder {
    model: BertModel,
    tokenizer: Tokenizer,
    device: Device,
    pub device_kind: &'static str,
}

impl LocalEmbedder {
    /// Load a BERT-family sentence embedder from the existing HuggingFace cache.
    pub fn load(repo_id: &str) -> Result<LocalEmbedder> {
        let (device, device_kind) = crate::best_device();
        let config_file = crate::hf_file(repo_id, "config.json").context("config.json")?;
        let tokenizer_file = crate::hf_file(repo_id, "tokenizer.json").context("tokenizer.json")?;
        let weights = crate::hf_file(repo_id, "model.safetensors").context("model weights")?;

        let config: Config = serde_json::from_str(&std::fs::read_to_string(config_file)?)?;
        let mut tokenizer =
            Tokenizer::from_file(tokenizer_file).map_err(|e| anyhow::anyhow!("tokenizer: {e}"))?;
        let _ = tokenizer.with_padding(None).with_truncation(None);

        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[weights], DTYPE, &device)? };
        let model = BertModel::load(vb, &config)?;
        Ok(LocalEmbedder {
            model,
            tokenizer,
            device,
            device_kind,
        })
    }

    /// Embed a single text into an L2-normalized vector (mean-pooled BERT).
    pub fn embed(&self, text: &str) -> Result<Vec<f32>> {
        if text.len() > crate::MAX_MODEL_TEXT_BYTES {
            anyhow::bail!(
                "ModelResourceError: embedding input is {} bytes; maximum is {}",
                text.len(),
                crate::MAX_MODEL_TEXT_BYTES
            );
        }
        let tokens = self
            .tokenizer
            .encode(text, true)
            .map_err(|e| anyhow::anyhow!("encode: {e}"))?;
        if tokens.get_ids().len() > crate::MAX_MODEL_TEXT_TOKENS {
            anyhow::bail!(
                "ModelResourceError: embedding input is {} tokens; maximum is {}",
                tokens.get_ids().len(),
                crate::MAX_MODEL_TEXT_TOKENS
            );
        }
        let ids = Tensor::new(tokens.get_ids(), &self.device)?.unsqueeze(0)?;
        let type_ids = ids.zeros_like()?;
        let out = self.model.forward(&ids, &type_ids, None)?; // [1, seq, hidden]
        let (_b, n, _h) = out.dims3()?;
        let pooled = (out.sum(1)? / (n as f64))?; // mean over tokens -> [1, hidden]
        let norm = pooled.sqr()?.sum_keepdim(1)?.sqrt()?;
        let normed = pooled.broadcast_div(&norm)?;
        Ok(normed.flatten_all()?.to_vec1::<f32>()?)
    }
}
