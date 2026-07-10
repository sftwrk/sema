//! Native sentence embeddings via candle BERT (LANGUAGE §5.43) — a real neural
//! embedder (e.g. all-MiniLM-L6-v2) with zero Python. Loaded from the HF hub and
//! cached; backs the `embed` capability when configured so semantic ops (`~=`,
//! similarity, retrieval) run on a real model out of the box.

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
    /// Load a BERT-family sentence embedder by HuggingFace repo id (downloaded +
    /// cached by hf-hub).
    pub fn load(repo_id: &str) -> Result<LocalEmbedder> {
        let (device, device_kind) = crate::best_device();
        let api = hf_hub::api::sync::Api::new().context("hf-hub api")?;
        let repo = api.repo(hf_hub::Repo::new(
            repo_id.to_string(),
            hf_hub::RepoType::Model,
        ));
        let config_file = repo.get("config.json").context("config.json")?;
        let tokenizer_file = repo.get("tokenizer.json").context("tokenizer.json")?;
        let weights = repo.get("model.safetensors");

        let config: Config = serde_json::from_str(&std::fs::read_to_string(config_file)?)?;
        let mut tokenizer =
            Tokenizer::from_file(tokenizer_file).map_err(|e| anyhow::anyhow!("tokenizer: {e}"))?;
        let _ = tokenizer.with_padding(None).with_truncation(None);

        let vb = match weights {
            Ok(w) => unsafe { VarBuilder::from_mmaped_safetensors(&[w], DTYPE, &device)? },
            Err(_) => {
                let w = repo.get("pytorch_model.bin").context("model weights")?;
                VarBuilder::from_pth(w, DTYPE, &device)?
            }
        };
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
        let tokens = self
            .tokenizer
            .encode(text, true)
            .map_err(|e| anyhow::anyhow!("encode: {e}"))?;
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
