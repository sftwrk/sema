//! Native speech-to-text via candle Whisper (LANGUAGE §5.43) — real STT with
//! zero Python. Loads whisper-tiny from the HF hub, reads a 16 kHz mono WAV,
//! computes the mel spectrogram (embedded mel filters), and greedily decodes.

use anyhow::{Context, Result};
use candle_core::{IndexOp, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::whisper::{self as m, audio, model::Whisper, Config};
use tokenizers::Tokenizer;

// 80-mel filters (shape [80, 201]) — the standard whisper filterbank.
const MEL_FILTERS: &[u8] = include_bytes!("../assets/melfilters.bytes");

pub struct LocalTranscriber {
    model: Whisper,
    tokenizer: Tokenizer,
    config: Config,
    mel_filters: Vec<f32>,
    device: candle_core::Device,
    pub device_kind: &'static str,
}

impl LocalTranscriber {
    pub fn load(repo_id: &str) -> Result<LocalTranscriber> {
        let (device, device_kind) = crate::best_device();
        let api = hf_hub::api::sync::Api::new()?;
        let repo = api.repo(hf_hub::Repo::new(
            repo_id.to_string(),
            hf_hub::RepoType::Model,
        ));
        let config: Config =
            serde_json::from_str(&std::fs::read_to_string(repo.get("config.json")?)?)?;
        let tokenizer = Tokenizer::from_file(repo.get("tokenizer.json")?)
            .map_err(|e| anyhow::anyhow!("tokenizer: {e}"))?;
        let weights = repo.get("model.safetensors").context("model.safetensors")?;
        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[weights], m::DTYPE, &device)? };
        let model = Whisper::load(&vb, config.clone())?;
        let mel_filters: Vec<f32> = MEL_FILTERS
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        Ok(LocalTranscriber {
            model,
            tokenizer,
            config,
            mel_filters,
            device,
            device_kind,
        })
    }

    fn token(&self, s: &str) -> Result<u32> {
        self.tokenizer
            .token_to_id(s)
            .ok_or_else(|| anyhow::anyhow!("missing token {s}"))
    }

    /// Transcribe a 16 kHz mono WAV file (English, greedy). Windows audio longer
    /// than 30 s so the whole file is transcribed (a single mel is capped at 30 s).
    pub fn transcribe(&mut self, wav_path: &str) -> Result<String> {
        let mut parts: Vec<String> = Vec::new();
        self.transcribe_stream(wav_path, |seg| parts.push(seg.to_string()))?;
        Ok(parts.join(" ").trim().to_string())
    }

    /// Streaming transcription (LANGUAGE §5.25): split the audio into 30-second
    /// windows (whisper's native context) and emit each window's transcript via
    /// `on_segment` as it is decoded — so a long recording transcribes
    /// progressively (and a live feed would push windows the same way), and the
    /// caller can start the next stage before the whole file is done.
    pub fn transcribe_stream(
        &mut self,
        wav_path: &str,
        mut on_segment: impl FnMut(&str),
    ) -> Result<String> {
        let pcm = read_wav_16k_mono(wav_path)?;
        let window = m::N_SAMPLES; // 30 s at 16 kHz
        let mut all: Vec<String> = Vec::new();
        let mut start = 0usize;
        while start < pcm.len().max(1) {
            let end = (start + window).min(pcm.len());
            let chunk = &pcm[start..end];
            let seg = self.transcribe_window(chunk)?;
            if !seg.is_empty() {
                on_segment(&seg);
                all.push(seg);
            }
            if end >= pcm.len() {
                break;
            }
            start = end;
        }
        Ok(all.join(" ").trim().to_string())
    }

    /// Transcribe one ≤30 s PCM window (English, greedy). The window is padded (or
    /// trimmed) to exactly 30 s so the mel is always whisper's fixed 3000 frames /
    /// 1500 encoder positions — a short final window and an exact-30 s window both
    /// decode correctly.
    fn transcribe_window(&mut self, pcm: &[f32]) -> Result<String> {
        let n_mels = self.config.num_mel_bins;
        let mel = audio::pcm_to_mel(&self.config, pcm, &self.mel_filters);
        // candle's pcm_to_mel rounds the frame count up to a multiple of 1500 and
        // adds another 1500 of padding, so a 30 s window yields 4500 frames — over
        // whisper's fixed 1500-position (3000-frame) encoder. Trim to N_FRAMES so
        // every window (short or full-30 s) fits exactly.
        let full = mel.len() / n_mels;
        let frames = full.min(m::N_FRAMES);
        let mut mel = mel;
        mel.truncate(frames * n_mels);
        let mel = Tensor::from_vec(mel, (1, n_mels, frames), &self.device)?;
        let audio_features = self.model.encoder.forward(&mel, true)?;

        let sot = self.token(m::SOT_TOKEN)?;
        let eot = self.token(m::EOT_TOKEN)?;
        let transcribe = self.token(m::TRANSCRIBE_TOKEN)?;
        let no_ts = self.token(m::NO_TIMESTAMPS_TOKEN)?;
        let en = self.token("<|en|>").unwrap_or(sot);
        let mut tokens: Vec<u32> = vec![sot, en, transcribe, no_ts];

        let max_new = self.config.max_target_positions.min(224);
        for _ in 0..max_new {
            let t = Tensor::new(tokens.as_slice(), &self.device)?.unsqueeze(0)?;
            // flush the kv-cache each step and recompute over the full prefix —
            // O(n^2) but correct for short clips; decoder.forward returns hidden
            // states, so project to vocab logits via final_linear.
            let hidden = self.model.decoder.forward(&t, &audio_features, true)?;
            let seq = hidden.dim(1)?;
            let last_hidden = hidden.i((.., seq - 1..seq))?; // [1, 1, d_model]
            let logits = self.model.decoder.final_linear(&last_hidden)?; // [1, 1, vocab]
            let next = logits.i((0, 0))?.argmax(0)?.to_scalar::<u32>()?;
            if next == eot {
                break;
            }
            tokens.push(next);
        }
        let text = self
            .tokenizer
            .decode(&tokens[4..], true)
            .map_err(|e| anyhow::anyhow!("decode: {e}"))?;
        Ok(text.trim().to_string())
    }
}

/// Read a WAV into mono f32 PCM at 16 kHz (whisper's sample rate). Averages
/// channels; nearest-neighbour resamples if the file isn't already 16 kHz.
fn read_wav_16k_mono(path: &str) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::open(path).with_context(|| format!("open wav {path}"))?;
    let spec = reader.spec();
    let ch = spec.channels as usize;
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().filter_map(|s| s.ok()).collect(),
        hound::SampleFormat::Int => {
            let max = (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .filter_map(|s| s.ok())
                .map(|v| v as f32 / max)
                .collect()
        }
    };
    // Downmix to mono.
    let mono: Vec<f32> = if ch <= 1 {
        raw
    } else {
        raw.chunks(ch)
            .map(|c| c.iter().sum::<f32>() / ch as f32)
            .collect()
    };
    // Resample to 16 kHz if needed (nearest-neighbour — fine for STT).
    if spec.sample_rate == m::SAMPLE_RATE as u32 {
        return Ok(mono);
    }
    let ratio = m::SAMPLE_RATE as f32 / spec.sample_rate as f32;
    let out_len = (mono.len() as f32 * ratio) as usize;
    Ok((0..out_len)
        .map(|i| mono[((i as f32) / ratio) as usize % mono.len().max(1)])
        .collect())
}
