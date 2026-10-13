//! Real local model inference for Sema (LANGUAGE §5.33): loads a quantized
//! GGUF language model and generates text on the GPU (Apple Metal) when
//! available, else CPU. This is the non-mock model engine — the honest backend
//! behind `simulate`/`~=`/`semantic.*` once a model is configured. Built on
//! `candle` (pure-Rust tensors + kernels), no Python.

use std::collections::HashSet;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use byteorder::{LittleEndian, ReadBytesExt};
use candle_core::quantized::{gguf_file, GgmlDType};
use candle_core::Device;
use candle_transformers::generation::{LogitsProcessor, Sampling};
use candle_transformers::models::quantized_llama::ModelWeights;
use sha2::{Digest, Sha256};
use tokenizers::Tokenizer;

mod bundle;
mod embed;
mod ocr;
mod stt;
mod vision;
mod vqa;
pub use bundle::{ModelBundleError, PreparedGenerationTokenizer};
pub use embed::LocalEmbedder;
pub use ocr::LocalOcr;
pub use stt::LocalTranscriber;
pub use vision::LocalCaptioner;
pub use vqa::LocalVqa;

/// A loaded GGUF model ready for generation, pinned to a device.
pub struct LocalModel {
    model: ModelWeights,
    gguf_sha256: [u8; 32],
    tokenizer: std::sync::Arc<Tokenizer>,
    device: Device,
    eos: u32,
    pub device_kind: &'static str,
}

pub const MAX_GGUF_BYTES: u64 = 16 * 1024 * 1024 * 1024;
pub const MAX_TOKENIZER_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_GENERATION_TOKENS: usize = 65_536;
pub const MAX_PROMPT_BYTES: usize = 1024 * 1024;
pub const MAX_LOCAL_CONTEXT_TOKENS: usize = 2_048;
pub const MAX_MODEL_TEXT_BYTES: usize = 64 * 1024;
pub const MAX_MODEL_TEXT_TOKENS: usize = 512;
const MAX_IMAGE_DIMENSION: u32 = 8_192;
const MAX_IMAGE_PIXELS: u64 = 32 * 1024 * 1024;
const MAX_GGUF_METADATA_ITEMS: u64 = 16_384;
const MAX_GGUF_TENSORS: u64 = 131_072;
const MAX_GGUF_STRING_BYTES: u64 = 1024 * 1024;
const MAX_GGUF_TOTAL_STRING_BYTES: u64 = 32 * 1024 * 1024;
const MAX_GGUF_HEADER_BYTES: u64 = 64 * 1024 * 1024;
const MAX_GGUF_ARRAY_ITEMS: u64 = 262_144;
const MAX_GGUF_ARRAY_DEPTH: usize = 8;
const MAX_GGUF_DIMENSIONS: u32 = 8;
const MAX_GGUF_TENSOR_ELEMENTS: u64 = 16 * 1024 * 1024 * 1024;
const MAX_GGUF_TOTAL_ELEMENTS: u64 = 32 * 1024 * 1024 * 1024;
const MAX_GGUF_TENSOR_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_GGUF_TOTAL_TENSOR_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_GGUF_DEQUANTIZED_TENSOR_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_GGUF_ALIGNMENT: u64 = 4096;
const MAX_LLAMA_BLOCKS: u64 = 256;
const MAX_LLAMA_EMBEDDING: u64 = 32_768;
const MAX_LLAMA_FEED_FORWARD: u64 = 262_144;
const MAX_LLAMA_HEADS: u64 = 512;
const MAX_LLAMA_ROPE_DIMENSIONS: u64 = 8192;
const MAX_LLAMA_CONTEXT: u64 = 131_072;
const MAX_LLAMA_EXPERTS: u64 = 256;
const MAX_HF_REF_BYTES: u64 = 128;

#[derive(Debug, PartialEq)]
pub struct InferenceOptions {
    pub gguf: String,
    pub tokenizer: String,
    pub prompt: String,
    pub max_tokens: usize,
    pub temperature: f64,
    pub seed: u64,
}

impl InferenceOptions {
    pub fn parse(args: &[String]) -> std::result::Result<Self, String> {
        const FLAGS: &[&str] = &[
            "--gguf",
            "--tokenizer",
            "--prompt",
            "--max",
            "--temp",
            "--seed",
        ];
        let mut seen = Vec::new();
        let mut index = 0;
        while index < args.len() {
            let flag = args[index].as_str();
            if !FLAGS.contains(&flag) {
                return Err(format!("ModelArgumentError: unsupported option {flag:?}"));
            }
            if seen.contains(&flag) {
                return Err(format!("ModelArgumentError: duplicate option {flag}"));
            }
            seen.push(flag);
            match args.get(index + 1) {
                Some(value) if !value.starts_with("--") => {}
                _ => return Err(format!("ModelArgumentError: {flag} requires a value")),
            }
            index += 2;
        }
        let value = |flag: &str, default: &str| {
            args.iter()
                .position(|arg| arg == flag)
                .and_then(|index| args.get(index + 1))
                .cloned()
                .unwrap_or_else(|| default.to_string())
        };
        let gguf = value("--gguf", "");
        let tokenizer = value("--tokenizer", "");
        if gguf.is_empty() || tokenizer.is_empty() {
            return Err("ModelArgumentError: --gguf and --tokenizer are required".into());
        }
        let prompt = value("--prompt", "Hello");
        if prompt.len() > MAX_PROMPT_BYTES {
            return Err(format!(
                "ModelResourceError: prompt is {} bytes; maximum is {MAX_PROMPT_BYTES}",
                prompt.len()
            ));
        }
        let max_tokens = value("--max", "64")
            .parse::<usize>()
            .map_err(|_| "ModelArgumentError: --max must be a non-negative integer".to_string())?;
        if max_tokens > MAX_GENERATION_TOKENS {
            return Err(format!(
                "ModelResourceError: max_tokens {max_tokens} exceeds {MAX_GENERATION_TOKENS}"
            ));
        }
        let temperature = value("--temp", "0.0")
            .parse::<f64>()
            .map_err(|_| "ModelArgumentError: --temp must be a number".to_string())?;
        if !temperature.is_finite() || temperature < 0.0 {
            return Err("ModelArgumentError: --temp must be finite and non-negative".into());
        }
        let seed = value("--seed", "42")
            .parse::<u64>()
            .map_err(|_| "ModelArgumentError: --seed must be a non-negative integer".to_string())?;
        Ok(Self {
            gguf,
            tokenizer,
            prompt,
            max_tokens,
            temperature,
            seed,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ModelArtifactError {
    NotFound {
        kind: &'static str,
        path: PathBuf,
    },
    Corrupt {
        kind: &'static str,
        detail: String,
    },
    Resource {
        kind: &'static str,
        bytes: u64,
        max: u64,
    },
    ResourceDetail {
        kind: &'static str,
        detail: String,
    },
    Invalid {
        kind: &'static str,
        detail: String,
    },
}

impl fmt::Display for ModelArtifactError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { kind, path } => {
                write!(f, "ModelNotFound: {kind} artifact {}", path.display())
            }
            Self::Corrupt { kind, detail } => write!(f, "ModelCorrupt: {kind}: {detail}"),
            Self::Resource { kind, bytes, max } => {
                write!(
                    f,
                    "ModelResourceError: {kind} is {bytes} bytes; maximum is {max}"
                )
            }
            Self::ResourceDetail { kind, detail } => {
                write!(f, "ModelResourceError: {kind}: {detail}")
            }
            Self::Invalid { kind, detail } => write!(f, "ModelArtifactError: {kind}: {detail}"),
        }
    }
}

impl std::error::Error for ModelArtifactError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelArtifactInfo {
    pub gguf_bytes: u64,
    pub tokenizer_bytes: u64,
    pub gguf_version: u32,
}

/// Open, validated artifact descriptors. Project runtimes retain this object so
/// the bytes loaded later are the bytes that passed preflight even if a pathname
/// is replaced in the meantime.
pub struct ModelArtifacts {
    gguf: File,
    gguf_sha256: [u8; 32],
    tokenizer: std::sync::Arc<Tokenizer>,
    info: ModelArtifactInfo,
    identity: String,
    gguf_source: PathBuf,
    tokenizer_source: PathBuf,
}

impl ModelArtifacts {
    pub fn info(&self) -> &ModelArtifactInfo {
        &self.info
    }

    pub fn identity(&self) -> &str {
        &self.identity
    }

    pub fn sources_within(&self, root: &Path) -> bool {
        std::fs::canonicalize(root).is_ok_and(|root| {
            self.gguf_source.starts_with(&root) && self.tokenizer_source.starts_with(&root)
        })
    }

    fn verified_gguf(&self) -> std::result::Result<File, ModelArtifactError> {
        let mut file = self
            .gguf
            .try_clone()
            .map_err(|error| ModelArtifactError::Invalid {
                kind: "GGUF",
                detail: format!("clone validated descriptor: {error}"),
            })?;
        let digest = hash_opened_artifact("GGUF", &mut file, self.info.gguf_bytes)?;
        if digest != self.gguf_sha256 {
            return Err(ModelArtifactError::Invalid {
                kind: "GGUF",
                detail: "content changed after artifact preflight".into(),
            });
        }
        Ok(file)
    }
}

/// Cheap, bounded artifact preflight shared by the public CLI and project
/// config seam. Full architecture/tokenizer validation still happens in
/// `LocalModel::load`, but explicit missing/corrupt/resource failures are
/// rejected before model allocation.
pub fn validate_artifacts(
    gguf_path: impl AsRef<Path>,
    tokenizer_path: impl AsRef<Path>,
) -> std::result::Result<ModelArtifactInfo, ModelArtifactError> {
    open_artifacts(gguf_path, tokenizer_path).map(|artifacts| artifacts.info)
}

pub fn open_artifacts(
    gguf_path: impl AsRef<Path>,
    tokenizer_path: impl AsRef<Path>,
) -> std::result::Result<ModelArtifacts, ModelArtifactError> {
    let gguf_path = gguf_path.as_ref();
    let tokenizer_path = tokenizer_path.as_ref();
    let (gguf_source, gguf_bytes) = open_regular_artifact("GGUF", gguf_path, MAX_GGUF_BYTES)?;
    let gguf_source_path = verify_opened_path("GGUF", &gguf_source, gguf_path)?;
    let (tokenizer_file, tokenizer_bytes) =
        open_regular_artifact("tokenizer", tokenizer_path, MAX_TOKENIZER_BYTES)?;
    let tokenizer_source_path = verify_opened_path("tokenizer", &tokenizer_file, tokenizer_path)?;

    open_artifacts_from_descriptors(
        gguf_source,
        gguf_bytes,
        gguf_source_path,
        None,
        tokenizer_file,
        tokenizer_bytes,
        tokenizer_source_path,
        None,
        None,
        None,
    )
}

/// Open exact generation artifacts from an installed content-addressed bundle.
/// Runtime resolution never consults environment caches or repository refs.
pub fn open_generation_bundle(
    root: impl AsRef<Path>,
    manifest_path: &str,
) -> std::result::Result<ModelArtifacts, ModelBundleError> {
    bundle::open_generation_bundle(root.as_ref(), manifest_path)
}

/// Validate only the bounded manifest and content-addressed generation name.
/// Artifact hashing, snapshots, and model allocation remain deferred until an
/// authorized native load is selected.
pub fn validate_generation_bundle_manifest(
    root: impl AsRef<Path>,
    manifest_path: &str,
) -> std::result::Result<String, ModelBundleError> {
    bundle::validate_generation_bundle_manifest(root.as_ref(), manifest_path)
}

/// Read a bounded immutable tokenizer byte snapshot. When generation supplies
/// an already prepared object, verify its source digest at the caller and reuse
/// that object rather than parsing or substituting a different tokenizer.
fn read_tokenizer_snapshot(
    mut file: File,
    expected_bytes: u64,
    prepared: Option<&std::sync::Arc<Tokenizer>>,
) -> std::result::Result<(std::sync::Arc<Tokenizer>, [u8; 32]), ModelArtifactError> {
    if expected_bytes > MAX_TOKENIZER_BYTES {
        return Err(ModelArtifactError::Resource {
            kind: "tokenizer",
            bytes: expected_bytes,
            max: MAX_TOKENIZER_BYTES,
        });
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|error| ModelArtifactError::Invalid {
            kind: "tokenizer",
            detail: format!("rewind tokenizer snapshot: {error}"),
        })?;
    let mut bytes = Vec::with_capacity(expected_bytes as usize);
    file.take(expected_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| ModelArtifactError::Corrupt {
            kind: "tokenizer",
            detail: format!("read tokenizer snapshot: {error}"),
        })?;
    if bytes.len() as u64 != expected_bytes {
        return Err(ModelArtifactError::Invalid {
            kind: "tokenizer",
            detail: "content changed while snapshotting tokenizer".into(),
        });
    }
    let digest = Sha256::digest(&bytes).into();
    let tokenizer = match prepared {
        Some(tokenizer) => std::sync::Arc::clone(tokenizer),
        None => {
            if bytes
                .iter()
                .copied()
                .find(|byte| !byte.is_ascii_whitespace())
                != Some(b'{')
            {
                return Err(ModelArtifactError::Corrupt {
                    kind: "tokenizer",
                    detail: "expected a JSON object".into(),
                });
            }
            std::sync::Arc::new(Tokenizer::from_bytes(&bytes).map_err(|error| {
                ModelArtifactError::Corrupt {
                    kind: "tokenizer",
                    detail: error.to_string(),
                }
            })?)
        }
    };
    if tokenizer.get_truncation().is_some() {
        return Err(ModelArtifactError::Invalid {
            kind: "tokenizer",
            detail: "truncating tokenizers cannot preserve complete requests or responses".into(),
        });
    }
    Ok((tokenizer, digest))
}

#[allow(clippy::too_many_arguments)]
fn open_artifacts_from_descriptors(
    mut gguf_source: File,
    gguf_bytes: u64,
    gguf_source_path: PathBuf,
    expected_gguf_sha256: Option<[u8; 32]>,
    tokenizer_file: File,
    tokenizer_bytes: u64,
    tokenizer_source_path: PathBuf,
    expected_tokenizer_sha256: Option<[u8; 32]>,
    identity: Option<String>,
    prepared_tokenizer: Option<&std::sync::Arc<Tokenizer>>,
) -> std::result::Result<ModelArtifacts, ModelArtifactError> {
    let mut gguf = snapshot_artifact("GGUF", &mut gguf_source, gguf_bytes)?;

    let mut header = [0_u8; 8];
    gguf.read_exact(&mut header)
        .and_then(|()| gguf.seek(SeekFrom::Start(0)).map(|_| ()))
        .map_err(|error| ModelArtifactError::Corrupt {
            kind: "GGUF",
            detail: format!("cannot read header: {error}"),
        })?;
    if &header[..4] != b"GGUF" {
        return Err(ModelArtifactError::Corrupt {
            kind: "GGUF",
            detail: "missing GGUF magic".into(),
        });
    }
    let gguf_version = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    if !(2..=3).contains(&gguf_version) {
        return Err(ModelArtifactError::Corrupt {
            kind: "GGUF",
            detail: format!("unsupported format version {gguf_version}"),
        });
    }

    let (tokenizer, tokenizer_sha256) =
        read_tokenizer_snapshot(tokenizer_file, tokenizer_bytes, prepared_tokenizer)?;
    let gguf_sha256 = hash_opened_artifact("GGUF", &mut gguf, gguf_bytes)?;
    if expected_gguf_sha256.is_some_and(|expected| expected != gguf_sha256) {
        return Err(ModelArtifactError::Invalid {
            kind: "GGUF",
            detail: "content does not match bundle manifest SHA-256".into(),
        });
    }
    if expected_tokenizer_sha256.is_some_and(|expected| expected != tokenizer_sha256) {
        return Err(ModelArtifactError::Invalid {
            kind: "tokenizer",
            detail: "content does not match bundle manifest SHA-256".into(),
        });
    }
    let identity = identity.unwrap_or_else(|| {
        let mut digest = Sha256::new();
        digest.update(b"sema-model-artifacts-v1\0");
        digest.update(gguf_sha256);
        digest.update(tokenizer_sha256);
        digest
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    });
    Ok(ModelArtifacts {
        gguf,
        gguf_sha256,
        tokenizer,
        info: ModelArtifactInfo {
            gguf_bytes,
            tokenizer_bytes,
            gguf_version,
        },
        identity,
        gguf_source: gguf_source_path,
        tokenizer_source: tokenizer_source_path,
    })
}

fn verify_opened_path(
    kind: &'static str,
    file: &File,
    path: &Path,
) -> std::result::Result<PathBuf, ModelArtifactError> {
    let canonical = std::fs::canonicalize(path).map_err(|error| ModelArtifactError::Invalid {
        kind,
        detail: format!("re-resolve opened path: {error}"),
    })?;
    let opened = file
        .metadata()
        .map_err(|error| ModelArtifactError::Invalid {
            kind,
            detail: format!("inspect opened descriptor: {error}"),
        })?;
    let current = std::fs::metadata(&canonical).map_err(|error| ModelArtifactError::Invalid {
        kind,
        detail: format!("inspect re-resolved path: {error}"),
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if opened.dev() != current.dev() || opened.ino() != current.ino() {
            return Err(ModelArtifactError::Invalid {
                kind,
                detail: "path identity changed while opening artifact".into(),
            });
        }
    }
    #[cfg(not(unix))]
    if opened.len() != current.len() || opened.modified().ok() != current.modified().ok() {
        return Err(ModelArtifactError::Invalid {
            kind,
            detail: "path identity changed while opening artifact".into(),
        });
    }
    Ok(canonical)
}

fn snapshot_artifact(
    kind: &'static str,
    source: &mut File,
    expected_bytes: u64,
) -> std::result::Result<File, ModelArtifactError> {
    source
        .seek(SeekFrom::Start(0))
        .map_err(|error| ModelArtifactError::Invalid {
            kind,
            detail: format!("rewind for private snapshot: {error}"),
        })?;
    let mut snapshot = tempfile::tempfile().map_err(|error| ModelArtifactError::Invalid {
        kind,
        detail: format!("create private snapshot: {error}"),
    })?;
    let copied =
        std::io::copy(&mut source.take(expected_bytes + 1), &mut snapshot).map_err(|error| {
            ModelArtifactError::Invalid {
                kind,
                detail: format!("copy private snapshot: {error}"),
            }
        })?;
    if copied != expected_bytes {
        return Err(ModelArtifactError::Invalid {
            kind,
            detail: format!(
                "content changed while snapshotting: expected {expected_bytes} bytes, copied {copied}"
            ),
        });
    }
    snapshot
        .seek(SeekFrom::Start(0))
        .map_err(|error| ModelArtifactError::Invalid {
            kind,
            detail: format!("rewind private snapshot: {error}"),
        })?;
    Ok(snapshot)
}

fn hash_opened_artifact(
    kind: &'static str,
    file: &mut File,
    expected_bytes: u64,
) -> std::result::Result<[u8; 32], ModelArtifactError> {
    file.seek(SeekFrom::Start(0))
        .map_err(|error| ModelArtifactError::Invalid {
            kind,
            detail: format!("rewind for identity check: {error}"),
        })?;
    let mut digest = Sha256::new();
    let mut total = 0_u64;
    let mut chunk = [0_u8; 64 * 1024];
    loop {
        let count = file
            .read(&mut chunk)
            .map_err(|error| ModelArtifactError::Invalid {
                kind,
                detail: format!("read for identity check: {error}"),
            })?;
        if count == 0 {
            break;
        }
        total = total.saturating_add(count as u64);
        if total > expected_bytes {
            return Err(ModelArtifactError::Invalid {
                kind,
                detail: "content grew after artifact preflight".into(),
            });
        }
        digest.update(&chunk[..count]);
    }
    if total != expected_bytes {
        return Err(ModelArtifactError::Invalid {
            kind,
            detail: format!("content size changed after artifact preflight: {total} bytes"),
        });
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|error| ModelArtifactError::Invalid {
            kind,
            detail: format!("rewind after identity check: {error}"),
        })?;
    Ok(digest.finalize().into())
}

fn open_regular_artifact(
    kind: &'static str,
    path: &Path,
    max: u64,
) -> std::result::Result<(File, u64), ModelArtifactError> {
    let link_metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ModelArtifactError::NotFound {
                kind,
                path: path.to_path_buf(),
            });
        }
        Err(error) => {
            return Err(ModelArtifactError::Invalid {
                kind,
                detail: error.to_string(),
            });
        }
    };
    if link_metadata.file_type().is_symlink() || !link_metadata.is_file() {
        return Err(ModelArtifactError::Invalid {
            kind,
            detail: format!("{} is not a non-symlink regular file", path.display()),
        });
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options
        .open(path)
        .map_err(|error| ModelArtifactError::Invalid {
            kind,
            detail: format!("open {}: {error}", path.display()),
        })?;
    let metadata = file
        .metadata()
        .map_err(|error| ModelArtifactError::Invalid {
            kind,
            detail: format!("inspect opened {}: {error}", path.display()),
        })?;
    if !metadata.is_file() {
        return Err(ModelArtifactError::Invalid {
            kind,
            detail: format!("{} did not open as a regular file", path.display()),
        });
    }
    if metadata.len() > max {
        return Err(ModelArtifactError::Resource {
            kind,
            bytes: metadata.len(),
            max,
        });
    }
    Ok((file, metadata.len()))
}

fn validate_generation_request(prompt: &str, max_tokens: usize, temperature: f64) -> Result<()> {
    if !temperature.is_finite() || temperature < 0.0 {
        anyhow::bail!(
            "ModelArgumentError: temperature must be finite and non-negative, got {temperature}"
        );
    }
    if max_tokens > MAX_GENERATION_TOKENS {
        anyhow::bail!(
            "ModelResourceError: max_tokens {max_tokens} exceeds {MAX_GENERATION_TOKENS}"
        );
    }
    if prompt.len() > MAX_PROMPT_BYTES {
        anyhow::bail!(
            "ModelResourceError: prompt is {} bytes; maximum is {MAX_PROMPT_BYTES}",
            prompt.len()
        );
    }
    Ok(())
}

fn validate_local_context(prompt_tokens: usize, max_tokens: usize) -> Result<()> {
    let context_tokens = prompt_tokens
        .checked_add(max_tokens)
        .ok_or_else(|| anyhow::anyhow!("ModelResourceError: context token count overflow"))?;
    if context_tokens > MAX_LOCAL_CONTEXT_TOKENS {
        anyhow::bail!(
            "ModelResourceError: local context requires {context_tokens} tokens; maximum is {MAX_LOCAL_CONTEXT_TOKENS}"
        );
    }
    Ok(())
}

struct GgufScanner<'a> {
    file: &'a mut File,
    bytes: u64,
    version: u32,
    array_items: u64,
    string_bytes: u64,
}

impl GgufScanner<'_> {
    fn corrupt(detail: impl Into<String>) -> ModelArtifactError {
        ModelArtifactError::Corrupt {
            kind: "GGUF",
            detail: detail.into(),
        }
    }

    fn resource(detail: impl Into<String>) -> ModelArtifactError {
        ModelArtifactError::ResourceDetail {
            kind: "GGUF header",
            detail: detail.into(),
        }
    }

    fn u32(&mut self) -> std::result::Result<u32, ModelArtifactError> {
        self.file
            .read_u32::<LittleEndian>()
            .map_err(|error| Self::corrupt(format!("truncated u32: {error}")))
    }

    fn u64(&mut self) -> std::result::Result<u64, ModelArtifactError> {
        self.file
            .read_u64::<LittleEndian>()
            .map_err(|error| Self::corrupt(format!("truncated u64: {error}")))
    }

    fn count(&mut self) -> std::result::Result<u64, ModelArtifactError> {
        if self.version == 1 {
            self.u32().map(u64::from)
        } else {
            self.u64()
        }
    }

    fn skip(&mut self, bytes: u64) -> std::result::Result<(), ModelArtifactError> {
        let position = self
            .file
            .stream_position()
            .map_err(|error| Self::corrupt(format!("read position: {error}")))?;
        let end = position
            .checked_add(bytes)
            .ok_or_else(|| Self::resource("GGUF header offset overflow"))?;
        if end > self.bytes {
            return Err(Self::corrupt("GGUF header length exceeds the artifact"));
        }
        if end > MAX_GGUF_HEADER_BYTES {
            return Err(Self::resource(format!(
                "GGUF header exceeds {MAX_GGUF_HEADER_BYTES} bytes"
            )));
        }
        self.file
            .seek(SeekFrom::Start(end))
            .map_err(|error| Self::corrupt(format!("skip header value: {error}")))?;
        Ok(())
    }

    fn string_length(&mut self) -> std::result::Result<u64, ModelArtifactError> {
        let length = self.count()?;
        if length > MAX_GGUF_STRING_BYTES {
            return Err(Self::resource(format!(
                "GGUF string length {length} exceeds {MAX_GGUF_STRING_BYTES}"
            )));
        }
        self.string_bytes = self
            .string_bytes
            .checked_add(length)
            .ok_or_else(|| Self::resource("GGUF aggregate string bytes overflow"))?;
        if self.string_bytes > MAX_GGUF_TOTAL_STRING_BYTES {
            return Err(Self::resource(format!(
                "GGUF strings contain {} bytes; maximum is {MAX_GGUF_TOTAL_STRING_BYTES}",
                self.string_bytes
            )));
        }
        Ok(length)
    }

    fn string(&mut self) -> std::result::Result<(), ModelArtifactError> {
        let length = self.string_length()?;
        self.skip(length)
    }

    fn text(&mut self) -> std::result::Result<String, ModelArtifactError> {
        let length = self.string_length()? as usize;
        let mut bytes = vec![0; length];
        self.file
            .read_exact(&mut bytes)
            .map_err(|error| Self::corrupt(format!("truncated string: {error}")))?;
        String::from_utf8(bytes).map_err(|_| Self::corrupt("GGUF key/value is not UTF-8"))
    }

    fn value(
        &mut self,
        value_type: u32,
        depth: usize,
    ) -> std::result::Result<(), ModelArtifactError> {
        match value_type {
            0 | 1 | 7 => self.skip(1),
            2 | 3 => self.skip(2),
            4..=6 => self.skip(4),
            8 => self.string(),
            9 => {
                if depth >= MAX_GGUF_ARRAY_DEPTH {
                    return Err(Self::resource("GGUF array nesting exceeds the limit"));
                }
                let element_type = self.u32()?;
                if element_type > 12 {
                    return Err(Self::corrupt(format!(
                        "unknown GGUF array element type {element_type}"
                    )));
                }
                let count = self.count()?;
                self.array_items = self
                    .array_items
                    .checked_add(count)
                    .ok_or_else(|| Self::resource("GGUF array item count overflow"))?;
                if self.array_items > MAX_GGUF_ARRAY_ITEMS {
                    return Err(Self::resource(format!(
                        "GGUF arrays contain {} items; maximum is {MAX_GGUF_ARRAY_ITEMS}",
                        self.array_items
                    )));
                }
                for _ in 0..count {
                    self.value(element_type, depth + 1)?;
                }
                Ok(())
            }
            10..=12 => self.skip(8),
            other => Err(Self::corrupt(format!("unknown GGUF metadata type {other}"))),
        }
    }
}

#[derive(Default)]
struct GgufMetadata {
    architecture: Option<String>,
    alignment: Option<u64>,
    blocks: Option<u64>,
    embedding: Option<u64>,
    feed_forward: Option<u64>,
    heads: Option<u64>,
    kv_heads: Option<u64>,
    rope_dimensions: Option<u64>,
    context: Option<u64>,
    experts: Option<u64>,
    experts_used: Option<u64>,
}

impl GgufMetadata {
    fn capture(
        &mut self,
        key: &str,
        value_type: u32,
        scanner: &mut GgufScanner<'_>,
    ) -> std::result::Result<(), ModelArtifactError> {
        if key == "general.architecture" {
            if value_type != 8 {
                return Err(GgufScanner::corrupt(
                    "general.architecture must be a string",
                ));
            }
            self.architecture = Some(scanner.text()?);
            return Ok(());
        }
        let slot = match key {
            "general.alignment" => &mut self.alignment,
            "llama.block_count" => &mut self.blocks,
            "llama.embedding_length" => &mut self.embedding,
            "llama.feed_forward_length" => &mut self.feed_forward,
            "llama.attention.head_count" => &mut self.heads,
            "llama.attention.head_count_kv" => &mut self.kv_heads,
            "llama.rope.dimension_count" => &mut self.rope_dimensions,
            "llama.context_length" => &mut self.context,
            "llama.expert_count" => &mut self.experts,
            "llama.expert_used_count" => &mut self.experts_used,
            _ => return scanner.value(value_type, 0),
        };
        if value_type != 4 {
            return Err(GgufScanner::corrupt(format!(
                "GGUF metadata {key} must be u32"
            )));
        }
        *slot = Some(u64::from(scanner.u32()?));
        Ok(())
    }

    fn validate(&self) -> std::result::Result<u64, ModelArtifactError> {
        if self
            .architecture
            .as_deref()
            .is_some_and(|value| value != "llama")
        {
            return Err(GgufScanner::corrupt(
                "GGUF architecture is not compatible with the llama backend",
            ));
        }
        for (name, value, maximum) in [
            ("block_count", self.blocks, MAX_LLAMA_BLOCKS),
            ("embedding_length", self.embedding, MAX_LLAMA_EMBEDDING),
            (
                "feed_forward_length",
                self.feed_forward,
                MAX_LLAMA_FEED_FORWARD,
            ),
            ("attention.head_count", self.heads, MAX_LLAMA_HEADS),
            ("attention.head_count_kv", self.kv_heads, MAX_LLAMA_HEADS),
            (
                "rope.dimension_count",
                self.rope_dimensions,
                MAX_LLAMA_ROPE_DIMENSIONS,
            ),
            ("context_length", self.context, MAX_LLAMA_CONTEXT),
        ] {
            if value.is_some_and(|value| value == 0 || value > maximum) {
                return Err(GgufScanner::resource(format!(
                    "GGUF llama.{name} is outside 1..={maximum}"
                )));
            }
        }
        if self.experts.is_some_and(|value| value > MAX_LLAMA_EXPERTS)
            || self
                .experts_used
                .is_some_and(|value| value > MAX_LLAMA_EXPERTS)
        {
            return Err(GgufScanner::resource(format!(
                "GGUF llama expert counts exceed {MAX_LLAMA_EXPERTS}"
            )));
        }
        if let (Some(embedding), Some(heads)) = (self.embedding, self.heads) {
            if embedding % heads != 0 {
                return Err(GgufScanner::corrupt(
                    "GGUF embedding length is not divisible by attention heads",
                ));
            }
            if self
                .rope_dimensions
                .is_some_and(|rope| rope != embedding / heads || rope % 2 != 0)
            {
                return Err(GgufScanner::corrupt(
                    "GGUF rope dimensions do not match the even attention head dimension",
                ));
            }
        }
        if let (Some(heads), Some(kv_heads)) = (self.heads, self.kv_heads) {
            if heads % kv_heads != 0 {
                return Err(GgufScanner::corrupt(
                    "GGUF attention heads are not divisible by KV heads",
                ));
            }
        }
        if self.experts_used.unwrap_or(0) > self.experts.unwrap_or(0) {
            return Err(GgufScanner::corrupt(
                "GGUF used expert count exceeds expert count",
            ));
        }
        let alignment = self.alignment.unwrap_or(32);
        if alignment == 0 || alignment > MAX_GGUF_ALIGNMENT || !alignment.is_power_of_two() {
            return Err(GgufScanner::resource(format!(
                "GGUF alignment must be a power of two in 1..={MAX_GGUF_ALIGNMENT}"
            )));
        }
        Ok(alignment)
    }
}

fn ggml_dtype(code: u32) -> std::result::Result<GgmlDType, ModelArtifactError> {
    match code {
        0 => Ok(GgmlDType::F32),
        1 => Ok(GgmlDType::F16),
        2 => Ok(GgmlDType::Q4_0),
        3 => Ok(GgmlDType::Q4_1),
        6 => Ok(GgmlDType::Q5_0),
        7 => Ok(GgmlDType::Q5_1),
        8 => Ok(GgmlDType::Q8_0),
        9 => Ok(GgmlDType::Q8_1),
        10 => Ok(GgmlDType::Q2K),
        11 => Ok(GgmlDType::Q3K),
        12 => Ok(GgmlDType::Q4K),
        13 => Ok(GgmlDType::Q5K),
        14 => Ok(GgmlDType::Q6K),
        15 => Ok(GgmlDType::Q8K),
        _ => Err(GgufScanner::corrupt(format!(
            "unknown GGUF tensor dtype {code}"
        ))),
    }
}

fn preflight_gguf_structure(
    file: &mut File,
    bytes: u64,
) -> std::result::Result<(), ModelArtifactError> {
    file.seek(SeekFrom::Start(0))
        .map_err(|error| GgufScanner::corrupt(format!("rewind header: {error}")))?;
    let mut scanner = GgufScanner {
        file,
        bytes,
        version: 0,
        array_items: 0,
        string_bytes: 0,
    };
    if scanner.u32()? != 0x4655_4747 {
        return Err(GgufScanner::corrupt("missing GGUF magic"));
    }
    scanner.version = scanner.u32()?;
    if !(2..=3).contains(&scanner.version) {
        return Err(GgufScanner::corrupt(format!(
            "unsupported GGUF version {}",
            scanner.version
        )));
    }
    let tensors = scanner.count()?;
    let metadata = scanner.count()?;
    if tensors > MAX_GGUF_TENSORS || metadata > MAX_GGUF_METADATA_ITEMS {
        return Err(GgufScanner::resource(format!(
            "GGUF declares {tensors} tensors/{metadata} metadata items; maxima are {MAX_GGUF_TENSORS}/{MAX_GGUF_METADATA_ITEMS}"
        )));
    }
    let mut metadata_keys = HashSet::new();
    metadata_keys
        .try_reserve(metadata as usize)
        .map_err(|_| GgufScanner::resource("GGUF metadata-key allocation failed"))?;
    let mut model_metadata = GgufMetadata::default();
    for _ in 0..metadata {
        let key = scanner.text()?;
        if !metadata_keys.insert(key.clone()) {
            return Err(GgufScanner::corrupt(format!(
                "duplicate GGUF metadata key {key:?}"
            )));
        }
        let value_type = scanner.u32()?;
        model_metadata.capture(&key, value_type, &mut scanner)?;
    }
    let alignment = model_metadata.validate()?;
    let mut total_elements = 0_u64;
    let mut total_tensor_bytes = 0_u64;
    let mut extents = Vec::new();
    extents
        .try_reserve_exact(tensors as usize)
        .map_err(|_| GgufScanner::resource("GGUF tensor-extent allocation failed"))?;
    for _ in 0..tensors {
        scanner.string()?;
        let dimensions = scanner.u32()?;
        if dimensions > MAX_GGUF_DIMENSIONS {
            return Err(GgufScanner::resource(format!(
                "GGUF tensor rank {dimensions} exceeds {MAX_GGUF_DIMENSIONS}"
            )));
        }
        let mut elements = 1_u64;
        let mut first_dimension = None;
        for dimension_index in 0..dimensions {
            let dimension = scanner.count()?;
            if dimension_index == 0 {
                first_dimension = Some(dimension);
            }
            elements = elements
                .checked_mul(dimension)
                .ok_or_else(|| GgufScanner::resource("GGUF tensor shape overflow"))?;
            if elements > MAX_GGUF_TENSOR_ELEMENTS {
                return Err(GgufScanner::resource(format!(
                    "GGUF tensor declares {elements} elements; maximum is {MAX_GGUF_TENSOR_ELEMENTS}"
                )));
            }
        }
        total_elements = total_elements
            .checked_add(elements)
            .ok_or_else(|| GgufScanner::resource("GGUF total element count overflow"))?;
        if total_elements > MAX_GGUF_TOTAL_ELEMENTS {
            return Err(GgufScanner::resource(format!(
                "GGUF tensors declare {total_elements} total elements; maximum is {MAX_GGUF_TOTAL_ELEMENTS}"
            )));
        }
        let dtype = ggml_dtype(scanner.u32()?)?;
        let block_size = dtype.block_size() as u64;
        if block_size > 1
            && (first_dimension.is_none()
                || first_dimension.is_some_and(|size| size % block_size != 0))
        {
            return Err(GgufScanner::corrupt(format!(
                "GGUF quantized tensor row is not divisible by block size {block_size}"
            )));
        }
        if elements % block_size != 0 {
            return Err(GgufScanner::corrupt(format!(
                "GGUF tensor element count {elements} is not divisible by block size {block_size}"
            )));
        }
        let tensor_bytes = elements
            .checked_div(block_size)
            .and_then(|blocks| blocks.checked_mul(dtype.type_size() as u64))
            .ok_or_else(|| GgufScanner::resource("GGUF tensor byte count overflow"))?;
        let dequantized_bytes = elements
            .checked_mul(4)
            .ok_or_else(|| GgufScanner::resource("GGUF dequantized tensor bytes overflow"))?;
        if tensor_bytes > MAX_GGUF_TENSOR_BYTES
            || dequantized_bytes > MAX_GGUF_DEQUANTIZED_TENSOR_BYTES
        {
            return Err(GgufScanner::resource(format!(
                "GGUF tensor needs {tensor_bytes} raw/{dequantized_bytes} dequantized bytes"
            )));
        }
        total_tensor_bytes = total_tensor_bytes
            .checked_add(tensor_bytes)
            .ok_or_else(|| GgufScanner::resource("GGUF total tensor bytes overflow"))?;
        if total_tensor_bytes > MAX_GGUF_TOTAL_TENSOR_BYTES || total_tensor_bytes > bytes {
            return Err(GgufScanner::resource(format!(
                "GGUF tensors declare {total_tensor_bytes} bytes; artifact={bytes}, budget={MAX_GGUF_TOTAL_TENSOR_BYTES}"
            )));
        }
        let offset = scanner.u64()?;
        extents.push((offset, tensor_bytes));
    }
    let header_end = scanner
        .file
        .stream_position()
        .map_err(|error| GgufScanner::corrupt(format!("GGUF header position: {error}")))?;
    if header_end > MAX_GGUF_HEADER_BYTES {
        return Err(GgufScanner::resource(format!(
            "GGUF header is {header_end} bytes; maximum is {MAX_GGUF_HEADER_BYTES}"
        )));
    }
    let tensor_data_start = header_end
        .checked_add(alignment - 1)
        .map(|value| value / alignment * alignment)
        .ok_or_else(|| GgufScanner::resource("GGUF aligned data offset overflow"))?;
    if tensors > 0 && tensor_data_start > bytes {
        return Err(GgufScanner::resource(
            "GGUF aligned tensor-data start exceeds the artifact",
        ));
    }
    extents.sort_unstable_by_key(|extent| extent.0);
    let mut previous_end = 0_u64;
    for (offset, tensor_bytes) in extents {
        if offset % alignment != 0 || offset < previous_end {
            return Err(GgufScanner::corrupt(
                "GGUF tensor extents are unaligned or overlap",
            ));
        }
        previous_end = offset
            .checked_add(tensor_bytes)
            .ok_or_else(|| GgufScanner::resource("GGUF tensor extent overflow"))?;
        let absolute_end = tensor_data_start
            .checked_add(previous_end)
            .ok_or_else(|| GgufScanner::resource("GGUF absolute tensor extent overflow"))?;
        if absolute_end > bytes {
            return Err(GgufScanner::resource(format!(
                "GGUF tensor extent {absolute_end} exceeds the {bytes}-byte artifact"
            )));
        }
    }
    scanner
        .file
        .seek(SeekFrom::Start(0))
        .map_err(|error| GgufScanner::corrupt(format!("rewind after preflight: {error}")))?;
    Ok(())
}

/// Resolve a bounded HuggingFace artifact from the existing confined cache.
/// Runtime inference never downloads unbounded weights or writes host cache
/// state; operators prefetch reviewed artifacts out of band.
pub struct HfFile {
    _file: File,
    path: PathBuf,
}

#[derive(Debug)]
struct HfCacheMiss {
    repo_id: String,
    file: String,
}

impl fmt::Display for HfCacheMiss {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "ModelNotFound: cached HuggingFace artifact {}/{}; prefetch it explicitly",
            self.repo_id, self.file
        )
    }
}

impl std::error::Error for HfCacheMiss {}

impl AsRef<Path> for HfFile {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

struct LocalHfCache {
    root: PathBuf,
}

#[derive(Debug)]
struct CachedHfPath {
    path: PathBuf,
    allowed_root: PathBuf,
}

impl LocalHfCache {
    fn from_environment() -> Result<Self> {
        Ok(Self {
            root: hf_cache_root_from(
                std::env::var_os("HF_HOME").map(PathBuf::from),
                std::env::var_os("HOME").map(PathBuf::from),
                std::env::var_os("USERPROFILE").map(PathBuf::from),
                cfg!(windows),
            )?,
        })
    }

    /// Match hf-hub's local model-cache layout: `refs/main` selects a snapshot
    /// whose files may be regular files or symlinks into the same repo's
    /// `blobs` directory.
    fn model_file(&self, repo_id: &str, file: &str) -> Result<Option<CachedHfPath>> {
        let root = match std::fs::canonicalize(&self.root) {
            Ok(root) => root,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("resolve HuggingFace cache"),
        };
        let repo = match canonical_cache_directory(
            &root.join(format!("models--{}", repo_id.replace('/', "--"))),
            &root,
            "repository",
        )? {
            Some(repo) => repo,
            None => return Ok(None),
        };
        let refs = match canonical_cache_directory(&repo.join("refs"), &repo, "refs")? {
            Some(refs) => refs,
            None => return Ok(None),
        };
        let ref_path = refs.join("main");
        let ref_metadata = match std::fs::symlink_metadata(&ref_path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("inspect HuggingFace main ref"),
        };
        if ref_metadata.file_type().is_symlink() || !ref_metadata.is_file() {
            anyhow::bail!("ModelPathError: HuggingFace main ref is not a regular file");
        }
        let resolved_ref =
            std::fs::canonicalize(&ref_path).context("resolve HuggingFace main ref")?;
        if !resolved_ref.starts_with(&refs) {
            anyhow::bail!("ModelPathError: HuggingFace main ref escapes its refs directory");
        }
        let (ref_file, ref_bytes) =
            open_regular_artifact("HuggingFace main ref", &ref_path, MAX_HF_REF_BYTES)
                .map_err(anyhow::Error::new)?;
        let mut revision = String::new();
        ref_file
            .take(ref_bytes + 1)
            .read_to_string(&mut revision)
            .context("read HuggingFace main ref")?;
        let revision = revision.trim();
        validate_hf_revision(revision)?;
        let snapshots =
            match canonical_cache_directory(&repo.join("snapshots"), &repo, "snapshots")? {
                Some(snapshots) => snapshots,
                None => return Ok(None),
            };
        let snapshot = match canonical_cache_directory(
            &snapshots.join(revision),
            &snapshots,
            "snapshot revision",
        )? {
            Some(snapshot) => snapshot,
            None => return Ok(None),
        };
        let candidate = snapshot.join(file);
        let metadata = match std::fs::symlink_metadata(&candidate) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("inspect HuggingFace snapshot artifact"),
        };
        let (resolved, allowed_root) = if metadata.file_type().is_symlink() {
            let blobs = canonical_cache_directory(&repo.join("blobs"), &repo, "blobs")?
                .ok_or_else(|| {
                    anyhow::anyhow!("ModelPathError: HuggingFace blobs directory is missing")
                })?;
            let resolved = std::fs::canonicalize(&candidate)
                .context("resolve HuggingFace snapshot blob link")?;
            if !resolved.starts_with(&blobs) {
                anyhow::bail!(
                    "ModelPathError: HuggingFace snapshot blob link escapes its repository"
                );
            }
            (resolved, blobs)
        } else {
            if !metadata.is_file() {
                anyhow::bail!("ModelPathError: HuggingFace snapshot artifact is not a file");
            }
            let resolved = std::fs::canonicalize(&candidate)
                .context("resolve HuggingFace snapshot artifact")?;
            if !resolved.starts_with(&snapshot) {
                anyhow::bail!("ModelPathError: HuggingFace snapshot escapes its revision");
            }
            (resolved, snapshot)
        };
        Ok(Some(CachedHfPath {
            path: resolved,
            allowed_root,
        }))
    }
}

fn canonical_cache_directory(path: &Path, parent: &Path, kind: &str) -> Result<Option<PathBuf>> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("inspect HuggingFace {kind}")),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        anyhow::bail!("ModelPathError: HuggingFace {kind} is not a non-symlink directory");
    }
    let resolved =
        std::fs::canonicalize(path).with_context(|| format!("resolve HuggingFace {kind}"))?;
    if !resolved.starts_with(parent) {
        anyhow::bail!("ModelPathError: HuggingFace {kind} escapes its parent");
    }
    Ok(Some(resolved))
}

fn hf_cache_root_from(
    hf_home: Option<PathBuf>,
    home: Option<PathBuf>,
    user_profile: Option<PathBuf>,
    windows: bool,
) -> Result<PathBuf> {
    let mut root = if let Some(root) = hf_home {
        root
    } else if let Some(root) = if windows {
        user_profile.or(home)
    } else {
        home.or(user_profile)
    } {
        root.join(".cache").join("huggingface")
    } else {
        anyhow::bail!("ModelConfigError: HF_HOME, HOME, or USERPROFILE is required");
    };
    root.push("hub");
    Ok(root)
}

fn cached_hf_path(cache: &LocalHfCache, repo_id: &str, file: &str) -> Result<CachedHfPath> {
    cache.model_file(repo_id, file)?.ok_or_else(|| {
        HfCacheMiss {
            repo_id: repo_id.to_string(),
            file: file.to_string(),
        }
        .into()
    })
}

fn validate_hf_revision(revision: &str) -> Result<()> {
    if revision.is_empty()
        || revision.len() > MAX_HF_REF_BYTES as usize
        || revision == "."
        || revision == ".."
        || !revision
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        anyhow::bail!("ModelPathError: invalid HuggingFace cached revision {revision:?}");
    }
    Ok(())
}

pub fn hf_file(repo_id: &str, file: &str) -> Result<HfFile> {
    validate_hf_repo_id(repo_id)?;
    validate_hf_file(file)?;
    let cache = LocalHfCache::from_environment()?;
    let cached = cached_hf_path(&cache, repo_id, file)?;
    let allowed_root = std::fs::canonicalize(&cached.allowed_root)
        .context("resolve HuggingFace artifact provenance root")?;
    if allowed_root != cached.allowed_root {
        anyhow::bail!("ModelPathError: cached HuggingFace provenance root changed identity");
    }
    let resolved = std::fs::canonicalize(&cached.path)
        .with_context(|| format!("resolve cached HuggingFace artifact {repo_id}/{file}"))?;
    if !resolved.starts_with(&allowed_root) {
        anyhow::bail!("ModelPathError: cached HuggingFace artifact escapes its repository");
    }
    let metadata = std::fs::metadata(&resolved)
        .with_context(|| format!("inspect cached HuggingFace artifact {repo_id}/{file}"))?;
    if !metadata.is_file() {
        anyhow::bail!("ModelPathError: cached HuggingFace artifact is not a regular file");
    }
    let max = if file.ends_with(".json") {
        MAX_TOKENIZER_BYTES
    } else {
        MAX_GGUF_BYTES
    };
    if metadata.len() > max {
        anyhow::bail!(
            "ModelResourceError: cached {file} is {} bytes; maximum is {max}",
            metadata.len()
        );
    }
    let (mut source, opened_bytes) = open_regular_artifact("HuggingFace cache", &resolved, max)?;
    if opened_bytes != metadata.len() {
        anyhow::bail!("ModelPathError: cached HuggingFace artifact changed before snapshot");
    }
    let final_target = std::fs::canonicalize(&resolved)?;
    if !final_target.starts_with(&allowed_root) {
        anyhow::bail!("ModelPathError: cached HuggingFace artifact changed repositories");
    }
    let snapshot = snapshot_artifact("HuggingFace cache", &mut source, opened_bytes)?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let prefix = if cfg!(target_os = "linux") {
            "/proc/self/fd"
        } else {
            "/dev/fd"
        };
        return Ok(HfFile {
            path: PathBuf::from(format!("{prefix}/{}", snapshot.as_raw_fd())),
            _file: snapshot,
        });
    }
    #[cfg(not(unix))]
    {
        let _ = snapshot;
        anyhow::bail!("ModelUnavailable: private HuggingFace snapshots require fd paths")
    }
}

fn validate_hf_repo_id(repo_id: &str) -> Result<()> {
    let parts: Vec<&str> = repo_id.split('/').collect();
    if parts.is_empty()
        || parts.len() > 2
        || repo_id.len() > 256
        || parts.iter().any(|part| {
            part.is_empty()
                || *part == "."
                || *part == ".."
                || !part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        })
    {
        anyhow::bail!("ModelConfigError: invalid HuggingFace repository id {repo_id:?}");
    }
    Ok(())
}

fn validate_hf_file(file: &str) -> Result<()> {
    if file.is_empty()
        || file.len() > 128
        || file == "."
        || file == ".."
        || !file
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        anyhow::bail!("ModelConfigError: invalid HuggingFace artifact name {file:?}");
    }
    Ok(())
}

/// Choose the best available device: Metal GPU, else CPU.
pub fn best_device() -> (Device, &'static str) {
    #[cfg(all(feature = "metal", target_os = "macos"))]
    if metal::Device::all().is_empty() {
        return (Device::Cpu, "cpu");
    }
    match Device::new_metal(0) {
        Ok(d) => (d, "metal-gpu"),
        Err(_) => (Device::Cpu, "cpu"),
    }
}

pub(crate) fn validate_image_dimensions(path: &str) -> Result<()> {
    let reader = image::ImageReader::open(path)
        .with_context(|| format!("open image {path}"))?
        .with_guessed_format()
        .context("detect image format")?;
    let (width, height) = reader.into_dimensions().context("read image dimensions")?;
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or_else(|| anyhow::anyhow!("ModelResourceError: image dimensions overflow"))?;
    if width == 0
        || height == 0
        || width > MAX_IMAGE_DIMENSION
        || height > MAX_IMAGE_DIMENSION
        || pixels > MAX_IMAGE_PIXELS
    {
        anyhow::bail!(
            "ModelResourceError: image dimensions {width}x{height} exceed {MAX_IMAGE_DIMENSION} per axis or {MAX_IMAGE_PIXELS} pixels"
        );
    }
    Ok(())
}

impl LocalModel {
    /// Text/completion count, excluding tokenizer-added request special tokens.
    pub fn count_tokens(&self, text: &str) -> Option<usize> {
        self.tokenizer
            .encode(text, false)
            .ok()
            .map(|encoding| encoding.get_ids().len())
    }

    /// Exact request encoding used by generate_stream: the same tokenizer
    /// object with add_special_tokens=true, including its postprocessor.
    pub fn count_request_tokens(&self, text: &str) -> Option<usize> {
        self.tokenizer
            .encode(text, true)
            .ok()
            .map(|encoding| encoding.get_ids().len())
    }

    /// After admission, reuse already-loaded weights only when their verified
    /// GGUF digest matches, then attach the exact prepared tokenizer object.
    /// This does not reopen tokenizers or load/drop weight tensors.
    pub fn rebind_artifact_tokenizer(&mut self, artifacts: &ModelArtifacts) -> bool {
        if self.gguf_sha256 != artifacts.gguf_sha256 {
            return false;
        }
        self.tokenizer = std::sync::Arc::clone(&artifacts.tokenizer);
        self.eos = self
            .tokenizer
            .token_to_id("</s>")
            .or_else(|| self.tokenizer.token_to_id("<|endoftext|>"))
            .unwrap_or(2);
        true
    }

    /// Load a llama-architecture GGUF plus its tokenizer.
    pub fn load(gguf_path: &str, tokenizer_path: &str) -> Result<LocalModel> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Self::load_inner(gguf_path, tokenizer_path)
        }))
        .map_err(|panic| {
            let detail = panic
                .downcast_ref::<&str>()
                .map(|message| (*message).to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "non-string backend panic".to_string());
            anyhow::anyhow!("ModelLoadError: backend panicked: {detail}")
        })?
    }

    fn load_inner(gguf_path: &str, tokenizer_path: &str) -> Result<LocalModel> {
        let artifacts = open_artifacts(Path::new(gguf_path), Path::new(tokenizer_path))?;
        Self::load_artifacts_inner(&artifacts)
    }

    pub fn load_artifacts(artifacts: &ModelArtifacts) -> Result<LocalModel> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Self::load_artifacts_inner(artifacts)
        }))
        .map_err(|panic| {
            let detail = panic
                .downcast_ref::<&str>()
                .map(|message| (*message).to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "non-string backend panic".to_string());
            anyhow::anyhow!("ModelLoadError: backend panicked: {detail}")
        })?
    }

    fn load_artifacts_inner(artifacts: &ModelArtifacts) -> Result<LocalModel> {
        let (device, device_kind) = best_device();
        let mut file = artifacts.verified_gguf()?;
        preflight_gguf_structure(&mut file, artifacts.info.gguf_bytes)?;
        let content = gguf_file::Content::read(&mut file).context("read validated gguf")?;
        let model = ModelWeights::from_gguf(content, &mut file, &device)
            .context("build model from gguf")?;
        let tokenizer = artifacts.tokenizer.clone();
        let eos = tokenizer
            .token_to_id("</s>")
            .or_else(|| tokenizer.token_to_id("<|endoftext|>"))
            .unwrap_or(2);
        Ok(LocalModel {
            model,
            gguf_sha256: artifacts.gguf_sha256,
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
        validate_generation_request(prompt, max_tokens, temperature)?;
        if max_tokens == 0 {
            return Ok(String::new());
        }
        let tokens = self
            .tokenizer
            .encode(prompt, true)
            .map_err(|e| anyhow::anyhow!("tokenize: {e}"))?;
        validate_local_context(tokens.get_ids().len(), max_tokens)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    const TOKENIZER: &[u8] = br#"{"version":"1.0","truncation":null,"padding":null,"added_tokens":[],"normalizer":null,"pre_tokenizer":null,"post_processor":null,"decoder":null,"model":{"type":"WordLevel","vocab":{"<unk>":0},"unk_token":"<unk>"}}"#;

    fn temp_dir(name: &str) -> PathBuf {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("sema-model-{name}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn artifact_preflight_is_typed_and_bounded() {
        let root = temp_dir("artifact-preflight");
        let gguf = root.join("model.gguf");
        let tokenizer = root.join("tokenizer.json");
        let missing = validate_artifacts(&gguf, &tokenizer).unwrap_err();
        assert!(matches!(missing, ModelArtifactError::NotFound { .. }));
        assert!(missing.to_string().starts_with("ModelNotFound:"));

        std::fs::write(&gguf, b"bad-data").unwrap();
        std::fs::write(&tokenizer, TOKENIZER).unwrap();
        let corrupt = validate_artifacts(&gguf, &tokenizer).unwrap_err();
        assert!(matches!(corrupt, ModelArtifactError::Corrupt { .. }));
        assert!(corrupt.to_string().starts_with("ModelCorrupt:"));

        std::fs::File::create(&gguf)
            .unwrap()
            .set_len(MAX_GGUF_BYTES + 1)
            .unwrap();
        let resource = validate_artifacts(&gguf, &tokenizer).unwrap_err();
        assert!(matches!(resource, ModelArtifactError::Resource { .. }));
        assert!(resource.to_string().starts_with("ModelResourceError:"));
    }

    #[test]
    fn artifact_preflight_reports_gguf_identity() {
        let root = temp_dir("artifact-identity");
        let gguf = root.join("model.gguf");
        let tokenizer = root.join("tokenizer.json");
        std::fs::write(&gguf, b"GGUF\x03\0\0\0").unwrap();
        std::fs::write(&tokenizer, TOKENIZER).unwrap();
        assert_eq!(
            validate_artifacts(&gguf, &tokenizer).unwrap(),
            ModelArtifactInfo {
                gguf_bytes: 8,
                tokenizer_bytes: TOKENIZER.len() as u64,
                gguf_version: 3,
            }
        );
    }

    #[test]
    fn decoded_image_and_local_context_limits_precede_tensor_work() {
        let root = temp_dir("decoded-resource-limits");
        let image = root.join("wide.png");
        image::RgbImage::new(MAX_IMAGE_DIMENSION + 1, 1)
            .save(&image)
            .unwrap();
        let error = validate_image_dimensions(image.to_str().unwrap()).unwrap_err();
        assert!(
            error.to_string().starts_with("ModelResourceError:"),
            "{error}"
        );

        validate_local_context(1, MAX_LOCAL_CONTEXT_TOKENS - 1).unwrap();
        let error = validate_local_context(1, MAX_LOCAL_CONTEXT_TOKENS).unwrap_err();
        assert!(
            error.to_string().starts_with("ModelResourceError:"),
            "{error}"
        );
        assert!(validate_local_context(usize::MAX, 1).is_err());
    }

    #[test]
    fn device_selection_falls_back_without_panicking() {
        let (_, kind) = best_device();
        assert!(matches!(kind, "metal-gpu" | "cpu"));
    }

    #[test]
    fn gguf_header_counts_are_bounded_before_candle() {
        fn header(tensors: u64, metadata: u64) -> Vec<u8> {
            let mut bytes = b"GGUF\x03\0\0\0".to_vec();
            bytes.extend_from_slice(&tensors.to_le_bytes());
            bytes.extend_from_slice(&metadata.to_le_bytes());
            bytes
        }

        fn u32_metadata(key: &str, value: u32) -> Vec<u8> {
            let mut bytes = (key.len() as u64).to_le_bytes().to_vec();
            bytes.extend_from_slice(key.as_bytes());
            bytes.extend_from_slice(&4_u32.to_le_bytes());
            bytes.extend_from_slice(&value.to_le_bytes());
            bytes
        }

        fn tensor_header(dimensions: &[u64], dtype: u32, offset: u64) -> Vec<u8> {
            let mut bytes = 1_u64.to_le_bytes().to_vec();
            bytes.push(b'x');
            bytes.extend_from_slice(&(dimensions.len() as u32).to_le_bytes());
            for dimension in dimensions {
                bytes.extend_from_slice(&dimension.to_le_bytes());
            }
            bytes.extend_from_slice(&dtype.to_le_bytes());
            bytes.extend_from_slice(&offset.to_le_bytes());
            bytes
        }

        let root = temp_dir("gguf-header-bounds");
        let path = root.join("header.gguf");

        let valid = header(0, 0);
        std::fs::write(&path, &valid).unwrap();
        let mut file = File::open(&path).unwrap();
        preflight_gguf_structure(&mut file, valid.len() as u64).unwrap();

        let mut huge_string = header(0, 1);
        huge_string.extend_from_slice(&u64::MAX.to_le_bytes());
        std::fs::write(&path, &huge_string).unwrap();
        let mut file = File::open(&path).unwrap();
        let error = preflight_gguf_structure(&mut file, huge_string.len() as u64).unwrap_err();
        assert!(
            matches!(error, ModelArtifactError::ResourceDetail { .. }),
            "{error}"
        );

        let mut huge_rank = header(1, 0);
        huge_rank.extend_from_slice(&1_u64.to_le_bytes());
        huge_rank.push(b'x');
        huge_rank.extend_from_slice(&u32::MAX.to_le_bytes());
        std::fs::write(&path, &huge_rank).unwrap();
        let mut file = File::open(&path).unwrap();
        let error = preflight_gguf_structure(&mut file, huge_rank.len() as u64).unwrap_err();
        assert!(
            matches!(error, ModelArtifactError::ResourceDetail { .. }),
            "{error}"
        );

        let mut huge_array = header(0, 1);
        huge_array.extend_from_slice(&1_u64.to_le_bytes());
        huge_array.push(b'x');
        huge_array.extend_from_slice(&9_u32.to_le_bytes());
        huge_array.extend_from_slice(&0_u32.to_le_bytes());
        huge_array.extend_from_slice(&(MAX_GGUF_ARRAY_ITEMS + 1).to_le_bytes());
        std::fs::write(&path, &huge_array).unwrap();
        let mut file = File::open(&path).unwrap();
        let error = preflight_gguf_structure(&mut file, huge_array.len() as u64).unwrap_err();
        assert!(
            matches!(error, ModelArtifactError::ResourceDetail { .. }),
            "{error}"
        );

        let mut huge_tensor = header(1, 0);
        huge_tensor.extend_from_slice(&1_u64.to_le_bytes());
        huge_tensor.push(b'x');
        huge_tensor.extend_from_slice(&1_u32.to_le_bytes());
        huge_tensor.extend_from_slice(&MAX_GGUF_TENSOR_ELEMENTS.to_le_bytes());
        huge_tensor.extend_from_slice(&0_u32.to_le_bytes());
        huge_tensor.extend_from_slice(&0_u64.to_le_bytes());
        std::fs::write(&path, &huge_tensor).unwrap();
        let mut file = File::open(&path).unwrap();
        let error = preflight_gguf_structure(&mut file, huge_tensor.len() as u64).unwrap_err();
        assert!(
            matches!(error, ModelArtifactError::ResourceDetail { .. }),
            "{error}"
        );

        for (key, value) in [
            ("llama.block_count", MAX_LLAMA_BLOCKS as u32 + 1),
            (
                "llama.rope.dimension_count",
                MAX_LLAMA_ROPE_DIMENSIONS as u32 + 1,
            ),
            ("llama.expert_count", MAX_LLAMA_EXPERTS as u32 + 1),
            ("general.alignment", 0),
        ] {
            let mut hostile_metadata = header(0, 1);
            hostile_metadata.extend_from_slice(&u32_metadata(key, value));
            std::fs::write(&path, &hostile_metadata).unwrap();
            let mut file = File::open(&path).unwrap();
            let error =
                preflight_gguf_structure(&mut file, hostile_metadata.len() as u64).unwrap_err();
            assert!(
                matches!(error, ModelArtifactError::ResourceDetail { .. }),
                "{key}: {error}"
            );
        }

        let mut duplicate_metadata = header(0, 2);
        let alignment = u32_metadata("general.alignment", 32);
        duplicate_metadata.extend_from_slice(&alignment);
        duplicate_metadata.extend_from_slice(&alignment);
        std::fs::write(&path, &duplicate_metadata).unwrap();
        let mut file = File::open(&path).unwrap();
        let error =
            preflight_gguf_structure(&mut file, duplicate_metadata.len() as u64).unwrap_err();
        assert!(
            matches!(error, ModelArtifactError::Corrupt { .. }),
            "{error}"
        );

        let mut bounded_tensor = header(1, 0);
        bounded_tensor.extend_from_slice(&tensor_header(&[1], 0, 0));
        let data_start = bounded_tensor.len().div_ceil(32) * 32;
        bounded_tensor.resize(data_start + 4, 0);
        std::fs::write(&path, &bounded_tensor).unwrap();
        let mut file = File::open(&path).unwrap();
        preflight_gguf_structure(&mut file, bounded_tensor.len() as u64).unwrap();

        bounded_tensor.pop();
        std::fs::write(&path, &bounded_tensor).unwrap();
        let mut file = File::open(&path).unwrap();
        let error = preflight_gguf_structure(&mut file, bounded_tensor.len() as u64).unwrap_err();
        assert!(
            matches!(error, ModelArtifactError::ResourceDetail { .. }),
            "{error}"
        );

        let mut invalid_row = header(1, 0);
        invalid_row.extend_from_slice(&tensor_header(&[1, 32], 2, 0));
        let data_start = invalid_row.len().div_ceil(32) * 32;
        invalid_row.resize(data_start + GgmlDType::Q4_0.type_size(), 0);
        std::fs::write(&path, &invalid_row).unwrap();
        let mut file = File::open(&path).unwrap();
        let error = preflight_gguf_structure(&mut file, invalid_row.len() as u64).unwrap_err();
        assert!(
            matches!(error, ModelArtifactError::Corrupt { .. }),
            "{error}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn artifacts_reject_symlinks_and_bind_opened_identity() {
        use std::os::unix::fs::symlink;

        let root = temp_dir("artifact-binding");
        let gguf = root.join("model.gguf");
        let tokenizer = root.join("tokenizer.json");
        std::fs::write(&gguf, b"GGUF\x03\0\0\0").unwrap();
        std::fs::write(&tokenizer, TOKENIZER).unwrap();
        let artifacts = open_artifacts(&gguf, &tokenizer).unwrap();
        std::fs::write(&gguf, b"replacement that grows the original inode").unwrap();
        let mut opened = artifacts.gguf.try_clone().unwrap();
        opened.seek(SeekFrom::Start(0)).unwrap();
        let mut header = [0_u8; 4];
        opened.read_exact(&mut header).unwrap();
        assert_eq!(&header, b"GGUF");

        let linked = root.join("linked.gguf");
        symlink(&gguf, &linked).unwrap();
        let error = open_artifacts(&linked, &tokenizer)
            .err()
            .expect("symlink rejected");
        assert!(matches!(error, ModelArtifactError::Invalid { .. }));
    }

    #[test]
    fn huggingface_identifiers_are_confined() {
        for invalid in ["../escape", "a/../../b", "/absolute", "a/b/c", "a b"] {
            assert!(validate_hf_repo_id(invalid).is_err(), "accepted {invalid}");
        }
        assert!(validate_hf_repo_id("vikhyatk/moondream2").is_ok());
        assert!(validate_hf_repo_id("roberta-base").is_ok());
        assert!(validate_hf_file("../model.safetensors").is_err());
        assert!(validate_hf_file("model.safetensors").is_ok());
    }

    #[test]
    fn huggingface_cache_root_preserves_environment_precedence() {
        let hf_home = PathBuf::from("/hf");
        let home = PathBuf::from("/home/user");
        let profile = PathBuf::from("C:/Users/user");
        assert_eq!(
            hf_cache_root_from(
                Some(hf_home.clone()),
                Some(home.clone()),
                Some(profile.clone()),
                false,
            )
            .unwrap(),
            hf_home.join("hub")
        );
        assert_eq!(
            hf_cache_root_from(None, Some(home.clone()), Some(profile.clone()), false).unwrap(),
            home.join(".cache/huggingface/hub")
        );
        assert_eq!(
            hf_cache_root_from(None, Some(home), Some(profile.clone()), true).unwrap(),
            profile.join(".cache/huggingface/hub")
        );
        assert!(hf_cache_root_from(None, None, None, false).is_err());
    }

    #[test]
    fn huggingface_cache_misses_are_typed_for_absent_root_ref_and_file() {
        let root = temp_dir("hf-cache-misses").join("missing-hub");
        let cache = LocalHfCache { root: root.clone() };
        for (repo_id, file) in [("owner/model", "config.json")] {
            let error = cached_hf_path(&cache, repo_id, file).unwrap_err();
            assert!(error.downcast_ref::<HfCacheMiss>().is_some());
        }

        std::fs::create_dir_all(&root).unwrap();
        let error = cached_hf_path(&cache, "owner/model", "config.json").unwrap_err();
        assert!(error.downcast_ref::<HfCacheMiss>().is_some());

        let repo = root.join("models--owner--model");
        let refs = repo.join("refs");
        let revision = "0123456789abcdef0123456789abcdef01234567";
        std::fs::create_dir_all(&refs).unwrap();
        std::fs::write(refs.join("main"), revision).unwrap();
        let error = cached_hf_path(&cache, "owner/model", "config.json").unwrap_err();
        assert!(error.downcast_ref::<HfCacheMiss>().is_some());
    }

    #[test]
    fn huggingface_cache_layout_and_ref_bounds_are_compatible() {
        let root = temp_dir("hf-cache").join("hub");
        let repo = root.join("models--owner--model");
        let refs = repo.join("refs");
        let revision = "0123456789abcdef0123456789abcdef01234567";
        let snapshot = repo.join("snapshots").join(revision);
        std::fs::create_dir_all(&refs).unwrap();
        std::fs::create_dir_all(&snapshot).unwrap();
        std::fs::write(refs.join("main"), format!("{revision}\n")).unwrap();
        std::fs::write(snapshot.join("config.json"), b"{}").unwrap();
        let cache = LocalHfCache { root };
        assert_eq!(
            cache
                .model_file("owner/model", "config.json")
                .unwrap()
                .unwrap()
                .path,
            std::fs::canonicalize(snapshot.join("config.json")).unwrap()
        );
        for invalid in ["../escape", "refs/main", "bad ref", "", ".", ".."] {
            std::fs::write(refs.join("main"), invalid).unwrap();
            let error = cache.model_file("owner/model", "config.json").unwrap_err();
            assert!(error
                .to_string()
                .contains("invalid HuggingFace cached revision"));
        }
        std::fs::write(refs.join("main"), "a".repeat(MAX_HF_REF_BYTES as usize + 1)).unwrap();
        assert!(cache.model_file("owner/model", "config.json").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn huggingface_cache_accepts_own_blob_link_and_rejects_cross_repo_link() {
        use std::os::unix::fs::symlink;

        let root = temp_dir("hf-cache-blobs").join("hub");
        let revision = "0123456789abcdef0123456789abcdef01234567";
        let repo = root.join("models--owner--model");
        let snapshot = repo.join("snapshots").join(revision);
        let blobs = repo.join("blobs");
        std::fs::create_dir_all(repo.join("refs")).unwrap();
        std::fs::create_dir_all(&snapshot).unwrap();
        std::fs::create_dir_all(&blobs).unwrap();
        std::fs::write(repo.join("refs/main"), revision).unwrap();
        std::fs::write(blobs.join("digest"), b"{}").unwrap();
        symlink("../../blobs/digest", snapshot.join("config.json")).unwrap();
        let cache = LocalHfCache { root: root.clone() };
        let cached = cache
            .model_file("owner/model", "config.json")
            .unwrap()
            .unwrap();
        assert_eq!(
            cached.path,
            std::fs::canonicalize(blobs.join("digest")).unwrap()
        );
        assert_eq!(cached.allowed_root, std::fs::canonicalize(&blobs).unwrap());

        let other = root.join("models--other--model").join("blobs");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("digest"), b"cross-repo").unwrap();
        std::fs::remove_file(snapshot.join("config.json")).unwrap();
        symlink(
            "../../../models--other--model/blobs/digest",
            snapshot.join("config.json"),
        )
        .unwrap();
        assert!(cache
            .model_file("owner/model", "config.json")
            .unwrap_err()
            .to_string()
            .contains("blob link escapes its repository"));
    }

    #[cfg(unix)]
    #[test]
    fn huggingface_cache_rejects_ref_and_intermediate_symlinks() {
        use std::os::unix::fs::symlink;

        let base = temp_dir("hf-cache-escape");
        let root = base.join("hub");
        let repo = root.join("models--owner--model");
        let refs = repo.join("refs");
        let revision = "0123456789abcdef0123456789abcdef01234567";
        std::fs::create_dir_all(&refs).unwrap();
        let outside_ref = base.join("outside-ref");
        std::fs::write(&outside_ref, revision).unwrap();
        symlink(&outside_ref, refs.join("main")).unwrap();
        let cache = LocalHfCache { root: root.clone() };
        assert!(cache
            .model_file("owner/model", "config.json")
            .unwrap_err()
            .to_string()
            .contains("main ref is not a regular file"));

        std::fs::remove_file(refs.join("main")).unwrap();
        std::fs::write(refs.join("main"), revision).unwrap();
        let outside = base.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("config.json"), b"{}").unwrap();
        std::fs::create_dir_all(repo.join("snapshots")).unwrap();
        symlink(&outside, repo.join("snapshots").join(revision)).unwrap();
        assert!(cache
            .model_file("owner/model", "config.json")
            .unwrap_err()
            .to_string()
            .contains("snapshot revision is not a non-symlink directory"));
    }

    #[test]
    fn generation_request_rejects_invalid_temperature_and_resources() {
        for temperature in [f64::NAN, f64::INFINITY, -0.1] {
            let error = validate_generation_request("ok", 1, temperature).unwrap_err();
            assert!(error.to_string().starts_with("ModelArgumentError:"));
        }
        let error = validate_generation_request("ok", MAX_GENERATION_TOKENS + 1, 0.0).unwrap_err();
        assert!(error.to_string().starts_with("ModelResourceError:"));
        let prompt = "x".repeat(MAX_PROMPT_BYTES + 1);
        let error = validate_generation_request(&prompt, 1, 0.0).unwrap_err();
        assert!(error.to_string().starts_with("ModelResourceError:"));
    }

    #[test]
    fn inference_options_reject_unknown_dangling_and_duplicate_flags() {
        let parse = |args: &[&str]| {
            InferenceOptions::parse(
                &args
                    .iter()
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>(),
            )
        };
        for args in [
            vec!["--gguf", "m", "--tokenizer"],
            vec!["--gguf", "m", "--tokenizer", "t", "--unknown", "x"],
            vec!["--gguf", "m", "--gguf", "n", "--tokenizer", "t"],
            vec!["--gguf", "m", "--tokenizer", "t", "--prompt"],
        ] {
            let error = parse(&args).unwrap_err();
            assert!(error.starts_with("ModelArgumentError:"), "{error}");
        }
    }
}
