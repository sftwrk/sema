//! Real model backend behind the config registry (LANGUAGE §5.43).
//!
//! When the `real-model` feature is linked AND `sema.toml` points `[models]
//! generate`/`tokenizer` at real files, the runtime drives the agent loop and
//! long-stream compaction with a real local GGUF model (sema-model, on the GPU)
//! instead of the deterministic mock. The model is loaded once and reused across
//! calls (serve-style), so it is paid for a single time. With the feature off
//! (the default build) this is a zero-cost absent backend; unconfigured projects
//! use the mock, while explicit real-model configuration fails during config
//! validation. The exact same seam is shared by every generation consumer.

pub const MAX_GENERATION_TOKENS: usize = 65_536;
pub const MAX_PROMPT_BYTES: usize = 1024 * 1024;

/// A lazily-loaded, cached real-model backend.
#[cfg(feature = "real-model")]
pub struct RealBackend {
    model: Option<sema_model::LocalModel>,
    loaded_key: Option<String>,
    loaded_request: Option<String>,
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
            loaded_request: None,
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
    pub fn vqa(
        &mut self,
        repo_id: &str,
        image_path: &str,
        question: &str,
    ) -> Result<Option<String>, String> {
        if repo_id.is_empty() {
            return Ok(None);
        }
        if self.vqa_key.as_deref() != Some(repo_id) {
            match catch_backend("ModelLoadError", "VQA", || {
                sema_model::LocalVqa::load(repo_id)
            }) {
                Ok(m) => {
                    eprintln!(
                        "[sema] real VQA '{repo_id}' loaded on {} (config-registry seam)",
                        m.device_kind
                    );
                    self.vqa = Some(m);
                    self.vqa_key = Some(repo_id.to_string());
                }
                Err(error) => return Err(error),
            }
        }
        match self.vqa.as_mut().map(|m| {
            catch_backend("ModelInferenceError", "VQA", || {
                m.answer(image_path, question)
            })
        }) {
            Some(Ok(text)) => Ok(Some(text)),
            Some(Err(error)) => Err(error),
            None => Err("ModelLoadError: VQA cache was not initialized".into()),
        }
    }

    /// Recognize text in an image with a real candle TrOCR model (cached).
    pub fn ocr(&mut self, repo_id: &str, image_path: &str) -> Result<Option<String>, String> {
        if repo_id.is_empty() {
            return Ok(None);
        }
        if self.ocr_key.as_deref() != Some(repo_id) {
            match catch_backend("ModelLoadError", "OCR", || {
                sema_model::LocalOcr::load(repo_id)
            }) {
                Ok(m) => {
                    eprintln!(
                        "[sema] real OCR '{repo_id}' loaded on {} (config-registry seam)",
                        m.device_kind
                    );
                    self.ocr = Some(m);
                    self.ocr_key = Some(repo_id.to_string());
                }
                Err(error) => return Err(error),
            }
        }
        match self
            .ocr
            .as_mut()
            .map(|m| catch_backend("ModelInferenceError", "OCR", || m.recognize(image_path)))
        {
            Some(Ok(text)) => Ok(Some(text)),
            Some(Err(error)) => Err(error),
            None => Err("ModelLoadError: OCR cache was not initialized".into()),
        }
    }

    fn ensure_caption(&mut self, repo_id: &str) -> Result<bool, String> {
        if repo_id.is_empty() {
            return Ok(false);
        }
        if self.caption_key.as_deref() != Some(repo_id) {
            match catch_backend("ModelLoadError", "vision", || {
                sema_model::LocalCaptioner::load(repo_id)
            }) {
                Ok(c) => {
                    eprintln!(
                        "[sema] real vision '{repo_id}' loaded on {} (config-registry seam)",
                        c.device_kind
                    );
                    self.caption = Some(c);
                    self.caption_key = Some(repo_id.to_string());
                }
                Err(error) => return Err(error),
            }
        }
        Ok(true)
    }

    /// Caption an image with a real candle BLIP model (loaded once, cached).
    pub fn caption(&mut self, repo_id: &str, image_path: &str) -> Result<Option<String>, String> {
        if !self.ensure_caption(repo_id)? {
            return Ok(None);
        }
        let model = self
            .caption
            .as_mut()
            .ok_or_else(|| "ModelLoadError: vision cache was not initialized".to_string())?;
        catch_backend("ModelInferenceError", "vision", || {
            model.caption(image_path)
        })
        .map(Some)
    }

    /// Transcribe a WAV with a real candle Whisper model (loaded once, cached).
    pub fn transcribe(&mut self, repo_id: &str, wav_path: &str) -> Result<Option<String>, String> {
        if repo_id.is_empty() {
            return Ok(None);
        }
        if self.stt_key.as_deref() != Some(repo_id) {
            match catch_backend("ModelLoadError", "STT", || {
                sema_model::LocalTranscriber::load(repo_id)
            }) {
                Ok(t) => {
                    eprintln!(
                        "[sema] real STT '{repo_id}' loaded on {} (config-registry seam)",
                        t.device_kind
                    );
                    self.stt = Some(t);
                    self.stt_key = Some(repo_id.to_string());
                }
                Err(error) => return Err(error),
            }
        }
        let model = self
            .stt
            .as_mut()
            .ok_or_else(|| "ModelLoadError: STT cache was not initialized".to_string())?;
        catch_backend("ModelInferenceError", "STT", || model.transcribe(wav_path)).map(Some)
    }

    /// Streaming transcription: emit each 30 s window's transcript via `on_segment`
    /// as it decodes (§5.25). Returns the full transcript, or None if no model.
    pub fn transcribe_stream(
        &mut self,
        repo_id: &str,
        wav_path: &str,
        on_segment: impl FnMut(&str),
    ) -> Result<Option<String>, String> {
        if repo_id.is_empty() {
            return Ok(None);
        }
        if self.stt_key.as_deref() != Some(repo_id) {
            match catch_backend("ModelLoadError", "STT", || {
                sema_model::LocalTranscriber::load(repo_id)
            }) {
                Ok(t) => {
                    self.stt = Some(t);
                    self.stt_key = Some(repo_id.to_string());
                }
                Err(error) => return Err(error),
            }
        }
        match self.stt.as_mut().map(|t| {
            catch_backend("ModelInferenceError", "STT streaming", || {
                t.transcribe_stream(wav_path, on_segment)
            })
        }) {
            Some(Ok(text)) => Ok(Some(text)),
            Some(Err(error)) => Err(error),
            None => Err("ModelLoadError: STT cache was not initialized".into()),
        }
    }

    /// Embed text with a real candle BERT model (loaded once, cached). Only an
    /// unconfigured backend returns None; configured failures remain typed.
    pub fn embed(&mut self, repo_id: &str, text: &str) -> Result<Option<Vec<f64>>, String> {
        if repo_id.is_empty() {
            return Ok(None);
        }
        if self.embed_key.as_deref() != Some(repo_id) {
            match catch_backend("ModelLoadError", "embed", || {
                sema_model::LocalEmbedder::load(repo_id)
            }) {
                Ok(e) => {
                    eprintln!(
                        "[sema] real embedder '{repo_id}' loaded on {} (config-registry seam)",
                        e.device_kind
                    );
                    self.embedder = Some(e);
                    self.embed_key = Some(repo_id.to_string());
                }
                Err(error) => return Err(error),
            }
        }
        let model = self
            .embedder
            .as_ref()
            .ok_or_else(|| "ModelLoadError: embed cache was not initialized".to_string())?;
        catch_backend("ModelInferenceError", "embed", || model.embed(text))
            .map(|values| Some(values.into_iter().map(|value| value as f64).collect()))
    }

    pub fn generate_bundle(
        &mut self,
        root: &std::path::Path,
        manifest: &str,
        identity: &str,
        prompt: &str,
        max_tokens: usize,
    ) -> Result<Option<String>, String> {
        self.ensure_bundle(root, manifest, identity)?;
        self.generate_loaded(prompt, max_tokens)
    }

    pub fn generate_legacy_paths(
        &mut self,
        root: &std::path::Path,
        gguf: &str,
        tokenizer: &str,
        prompt: &str,
        max_tokens: usize,
    ) -> Result<Option<String>, String> {
        self.ensure_legacy_paths(root, gguf, tokenizer)?;
        self.generate_loaded(prompt, max_tokens)
    }

    fn generate_loaded(
        &mut self,
        prompt: &str,
        max_tokens: usize,
    ) -> Result<Option<String>, String> {
        let model = self
            .model
            .as_mut()
            .ok_or_else(|| "ModelLoadError: model cache was not initialized".to_string())?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            model.generate(prompt, max_tokens, 0.0, 42)
        }))
        .map_err(|panic| {
            format!(
                "ModelGenerationError: backend panicked: {}",
                panic_detail(&panic)
            )
        })?
        .map(Some)
        .map_err(|error| typed_model_error("ModelGenerationError", &format!("{error:#}")))
    }

    pub fn generate_bundle_stream(
        &mut self,
        root: &std::path::Path,
        manifest: &str,
        identity: &str,
        prompt: &str,
        max_tokens: usize,
        on_token: impl FnMut(&str),
    ) -> Result<Option<String>, String> {
        self.ensure_bundle(root, manifest, identity)?;
        self.generate_stream_loaded(prompt, max_tokens, on_token)
    }

    pub fn generate_legacy_paths_stream(
        &mut self,
        root: &std::path::Path,
        gguf: &str,
        tokenizer: &str,
        prompt: &str,
        max_tokens: usize,
        on_token: impl FnMut(&str),
    ) -> Result<Option<String>, String> {
        self.ensure_legacy_paths(root, gguf, tokenizer)?;
        self.generate_stream_loaded(prompt, max_tokens, on_token)
    }

    fn generate_stream_loaded(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        on_token: impl FnMut(&str),
    ) -> Result<Option<String>, String> {
        let model = self
            .model
            .as_mut()
            .ok_or_else(|| "ModelLoadError: model cache was not initialized".to_string())?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            model.generate_stream(prompt, max_tokens, 0.0, 42, on_token)
        }))
        .map_err(|panic| {
            format!(
                "ModelGenerationError: backend panicked: {}",
                panic_detail(&panic)
            )
        })?
        .map(Some)
        .map_err(|error| typed_model_error("ModelGenerationError", &format!("{error:#}")))
    }

    fn ensure_bundle(
        &mut self,
        root: &std::path::Path,
        manifest: &str,
        identity: &str,
    ) -> Result<(), String> {
        if self.loaded_key.as_deref() == Some(identity) {
            return Ok(());
        }
        let artifacts = sema_model::open_generation_bundle(root, manifest)
            .map_err(|error| error.to_string())?;
        if artifacts.identity() != identity {
            return Err("ModelIntegrityError: bundle identity changed after configuration".into());
        }
        self.ensure_generation(&artifacts)?;
        self.loaded_request = None;
        Ok(())
    }

    fn ensure_legacy_paths(
        &mut self,
        root: &std::path::Path,
        gguf: &str,
        tokenizer: &str,
    ) -> Result<(), String> {
        let request = format!("{}:{gguf}|{}:{tokenizer}", gguf.len(), tokenizer.len());
        if self.loaded_request.as_deref() == Some(&request) {
            return Ok(());
        }
        let gguf_path =
            crate::config::confined_project_file(root, gguf, "GGUF").map_err(|error| {
                if error.contains("No such file or directory") {
                    format!("ModelNotFound: GGUF artifact {}", root.join(gguf).display())
                } else {
                    error
                }
            })?;
        let tokenizer_path = crate::config::confined_project_file(root, tokenizer, "tokenizer")
            .map_err(|error| {
                if error.contains("No such file or directory") {
                    format!(
                        "ModelNotFound: tokenizer artifact {}",
                        root.join(tokenizer).display()
                    )
                } else {
                    error
                }
            })?;
        let artifacts = sema_model::open_artifacts(gguf_path, tokenizer_path)
            .map_err(|error| error.to_string())?;
        if !artifacts.sources_within(root) {
            return Err(
                "ModelPathError: opened legacy model artifact escaped the project root".into(),
            );
        }
        self.ensure_generation(&artifacts)?;
        self.loaded_request = Some(request);
        Ok(())
    }

    fn ensure_generation(&mut self, artifacts: &sema_model::ModelArtifacts) -> Result<(), String> {
        let key = artifacts.identity();
        if self.loaded_key.as_deref() == Some(key) {
            return Ok(());
        }
        match sema_model::LocalModel::load_artifacts(artifacts) {
            Ok(model) => {
                eprintln!(
                    "[sema] real model loaded on {} for identity {key}",
                    model.device_kind
                );
                self.model = Some(model);
                self.loaded_key = Some(key.to_string());
                Ok(())
            }
            Err(error) => Err(typed_model_error("ModelLoadError", &format!("{error:#}"))),
        }
    }
}

#[cfg(feature = "real-model")]
fn typed_model_error(default_kind: &str, message: &str) -> String {
    if message.starts_with("Model") && message.contains(": ") {
        message.to_string()
    } else {
        format!("{default_kind}: {message}")
    }
}

#[cfg(feature = "real-model")]
fn catch_backend<T, E>(
    default_kind: &str,
    label: &str,
    call: impl FnOnce() -> Result<T, E>,
) -> Result<T, String>
where
    E: std::fmt::Display,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(typed_model_error(
            default_kind,
            &format!("{label}: {error}"),
        )),
        Err(panic) => Err(format!(
            "{default_kind}: {label} backend panicked: {}",
            panic_detail(&panic)
        )),
    }
}

#[cfg(feature = "real-model")]
fn panic_detail(panic: &Box<dyn std::any::Any + Send>) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|message| (*message).to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-string backend panic".to_string())
}

#[cfg(all(test, feature = "real-model"))]
mod tests {
    use super::catch_backend;

    #[test]
    fn configured_backend_panics_are_typed() {
        let error = catch_backend(
            "ModelInferenceError",
            "injected",
            || -> Result<(), String> { panic!("backend fault") },
        )
        .unwrap_err();
        assert!(error.starts_with("ModelInferenceError:"), "{error}");
        assert!(error.contains("backend fault"), "{error}");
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
    pub fn embed(&mut self, _repo_id: &str, _text: &str) -> Result<Option<Vec<f64>>, String> {
        Ok(None)
    }
    pub fn transcribe(
        &mut self,
        _repo_id: &str,
        _wav_path: &str,
    ) -> Result<Option<String>, String> {
        Ok(None)
    }
    pub fn transcribe_stream(
        &mut self,
        _repo_id: &str,
        _wav_path: &str,
        _on: impl FnMut(&str),
    ) -> Result<Option<String>, String> {
        Ok(None)
    }
    pub fn caption(&mut self, _repo_id: &str, _image_path: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    pub fn ocr(&mut self, _repo_id: &str, _image_path: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    pub fn vqa(
        &mut self,
        _repo_id: &str,
        _image_path: &str,
        _q: &str,
    ) -> Result<Option<String>, String> {
        Ok(None)
    }
}
