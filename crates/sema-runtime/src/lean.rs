//! Bounded Lean 4 kernel adapter (`lean.check`, LANGUAGE D109).
//!
//! Development PATH checks execute best-effort and stay `CheckedUntrusted`.
//! Digest-pinned root-owned toolchains remain unavailable while the confined
//! runner prototype lacks deny-by-default read/process/IPC isolation, an
//! independently replayed proof artifact, and full resource quotas.
//! `AuthenticatedConfined` and `Verified` therefore remain unreachable.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sema_core::span::Span;
use sha2::{Digest, Sha256};

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::pybridge::process_limits::{ChildError, ChildErrorKind, CommandLimits, OutputStream};
use crate::value::{StructVal, Value};

pub(crate) mod elaborate;
mod runner;

const SCHEMA: &str = "sema.lean-check/v4";
const EXPECTED_VERSION: &str = "4.10.0";
const MODULE_FILE: &str = "Main.lean";
const MAX_SOURCE_BYTES: usize = 256 * 1024;
const MAX_KERNEL_BYTES: u64 = 512 * 1024 * 1024;
const MAX_TOOLCHAIN_ENTRIES: usize = 100_000;
const MAX_TOOLCHAIN_PATH_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOOLCHAIN_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_TOOLCHAIN_TOTAL_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const MAX_TOOLCHAIN_DEPTH: usize = 64;
const TOOLCHAIN_MANIFEST_SCHEMA: &str = "sema.lean-toolchain-manifest/v1";
const LEAN_LIMITS: CommandLimits = CommandLimits {
    stdout_bytes: 256 * 1024,
    stderr_bytes: 256 * 1024,
    timeout: Duration::from_secs(15),
};
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileIdentity {
    len: u64,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(unix)]
    uid: u32,
    #[cfg(unix)]
    mode: u32,
    #[cfg(unix)]
    modified_seconds: i64,
    #[cfg(unix)]
    modified_nanoseconds: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ToolchainManifest {
    root: PathBuf,
    sha256: String,
    kernel_sha256: Option<String>,
    entries: usize,
    files: usize,
    content_bytes: u64,
    path_bytes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeanToolchainManifestReport {
    pub binary_path: PathBuf,
    pub binary_sha256: String,
    pub binary_bytes: u64,
    pub toolchain_root: PathBuf,
    pub toolchain_manifest_schema: &'static str,
    pub toolchain_manifest_sha256: String,
    pub entries: usize,
    pub files: usize,
    pub content_bytes: u64,
    pub path_bytes: usize,
}

/// Inspect a fully provisioned production toolchain with the exact validation
/// and canonical manifest encoding used by `lean.check`. This never executes
/// Lean and never computes-and-trusts a missing runtime pin: it is an offline
/// provisioning helper whose output the operator must explicitly configure.
pub fn inspect_lean_toolchain(binary: &Path) -> Result<LeanToolchainManifestReport, String> {
    let deadline = runner::LeanDeadline::new(LEAN_LIMITS.timeout);
    let (canonical, identity, binary_sha256) = inspect_kernel_bounded(binary, &deadline)?;
    if canonical != binary {
        return Err("lean-kernel-path-must-be-canonical-and-symlink-free".into());
    }
    if canonical.to_str().is_none() {
        return Err("lean-kernel-path-is-not-utf8".into());
    }
    let manifest = trusted_install(&canonical, &deadline)?;
    if manifest.kernel_sha256.as_deref() != Some(binary_sha256.as_str()) {
        return Err("lean-kernel-changed-during-toolchain-manifest".into());
    }
    let (after_path, after_identity) = kernel_identity(&canonical)?;
    if after_path != canonical || after_identity != identity {
        return Err("lean-kernel-changed-during-toolchain-manifest".into());
    }
    if manifest.root.to_str().is_none() {
        return Err("lean-toolchain-root-is-not-utf8".into());
    }
    Ok(LeanToolchainManifestReport {
        binary_path: canonical,
        binary_sha256,
        binary_bytes: identity.len,
        toolchain_root: manifest.root,
        toolchain_manifest_schema: TOOLCHAIN_MANIFEST_SCHEMA,
        toolchain_manifest_sha256: manifest.sha256,
        entries: manifest.entries,
        files: manifest.files,
        content_bytes: manifest.content_bytes,
        path_bytes: manifest.path_bytes,
    })
}

#[derive(Clone, Debug)]
pub(crate) enum LeanKernelSelection {
    Pinned {
        path: PathBuf,
        expected_sha256: Option<OsString>,
        expected_toolchain_sha256: Option<OsString>,
    },
    InvalidPinned {
        expected_sha256: Option<OsString>,
        expected_toolchain_sha256: Option<OsString>,
    },
    Development {
        path_env: Option<OsString>,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct LeanKernel {
    path: Option<PathBuf>,
    root: Option<PathBuf>,
    sha256: Option<String>,
    identity: Option<FileIdentity>,
    toolchain_manifest: Option<ToolchainManifest>,
    runnable: bool,
    trusted: bool,
    provenance: String,
}

struct CheckEvidence {
    status: &'static str,
    accepted: bool,
    reason: String,
    source_sha256: String,
    source_bytes: usize,
    version: Option<String>,
    version_exit_code: Option<i32>,
    check_exit_code: Option<i32>,
    process_exit_clean: bool,
    kernel_path: Option<String>,
    kernel_root: Option<String>,
    kernel_sha256: Option<String>,
    toolchain_manifest_schema: Option<String>,
    toolchain_manifest_sha256: Option<String>,
    toolchain_entries: Option<usize>,
    toolchain_files: Option<usize>,
    toolchain_content_bytes: Option<u64>,
    toolchain_path_bytes: Option<usize>,
    provenance_verified: bool,
    execution_confined: bool,
    origin_authenticated: bool,
    certificate_replayed: bool,
    certificate: Option<String>,
    provenance: String,
    stdout: String,
    stderr: String,
}

impl CheckEvidence {
    fn value(self) -> Value {
        let mut fields = BTreeMap::new();
        fields.insert("schema".into(), Value::str(SCHEMA));
        fields.insert("status".into(), Value::str(self.status));
        fields.insert("accepted".into(), Value::Bool(self.accepted));
        fields.insert(
            "kernel_checked".into(),
            Value::Bool(self.process_exit_clean),
        );
        fields.insert(
            "process_exit_clean".into(),
            Value::Bool(self.process_exit_clean),
        );
        fields.insert(
            "provenance_verified".into(),
            Value::Bool(self.provenance_verified),
        );
        fields.insert(
            "execution_confined".into(),
            Value::Bool(self.execution_confined),
        );
        fields.insert(
            "origin_authenticated".into(),
            Value::Bool(self.origin_authenticated),
        );
        fields.insert(
            "certificate_replayed".into(),
            Value::Bool(self.certificate_replayed),
        );
        fields.insert(
            "certificate".into(),
            self.certificate.map(Value::str).unwrap_or(Value::None),
        );
        fields.insert("provenance".into(), Value::str(self.provenance));
        fields.insert(
            "kernel_path".into(),
            self.kernel_path.map(Value::str).unwrap_or(Value::None),
        );
        fields.insert(
            "kernel_root".into(),
            self.kernel_root.map(Value::str).unwrap_or(Value::None),
        );
        fields.insert(
            "kernel_sha256".into(),
            self.kernel_sha256.map(Value::str).unwrap_or(Value::None),
        );
        fields.insert(
            "toolchain_manifest_schema".into(),
            self.toolchain_manifest_schema
                .map(Value::str)
                .unwrap_or(Value::None),
        );
        fields.insert(
            "toolchain_manifest_sha256".into(),
            self.toolchain_manifest_sha256
                .map(Value::str)
                .unwrap_or(Value::None),
        );
        fields.insert(
            "toolchain_entries".into(),
            self.toolchain_entries
                .map(|count| Value::Int(count as i64))
                .unwrap_or(Value::None),
        );
        fields.insert(
            "toolchain_files".into(),
            self.toolchain_files
                .map(|count| Value::Int(count as i64))
                .unwrap_or(Value::None),
        );
        fields.insert(
            "toolchain_content_bytes".into(),
            self.toolchain_content_bytes
                .map(|bytes| Value::Int(bytes as i64))
                .unwrap_or(Value::None),
        );
        fields.insert(
            "toolchain_path_bytes".into(),
            self.toolchain_path_bytes
                .map(|bytes| Value::Int(bytes as i64))
                .unwrap_or(Value::None),
        );
        fields.insert("reason".into(), Value::str(self.reason));
        fields.insert("expected_version".into(), Value::str(EXPECTED_VERSION));
        fields.insert(
            "version".into(),
            self.version.map(Value::str).unwrap_or(Value::None),
        );
        fields.insert("source_sha256".into(), Value::str(self.source_sha256));
        fields.insert("source_bytes".into(), Value::Int(self.source_bytes as i64));
        fields.insert(
            "version_exit_code".into(),
            self.version_exit_code
                .map(|code| Value::Int(code as i64))
                .unwrap_or(Value::None),
        );
        fields.insert(
            "check_exit_code".into(),
            self.check_exit_code
                .map(|code| Value::Int(code as i64))
                .unwrap_or(Value::None),
        );
        fields.insert("stdout".into(), Value::str(self.stdout));
        fields.insert("stderr".into(), Value::str(self.stderr));
        Value::Struct(Rc::new(StructVal {
            ty: "LeanCheckResult".into(),
            fields: RefCell::new(fields),
        }))
    }
}

impl LeanKernelSelection {
    /// Capture only the operator's immutable selection inputs before project
    /// code can mutate the process environment. This phase performs no path
    /// lookup, metadata read, hashing, or toolchain traversal; those operations
    /// happen only after the per-call `proc.run` authorization gate.
    pub(crate) fn capture() -> Self {
        let path = std::env::var_os("SEMA_LEAN_BINARY");
        let expected_sha256 = std::env::var_os("SEMA_LEAN_SHA256");
        let expected_toolchain_sha256 = std::env::var_os("SEMA_LEAN_TOOLCHAIN_SHA256");
        match path {
            Some(path) => Self::Pinned {
                path: PathBuf::from(path),
                expected_sha256,
                expected_toolchain_sha256,
            },
            None if expected_sha256.is_some() || expected_toolchain_sha256.is_some() => {
                Self::InvalidPinned {
                    expected_sha256,
                    expected_toolchain_sha256,
                }
            }
            None => Self::Development {
                path_env: std::env::var_os("PATH"),
            },
        }
    }

    fn resolve(&self, deadline: &runner::LeanDeadline) -> LeanKernel {
        match self {
            Self::Pinned {
                path,
                expected_sha256,
                expected_toolchain_sha256,
            } => {
                let expected = match expected_sha256.as_deref().and_then(OsStr::to_str) {
                    Some(expected) => expected,
                    None if expected_sha256.is_some() => {
                        return LeanKernel::unavailable("invalid-sema-lean-sha256")
                    }
                    None => return LeanKernel::unavailable("missing-sema-lean-sha256"),
                };
                let expected_toolchain = match expected_toolchain_sha256
                    .as_deref()
                    .and_then(OsStr::to_str)
                {
                    Some(expected) => expected,
                    None if expected_toolchain_sha256.is_some() => {
                        return LeanKernel::unavailable("invalid-sema-lean-toolchain-sha256")
                    }
                    None => return LeanKernel::unavailable("missing-sema-lean-toolchain-sha256"),
                };
                LeanKernel::capture_pinned_core(
                    path.clone(),
                    expected,
                    expected_toolchain,
                    deadline,
                )
            }
            Self::InvalidPinned { .. } => LeanKernel::unavailable("sema-lean-pin-without-binary"),
            Self::Development { path_env } => {
                LeanKernel::capture_development_from(path_env.as_deref())
            }
        }
    }

    fn mode(&self) -> &'static str {
        match self {
            Self::Pinned { .. } => "pinned",
            Self::InvalidPinned { .. } => "pinned-invalid",
            Self::Development { .. } => "development",
        }
    }

    fn discovery_resource(&self, source_sha256: &str, source_bytes: usize) -> String {
        let encode = crate::bridge_source::percent_encode_resource;
        let mut resource = format!(
            "lean:v2:phase=discover:mode={}:source_sha256={source_sha256}:source_bytes={source_bytes}:expected_version={}:fragment_policy={}:toolchain_manifest_schema={}",
            self.mode(),
            encode(EXPECTED_VERSION),
            encode(runner::FRAGMENT_POLICY_ID),
            encode(TOOLCHAIN_MANIFEST_SCHEMA),
        );
        match self {
            Self::Pinned {
                path,
                expected_sha256,
                expected_toolchain_sha256,
            } => {
                let path_text = path
                    .to_str()
                    .map(encode)
                    .unwrap_or_else(|| "non-utf8".into());
                let digest_text = expected_sha256
                    .as_deref()
                    .and_then(OsStr::to_str)
                    .map(encode)
                    .unwrap_or_else(|| {
                        if expected_sha256.is_some() {
                            "non-utf8".into()
                        } else {
                            "missing".into()
                        }
                    });
                let toolchain_digest_text = expected_toolchain_sha256
                    .as_deref()
                    .and_then(OsStr::to_str)
                    .map(encode)
                    .unwrap_or_else(|| {
                        if expected_toolchain_sha256.is_some() {
                            "non-utf8".into()
                        } else {
                            "missing".into()
                        }
                    });
                resource.push_str(&format!(
                    ":requested_path={path_text}:requested_path_input_sha256={}:requested_sha256={digest_text}:requested_sha256_input_sha256={}:requested_toolchain_sha256={toolchain_digest_text}:requested_toolchain_sha256_input_sha256={}",
                    os_value_sha256(Some(path.as_os_str())),
                    os_value_sha256(expected_sha256.as_deref()),
                    os_value_sha256(expected_toolchain_sha256.as_deref()),
                ));
            }
            Self::InvalidPinned {
                expected_sha256,
                expected_toolchain_sha256,
            } => {
                resource.push_str(&format!(
                    ":requested_path=missing:requested_path_input_sha256=absent:requested_sha256_input_sha256={}:requested_toolchain_sha256_input_sha256={}",
                    os_value_sha256(expected_sha256.as_deref()),
                    os_value_sha256(expected_toolchain_sha256.as_deref()),
                ));
            }
            Self::Development { path_env } => resource.push_str(&format!(
                ":path_env_sha256={}",
                os_value_sha256(path_env.as_deref())
            )),
        }
        resource
    }

    fn execution_resource(
        &self,
        kernel: &LeanKernel,
        source_sha256: &str,
        source_bytes: usize,
    ) -> Result<String, String> {
        let encode = crate::bridge_source::percent_encode_resource;
        let kernel_path = kernel
            .path
            .as_deref()
            .and_then(Path::to_str)
            .ok_or_else(|| "lean-kernel-path-is-not-utf8".to_string())?;
        let kernel_sha256 = kernel
            .sha256
            .as_deref()
            .ok_or_else(|| "lean-kernel-sha256-missing-after-resolution".to_string())?;
        let root = kernel
            .root
            .as_deref()
            .and_then(Path::to_str)
            .map(encode)
            .unwrap_or_else(|| "none".into());
        let (
            manifest_sha256,
            manifest_entries,
            manifest_files,
            manifest_content_bytes,
            manifest_path_bytes,
        ) = kernel
            .toolchain_manifest
            .as_ref()
            .map(|manifest| {
                (
                    manifest.sha256.as_str(),
                    manifest.entries,
                    manifest.files,
                    manifest.content_bytes,
                    manifest.path_bytes,
                )
            })
            .unwrap_or(("none", 0, 0, 0, 0));
        Ok(format!(
            "lean:v2:phase=execute:mode={}:source_sha256={source_sha256}:source_bytes={source_bytes}:expected_version={}:fragment_policy={}:kernel_path={}:kernel_sha256={kernel_sha256}:toolchain_root={root}:toolchain_manifest_schema={}:toolchain_manifest_sha256={manifest_sha256}:toolchain_entries={manifest_entries}:toolchain_files={manifest_files}:toolchain_content_bytes={manifest_content_bytes}:toolchain_path_bytes={manifest_path_bytes}",
            self.mode(),
            encode(EXPECTED_VERSION),
            encode(runner::FRAGMENT_POLICY_ID),
            encode(kernel_path),
            encode(TOOLCHAIN_MANIFEST_SCHEMA),
        ))
    }
}

impl LeanKernel {
    /// Environment-free pin validation core (exercised directly by tests): a
    /// UTF-8 canonical symlink-free path, an exact digest match, and a
    /// root-owned immutable toolchain are all REQUIRED before the kernel is
    /// even considered runnable. Failure NEVER falls back to PATH discovery —
    /// the returned kernel carries no executable at all.
    fn capture_pinned_core(
        path: PathBuf,
        expected: &str,
        expected_toolchain: &str,
        deadline: &runner::LeanDeadline,
    ) -> Self {
        if path.to_str().is_none() {
            return Self::unavailable("lean-kernel-path-is-not-utf8");
        }
        if !valid_sha256(expected) {
            return Self::unavailable("invalid-sema-lean-sha256");
        }
        if !valid_sha256(expected_toolchain) {
            return Self::unavailable("invalid-sema-lean-toolchain-sha256");
        }
        let expected = expected.to_ascii_lowercase();
        let expected_toolchain = expected_toolchain.to_ascii_lowercase();
        let (canonical, identity, actual) = match inspect_kernel_bounded(&path, deadline) {
            Ok(inspected) => inspected,
            Err(reason) => return Self::unavailable(&reason),
        };
        if canonical != path {
            return Self::unavailable("pinned-lean-path-must-be-canonical-and-symlink-free");
        }
        if actual != expected {
            return Self::unavailable("pinned-lean-sha256-mismatch");
        }
        let manifest = match trusted_install(&canonical, deadline) {
            Ok(manifest) => manifest,
            Err(reason) => {
                return Self {
                    path: Some(canonical),
                    root: None,
                    sha256: Some(actual),
                    identity: Some(identity),
                    toolchain_manifest: None,
                    runnable: false,
                    trusted: false,
                    provenance: reason,
                };
            }
        };
        if manifest.kernel_sha256.as_deref() != Some(actual.as_str()) {
            return Self::unavailable("lean-kernel-changed-during-toolchain-manifest");
        }
        let (after_path, after_identity) = match kernel_identity(&canonical) {
            Ok(inspected) => inspected,
            Err(_) => return Self::unavailable("lean-kernel-changed-during-toolchain-manifest"),
        };
        if after_path != canonical || after_identity != identity {
            return Self::unavailable("lean-kernel-changed-during-toolchain-manifest");
        }
        if manifest.sha256 != expected_toolchain {
            return Self::unavailable("pinned-lean-toolchain-sha256-mismatch");
        }
        // The pinned toolchain is valid; whether it may EXECUTE depends on the
        // production-confined runner being available on this host. Absence
        // fails closed to `Unavailable` — never to unconfined execution.
        let runnable = runner::available();
        Self {
            path: Some(canonical),
            root: Some(manifest.root.clone()),
            sha256: Some(actual),
            identity: Some(identity),
            toolchain_manifest: Some(manifest),
            runnable,
            trusted: true,
            provenance: if runnable {
                "operator-pinned-root-owned-immutable-toolchain".into()
            } else {
                "pinned-toolchain-ready-but-production-confined-runner-unavailable".into()
            },
        }
    }

    fn capture_development_from(path_env: Option<&OsStr>) -> Self {
        let Some(path) = find_lean(path_env) else {
            return Self::unavailable("lean-not-installed");
        };
        let (path, identity) = match kernel_identity(&path) {
            Ok(inspected) => inspected,
            Err(reason) => return Self::unavailable(&reason),
        };
        let sha256 = match hash_kernel(&path, identity.len) {
            Ok(digest) => digest,
            Err(reason) => return Self::unavailable(&reason),
        };
        if path.to_str().is_none() {
            return Self::unavailable("lean-kernel-path-is-not-utf8");
        }
        Self {
            path: Some(path),
            root: None,
            sha256: Some(sha256),
            identity: Some(identity),
            toolchain_manifest: None,
            runnable: true,
            trusted: false,
            provenance: "development-path-executable-not-production-trusted".into(),
        }
    }

    fn unavailable(reason: &str) -> Self {
        Self {
            path: None,
            root: None,
            sha256: None,
            identity: None,
            toolchain_manifest: None,
            runnable: false,
            trusted: false,
            provenance: reason.into(),
        }
    }

    fn revalidate(&self) -> Result<(), String> {
        if !self.runnable {
            return Err(self.provenance.clone());
        }
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| "lean-kernel-path-missing".to_string())?;
        let (canonical, identity) = kernel_identity(path)?;
        if canonical != *path || self.identity.as_ref() != Some(&identity) {
            return Err("lean-kernel-changed-after-capture".into());
        }
        if let Some(expected) = &self.sha256 {
            let actual = hash_kernel(&canonical, identity.len)?;
            if &actual != expected {
                return Err("lean-kernel-changed-after-capture".into());
            }
        }
        if self.trusted {
            trusted_path(path)?;
        }
        Ok(())
    }

    fn revalidate_toolchain(
        &self,
        deadline: &runner::LeanDeadline,
    ) -> Result<Option<ToolchainManifest>, String> {
        if !self.trusted {
            return Ok(None);
        }
        let path = self
            .path
            .as_deref()
            .ok_or_else(|| "lean-kernel-path-missing".to_string())?;
        let expected = self
            .toolchain_manifest
            .as_ref()
            .ok_or_else(|| "lean-toolchain-manifest-missing-after-capture".to_string())?;
        let actual = trusted_install(path, deadline)?;
        if &actual != expected || self.root.as_ref() != Some(&actual.root) {
            return Err("lean-toolchain-manifest-changed-after-capture".into());
        }
        Ok(Some(actual))
    }

    fn attach(&self, result: &mut CheckEvidence) {
        result.kernel_path = self
            .path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        result.kernel_root = self
            .root
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        result.kernel_sha256 = self.sha256.clone();
        if let Some(manifest) = &self.toolchain_manifest {
            result.toolchain_manifest_schema = Some(TOOLCHAIN_MANIFEST_SCHEMA.into());
            result.toolchain_manifest_sha256 = Some(manifest.sha256.clone());
            result.toolchain_entries = Some(manifest.entries);
            result.toolchain_files = Some(manifest.files);
            result.toolchain_content_bytes = Some(manifest.content_bytes);
            result.toolchain_path_bytes = Some(manifest.path_bytes);
        }
        // Toolchain provenance alone cannot authenticate a theorem result.
        // A future qualified consumer must set this only after validating the
        // worker origin, confinement, proof replay, and axiom audit together.
        result.provenance_verified = false;
        result.provenance = self.provenance.clone();
    }
}

impl Interp {
    pub(crate) fn lean_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        if !matches!(op, "check" | "is_verified") {
            return self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'lean.{op}'"),
            );
        }
        if args.len() != 1 || !kwargs.is_empty() {
            return self.err_at(
                ctx,
                span,
                "ShapeError",
                &format!(
                    "lean.{op} expects exactly one positional argument and no keywords, got {} positional and {} keyword argument(s)",
                    args.len(),
                    kwargs.len()
                ),
            );
        }
        if op == "is_verified" {
            let Value::Struct(value) = &args[0] else {
                return Ok(Value::Bool(false));
            };
            if !self.is_lean_evidence(value) {
                return Ok(Value::Bool(false));
            }
            let fields = value.fields.borrow();
            let verified = matches!(fields.get("accepted"), Some(Value::Bool(true)))
                && matches!(fields.get("status"), Some(Value::Str(status)) if status.as_str() == "Verified")
                && matches!(fields.get("kernel_checked"), Some(Value::Bool(true)))
                && matches!(fields.get("process_exit_clean"), Some(Value::Bool(true)))
                && matches!(fields.get("provenance_verified"), Some(Value::Bool(true)))
                && matches!(fields.get("execution_confined"), Some(Value::Bool(true)))
                && matches!(fields.get("origin_authenticated"), Some(Value::Bool(true)))
                && matches!(fields.get("certificate_replayed"), Some(Value::Bool(true)))
                && matches!(fields.get("toolchain_manifest_schema"), Some(Value::Str(schema)) if schema.as_str() == TOOLCHAIN_MANIFEST_SCHEMA)
                && matches!(fields.get("toolchain_manifest_sha256"), Some(Value::Str(digest)) if valid_sha256(digest))
                && matches!(fields.get("certificate"), Some(Value::Str(certificate)) if !certificate.is_empty());
            return Ok(Value::Bool(verified));
        }
        let Value::Str(source) = &args[0] else {
            return self.err_at(ctx, span, "DTypeError", "lean.check source must be str");
        };
        let result = self.lean_check(ctx, source, span)?;
        if let Value::Struct(value) = &result {
            self.lean_evidence
                .insert(Rc::as_ptr(value) as usize, Rc::downgrade(value));
        }
        Ok(result)
    }

    pub(crate) fn is_lean_evidence(&self, value: &Rc<StructVal>) -> bool {
        self.lean_evidence
            .get(&(Rc::as_ptr(value) as usize))
            .and_then(std::rc::Weak::upgrade)
            .is_some_and(|registered| Rc::ptr_eq(&registered, value))
    }

    fn lean_check(&mut self, ctx: &Ctx, source: &str, span: Span) -> ExecResult<Value> {
        let deadline = runner::LeanDeadline::new(LEAN_LIMITS.timeout);
        let source_bytes = source.len();
        let selection = self.lean_selection.clone();
        if source_bytes > MAX_SOURCE_BYTES {
            return Ok(evidence(
                "Error",
                false,
                format!(
                    "source-too-large: {} bytes exceeds {MAX_SOURCE_BYTES}",
                    source_bytes
                ),
                String::new(),
                source_bytes,
            )
            .value());
        }
        let digest = crate::util::sha256_hex(source.as_bytes());
        if let Err(reason) = verified_fragment(source) {
            return Ok(evidence(
                "Unknown",
                false,
                format!("source-outside-verified-fragment: {reason}"),
                digest,
                source_bytes,
            )
            .value());
        }
        if deadline.expired() {
            return Ok(evidence(
                "Error",
                false,
                "lean-total-deadline-exceeded".into(),
                digest,
                source_bytes,
            )
            .value());
        }
        let discovery_resource = selection.discovery_resource(&digest, source_bytes);
        self.journal
            .record("lean.discover", &[("resource", discovery_resource.clone())]);
        self.check_effect_op_scoped_resource(
            ctx,
            span,
            "proc.run",
            &discovery_resource,
            &discovery_resource,
        )?;
        let kernel = selection.resolve(&deadline);
        let finish = |mut result: CheckEvidence| {
            kernel.attach(&mut result);
            result.value()
        };
        if !kernel.runnable {
            return Ok(finish(evidence(
                "Unavailable",
                false,
                kernel.provenance.clone(),
                digest,
                source_bytes,
            )));
        }
        if let Err(reason) = kernel.revalidate() {
            return Ok(finish(evidence(
                "Unavailable",
                false,
                format!("lean-provenance-invalid: {reason}"),
                digest,
                source_bytes,
            )));
        }
        let Some(binary) = kernel.path.clone() else {
            return Ok(finish(evidence(
                "Unavailable",
                false,
                "lean-kernel-path-missing".into(),
                digest,
                source_bytes,
            )));
        };
        let Some(binary_text) = binary.to_str().map(str::to_owned) else {
            return Ok(finish(evidence(
                "Unavailable",
                false,
                "lean-kernel-path-is-not-utf8".into(),
                digest,
                source_bytes,
            )));
        };

        let version_args = vec!["--version".to_string()];
        let module_file = if kernel.trusted {
            runner::CONFINED_MODULE_FILE
        } else {
            MODULE_FILE
        };
        let check_args = vec!["-DwarningAsError=true".to_string(), module_file.to_string()];
        for argv in [&version_args, &check_args] {
            if let Some(reason) = self.denied_command_reason(&binary_text, argv) {
                return self.err_at(ctx, span, "Denied", &reason);
            }
        }
        let execution_resource = match selection.execution_resource(&kernel, &digest, source_bytes)
        {
            Ok(resource) => resource,
            Err(reason) => {
                return Ok(finish(evidence(
                    "Unavailable",
                    false,
                    reason,
                    digest,
                    source_bytes,
                )))
            }
        };
        self.journal
            .record("lean.execute", &[("resource", execution_resource.clone())]);
        self.check_effect_op_scoped_resource(
            ctx,
            span,
            "proc.run",
            &execution_resource,
            &execution_resource,
        )?;
        if let Err(reason) = kernel.revalidate() {
            return Ok(finish(evidence(
                "Unavailable",
                false,
                format!("lean-provenance-changed-after-approval: {reason}"),
                digest,
                source_bytes,
            )));
        }

        if kernel.trusted {
            // ---- Production-pinned path: execution happens exclusively inside
            // the confined runner. No PATH fallback, no best-effort wrapper, no
            // unconfined execution; a missing production launcher fails closed
            // to `Unavailable`. The root posture's command denylist is honored
            // for both child invocations before anything is spawned.
            let run = runner::confined_check(&kernel, source, &digest, &deadline);
            match &run.attestation {
                Some(attestation) => self.journal.record(
                    "sandbox",
                    &[
                        ("launcher", attestation.launcher_path.clone()),
                        ("profile_sha256", attestation.profile_sha256.clone()),
                        ("confined", "true".to_string()),
                        ("net", "false".to_string()),
                        ("fs_write", "workdir-only".to_string()),
                    ],
                ),
                None => self.journal.record(
                    "sandbox",
                    &[
                        ("status", "unavailable".to_string()),
                        ("reason", run.evidence.reason.clone()),
                    ],
                ),
            }
            return Ok(finish(run.evidence));
        }

        // ---- Development path: best-effort wrapper, `CheckedUntrusted`
        // ceiling. Never reaches `AuthenticatedConfined` or `Verified`.
        let temp = match TempSource::create(source) {
            Ok(temp) => temp,
            Err(reason) => {
                return Ok(finish(evidence(
                    "Error",
                    false,
                    reason,
                    digest,
                    source_bytes,
                )));
            }
        };

        let version = match self.sandbox_command(binary_text.clone(), version_args) {
            Ok(command) => command,
            Err(reason) => return self.err_at(ctx, span, "Denied", &reason),
        };
        let mut version_command = std::process::Command::new(&version.program);
        version_command.args(&version.argv).current_dir(temp.root());
        let check = match self.sandbox_command(binary_text, check_args) {
            Ok(command) => command,
            Err(reason) => return self.err_at(ctx, span, "Denied", &reason),
        };
        let mut check_command = std::process::Command::new(&check.program);
        check_command.args(&check.argv).current_dir(temp.root());
        let checked = runner::untrusted_check(
            &kernel,
            &digest,
            source_bytes,
            version_command,
            version.scratch.as_deref(),
            check_command,
            check.scratch.as_deref(),
            &deadline,
        );
        self.release_sandbox_scratch(version.scratch.as_deref());
        self.release_sandbox_scratch(check.scratch.as_deref());
        Ok(finish(checked))
    }
}

fn evidence(
    status: &'static str,
    accepted: bool,
    reason: String,
    source_sha256: String,
    source_bytes: usize,
) -> CheckEvidence {
    CheckEvidence {
        status,
        accepted,
        reason,
        source_sha256,
        source_bytes,
        version: None,
        version_exit_code: None,
        check_exit_code: None,
        process_exit_clean: false,
        kernel_path: None,
        kernel_root: None,
        kernel_sha256: None,
        toolchain_manifest_schema: None,
        toolchain_manifest_sha256: None,
        toolchain_entries: None,
        toolchain_files: None,
        toolchain_content_bytes: None,
        toolchain_path_bytes: None,
        provenance_verified: false,
        execution_confined: false,
        origin_authenticated: false,
        certificate_replayed: false,
        certificate: None,
        provenance: "unavailable".into(),
        stdout: String::new(),
        stderr: String::new(),
    }
}

fn set_version_evidence(result: &mut CheckEvidence, version: String, code: i32, stderr: String) {
    result.version = Some(version);
    result.version_exit_code = Some(code);
    result.stderr = stderr;
}

fn child_failure(
    error: ChildError,
    digest: String,
    source_bytes: usize,
    version: bool,
) -> CheckEvidence {
    let status = if version && error.kind == ChildErrorKind::Spawn {
        "Unavailable"
    } else {
        "Error"
    };
    evidence(
        status,
        false,
        format!("{}: {error}", child_reason(error.kind)),
        digest,
        source_bytes,
    )
}

fn child_reason(kind: ChildErrorKind) -> &'static str {
    match kind {
        ChildErrorKind::Spawn => "lean-spawn-failed",
        ChildErrorKind::Timeout => "lean-timeout",
        ChildErrorKind::MemoryTooLarge => "lean-memory-too-large",
        ChildErrorKind::ScratchTooLarge => "lean-scratch-too-large",
        ChildErrorKind::OutputTooLarge(OutputStream::Stdout) => "lean-stdout-too-large",
        ChildErrorKind::OutputTooLarge(OutputStream::Stderr) => "lean-stderr-too-large",
        ChildErrorKind::RequestTooLarge => "lean-input-too-large",
        ChildErrorKind::ResponseTooLarge => "lean-response-too-large",
        ChildErrorKind::MissingNewline | ChildErrorKind::Protocol => "lean-protocol-error",
        ChildErrorKind::Closed => "lean-process-closed",
        ChildErrorKind::Io => "lean-io-error",
        ChildErrorKind::Remote => "lean-remote-error",
    }
}

fn exact_version(output: &str) -> bool {
    output.len() <= 512
        && !output.chars().any(char::is_control)
        && output
            .strip_prefix("Lean (version ")
            .and_then(|rest| rest.strip_suffix(')'))
            .and_then(|rest| rest.split_once(','))
            .is_some_and(|(version, build)| version == EXPECTED_VERSION && !build.trim().is_empty())
}

fn verified_fragment(source: &str) -> Result<(), String> {
    if source.as_bytes().contains(&b'\r') {
        return Err("carriage returns are outside the LF-only verified fragment".into());
    }
    let masked = mask_comments_and_strings(source)?;
    let mut declarations = 0usize;
    for line in masked.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            return Err("multiline/indented declarations are outside the verified fragment".into());
        }
        let command = line.trim_start();
        if command.starts_with("theorem ") {
            declarations += 1;
        } else {
            return Err("only named top-level theorem declarations are allowed".into());
        }
    }
    if declarations == 0 {
        return Err("at least one named theorem declaration is required".into());
    }
    if masked.contains('#') {
        return Err("command elaborators beginning with # are forbidden".into());
    }
    const FORBIDDEN: &[&str] = &[
        "abbrev",
        "admit",
        "attribute",
        "axiom",
        "builtin_initialize",
        "bv_decide",
        "class",
        "coinductive",
        "def",
        "deriving",
        "elab",
        "end",
        "environment",
        "example",
        "export",
        "extern",
        "import",
        "include",
        "inductive",
        "initialize",
        "instance",
        "implemented_by",
        "infix",
        "infixl",
        "infixr",
        "macro",
        "macro_rules",
        "mutual",
        "native",
        "native_decide",
        "namespace",
        "notation",
        "omit",
        "opaque",
        "ofreducebool",
        "open",
        "partial",
        "postfix",
        "prefix",
        "run_tac",
        "section",
        "set_option",
        "sorry",
        "structure",
        "syntax",
        "trustcompiler",
        "unsafe",
        "universe",
        "universes",
        "variable",
        "variables",
    ];
    for token in identifier_tokens(&masked) {
        if FORBIDDEN.contains(&token.as_str()) {
            return Err(format!("forbidden Lean feature `{token}`"));
        }
    }
    Ok(())
}

fn mask_comments_and_strings(source: &str) -> Result<String, String> {
    #[derive(Clone, Copy)]
    enum State {
        Code,
        LineComment,
        BlockComment(usize),
        String(bool),
    }

    let bytes = source.as_bytes();
    let mut masked = bytes.to_vec();
    let mut state = State::Code;
    let mut index = 0usize;
    while index < bytes.len() {
        let pair = bytes.get(index..index.saturating_add(2));
        match state {
            State::Code if pair == Some(b"--") => {
                masked[index] = b' ';
                masked[index + 1] = b' ';
                state = State::LineComment;
                index += 2;
            }
            State::Code if pair == Some(b"/-") => {
                masked[index] = b' ';
                masked[index + 1] = b' ';
                state = State::BlockComment(1);
                index += 2;
            }
            State::Code if bytes.get(index..index.saturating_add(3)) == Some(b"\"\"\"") => {
                return Err("triple-quoted strings are outside the verified fragment".into());
            }
            State::Code if bytes[index] == b'"' => {
                if unsupported_string_prefix(bytes, index) {
                    return Err(
                        "raw/interpolated/prefixed strings are outside the verified fragment"
                            .into(),
                    );
                }
                masked[index] = b' ';
                state = State::String(false);
                index += 1;
            }
            State::LineComment if bytes[index] == b'\n' => {
                state = State::Code;
                index += 1;
            }
            State::LineComment => {
                masked[index] = b' ';
                index += 1;
            }
            State::BlockComment(depth) if pair == Some(b"/-") => {
                masked[index] = b' ';
                masked[index + 1] = b' ';
                state = State::BlockComment(depth + 1);
                index += 2;
            }
            State::BlockComment(depth) if pair == Some(b"-/") => {
                masked[index] = b' ';
                masked[index + 1] = b' ';
                state = if depth == 1 {
                    State::Code
                } else {
                    State::BlockComment(depth - 1)
                };
                index += 2;
            }
            State::BlockComment(depth) => {
                if bytes[index] != b'\n' {
                    masked[index] = b' ';
                }
                state = State::BlockComment(depth);
                index += 1;
            }
            State::String(escaped) => {
                let byte = bytes[index];
                if byte != b'\n' {
                    masked[index] = b' ';
                }
                state = if escaped {
                    State::String(false)
                } else if byte == b'\\' {
                    State::String(true)
                } else if byte == b'"' {
                    State::Code
                } else {
                    State::String(false)
                };
                index += 1;
            }
            State::Code => index += 1,
        }
    }
    match state {
        State::Code | State::LineComment => String::from_utf8(masked)
            .map_err(|error| format!("source is not valid UTF-8 after scanning: {error}")),
        State::BlockComment(_) => Err("unterminated block comment".into()),
        State::String(_) => Err("unterminated string literal".into()),
    }
}

fn unsupported_string_prefix(bytes: &[u8], quote: usize) -> bool {
    let mut prefix_end = quote;
    while prefix_end > 0 && bytes[prefix_end - 1] == b'#' {
        prefix_end -= 1;
    }
    if prefix_end > 0
        && matches!(
            bytes[prefix_end - 1],
            b'r' | b'R' | b's' | b'S' | b'f' | b'F'
        )
    {
        return true;
    }
    prefix_end >= 2
        && bytes[prefix_end - 1] == b'!'
        && matches!(bytes[prefix_end - 2], b's' | b'S' | b'f' | b'F')
}

fn identifier_tokens(source: &str) -> Vec<String> {
    source
        .split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .filter(|token| !token.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
fn inspect_kernel(path: &Path) -> Result<(PathBuf, FileIdentity, String), String> {
    let (canonical, identity) = kernel_identity(path)?;
    let sha256 = hash_kernel(&canonical, identity.len)?;
    Ok((canonical, identity, sha256))
}

fn inspect_kernel_bounded(
    path: &Path,
    deadline: &runner::LeanDeadline,
) -> Result<(PathBuf, FileIdentity, String), String> {
    let (canonical, identity) = kernel_identity(path)?;
    let sha256 = hash_kernel_bounded(&canonical, identity.len, Some(deadline))?;
    Ok((canonical, identity, sha256))
}

fn kernel_identity(path: &Path) -> Result<(PathBuf, FileIdentity), String> {
    if !path.is_absolute() {
        return Err("lean-kernel-path-must-be-absolute".into());
    }
    let canonical = fs::canonicalize(path)
        .map_err(|error| format!("lean-kernel-canonicalize-failed: {error}"))?;
    let metadata = fs::metadata(&canonical)
        .map_err(|error| format!("lean-kernel-metadata-failed: {error}"))?;
    if !metadata.is_file() {
        return Err("lean-kernel-is-not-a-regular-file".into());
    }
    if metadata.len() > MAX_KERNEL_BYTES {
        return Err(format!(
            "lean-kernel-too-large: {} bytes exceeds {MAX_KERNEL_BYTES}",
            metadata.len()
        ));
    }
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;

        FileIdentity {
            len: metadata.len(),
            device: metadata.dev(),
            inode: metadata.ino(),
            uid: metadata.uid(),
            mode: metadata.mode(),
            modified_seconds: metadata.mtime(),
            modified_nanoseconds: metadata.mtime_nsec(),
        }
    };
    #[cfg(not(unix))]
    let identity = FileIdentity {
        len: metadata.len(),
    };
    Ok((canonical, identity))
}

fn hash_kernel(canonical: &Path, expected_len: u64) -> Result<String, String> {
    hash_kernel_bounded(canonical, expected_len, None)
}

fn hash_kernel_bounded(
    canonical: &Path,
    expected_len: u64,
    deadline: Option<&runner::LeanDeadline>,
) -> Result<String, String> {
    let mut file =
        fs::File::open(canonical).map_err(|error| format!("lean-kernel-open-failed: {error}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut bytes = 0u64;
    loop {
        if deadline.is_some_and(runner::LeanDeadline::expired) {
            return Err("lean-toolchain-manifest-deadline-exceeded".into());
        }
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("lean-kernel-read-failed: {error}"))?;
        if read == 0 {
            break;
        }
        bytes = bytes
            .checked_add(read as u64)
            .ok_or_else(|| "lean-kernel-size-overflow".to_string())?;
        if bytes > MAX_KERNEL_BYTES {
            return Err("lean-kernel-grew-beyond-size-limit".into());
        }
        hasher.update(&buffer[..read]);
    }
    if bytes != expected_len {
        return Err("lean-kernel-size-changed-during-hash".into());
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(unix)]
#[derive(PartialEq, Eq)]
struct ToolchainEntry {
    path: String,
    kind: u8,
    mode: u32,
    uid: u32,
    gid: u32,
    size: u64,
    digest: Option<[u8; 32]>,
}

#[cfg(unix)]
fn trusted_install(
    path: &Path,
    deadline: &runner::LeanDeadline,
) -> Result<ToolchainManifest, String> {
    trusted_path(path)?;
    if path.file_name().and_then(OsStr::to_str) != Some("lean") {
        return Err("lean-kernel-must-be-toolchain-bin-lean".into());
    }
    let bin = path
        .parent()
        .filter(|parent| parent.file_name().and_then(|name| name.to_str()) == Some("bin"))
        .ok_or_else(|| "lean-kernel-must-be-inside-toolchain-bin".to_string())?;
    let root = bin
        .parent()
        .ok_or_else(|| "lean-toolchain-root-is-missing".to_string())?;
    let manifest = toolchain_manifest(root, 0, deadline)?;
    if manifest.kernel_sha256.is_none() {
        return Err("lean-toolchain-manifest-is-missing-bin-lean".into());
    }
    Ok(manifest)
}

#[cfg(unix)]
fn toolchain_manifest(
    root: &Path,
    required_uid: u32,
    deadline: &runner::LeanDeadline,
) -> Result<ToolchainManifest, String> {
    use std::os::unix::fs::MetadataExt;

    let root = root.to_path_buf();
    let root_metadata = fs::symlink_metadata(&root)
        .map_err(|error| format!("lean-toolchain-metadata-failed: {error}"))?;
    let root_device = root_metadata.dev();
    let mut pending = vec![(root.clone(), String::new(), 0usize)];
    let mut scheduled_entries = 1usize;
    let mut records = Vec::new();
    let mut path_bytes = 0usize;
    let mut files = 0usize;
    let mut content_bytes = 0u64;
    while let Some((current, relative, depth)) = pending.pop() {
        if deadline.expired() {
            return Err("lean-toolchain-manifest-deadline-exceeded".into());
        }
        if depth > MAX_TOOLCHAIN_DEPTH {
            return Err("lean-toolchain-depth-limit-exceeded".into());
        }
        let metadata = fs::symlink_metadata(&current)
            .map_err(|error| format!("lean-toolchain-metadata-failed: {error}"))?;
        if metadata.file_type().is_symlink() {
            return Err("lean-toolchain-contains-symlink".into());
        }
        if metadata.dev() != root_device {
            return Err("lean-toolchain-crosses-filesystem-boundary".into());
        }
        if metadata.uid() != required_uid {
            return Err("lean-toolchain-entry-is-not-root-owned".into());
        }
        validate_toolchain_mode(metadata.mode())?;
        if metadata.is_dir() {
            let before = metadata_identity(&metadata);
            let children = fs::read_dir(&current)
                .map_err(|error| format!("lean-toolchain-read-dir-failed: {error}"))?;
            for child in children {
                if deadline.expired() {
                    return Err("lean-toolchain-manifest-deadline-exceeded".into());
                }
                let child =
                    child.map_err(|error| format!("lean-toolchain-read-dir-failed: {error}"))?;
                let name = child.file_name();
                let name = utf8_toolchain_name(&name)?;
                let child_relative = if relative.is_empty() {
                    name.to_string()
                } else {
                    format!("{relative}/{name}")
                };
                let child_depth = depth
                    .checked_add(1)
                    .ok_or_else(|| "lean-toolchain-depth-overflow".to_string())?;
                if child_depth > MAX_TOOLCHAIN_DEPTH {
                    return Err("lean-toolchain-depth-limit-exceeded".into());
                }
                scheduled_entries = scheduled_entries
                    .checked_add(1)
                    .ok_or_else(|| "lean-toolchain-entry-count-overflow".to_string())?;
                if scheduled_entries > MAX_TOOLCHAIN_ENTRIES {
                    return Err("lean-toolchain-entry-limit-exceeded".into());
                }
                path_bytes = path_bytes
                    .checked_add(child_relative.len())
                    .ok_or_else(|| "lean-toolchain-path-size-overflow".to_string())?;
                if path_bytes > MAX_TOOLCHAIN_PATH_BYTES {
                    return Err("lean-toolchain-path-size-limit-exceeded".into());
                }
                pending.push((child.path(), child_relative, child_depth));
            }
            let after = fs::symlink_metadata(&current)
                .map_err(|error| format!("lean-toolchain-metadata-failed: {error}"))?;
            if metadata_identity(&after) != before {
                return Err("lean-toolchain-changed-during-manifest".into());
            }
            records.push(ToolchainEntry {
                path: relative,
                kind: b'D',
                mode: metadata.mode() & 0o7777,
                uid: metadata.uid(),
                gid: metadata.gid(),
                size: 0,
                digest: None,
            });
            continue;
        }
        if !metadata.is_file() {
            return Err("lean-toolchain-contains-unsupported-file-type".into());
        }
        if metadata.nlink() != 1 {
            return Err("lean-toolchain-file-has-multiple-hardlinks".into());
        }
        if metadata.len() > MAX_TOOLCHAIN_FILE_BYTES {
            return Err("lean-toolchain-file-size-limit-exceeded".into());
        }
        content_bytes = content_bytes
            .checked_add(metadata.len())
            .ok_or_else(|| "lean-toolchain-content-size-overflow".to_string())?;
        if content_bytes > MAX_TOOLCHAIN_TOTAL_BYTES {
            return Err("lean-toolchain-content-size-limit-exceeded".into());
        }
        files = files
            .checked_add(1)
            .ok_or_else(|| "lean-toolchain-file-count-overflow".to_string())?;
        records.push(ToolchainEntry {
            path: relative,
            kind: b'F',
            mode: metadata.mode() & 0o7777,
            uid: metadata.uid(),
            gid: metadata.gid(),
            size: metadata.len(),
            digest: Some(hash_toolchain_file(&current, &metadata, deadline)?),
        });
    }
    records.sort_by(|left, right| left.path.as_bytes().cmp(right.path.as_bytes()));
    if records
        .windows(2)
        .any(|pair| pair[0].path.as_bytes() == pair[1].path.as_bytes())
    {
        return Err("lean-toolchain-contains-duplicate-path".into());
    }
    let kernel_sha256 = records
        .iter()
        .find(|record| record.path == "bin/lean" && record.kind == b'F')
        .and_then(|record| record.digest.as_ref())
        .map(sha256_bytes_hex);
    let mut hasher = Sha256::new();
    hasher.update(TOOLCHAIN_MANIFEST_SCHEMA.as_bytes());
    hasher.update([0]);
    hasher.update((records.len() as u64).to_be_bytes());
    for record in &records {
        hasher.update([record.kind]);
        hasher.update((record.path.len() as u64).to_be_bytes());
        hasher.update(record.path.as_bytes());
        hasher.update(record.mode.to_be_bytes());
        hasher.update(record.uid.to_be_bytes());
        hasher.update(record.gid.to_be_bytes());
        hasher.update(record.size.to_be_bytes());
        if let Some(digest) = record.digest {
            hasher.update(digest);
        }
    }
    Ok(ToolchainManifest {
        root,
        sha256: format!("{:x}", hasher.finalize()),
        kernel_sha256,
        entries: records.len(),
        files,
        content_bytes,
        path_bytes,
    })
}

fn sha256_bytes_hex(digest: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(64);
    for byte in digest {
        text.push(HEX[(byte >> 4) as usize] as char);
        text.push(HEX[(byte & 0x0f) as usize] as char);
    }
    text
}

#[cfg(unix)]
fn validate_toolchain_mode(mode: u32) -> Result<(), String> {
    if mode & 0o022 != 0 {
        return Err("lean-toolchain-entry-is-group-or-world-writable".into());
    }
    if mode & 0o6000 != 0 {
        return Err("lean-toolchain-entry-has-setid-bit".into());
    }
    Ok(())
}

#[cfg(unix)]
fn utf8_toolchain_name(name: &OsStr) -> Result<&str, String> {
    name.to_str()
        .ok_or_else(|| "lean-toolchain-path-is-not-utf8".to_string())
}

#[cfg(not(unix))]
fn trusted_install(
    _path: &Path,
    _deadline: &runner::LeanDeadline,
) -> Result<ToolchainManifest, String> {
    Err("production-trusted-lean-toolchain-is-not-implemented-on-this-platform".into())
}

#[cfg(unix)]
fn metadata_identity(metadata: &fs::Metadata) -> (u64, u64, u32, u32, u32, u64, i64, i64) {
    use std::os::unix::fs::MetadataExt;

    (
        metadata.dev(),
        metadata.ino(),
        metadata.uid(),
        metadata.gid(),
        metadata.mode(),
        metadata.len(),
        metadata.mtime(),
        metadata.mtime_nsec(),
    )
}

#[cfg(unix)]
fn hash_toolchain_file(
    path: &Path,
    expected: &fs::Metadata,
    deadline: &runner::LeanDeadline,
) -> Result<[u8; 32], String> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut options = OpenOptions::new();
    options
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    let mut file = options
        .open(path)
        .map_err(|error| format!("lean-toolchain-open-failed: {error}"))?;
    let opened = file
        .metadata()
        .map_err(|error| format!("lean-toolchain-metadata-failed: {error}"))?;
    let identity = metadata_identity(expected);
    if metadata_identity(&opened) != identity {
        return Err("lean-toolchain-changed-during-manifest".into());
    }
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut bytes = 0u64;
    loop {
        if deadline.expired() {
            return Err("lean-toolchain-manifest-deadline-exceeded".into());
        }
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("lean-toolchain-read-failed: {error}"))?;
        if read == 0 {
            break;
        }
        bytes = bytes
            .checked_add(read as u64)
            .ok_or_else(|| "lean-toolchain-file-size-overflow".to_string())?;
        if bytes > expected.len() || bytes > MAX_TOOLCHAIN_FILE_BYTES {
            return Err("lean-toolchain-changed-during-manifest".into());
        }
        hasher.update(&buffer[..read]);
    }
    let closed_identity = file
        .metadata()
        .map_err(|error| format!("lean-toolchain-metadata-failed: {error}"))?;
    let path_identity = fs::symlink_metadata(path)
        .map_err(|error| format!("lean-toolchain-metadata-failed: {error}"))?;
    if bytes != expected.len()
        || metadata_identity(&closed_identity) != identity
        || metadata_identity(&path_identity) != identity
    {
        return Err("lean-toolchain-changed-during-manifest".into());
    }
    Ok(hasher.finalize().into())
}

#[cfg(unix)]
fn trusted_path(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    for component in path.ancestors() {
        let metadata = fs::symlink_metadata(component)
            .map_err(|error| format!("lean-trusted-path-metadata-failed: {error}"))?;
        if metadata.file_type().is_symlink() {
            return Err("lean-trusted-path-contains-symlink".into());
        }
        if metadata.uid() != 0 {
            return Err("lean-trusted-path-is-not-root-owned".into());
        }
        if metadata.mode() & 0o022 != 0 {
            return Err("lean-trusted-path-is-group-or-world-writable".into());
        }
    }
    let metadata = fs::metadata(path)
        .map_err(|error| format!("lean-trusted-path-metadata-failed: {error}"))?;
    if metadata.mode() & 0o111 == 0 {
        return Err("lean-kernel-is-not-executable".into());
    }
    Ok(())
}

#[cfg(not(unix))]
fn trusted_path(_path: &Path) -> Result<(), String> {
    Err("production-trusted-lean-path-is-not-implemented-on-this-platform".into())
}

fn find_lean(path: Option<&OsStr>) -> Option<PathBuf> {
    let path = path?;
    let name = if cfg!(windows) { "lean.exe" } else { "lean" };
    std::env::split_paths(path)
        .map(|directory| directory.join(name))
        .find(|candidate| candidate.is_file())
}

fn os_value_sha256(value: Option<&OsStr>) -> String {
    let Some(value) = value else {
        return "absent".into();
    };
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;

        value.as_bytes().to_vec()
    };
    #[cfg(windows)]
    let bytes = {
        use std::os::windows::ffi::OsStrExt;

        value
            .encode_wide()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    };
    #[cfg(not(any(unix, windows)))]
    let bytes = value.to_string_lossy().as_bytes().to_vec();
    crate::util::sha256_hex(&bytes)
}

struct TempSource {
    root: PathBuf,
}

impl TempSource {
    fn create_empty() -> Result<Self, String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("temporary-clock-error: {error}"))?
            .as_nanos();
        let nonce = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "sema-lean-{}-{nanos:032x}-{nonce:016x}",
            std::process::id()
        ));
        create_private_dir(&root).map_err(|error| format!("temporary-create-error: {error}"))?;
        Ok(Self { root })
    }

    fn create(source: &str) -> Result<Self, String> {
        let temp = Self::create_empty()?;
        let path = temp.root.join(MODULE_FILE);
        let write = open_private_file(&path).and_then(|mut file| {
            file.write_all(source.as_bytes())
                .and_then(|()| file.sync_all())
        });
        if let Err(error) = write {
            return Err(format!("temporary-write-error: {error}"));
        }
        Ok(temp)
    }

    fn root(&self) -> &Path {
        &self.root
    }
}

fn open_private_file(path: &Path) -> std::io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        options.mode(0o600);
    }
    options.open(path)
}

impl Drop for TempSource {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;

    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700).create(path)
}

#[cfg(not(unix))]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    fs::create_dir(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deadline() -> runner::LeanDeadline {
        runner::LeanDeadline::new(LEAN_LIMITS.timeout)
    }

    #[test]
    fn exact_version_is_fail_closed() {
        assert!(exact_version(
            "Lean (version 4.10.0, arm64-apple-darwin, commit abc, Release)"
        ));
        assert!(!exact_version(
            "Lean (version 4.11.0, arm64-apple-darwin, commit abc, Release)"
        ));
        assert!(!exact_version("4.10.0"));
        assert!(!exact_version(
            "Lean (version 4.10.0, arm64-apple-darwin)\nspoof"
        ));
        assert!(!exact_version("Lean (version 4.10.0,)"));
    }

    #[test]
    fn generic_evidence_cannot_attest_confinement() {
        let result = evidence("CheckedUntrusted", false, "test".into(), "0".repeat(64), 0);
        assert!(!result.execution_confined);
        assert!(!result.accepted);
        assert!(!runner::available());
    }

    #[test]
    fn development_discovery_never_claims_trusted_provenance() {
        let kernel = LeanKernelSelection::Development {
            path_env: std::env::var_os("PATH"),
        }
        .resolve(&deadline());
        assert!(!kernel.trusted);
        assert_ne!(
            kernel.provenance,
            "operator-pinned-root-owned-immutable-toolchain"
        );
    }

    #[test]
    fn kernel_revalidation_detects_replacement() {
        let source = TempSource::create("not a kernel").unwrap();
        let path = source.root().join("Main.lean");
        let (path, identity, sha256) = inspect_kernel(&path).unwrap();
        let kernel = LeanKernel {
            path: Some(path.clone()),
            root: None,
            sha256: Some(sha256),
            identity: Some(identity),
            toolchain_manifest: None,
            runnable: true,
            trusted: false,
            provenance: "test".into(),
        };
        assert!(kernel.revalidate().is_ok());
        let selection = LeanKernelSelection::Development { path_env: None };
        let resource = selection
            .execution_resource(&kernel, &"ab".repeat(32), 17)
            .unwrap();
        assert!(resource.contains("phase=execute"));
        assert!(resource.contains("kernel_sha256="));
        fs::write(&path, "replacement bytes").unwrap();
        assert_eq!(
            kernel.revalidate().unwrap_err(),
            "lean-kernel-changed-after-capture"
        );
    }

    #[test]
    fn digest_pin_syntax_is_exact() {
        assert!(valid_sha256(&"a5".repeat(32)));
        assert!(!valid_sha256(&"xz".repeat(32)));
        assert!(!valid_sha256(&"a5".repeat(31)));
    }

    #[test]
    fn orphaned_or_incomplete_toolchain_pins_fail_without_path_fallback() {
        let orphaned = LeanKernelSelection::InvalidPinned {
            expected_sha256: Some(OsString::from("a5".repeat(32))),
            expected_toolchain_sha256: None,
        };
        assert_eq!(orphaned.mode(), "pinned-invalid");
        assert_eq!(
            orphaned.resolve(&deadline()).provenance,
            "sema-lean-pin-without-binary"
        );
        let incomplete = LeanKernelSelection::Pinned {
            path: PathBuf::from("/definitely/missing/sema-lean"),
            expected_sha256: Some(OsString::from("a5".repeat(32))),
            expected_toolchain_sha256: None,
        };
        assert_eq!(
            incomplete.resolve(&deadline()).provenance,
            "missing-sema-lean-toolchain-sha256"
        );
    }

    #[cfg(unix)]
    fn test_toolchain_manifest(root: &Path) -> Result<ToolchainManifest, String> {
        use std::os::unix::fs::MetadataExt;

        let uid = fs::metadata(root).unwrap().uid();
        toolchain_manifest(root, uid, &deadline())
    }

    #[cfg(unix)]
    fn populate_manifest_fixture(root: &Path, reverse: bool) {
        fs::create_dir_all(root.join("lib/empty")).unwrap();
        let files = [
            ("bin/lean", b"lean kernel".as_slice()),
            ("lib/Init.olean", b"standard library".as_slice()),
        ];
        for (path, content) in if reverse {
            files.into_iter().rev().collect::<Vec<_>>()
        } else {
            files.into_iter().collect()
        } {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn toolchain_manifest_is_relocatable_canonical_and_content_complete() {
        use std::os::unix::fs::PermissionsExt;

        let left = TempSource::create("root marker").unwrap();
        let right = TempSource::create("root marker").unwrap();
        populate_manifest_fixture(left.root(), false);
        populate_manifest_fixture(right.root(), true);
        let baseline = test_toolchain_manifest(left.root()).unwrap();
        let relocated = test_toolchain_manifest(right.root()).unwrap();
        assert_eq!(baseline.sha256, relocated.sha256);
        assert_eq!(baseline.entries, relocated.entries);
        assert_eq!(baseline.files, relocated.files);
        assert_eq!(baseline.content_bytes, relocated.content_bytes);
        assert_eq!(baseline.path_bytes, relocated.path_bytes);

        let path = left.root().join("lib/Init.olean");
        fs::File::open(&path)
            .unwrap()
            .set_times(
                fs::FileTimes::new()
                    .set_modified(UNIX_EPOCH.checked_add(Duration::from_secs(1)).unwrap()),
            )
            .unwrap();
        let mtime_changed = test_toolchain_manifest(left.root()).unwrap();
        assert_eq!(baseline.sha256, mtime_changed.sha256);

        fs::write(&path, "changed contents!").unwrap();
        let changed = test_toolchain_manifest(left.root()).unwrap();
        assert_ne!(baseline.sha256, changed.sha256);

        fs::create_dir(left.root().join("new-empty-directory")).unwrap();
        let with_empty_directory = test_toolchain_manifest(left.root()).unwrap();
        assert_ne!(changed.sha256, with_empty_directory.sha256);

        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o640);
        fs::set_permissions(&path, permissions).unwrap();
        let mode_changed = test_toolchain_manifest(left.root()).unwrap();
        assert_ne!(with_empty_directory.sha256, mode_changed.sha256);

        let renamed_path = left.root().join("lib/InitRenamed.olean");
        fs::rename(&path, &renamed_path).unwrap();
        let renamed = test_toolchain_manifest(left.root()).unwrap();
        assert_ne!(mode_changed.sha256, renamed.sha256);

        let added_path = left.root().join("lib/Added.olean");
        fs::write(&added_path, "added").unwrap();
        let added = test_toolchain_manifest(left.root()).unwrap();
        assert_ne!(renamed.sha256, added.sha256);
        fs::remove_file(added_path).unwrap();
        let deleted = test_toolchain_manifest(left.root()).unwrap();
        assert_eq!(renamed.sha256, deleted.sha256);

        let changed_kind = left.root().join("lib/empty");
        fs::remove_dir(&changed_kind).unwrap();
        fs::write(&changed_kind, []).unwrap();
        assert_ne!(
            deleted.sha256,
            test_toolchain_manifest(left.root()).unwrap().sha256
        );
    }

    #[cfg(unix)]
    #[test]
    fn toolchain_manifest_framing_distinguishes_path_and_content_boundaries() {
        let left = TempSource::create("root marker").unwrap();
        let right = TempSource::create("root marker").unwrap();
        fs::write(left.root().join("a"), "bc").unwrap();
        fs::write(right.root().join("ab"), "c").unwrap();
        assert_ne!(
            test_toolchain_manifest(left.root()).unwrap().sha256,
            test_toolchain_manifest(right.root()).unwrap().sha256
        );
    }

    #[cfg(unix)]
    #[test]
    fn toolchain_manifest_rejects_aliases_unsafe_modes_depth_and_size() {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let symlinked = TempSource::create("root marker").unwrap();
        std::os::unix::fs::symlink("Main.lean", symlinked.root().join("alias")).unwrap();
        assert_eq!(
            test_toolchain_manifest(symlinked.root()).unwrap_err(),
            "lean-toolchain-contains-symlink"
        );

        let hardlinked = TempSource::create("root marker").unwrap();
        fs::hard_link(
            hardlinked.root().join(MODULE_FILE),
            hardlinked.root().join("alias"),
        )
        .unwrap();
        assert_eq!(
            test_toolchain_manifest(hardlinked.root()).unwrap_err(),
            "lean-toolchain-file-has-multiple-hardlinks"
        );

        let writable = TempSource::create("root marker").unwrap();
        let path = writable.root().join(MODULE_FILE);
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o666);
        fs::set_permissions(&path, permissions).unwrap();
        assert_eq!(
            test_toolchain_manifest(writable.root()).unwrap_err(),
            "lean-toolchain-entry-is-group-or-world-writable"
        );

        assert_eq!(
            validate_toolchain_mode(0o4700).unwrap_err(),
            "lean-toolchain-entry-has-setid-bit"
        );

        let special = TempSource {
            root: PathBuf::from("/tmp").join(format!(
                "sema-ltm-{}-{}",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            )),
        };
        create_private_dir(special.root()).unwrap();
        fs::write(special.root().join(MODULE_FILE), "root marker").unwrap();
        let socket_path = special.root().join("socket");
        let socket = std::os::unix::net::UnixListener::bind(&socket_path).unwrap();
        let mut permissions = fs::metadata(&socket_path).unwrap().permissions();
        permissions.set_mode(0o600);
        fs::set_permissions(&socket_path, permissions).unwrap();
        assert_eq!(
            test_toolchain_manifest(special.root()).unwrap_err(),
            "lean-toolchain-contains-unsupported-file-type"
        );
        drop(socket);

        let oversized = TempSource::create("root marker").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(oversized.root().join(MODULE_FILE))
            .unwrap()
            .set_len(MAX_TOOLCHAIN_FILE_BYTES + 1)
            .unwrap();
        assert_eq!(
            test_toolchain_manifest(oversized.root()).unwrap_err(),
            "lean-toolchain-file-size-limit-exceeded"
        );

        let deep = TempSource::create("root marker").unwrap();
        let mut current = deep.root().to_path_buf();
        for index in 0..=MAX_TOOLCHAIN_DEPTH {
            current.push(format!("d{index}"));
            fs::create_dir(&current).unwrap();
        }
        assert_eq!(
            test_toolchain_manifest(deep.root()).unwrap_err(),
            "lean-toolchain-depth-limit-exceeded"
        );

        assert_eq!(
            utf8_toolchain_name(OsStr::from_bytes(&[0xff, 0xfe])).unwrap_err(),
            "lean-toolchain-path-is-not-utf8"
        );

        let expired = TempSource::create("root marker").unwrap();
        let uid = fs::metadata(expired.root()).unwrap().uid();
        assert_eq!(
            toolchain_manifest(
                expired.root(),
                uid,
                &runner::LeanDeadline::new(Duration::ZERO),
            )
            .unwrap_err(),
            "lean-toolchain-manifest-deadline-exceeded"
        );
    }

    #[test]
    fn discovery_resource_is_io_free_exact_and_source_redacted() {
        let path = PathBuf::from("/definitely/missing/sema-lean");
        let expected = "a5".repeat(32);
        let expected_toolchain = "b6".repeat(32);
        let selection = LeanKernelSelection::Pinned {
            path: path.clone(),
            expected_sha256: Some(OsString::from(&expected)),
            expected_toolchain_sha256: Some(OsString::from(&expected_toolchain)),
        };
        let source = "theorem private_payload_name : True := True.intro";
        let digest = crate::util::sha256_hex(source.as_bytes());
        let resource = selection.discovery_resource(&digest, source.len());
        assert!(resource.contains("lean:v2:phase=discover:mode=pinned"));
        assert!(resource.contains(&format!("source_sha256={digest}")));
        assert!(resource.contains(&format!("source_bytes={}", source.len())));
        assert!(resource.contains("fragment_policy=sema.lean-fragment%2Fv3"));
        assert!(resource.contains("requested_path=%2Fdefinitely%2Fmissing%2Fsema-lean"));
        assert!(resource.contains(&format!("requested_sha256={expected}")));
        assert!(resource.contains(&format!("requested_toolchain_sha256={expected_toolchain}")));
        assert!(resource.contains("toolchain_manifest_schema=sema.lean-toolchain-manifest%2Fv1"));
        assert!(!resource.contains("private_payload_name"));
        assert!(
            !path.exists(),
            "resource construction must not touch the path"
        );
        let resolved = selection.resolve(&deadline());
        assert!(
            resolved
                .provenance
                .starts_with("lean-kernel-canonicalize-failed:"),
            "{}",
            resolved.provenance
        );
    }

    #[test]
    fn development_selection_resolves_only_its_captured_path() {
        let selected = TempSource::create("selected root").unwrap();
        let ignored = TempSource::create("ignored root").unwrap();
        fs::write(selected.root().join("lean"), "selected lean").unwrap();
        fs::write(ignored.root().join("lean"), "ignored lean").unwrap();
        let selection = LeanKernelSelection::Development {
            path_env: Some(selected.root().as_os_str().to_owned()),
        };
        let kernel = selection.resolve(&deadline());
        let selected_path = fs::canonicalize(selected.root().join("lean")).unwrap();
        assert_eq!(kernel.path.as_deref(), Some(selected_path.as_path()));
        assert!(kernel.sha256.is_some());
        assert!(!kernel.trusted);
    }

    #[test]
    fn temporary_source_is_private_and_removed() {
        let root = {
            let source = TempSource::create("theorem ok : True := True.intro").unwrap();
            assert_eq!(
                fs::read_to_string(source.root().join("Main.lean")).unwrap(),
                "theorem ok : True := True.intro"
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;

                let mode = fs::metadata(source.root().join("Main.lean"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777;
                assert_eq!(mode, 0o600);
            }
            source.root().to_path_buf()
        };
        assert!(!root.exists());
    }

    #[test]
    fn verified_fragment_scan_ignores_comments_and_strings_but_rejects_commands() {
        assert!(
            verified_fragment("theorem axiom_name : \"axiom\" = \"axiom\" := by rfl -- sorry")
                .is_ok()
        );
        assert!(verified_fragment(
            "theorem example_text : \"example\" = \"example\" := by rfl -- example"
        )
        .is_ok());
        assert!(verified_fragment(
            "/- axiom false_proof : False -/\ntheorem t : True := True.intro"
        )
        .is_ok());
        for source in [
            "axiom false_proof : False",
            "example : True := True.intro",
            "theorem seed : True := True.intro example : True := True.intro",
            "theorem false_proof : False := by sorry",
            "theorem t : True := by run_tac pure ()",
            "example : 1 + 1 = 2 := by native_decide",
            "example : 1 + 1 = 2 := by decide +native",
            "example : True := Lean.ofReduceBool true rfl",
            "example : True := Lean.trustCompiler _",
            "theorem t : True := True.intro\n  notation \"truthy\" => True\nexample : truthy := True.intro",
            "theorem t : r\"\\\\\" = r\"\\\\\" := rfl\naxiom evil : False\n-- \"",
            "example : s!\"{1}\" = \"1\" := rfl",
            "example : \"\"\"x\"\"\" = \"x\" := rfl",
            "example : \"unterminated := rfl",
            "theorem t : True := True.intro -- harmless\raxiom evil : False\r-- end",
            "theorem t : True := True.intro -- harmless\r  notation \"truthy\" => True\rexample : truthy := True.intro",
        ] {
            assert!(verified_fragment(source).is_err(), "{source}");
        }
    }

    #[test]
    fn pinned_capture_failure_never_falls_back_to_path_discovery() {
        let temp = TempSource::create("not a kernel").unwrap();
        let path = fs::canonicalize(temp.root().join(MODULE_FILE)).unwrap();

        let mismatch = LeanKernel::capture_pinned_core(
            path.clone(),
            &"a5".repeat(32),
            &"b6".repeat(32),
            &deadline(),
        );
        assert_eq!(mismatch.provenance, "pinned-lean-sha256-mismatch");
        assert!(mismatch.path.is_none(), "no executable may be retained");
        assert!(!mismatch.runnable && !mismatch.trusted);

        let invalid =
            LeanKernel::capture_pinned_core(path, "not-a-digest", &"b6".repeat(32), &deadline());
        assert_eq!(invalid.provenance, "invalid-sema-lean-sha256");
        assert!(invalid.path.is_none());
        assert!(!invalid.runnable && !invalid.trusted);
    }

    #[cfg(unix)]
    #[test]
    fn pinned_capture_rejects_symlinked_executable() {
        let temp = TempSource::create("kernel bytes").unwrap();
        let target = temp.root().join(MODULE_FILE);
        let link = temp.root().join("lean-link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let digest = crate::util::sha256_hex(b"kernel bytes");
        let kernel = LeanKernel::capture_pinned_core(link, &digest, &"b6".repeat(32), &deadline());
        assert_eq!(
            kernel.provenance,
            "pinned-lean-path-must-be-canonical-and-symlink-free"
        );
        assert!(kernel.path.is_none() && !kernel.runnable && !kernel.trusted);
    }

    #[cfg(unix)]
    #[test]
    fn pinned_capture_requires_root_owned_toolchain() {
        use std::os::unix::fs::MetadataExt;

        let temp = TempSource::create("probe").unwrap();
        if fs::metadata(temp.root()).unwrap().uid() == 0 {
            eprintln!("skipping pinned_capture_requires_root_owned_toolchain: running as root");
            return;
        }
        let base = temp.root().join("toolchain");
        fs::create_dir_all(base.join("bin")).unwrap();
        fs::write(base.join("bin/lean"), "fake lean").unwrap();
        let path = fs::canonicalize(base.join("bin/lean")).unwrap();
        let digest = crate::util::sha256_hex(b"fake lean");
        let kernel = LeanKernel::capture_pinned_core(path, &digest, &"b6".repeat(32), &deadline());
        assert!(
            !kernel.trusted,
            "user-owned toolchains must never be trusted"
        );
        assert!(!kernel.runnable);
        assert!(
            kernel.provenance.contains("not-root-owned"),
            "{}",
            kernel.provenance
        );
    }

    #[test]
    fn child_bound_failures_map_to_typed_reasons() {
        use crate::pybridge::process_limits::OutputStream;

        assert_eq!(child_reason(ChildErrorKind::Timeout), "lean-timeout");
        assert_eq!(
            child_reason(ChildErrorKind::OutputTooLarge(OutputStream::Stdout)),
            "lean-stdout-too-large"
        );
        assert_eq!(
            child_reason(ChildErrorKind::OutputTooLarge(OutputStream::Stderr)),
            "lean-stderr-too-large"
        );
        assert_eq!(child_reason(ChildErrorKind::Spawn), "lean-spawn-failed");
        assert_eq!(child_reason(ChildErrorKind::Io), "lean-io-error");
        assert_eq!(
            child_reason(ChildErrorKind::Protocol),
            "lean-protocol-error"
        );
    }

    #[test]
    fn kernel_attachment_never_promotes_provenance_from_a_status_string() {
        let temp = TempSource::create("pinned kernel bytes").unwrap();
        let path = fs::canonicalize(temp.root().join(MODULE_FILE)).unwrap();
        let (path, identity, sha256) = inspect_kernel(&path).unwrap();
        let manifest = ToolchainManifest {
            root: temp.root().to_path_buf(),
            sha256: "ef".repeat(32),
            kernel_sha256: Some(sha256.clone()),
            entries: 7,
            files: 4,
            content_bytes: 4096,
            path_bytes: 83,
        };
        let trusted = LeanKernel {
            path: Some(path.clone()),
            root: Some(temp.root().to_path_buf()),
            sha256: Some(sha256.clone()),
            identity: Some(identity.clone()),
            toolchain_manifest: Some(manifest.clone()),
            runnable: true,
            trusted: true,
            provenance: "operator-pinned-root-owned-immutable-toolchain".into(),
        };
        let untrusted = LeanKernel {
            path: Some(path),
            root: None,
            sha256: Some(sha256),
            identity: Some(identity),
            toolchain_manifest: None,
            runnable: true,
            trusted: false,
            provenance: "development-path-executable-not-production-trusted".into(),
        };
        for (kernel, status) in [
            (&trusted, "AuthenticatedConfined"),
            (&trusted, "Verified"),
            (&trusted, "CheckedUntrusted"),
            (&trusted, "Unknown"),
            (&untrusted, "AuthenticatedConfined"),
            (&untrusted, "CheckedUntrusted"),
        ] {
            let mut result = evidence(status, false, "test".into(), "0".repeat(64), 0);
            kernel.attach(&mut result);
            assert!(
                !result.provenance_verified,
                "{status} trusted={}",
                kernel.trusted
            );
            assert!(!result.accepted);
            if kernel.trusted {
                assert_eq!(
                    result.toolchain_manifest_schema.as_deref(),
                    Some(TOOLCHAIN_MANIFEST_SCHEMA)
                );
                assert_eq!(
                    result.toolchain_manifest_sha256.as_deref(),
                    Some(manifest.sha256.as_str())
                );
                assert_eq!(result.toolchain_entries, Some(manifest.entries));
                assert_eq!(result.toolchain_files, Some(manifest.files));
                assert_eq!(result.toolchain_content_bytes, Some(manifest.content_bytes));
                assert_eq!(result.toolchain_path_bytes, Some(manifest.path_bytes));
            } else {
                assert!(result.toolchain_manifest_sha256.is_none());
            }
        }
    }
}
