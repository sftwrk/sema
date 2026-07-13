use std::collections::BTreeSet;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{open_artifacts_from_descriptors, ModelArtifacts};

const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
const MAX_ARTIFACTS: usize = 64;
const MAX_BUNDLE_BYTES: u64 = 32 * 1024 * 1024 * 1024;
const CAPABILITIES: &[&str] = &["embed", "generate", "ocr", "stt", "tts", "vision", "vqa"];

#[derive(Debug, PartialEq, Eq)]
pub enum ModelBundleError {
    Config(String),
    Integrity(String),
    License(String),
    NotFound(PathBuf),
    Path(String),
    Resource(String),
}

impl fmt::Display for ModelBundleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(detail) => write!(formatter, "ModelConfigError: {detail}"),
            Self::Integrity(detail) => write!(formatter, "ModelIntegrityError: {detail}"),
            Self::License(detail) => write!(formatter, "ModelLicenseError: {detail}"),
            Self::NotFound(path) => write!(formatter, "ModelNotFound: {}", path.display()),
            Self::Path(detail) => write!(formatter, "ModelPathError: {detail}"),
            Self::Resource(detail) => write!(formatter, "ModelResourceError: {detail}"),
        }
    }
}

impl std::error::Error for ModelBundleError {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: String,
    bundle: String,
    version: u64,
    release_complete: bool,
    gaps: Vec<String>,
    artifacts: Vec<Artifact>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    id: String,
    capability: String,
    config_key: Option<String>,
    backend: String,
    serialization: String,
    repository: String,
    revision: String,
    filename: String,
    target: String,
    source: String,
    size: u64,
    sha256: String,
    license: String,
    license_source: String,
    provenance: String,
}

struct OpenedArtifact {
    spec: Artifact,
    file: File,
    path: PathBuf,
    digest: [u8; 32],
}

struct BundlePlan {
    manifest: Manifest,
    identity: String,
    canonical_manifest: PathBuf,
}

pub(super) fn validate_generation_bundle_manifest(
    root: &Path,
    manifest_path: &str,
) -> Result<String, ModelBundleError> {
    read_bundle_plan(root, manifest_path).map(|plan| plan.identity)
}

pub(super) fn open_generation_bundle(
    root: &Path,
    manifest_path: &str,
) -> Result<ModelArtifacts, ModelBundleError> {
    let BundlePlan {
        manifest,
        identity,
        canonical_manifest,
    } = read_bundle_plan(root, manifest_path)?;
    let generation = canonical_manifest.parent().ok_or_else(|| {
        ModelBundleError::Path("bundle manifest has no generation directory".into())
    })?;
    let mut opened = Vec::with_capacity(manifest.artifacts.len());
    for artifact in manifest.artifacts {
        let path = generation.join(&artifact.target);
        let (mut file, canonical, bytes) =
            open_exact_file(&path, "bundle artifact", artifact.size)?;
        if canonical.parent() != Some(generation) {
            return Err(ModelBundleError::Path(format!(
                "artifact {} escaped its generation directory",
                artifact.id
            )));
        }
        if bytes != artifact.size {
            return Err(ModelBundleError::Integrity(format!(
                "artifact {} is {bytes} bytes; expected {}",
                artifact.id, artifact.size
            )));
        }
        let digest = hash_file(&mut file, artifact.size)?;
        if hex_digest(digest) != artifact.sha256 {
            return Err(ModelBundleError::Integrity(format!(
                "artifact {} SHA-256 mismatch",
                artifact.id
            )));
        }
        opened.push(OpenedArtifact {
            spec: artifact,
            file,
            path: canonical,
            digest,
        });
    }
    let mut gguf = None;
    let mut tokenizer = None;
    for artifact in opened {
        match artifact.spec.config_key.as_deref() {
            Some("generate") => gguf = Some(artifact),
            Some("tokenizer") => tokenizer = Some(artifact),
            _ => unreachable!("validated schema v1 role"),
        }
    }
    let gguf = gguf
        .ok_or_else(|| ModelBundleError::Config("bundle has no GGUF generation artifact".into()))?;
    let tokenizer = tokenizer.ok_or_else(|| {
        ModelBundleError::Config("bundle has no JSON generation tokenizer".into())
    })?;
    open_artifacts_from_descriptors(
        gguf.file,
        gguf.spec.size,
        gguf.path,
        Some(gguf.digest),
        tokenizer.file,
        tokenizer.spec.size,
        tokenizer.path,
        Some(tokenizer.digest),
        Some(identity),
    )
    .map_err(|error| ModelBundleError::Integrity(error.to_string()))
}

fn read_bundle_plan(root: &Path, manifest_path: &str) -> Result<BundlePlan, ModelBundleError> {
    let (mut manifest_file, canonical_manifest, manifest_bytes) =
        open_project_file(root, manifest_path, "bundle manifest", MAX_MANIFEST_BYTES)?;
    let mut payload = Vec::with_capacity(manifest_bytes as usize);
    manifest_file
        .by_ref()
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut payload)
        .map_err(|error| ModelBundleError::Path(format!("read bundle manifest: {error}")))?;
    if payload.len() as u64 != manifest_bytes {
        return Err(ModelBundleError::Integrity(
            "bundle manifest changed while reading".into(),
        ));
    }
    let manifest: Manifest = serde_json::from_slice(&payload)
        .map_err(|error| ModelBundleError::Config(format!("invalid bundle manifest: {error}")))?;
    validate_manifest(&manifest)?;
    let identity = hex_digest(Sha256::digest(&payload).into());
    let expected_generation = format!("{}-v{}-{identity}", manifest.bundle, manifest.version);
    if canonical_manifest
        .file_name()
        .and_then(|name| name.to_str())
        != Some("manifest.json")
        || canonical_manifest
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            != Some(expected_generation.as_str())
    {
        return Err(ModelBundleError::Integrity(format!(
            "bundle manifest is not in its content-addressed generation {expected_generation}"
        )));
    }
    Ok(BundlePlan {
        manifest,
        identity,
        canonical_manifest,
    })
}

fn validate_manifest(manifest: &Manifest) -> Result<(), ModelBundleError> {
    if manifest.schema != "sema-model-bundle-v1" || manifest.version == 0 {
        return Err(ModelBundleError::Config(
            "unsupported model bundle schema or version".into(),
        ));
    }
    safe_component(&manifest.bundle, "bundle")?;
    if manifest.release_complete {
        return Err(ModelBundleError::Config(
            "schema v1 cannot declare release_complete=true".into(),
        ));
    }
    if !(1..=MAX_ARTIFACTS).contains(&manifest.artifacts.len()) {
        return Err(ModelBundleError::Resource(format!(
            "bundle must contain 1..={MAX_ARTIFACTS} artifacts"
        )));
    }
    let mut ids = BTreeSet::new();
    let mut targets = BTreeSet::new();
    let mut roles = BTreeSet::new();
    let mut covered = BTreeSet::new();
    let mut total = 0_u64;
    for artifact in &manifest.artifacts {
        safe_component(&artifact.id, "artifact id")?;
        safe_component(&artifact.backend, "backend")?;
        safe_component(&artifact.target, "artifact target")?;
        if !CAPABILITIES.contains(&artifact.capability.as_str()) {
            return Err(ModelBundleError::Config(format!(
                "artifact {} has unknown capability {}",
                artifact.id, artifact.capability
            )));
        }
        covered.insert(artifact.capability.as_str());
        if let Some(role) = &artifact.config_key {
            if !matches!(role.as_str(), "generate" | "tokenizer")
                || artifact.capability != "generate"
            {
                return Err(ModelBundleError::Config(format!(
                    "artifact {} has invalid config_key",
                    artifact.id
                )));
            }
            if !roles.insert(role.as_str()) {
                return Err(ModelBundleError::Config(format!(
                    "duplicate artifact role {role}"
                )));
            }
        }
        validate_repo(&artifact.repository)?;
        validate_hex(&artifact.revision, 40, "revision")?;
        validate_filename(&artifact.filename)?;
        validate_hex(&artifact.sha256, 64, "SHA-256")?;
        let (extension, max_bytes) = match artifact.serialization.as_str() {
            "gguf" => (".gguf", super::MAX_GGUF_BYTES),
            "json" => (".json", super::MAX_TOKENIZER_BYTES),
            "safetensors" => (".safetensors", super::MAX_GGUF_BYTES),
            other => {
                return Err(ModelBundleError::Config(format!(
                    "artifact {} has unsupported serialization {other}",
                    artifact.id
                )))
            }
        };
        let expected_serialization = match artifact.config_key.as_deref() {
            Some("generate") => "gguf",
            Some("tokenizer") => "json",
            _ => "",
        };
        if artifact.backend != "candle-quantized-llama"
            || artifact.serialization != expected_serialization
        {
            return Err(ModelBundleError::Config(format!(
                "artifact {} violates the schema v1 generation backend/role contract",
                artifact.id
            )));
        }
        if !artifact.filename.ends_with(extension) || !artifact.target.ends_with(extension) {
            return Err(ModelBundleError::Config(format!(
                "artifact {} filename/target does not match serialization",
                artifact.id
            )));
        }
        if !matches!(
            artifact.license.as_str(),
            "Apache-2.0" | "BSD-3-Clause" | "MIT"
        ) {
            return Err(ModelBundleError::License(format!(
                "artifact {} license {} is not reviewed",
                artifact.id, artifact.license
            )));
        }
        let base = format!("https://huggingface.co/{}/", artifact.repository);
        let expected_source = format!("{base}resolve/{}/{}", artifact.revision, artifact.filename);
        let expected_provenance = format!("{base}blob/{}/{}", artifact.revision, artifact.filename);
        let expected_license = format!("{base}blob/{}/README.md", artifact.revision);
        if artifact.source != expected_source
            || artifact.provenance != expected_provenance
            || artifact.license_source != expected_license
        {
            return Err(ModelBundleError::Config(format!(
                "artifact {} provenance URLs do not bind its repository/revision/file",
                artifact.id
            )));
        }
        if artifact.size == 0 || artifact.size > max_bytes {
            return Err(ModelBundleError::Resource(format!(
                "artifact {} size {} is outside the allowed range",
                artifact.id, artifact.size
            )));
        }
        total = total
            .checked_add(artifact.size)
            .ok_or_else(|| ModelBundleError::Resource("bundle byte total overflowed".into()))?;
        if !ids.insert(&artifact.id) || !targets.insert(artifact.target.to_ascii_lowercase()) {
            return Err(ModelBundleError::Config(format!(
                "artifact {} duplicates an id or target",
                artifact.id
            )));
        }
    }
    if total > MAX_BUNDLE_BYTES {
        return Err(ModelBundleError::Resource(format!(
            "bundle size {total} exceeds {MAX_BUNDLE_BYTES}"
        )));
    }
    if manifest.artifacts.len() != 2
        || covered != BTreeSet::from(["generate"])
        || roles != BTreeSet::from(["generate", "tokenizer"])
    {
        return Err(ModelBundleError::Config(
            "schema v1 requires exactly GGUF generate and JSON tokenizer artifacts".into(),
        ));
    }
    let expected_gaps: Vec<&str> = CAPABILITIES
        .iter()
        .copied()
        .filter(|capability| !covered.contains(capability))
        .collect();
    if manifest.gaps.iter().map(String::as_str).collect::<Vec<_>>() != expected_gaps {
        return Err(ModelBundleError::Config(
            "gaps must be the sorted complement of covered capabilities".into(),
        ));
    }
    Ok(())
}

fn open_project_file(
    root: &Path,
    relative: &str,
    kind: &str,
    max: u64,
) -> Result<(File, PathBuf, u64), ModelBundleError> {
    let relative = Path::new(relative);
    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(ModelBundleError::Path(format!(
            "{kind} must be a project-relative path without '.' or '..'"
        )));
    }
    let root_metadata = std::fs::symlink_metadata(root)
        .map_err(|error| ModelBundleError::Path(format!("inspect project root: {error}")))?;
    if root_metadata.file_type().is_symlink() || !root_metadata.is_dir() {
        return Err(ModelBundleError::Path(
            "project root must be a non-symlink directory".into(),
        ));
    }
    let canonical_root = std::fs::canonicalize(root)
        .map_err(|error| ModelBundleError::Path(format!("resolve project root: {error}")))?;
    let canonical_root_metadata = std::fs::symlink_metadata(&canonical_root)
        .map_err(|error| ModelBundleError::Path(format!("reinspect project root: {error}")))?;
    if !same_identity(&root_metadata, &canonical_root_metadata) {
        return Err(ModelBundleError::Integrity(
            "project root changed while resolving the bundle manifest".into(),
        ));
    }
    let mut cursor = canonical_root.clone();
    for component in relative.components() {
        let Component::Normal(component) = component else {
            unreachable!("validated component")
        };
        cursor.push(component);
        let metadata = std::fs::symlink_metadata(&cursor).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                ModelBundleError::NotFound(cursor.clone())
            } else {
                ModelBundleError::Path(format!("inspect {kind} {}: {error}", cursor.display()))
            }
        })?;
        if metadata.file_type().is_symlink() {
            return Err(ModelBundleError::Path(format!(
                "{kind} path contains a symlink: {}",
                cursor.display()
            )));
        }
    }
    let canonical = std::fs::canonicalize(&cursor)
        .map_err(|error| ModelBundleError::Path(format!("resolve {kind}: {error}")))?;
    if !canonical.starts_with(&canonical_root) {
        return Err(ModelBundleError::Path(format!(
            "{kind} escapes the project root"
        )));
    }
    let opened = open_exact_file(&canonical, kind, max)?;
    if !opened.1.starts_with(&canonical_root) {
        return Err(ModelBundleError::Path(format!(
            "opened {kind} escaped the project root"
        )));
    }
    Ok(opened)
}

fn open_exact_file(
    path: &Path,
    kind: &str,
    max: u64,
) -> Result<(File, PathBuf, u64), ModelBundleError> {
    let before = std::fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ModelBundleError::NotFound(path.to_path_buf())
        } else {
            ModelBundleError::Path(format!("inspect {kind}: {error}"))
        }
    })?;
    if before.file_type().is_symlink() || !before.is_file() {
        return Err(ModelBundleError::Path(format!(
            "{kind} is not a non-symlink regular file: {}",
            path.display()
        )));
    }
    if before.len() > max {
        return Err(ModelBundleError::Resource(format!(
            "{kind} is {} bytes; maximum is {max}",
            before.len()
        )));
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
        .map_err(|error| ModelBundleError::Path(format!("open {kind}: {error}")))?;
    let opened = file
        .metadata()
        .map_err(|error| ModelBundleError::Path(format!("inspect opened {kind}: {error}")))?;
    if !same_identity(&before, &opened) || before.len() != opened.len() {
        return Err(ModelBundleError::Integrity(format!(
            "{kind} changed while opening"
        )));
    }
    let canonical = std::fs::canonicalize(path)
        .map_err(|error| ModelBundleError::Path(format!("resolve opened {kind}: {error}")))?;
    let final_named = std::fs::metadata(&canonical)
        .map_err(|error| ModelBundleError::Path(format!("reinspect opened {kind}: {error}")))?;
    if !same_identity(&opened, &final_named) || opened.len() != final_named.len() {
        return Err(ModelBundleError::Integrity(format!(
            "{kind} path identity changed after opening"
        )));
    }
    Ok((file, canonical, opened.len()))
}

fn hash_file(file: &mut File, expected: u64) -> Result<[u8; 32], ModelBundleError> {
    file.seek(SeekFrom::Start(0))
        .map_err(|error| ModelBundleError::Path(format!("rewind artifact: {error}")))?;
    let mut digest = Sha256::new();
    let mut total = 0_u64;
    let mut chunk = [0_u8; 64 * 1024];
    loop {
        let count = file
            .read(&mut chunk)
            .map_err(|error| ModelBundleError::Path(format!("read artifact: {error}")))?;
        if count == 0 {
            break;
        }
        total = total.saturating_add(count as u64);
        if total > expected {
            return Err(ModelBundleError::Integrity(
                "artifact grew while hashing".into(),
            ));
        }
        digest.update(&chunk[..count]);
    }
    if total != expected {
        return Err(ModelBundleError::Integrity(format!(
            "artifact changed size while hashing: {total} != {expected}"
        )));
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|error| ModelBundleError::Path(format!("rewind artifact: {error}")))?;
    Ok(digest.finalize().into())
}

fn safe_component(value: &str, label: &str) -> Result<(), ModelBundleError> {
    if value.is_empty()
        || value.len() > 128
        || value == "."
        || value == ".."
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(ModelBundleError::Config(format!(
            "unsafe {label} {value:?}"
        )));
    }
    Ok(())
}

fn validate_repo(value: &str) -> Result<(), ModelBundleError> {
    let parts: Vec<&str> = value.split('/').collect();
    if parts.len() != 2 {
        return Err(ModelBundleError::Config(format!(
            "invalid repository {value:?}"
        )));
    }
    for part in parts {
        safe_component(part, "repository component")?;
    }
    Ok(())
}

fn validate_filename(value: &str) -> Result<(), ModelBundleError> {
    let path = Path::new(value);
    if path.is_absolute()
        || path.as_os_str().is_empty()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(ModelBundleError::Config(format!(
            "unsafe artifact filename {value:?}"
        )));
    }
    for component in path.components() {
        if let Component::Normal(component) = component {
            safe_component(&component.to_string_lossy(), "filename component")?;
        }
    }
    Ok(())
}

fn validate_hex(value: &str, length: usize, label: &str) -> Result<(), ModelBundleError> {
    if value.len() != length
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        return Err(ModelBundleError::Config(format!(
            "{label} must be {length} lowercase hexadecimal characters"
        )));
    }
    Ok(())
}

fn hex_digest(digest: [u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(64);
    for byte in digest {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

#[cfg(unix)]
fn same_identity(left: &std::fs::Metadata, right: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    left.dev() == right.dev() && left.ino() == right.ino()
}

#[cfg(not(unix))]
fn same_identity(left: &std::fs::Metadata, right: &std::fs::Metadata) -> bool {
    left.len() == right.len() && left.modified().ok() == right.modified().ok()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::{json, Value};

    use super::*;

    const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
    const TOKENIZER: &[u8] = br#"{"version":"1.0","truncation":null,"padding":null,"added_tokens":[],"normalizer":null,"pre_tokenizer":null,"post_processor":null,"decoder":null,"model":{"type":"WordLevel","vocab":{"<unk>":0},"unk_token":"<unk>"}}"#;

    fn digest(bytes: &[u8]) -> String {
        hex_digest(Sha256::digest(bytes).into())
    }

    fn artifact(id: &str, role: &str, filename: &str, target: &str, bytes: &[u8]) -> Value {
        let repository = if role == "generate" {
            "owner/model"
        } else {
            "owner/tokenizer"
        };
        json!({
            "id": id,
            "capability": "generate",
            "config_key": role,
            "backend": "candle-quantized-llama",
            "serialization": if role == "generate" { "gguf" } else { "json" },
            "repository": repository,
            "revision": REVISION,
            "filename": filename,
            "target": target,
            "source": format!("https://huggingface.co/{repository}/resolve/{REVISION}/{filename}"),
            "size": bytes.len(),
            "sha256": digest(bytes),
            "license": "Apache-2.0",
            "license_source": format!("https://huggingface.co/{repository}/blob/{REVISION}/README.md"),
            "provenance": format!("https://huggingface.co/{repository}/blob/{REVISION}/{filename}")
        })
    }

    fn manifest() -> Value {
        json!({
            "schema": "sema-model-bundle-v1",
            "bundle": "test-native",
            "version": 1,
            "release_complete": false,
            "gaps": ["embed", "ocr", "stt", "tts", "vision", "vqa"],
            "artifacts": [
                artifact("model", "generate", "model.gguf", "model.gguf", b"GGUF\x03\0\0\0"),
                artifact("tokenizer", "tokenizer", "tokenizer.json", "tokenizer.json", TOKENIZER)
            ]
        })
    }

    fn write_manifest(root: &Path, manifest: &Value) -> String {
        let payload = serde_json::to_vec(manifest).unwrap();
        write_payload(root, &payload, manifest)
    }

    fn write_payload(root: &Path, payload: &[u8], manifest: &Value) -> String {
        let identity = digest(payload);
        let generation = format!(
            "{}-v{}-{identity}",
            manifest["bundle"].as_str().unwrap(),
            manifest["version"].as_u64().unwrap()
        );
        let relative = format!("models/bundles/{generation}/manifest.json");
        let directory = root.join("models/bundles").join(generation);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("model.gguf"), b"GGUF\x03\0\0\0").unwrap();
        fs::write(directory.join("tokenizer.json"), TOKENIZER).unwrap();
        fs::write(root.join(&relative), payload).unwrap();
        relative
    }

    #[test]
    fn exact_bundle_opens_with_manifest_identity() {
        let root = tempfile::tempdir().unwrap();
        let manifest = manifest();
        let relative = write_manifest(root.path(), &manifest);
        let payload = fs::read(root.path().join(&relative)).unwrap();
        let artifacts = open_generation_bundle(root.path(), &relative).unwrap();
        assert_eq!(artifacts.identity(), digest(&payload));
        assert_eq!(artifacts.info().gguf_bytes, 8);
        assert!(artifacts.sources_within(root.path()));
    }

    #[test]
    fn duplicate_unknown_and_noncanonical_generation_fail_closed() {
        let root = tempfile::tempdir().unwrap();
        let base = manifest();
        let duplicate = serde_json::to_vec(&base)
            .unwrap()
            .strip_suffix(b"}")
            .unwrap()
            .iter()
            .copied()
            .chain(br#", "schema":"sema-model-bundle-v1"}"#.iter().copied())
            .collect::<Vec<_>>();
        let relative = write_payload(root.path(), &duplicate, &base);
        let error = open_generation_bundle(root.path(), &relative)
            .err()
            .expect("duplicate key rejected");
        assert!(
            error.to_string().starts_with("ModelConfigError:"),
            "{error}"
        );

        let root = tempfile::tempdir().unwrap();
        let mut unknown = manifest();
        unknown["unknown"] = Value::Bool(true);
        let relative = write_manifest(root.path(), &unknown);
        let error = open_generation_bundle(root.path(), &relative)
            .err()
            .expect("unknown field rejected");
        assert!(error.to_string().contains("unknown field"), "{error}");

        let root = tempfile::tempdir().unwrap();
        let relative = write_manifest(root.path(), &base);
        let wrong = relative.replace("test-native-v1-", "wrong-v1-");
        fs::create_dir_all(root.path().join(&wrong).parent().unwrap()).unwrap();
        fs::rename(root.path().join(&relative), root.path().join(&wrong)).unwrap();
        let error = open_generation_bundle(root.path(), &wrong)
            .err()
            .expect("wrong generation rejected");
        assert!(
            error.to_string().contains("content-addressed generation"),
            "{error}"
        );
    }

    #[test]
    fn corrupt_pickle_and_path_escape_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        let base = manifest();
        let relative = write_manifest(root.path(), &base);
        let model = root
            .path()
            .join(&relative)
            .parent()
            .unwrap()
            .join("model.gguf");
        fs::write(model, b"GGUF\x02\0\0\0").unwrap();
        let error = open_generation_bundle(root.path(), &relative)
            .err()
            .expect("corrupt artifact rejected");
        assert!(
            error.to_string().starts_with("ModelIntegrityError:"),
            "{error}"
        );

        let root = tempfile::tempdir().unwrap();
        let mut pickle = manifest();
        pickle["artifacts"][0]["serialization"] = Value::String("pickle".into());
        pickle["artifacts"][0]["filename"] = Value::String("pytorch_model.bin".into());
        pickle["artifacts"][0]["target"] = Value::String("pytorch_model.bin".into());
        let relative = write_manifest(root.path(), &pickle);
        let error = open_generation_bundle(root.path(), &relative)
            .err()
            .expect("pickle artifact rejected");
        assert!(
            error.to_string().contains("unsupported serialization"),
            "{error}"
        );

        let error = open_generation_bundle(root.path(), "../manifest.json")
            .err()
            .expect("path escape rejected");
        assert!(error.to_string().starts_with("ModelPathError:"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_generation_artifact_is_rejected() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let manifest = manifest();
        let relative = write_manifest(root.path(), &manifest);
        let directory = root.path().join(&relative).parent().unwrap().to_path_buf();
        let outside = root.path().join("outside.gguf");
        fs::write(&outside, b"GGUF\x03\0\0\0").unwrap();
        fs::remove_file(directory.join("model.gguf")).unwrap();
        symlink(outside, directory.join("model.gguf")).unwrap();
        let error = open_generation_bundle(root.path(), &relative)
            .err()
            .expect("symlink rejected");
        assert!(error.to_string().starts_with("ModelPathError:"), "{error}");
    }
}
