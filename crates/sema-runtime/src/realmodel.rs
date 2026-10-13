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
    prepared_tokenizer: Option<sema_model::PreparedGenerationTokenizer>,
    prepared_model_bound: bool,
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
    /// Initialize only the FIRST-call canonical tokenizer. Every preparation
    /// manifest/tokenizer/legacy-metadata read invokes `authorize(path)` before
    /// access. The caller supplies fs.read authorization, NOT model.load.
    /// Model loading is reserved for admitted generation. This method borrows
    /// only the tokenizer slot, so cached weights cannot be dropped or reloaded.
    pub fn prepare_complete_tokenizer(
        &mut self,
        root: &std::path::Path,
        config: &crate::config::Config,
        authorize: impl FnMut(&std::path::Path) -> Result<(), String>,
    ) -> Result<(), String> {
        prepare_complete_tokenizer_slot(&mut self.prepared_tokenizer, root, config, authorize)
    }

    /// Text/completion metering excludes tokenizer-added request special tokens.
    /// Both counters use the exact prepared object, before and after admission.
    pub fn count_tokens(&self, text: &str) -> Option<usize> {
        match &self.prepared_tokenizer {
            Some(prepared) => prepared.count_tokens(text),
            None => self.model.as_ref()?.count_tokens(text),
        }
    }

    /// Canonical request count includes the same special-token/postprocessor
    /// encoding as generation. Use this for prompt admission and prompt usage.
    pub fn count_request_tokens(&self, text: &str) -> Option<usize> {
        match &self.prepared_tokenizer {
            Some(prepared) => prepared.count_request_tokens(text),
            None => self.model.as_ref()?.count_request_tokens(text),
        }
    }

    pub(crate) fn tokenizer_identity(&self) -> Option<&str> {
        self.prepared_tokenizer
            .as_ref()
            .map(|prepared| prepared.identity())
            .or_else(|| self.model.as_ref().and(self.loaded_key.as_deref()))
    }

    /// Match configured requests, not the presence of already-loaded weights.
    pub(crate) fn matches_generation(
        &self,
        bundle: Option<&str>,
        legacy: Option<&(String, String)>,
    ) -> bool {
        self.prepared_tokenizer
            .as_ref()
            .is_some_and(|prepared| prepared.matches_generation(bundle, legacy))
    }

    /// Observe the actual weight cache; no synthetic operation counter.
    #[cfg(test)]
    pub(crate) fn complete_model_is_loaded(&self) -> bool {
        self.model.is_some()
    }

    /// Only called by actual generation, after the caller's resource admission
    /// and model.load authorization. Preparation never invokes this function.
    fn ensure_prepared_generation(&mut self) -> Result<(), String> {
        let prepared = self
            .prepared_tokenizer
            .as_ref()
            .ok_or_else(|| "ModelLoadError: tokenizer was not prepared".to_string())?;
        if self.prepared_model_bound {
            return prepared
                .verify_current()
                .map_err(|error| format!("ModelTokenizerChanged: {error}"));
        }
        let artifacts = prepared
            .open_artifacts()
            .map_err(|error| format!("ModelTokenizerChanged: {error}"))?;
        // Reuse matching cached weights, but bind the EXACT prepared tokenizer
        // object. A different generation replaces weights only here, after admission.
        let rebound = self
            .model
            .as_mut()
            .is_some_and(|model| model.rebind_artifact_tokenizer(&artifacts));
        if !rebound {
            let model = sema_model::LocalModel::load_artifacts(&artifacts)
                .map_err(|error| typed_model_error("ModelLoadError", &format!("{error:#}")))?;
            self.model = Some(model);
        }
        self.loaded_key = Some(artifacts.identity().to_string());
        self.loaded_request = None;
        self.prepared_model_bound = true;
        Ok(())
    }

    /// Actual loaded artifact identity, not merely a prepared tokenizer.
    pub(crate) fn loaded_model_identity(&self) -> Option<&str> {
        self.loaded_key.as_deref()
    }

    pub fn new() -> Self {
        RealBackend {
            model: None,
            prepared_tokenizer: None,
            prepared_model_bound: false,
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
        if let Some(prepared) = &self.prepared_tokenizer {
            if !prepared.matches_bundle(root, manifest, identity) {
                return Err(
                    "ModelTokenizerChanged: bundle request differs from the prepared tokenizer"
                        .into(),
                );
            }
            return self.ensure_prepared_generation();
        }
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
        if let Some(prepared) = &self.prepared_tokenizer {
            if !prepared.matches_legacy(root, gguf, tokenizer) {
                return Err(
                    "ModelTokenizerChanged: legacy request differs from the prepared tokenizer"
                        .into(),
                );
            }
            return self.ensure_prepared_generation();
        }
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

/// Deliberately cannot access RealBackend's model or weight-cache fields. Even
/// rejected admission may retain this read-only tokenizer, never mutate weights.
#[cfg(feature = "real-model")]
fn prepare_complete_tokenizer_slot(
    slot: &mut Option<sema_model::PreparedGenerationTokenizer>,
    root: &std::path::Path,
    config: &crate::config::Config,
    mut authorize: impl FnMut(&std::path::Path) -> Result<(), String>,
) -> Result<(), String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if let Some(prepared) = slot.as_ref() {
            let matches = match (
                config.model_bundle.as_deref(),
                config.model_bundle_identity.as_deref(),
                config.legacy_model_paths.as_ref(),
            ) {
                (Some(manifest), Some(identity), None) => prepared.matches_bundle(root, manifest, identity),
                (None, None, Some((gguf, tokenizer))) => prepared.matches_legacy(root, gguf, tokenizer),
                _ => false,
            };
            if !matches {
                return Err("ModelTokenizerChanged: generation configuration differs from the prepared tokenizer".into());
            }
            return prepared.verify_tokenizer_authorized(&mut authorize).map_err(|error| {
                match error {
                    sema_model::ModelBundleError::Authorization(error) => error,
                    error => format!("ModelTokenizerChanged: {error}"),
                }
            });
        }
        let prepared = match (
            config.model_bundle.as_deref(),
            config.model_bundle_identity.as_deref(),
            config.legacy_model_paths.as_ref(),
        ) {
            (Some(manifest), Some(identity), None) => {
                let prepared = sema_model::PreparedGenerationTokenizer::prepare_bundle(root, manifest, &mut authorize)
                    .map_err(|error| error.to_string())?;
                if prepared.identity() != identity {
                    return Err("ModelTokenizerChanged: bundle identity changed after configuration".into());
                }
                prepared
            }
            (None, None, Some((gguf, tokenizer))) => {
                sema_model::PreparedGenerationTokenizer::prepare_legacy(root, gguf, tokenizer, &mut authorize)
                    .map_err(|error| error.to_string())?
            }
            _ => return Err("ModelConfigError: complete-tokenizer preparation requires exactly one configured generation backend".into()),
        };
        *slot = Some(prepared);
        Ok(())
    })).map_err(|panic| format!("ModelLoadError: tokenizer initialization panicked: {}", panic_detail(&panic)))?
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

    // Feature-local canonical tokenization, not actual-model qualification.
    // None of these tests invokes inference or requires valid GGUF weights.
    const PLANNING_TOKENIZER: &[u8] = br#"{"version":"1.0","truncation":null,"padding":null,"added_tokens":[],"normalizer":null,"pre_tokenizer":{"type":"Whitespace"},"post_processor":null,"decoder":null,"model":{"type":"WordLevel","vocab":{"<unk>":0,"hello":1,"world":2},"unk_token":"<unk>"}}"#;

    fn tokenizer_fixture() -> (tempfile::TempDir, crate::config::Config) {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("model.gguf"),
            b"invalid weights are not loaded by preparation",
        )
        .unwrap();
        std::fs::write(root.path().join("tokenizer.json"), PLANNING_TOKENIZER).unwrap();
        let mut config = crate::config::Config::default();
        config.legacy_model_paths = Some(("model.gguf".into(), "tokenizer.json".into()));
        (root, config)
    }

    #[test]
    fn first_call_preparation_counts_without_loading_weights() {
        let (root, config) = tokenizer_fixture();
        let mut backend = super::RealBackend::new();
        assert_eq!(backend.count_tokens("hello world"), None);
        backend
            .prepare_complete_tokenizer(root.path(), &config, |_| Ok(()))
            .unwrap();
        let identity = backend.tokenizer_identity().unwrap().to_string();
        assert_eq!(backend.count_tokens("hello world"), Some(2));
        assert!(backend.model.is_none());
        assert!(backend.loaded_key.is_none());
        assert!(backend.matches_generation(None, config.legacy_model_paths.as_ref()));
        assert!(!backend.matches_generation(Some(&identity), None));
        backend
            .prepare_complete_tokenizer(root.path(), &config, |_| Ok(()))
            .unwrap();
        assert_eq!(backend.tokenizer_identity(), Some(identity.as_str()));
        assert!(backend.model.is_none());
    }

    #[test]
    fn prepared_runtime_denies_tokenizer_and_configuration_changes() {
        let (root, mut config) = tokenizer_fixture();
        let mut backend = super::RealBackend::new();
        backend
            .prepare_complete_tokenizer(root.path(), &config, |_| Ok(()))
            .unwrap();
        let identity = backend.tokenizer_identity().unwrap().to_string();
        config.legacy_model_paths = Some(("other.gguf".into(), "tokenizer.json".into()));
        assert!(!backend.matches_generation(None, config.legacy_model_paths.as_ref()));
        let error = backend
            .prepare_complete_tokenizer(root.path(), &config, |_| Ok(()))
            .unwrap_err();
        assert!(error.starts_with("ModelTokenizerChanged:"), "{error}");
        // This public generation call must fail at request identity checking,
        // before touching weights or invoking any inference.
        let error = backend
            .generate_legacy_paths(root.path(), "other.gguf", "tokenizer.json", "hello", 1)
            .unwrap_err();
        assert!(error.starts_with("ModelTokenizerChanged:"), "{error}");
        config.legacy_model_paths = Some(("model.gguf".into(), "tokenizer.json".into()));
        std::fs::write(root.path().join("tokenizer.json"), b"{}").unwrap();
        let error = backend
            .prepare_complete_tokenizer(root.path(), &config, |_| Ok(()))
            .unwrap_err();
        assert!(error.starts_with("ModelTokenizerChanged:"), "{error}");
        let error = backend
            .generate_legacy_paths(root.path(), "model.gguf", "tokenizer.json", "hello", 1)
            .unwrap_err();
        assert!(error.starts_with("ModelTokenizerChanged:"), "{error}");
        assert_eq!(backend.count_tokens("hello world"), Some(2));
        assert_eq!(backend.tokenizer_identity(), Some(identity.as_str()));
        assert!(backend.model.is_none());
    }

    #[test]
    fn prepared_runtime_denies_stream_and_root_switches_before_inference() {
        let (root, config) = tokenizer_fixture();
        let (other, _) = tokenizer_fixture();
        let mut backend = super::RealBackend::new();
        backend
            .prepare_complete_tokenizer(root.path(), &config, |_| Ok(()))
            .unwrap();
        let error = backend
            .generate_legacy_paths_stream(
                other.path(),
                "model.gguf",
                "tokenizer.json",
                "hello",
                1,
                |_| panic!("no callback before generation admission"),
            )
            .unwrap_err();
        assert!(error.starts_with("ModelTokenizerChanged:"), "{error}");
        assert!(backend.model.is_none());
        assert!(backend
            .prepare_complete_tokenizer(other.path(), &config, |_| Ok(()))
            .is_err());
    }

    #[test]
    fn preparation_observes_reads_preserves_cache_and_propagates_denial() {
        let (root, config) = tokenizer_fixture();
        let mut backend = super::RealBackend::new();
        // These are cache-metadata sentinels, not mock weights or model
        // qualification. The slot helper cannot borrow or alter cached weights.
        backend.loaded_key = Some("existing-generation".into());
        backend.loaded_request = Some("existing-request".into());
        let mut operations = Vec::new();
        backend
            .prepare_complete_tokenizer(root.path(), &config, |path| {
                operations.push(("fs.read", path.file_name().unwrap().to_owned()));
                Ok(())
            })
            .unwrap();
        assert_eq!(
            operations,
            vec![
                ("fs.read", std::ffi::OsString::from("model.gguf")),
                ("fs.read", std::ffi::OsString::from("tokenizer.json")),
            ]
        );
        assert_eq!(backend.loaded_key.as_deref(), Some("existing-generation"));
        assert_eq!(backend.loaded_request.as_deref(), Some("existing-request"));
        assert!(!backend.prepared_model_bound);
        assert!(backend.model.is_none());
        let identity = backend.tokenizer_identity().unwrap().to_string();
        operations.clear();
        let error = backend
            .prepare_complete_tokenizer(root.path(), &config, |path| {
                operations.push(("fs.read", path.file_name().unwrap().to_owned()));
                Err("CapabilityDenied: tokenizer fs.read".into())
            })
            .unwrap_err();
        assert_eq!(error, "CapabilityDenied: tokenizer fs.read");
        assert_eq!(
            operations,
            vec![("fs.read", std::ffi::OsString::from("tokenizer.json"))]
        );
        assert_eq!(backend.tokenizer_identity(), Some(identity.as_str()));
        assert_eq!(backend.loaded_key.as_deref(), Some("existing-generation"));
        assert_eq!(backend.loaded_request.as_deref(), Some("existing-request"));
        assert!(!backend.prepared_model_bound);
        assert!(backend.model.is_none());
    }

    #[test]
    fn denied_initial_read_does_not_touch_weights_or_initialize_tokenizer() {
        let root = tempfile::tempdir().unwrap();
        let mut config = crate::config::Config::default();
        config.legacy_model_paths = Some(("absent.gguf".into(), "absent.json".into()));
        let mut backend = super::RealBackend::new();
        let mut reads = Vec::new();
        let error = backend
            .prepare_complete_tokenizer(root.path(), &config, |path| {
                reads.push(path.to_path_buf());
                Err("CapabilityDenied: metadata fs.read".into())
            })
            .unwrap_err();
        assert_eq!(error, "CapabilityDenied: metadata fs.read");
        assert_eq!(reads, vec![root.path().join("absent.gguf")]);
        assert!(backend.prepared_tokenizer.is_none());
        assert!(backend.model.is_none());
    }

    #[test]
    fn prepared_request_counter_includes_bos_but_text_counter_does_not() {
        // Tokenizer-only qualification: invalid weights are never loaded.
        let (root, config) = tokenizer_fixture();
        let mut tokenizer: serde_json::Value = serde_json::from_slice(PLANNING_TOKENIZER).unwrap();
        tokenizer["model"]["vocab"]["<s>"] = serde_json::json!(3);
        tokenizer["added_tokens"] = serde_json::json!([{
            "id": 3, "content": "<s>", "single_word": false,
            "lstrip": false, "rstrip": false, "normalized": false, "special": true
        }]);
        tokenizer["post_processor"] = serde_json::json!({
            "type": "TemplateProcessing",
            "single": [
                {"SpecialToken": {"id": "<s>", "type_id": 0}},
                {"Sequence": {"id": "A", "type_id": 0}}
            ],
            "pair": [
                {"SpecialToken": {"id": "<s>", "type_id": 0}},
                {"Sequence": {"id": "A", "type_id": 0}},
                {"Sequence": {"id": "B", "type_id": 1}}
            ],
            "special_tokens": {"<s>": {"id": "<s>", "ids": [3], "tokens": ["<s>"]}}
        });
        std::fs::write(
            root.path().join("tokenizer.json"),
            serde_json::to_vec(&tokenizer).unwrap(),
        )
        .unwrap();
        let mut backend = super::RealBackend::new();
        assert_eq!(backend.count_request_tokens("hello world"), None);
        assert!(!backend.complete_model_is_loaded());
        backend
            .prepare_complete_tokenizer(root.path(), &config, |_| Ok(()))
            .unwrap();
        let identity = backend.tokenizer_identity().unwrap().to_string();
        assert_eq!(backend.count_tokens("hello world"), Some(2));
        assert_eq!(backend.count_request_tokens("hello world"), Some(3));
        assert_eq!(
            backend
                .prepared_tokenizer
                .as_ref()
                .unwrap()
                .count_request_tokens("hello world"),
            Some(3)
        );
        backend
            .prepare_complete_tokenizer(root.path(), &config, |_| Ok(()))
            .unwrap();
        assert_eq!(backend.count_request_tokens("hello world"), Some(3));
        assert_eq!(backend.tokenizer_identity(), Some(identity.as_str()));
        assert!(!backend.complete_model_is_loaded());
    }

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
