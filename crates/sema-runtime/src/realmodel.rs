//! Real model backend behind the config registry (LANGUAGE §5.43).
//!
//! When the `real-model` feature is linked AND `sema.toml` points `[models]
//! generate`/`tokenizer` at real files, the runtime drives the agent loop and
//! long-stream compaction with a real local GGUF model (sema-model, on the GPU)
//! instead of the deterministic mock. The model is loaded once and reused across
//! calls (serve-style), so it is paid for a single time. With the feature off
//! (the default build) this is a zero-cost stub that always defers to the mock —
//! the exact same seam every capability/modality plugs into.

/// A lazily-loaded, cached real-model backend.
#[cfg(feature = "real-model")]
pub struct RealBackend {
    model: Option<sema_model::LocalModel>,
    loaded_key: Option<String>,
    embedder: Option<sema_model::LocalEmbedder>,
    embed_key: Option<String>,
    stt: Option<sema_model::LocalTranscriber>,
    stt_key: Option<String>,
    caption: Option<sema_model::LocalCaptioner>,
    caption_key: Option<String>,
    ocr: Option<sema_model::LocalOcr>,
    ocr_key: Option<String>,
    vqa: Option<sema_model::LocalVqa>,
    vqa_key: Option<String>,
}

#[cfg(feature = "real-model")]
impl RealBackend {
    pub fn new() -> Self {
        RealBackend {
            model: None,
            loaded_key: None,
            embedder: None,
            embed_key: None,
            stt: None,
            stt_key: None,
            caption: None,
            caption_key: None,
            ocr: None,
            ocr_key: None,
            vqa: None,
            vqa_key: None,
        }
    }

    /// Answer a question about an image with a real candle moondream VLM (cached).
    pub fn vqa(&mut self, repo_id: &str, image_path: &str, question: &str) -> Option<String> {
        if repo_id.is_empty() {
            return None;
        }
        if self.vqa_key.as_deref() != Some(repo_id) {
            match sema_model::LocalVqa::load(repo_id) {
                Ok(m) => {
                    eprintln!(
                        "[sema] real VQA '{repo_id}' loaded on {} (config-registry seam)",
                        m.device_kind
                    );
                    self.vqa = Some(m);
                    self.vqa_key = Some(repo_id.to_string());
                }
                Err(e) => {
                    eprintln!("[sema:warn] VQA load failed ({e})");
                    return None;
                }
            }
        }
        match self.vqa.as_mut().map(|m| m.answer(image_path, question)) {
            Some(Ok(t)) => Some(t),
            Some(Err(e)) => {
                eprintln!("[sema:warn] VQA failed ({e})");
                None
            }
            None => None,
        }
    }

    /// Recognize text in an image with a real candle TrOCR model (cached).
    pub fn ocr(&mut self, repo_id: &str, image_path: &str) -> Option<String> {
        if repo_id.is_empty() {
            return None;
        }
        if self.ocr_key.as_deref() != Some(repo_id) {
            match sema_model::LocalOcr::load(repo_id) {
                Ok(m) => {
                    eprintln!(
                        "[sema] real OCR '{repo_id}' loaded on {} (config-registry seam)",
                        m.device_kind
                    );
                    self.ocr = Some(m);
                    self.ocr_key = Some(repo_id.to_string());
                }
                Err(e) => {
                    eprintln!("[sema:warn] OCR load failed ({e})");
                    return None;
                }
            }
        }
        match self.ocr.as_mut().map(|m| m.recognize(image_path)) {
            Some(Ok(t)) => Some(t),
            Some(Err(e)) => {
                eprintln!("[sema:warn] OCR failed ({e})");
                None
            }
            None => None,
        }
    }

    fn ensure_caption(&mut self, repo_id: &str) -> bool {
        if repo_id.is_empty() {
            return false;
        }
        if self.caption_key.as_deref() != Some(repo_id) {
            match sema_model::LocalCaptioner::load(repo_id) {
                Ok(c) => {
                    eprintln!(
                        "[sema] real vision '{repo_id}' loaded on {} (config-registry seam)",
                        c.device_kind
                    );
                    self.caption = Some(c);
                    self.caption_key = Some(repo_id.to_string());
                }
                Err(e) => {
                    eprintln!("[sema:warn] vision load failed ({e})");
                    return false;
                }
            }
        }
        true
    }

    /// Caption an image with a real candle BLIP model (loaded once, cached).
    pub fn caption(&mut self, repo_id: &str, image_path: &str) -> Option<String> {
        if !self.ensure_caption(repo_id) {
            return None;
        }
        self.caption
            .as_mut()
            .and_then(|c| c.caption(image_path).ok())
    }

    /// Transcribe a WAV with a real candle Whisper model (loaded once, cached).
    pub fn transcribe(&mut self, repo_id: &str, wav_path: &str) -> Option<String> {
        if repo_id.is_empty() {
            return None;
        }
        if self.stt_key.as_deref() != Some(repo_id) {
            match sema_model::LocalTranscriber::load(repo_id) {
                Ok(t) => {
                    eprintln!(
                        "[sema] real STT '{repo_id}' loaded on {} (config-registry seam)",
                        t.device_kind
                    );
                    self.stt = Some(t);
                    self.stt_key = Some(repo_id.to_string());
                }
                Err(e) => {
                    eprintln!("[sema:warn] STT load failed ({e})");
                    return None;
                }
            }
        }
        self.stt.as_mut().and_then(|t| t.transcribe(wav_path).ok())
    }

    /// Streaming transcription: emit each 30 s window's transcript via `on_segment`
    /// as it decodes (§5.25). Returns the full transcript, or None if no model.
    pub fn transcribe_stream(
        &mut self,
        repo_id: &str,
        wav_path: &str,
        on_segment: impl FnMut(&str),
    ) -> Option<String> {
        if repo_id.is_empty() {
            return None;
        }
        if self.stt_key.as_deref() != Some(repo_id) {
            match sema_model::LocalTranscriber::load(repo_id) {
                Ok(t) => {
                    self.stt = Some(t);
                    self.stt_key = Some(repo_id.to_string());
                }
                Err(e) => {
                    eprintln!("[sema:warn] STT load failed ({e})");
                    return None;
                }
            }
        }
        match self
            .stt
            .as_mut()
            .map(|t| t.transcribe_stream(wav_path, on_segment))
        {
            Some(Ok(text)) => Some(text),
            Some(Err(e)) => {
                eprintln!("[sema:warn] STT streaming failed ({e})");
                None
            }
            None => None,
        }
    }

    /// Embed text with a real candle BERT model (loaded once, cached). None if
    /// unconfigured or load fails → caller falls back to the hash embedder.
    pub fn embed(&mut self, repo_id: &str, text: &str) -> Option<Vec<f64>> {
        if repo_id.is_empty() {
            return None;
        }
        if self.embed_key.as_deref() != Some(repo_id) {
            match sema_model::LocalEmbedder::load(repo_id) {
                Ok(e) => {
                    eprintln!(
                        "[sema] real embedder '{repo_id}' loaded on {} (config-registry seam)",
                        e.device_kind
                    );
                    self.embedder = Some(e);
                    self.embed_key = Some(repo_id.to_string());
                }
                Err(e) => {
                    eprintln!(
                        "[sema:warn] embedder load failed ({e}); using the built-in embedder"
                    );
                    return None;
                }
            }
        }
        self.embedder
            .as_ref()
            .and_then(|e| e.embed(text).ok())
            .map(|v| v.into_iter().map(|x| x as f64).collect())
    }

    /// Generate a completion for `prompt` with the configured model, loading it
    /// once and caching it. Returns None if no real model is configured or it
    /// fails to load (caller falls back to the mock — never crashes, §5.40).
    pub fn generate(
        &mut self,
        gguf: &str,
        tokenizer: &str,
        prompt: &str,
        max_tokens: usize,
    ) -> Option<String> {
        if gguf.is_empty() || tokenizer.is_empty() {
            return None;
        }
        let key = format!("{gguf}|{tokenizer}");
        if self.loaded_key.as_deref() != Some(&key) {
            match sema_model::LocalModel::load(gguf, tokenizer) {
                Ok(m) => {
                    eprintln!(
                        "[sema] real model loaded on {} for the config-registry seam",
                        m.device_kind
                    );
                    self.model = Some(m);
                    self.loaded_key = Some(key);
                }
                Err(e) => {
                    eprintln!("[sema:warn] real model load failed ({e}); using the mock engine");
                    return None;
                }
            }
        }
        self.model
            .as_mut()
            .and_then(|m| m.generate(prompt, max_tokens, 0.0, 42).ok())
    }

    /// Streaming generation: like `generate`, but `on_token` receives each decoded
    /// piece live (§5.25). Returns the full text, or None if no model.
    pub fn generate_stream(
        &mut self,
        gguf: &str,
        tokenizer: &str,
        prompt: &str,
        max_tokens: usize,
        on_token: impl FnMut(&str),
    ) -> Option<String> {
        if gguf.is_empty() || tokenizer.is_empty() {
            return None;
        }
        let key = format!("{gguf}|{tokenizer}");
        if self.loaded_key.as_deref() != Some(&key) {
            match sema_model::LocalModel::load(gguf, tokenizer) {
                Ok(m) => {
                    self.model = Some(m);
                    self.loaded_key = Some(key);
                }
                Err(e) => {
                    eprintln!("[sema:warn] real model load failed ({e}); using the mock engine");
                    return None;
                }
            }
        }
        self.model.as_mut().and_then(|m| {
            m.generate_stream(prompt, max_tokens, 0.0, 42, on_token)
                .ok()
        })
    }
}

/// Zero-cost stub for default builds (no ML stack linked).
#[cfg(not(feature = "real-model"))]
pub struct RealBackend;

#[cfg(not(feature = "real-model"))]
impl RealBackend {
    pub fn new() -> Self {
        RealBackend
    }
    pub fn generate(
        &mut self,
        _gguf: &str,
        _tokenizer: &str,
        _prompt: &str,
        _max: usize,
    ) -> Option<String> {
        None
    }
    pub fn generate_stream(
        &mut self,
        _gguf: &str,
        _tokenizer: &str,
        _prompt: &str,
        _max: usize,
        _on: impl FnMut(&str),
    ) -> Option<String> {
        None
    }
    pub fn embed(&mut self, _repo_id: &str, _text: &str) -> Option<Vec<f64>> {
        None
    }
    pub fn transcribe(&mut self, _repo_id: &str, _wav_path: &str) -> Option<String> {
        None
    }
    pub fn transcribe_stream(
        &mut self,
        _repo_id: &str,
        _wav_path: &str,
        _on: impl FnMut(&str),
    ) -> Option<String> {
        None
    }
    pub fn caption(&mut self, _repo_id: &str, _image_path: &str) -> Option<String> {
        None
    }
    pub fn ocr(&mut self, _repo_id: &str, _image_path: &str) -> Option<String> {
        None
    }
    pub fn vqa(&mut self, _repo_id: &str, _image_path: &str, _q: &str) -> Option<String> {
        None
    }
}
