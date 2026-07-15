//! Unqualified confined-runner prototype for the pinned Lean toolchain.
//!
//! This module builds and replays candidate confinement evidence for the
//! digest-pinned Lean 4.10.0 toolchain using macOS Seatbelt via
//! [`crate::sandbox::confined_wrap`] with the network denied, filesystem
//! writes confined to a private `0700` working directory, the toolchain root
//! write-denied, a cleared environment, and the same bounded wall-clock/output
//! limits as the development path. Source bytes are written exactly once into
//! a bounded stdin pipe and Lean opens `/dev/fd/0`; no source pathname exists
//! for another same-UID process to swap. A clean exit remains
//! `CheckedUntrusted` because the replayable record proves invocation/
//! provenance facts, not an independently checked Lean proof artifact. The
//! prototype is deliberately unavailable because its current allow-by-default
//! read/process/IPC policy is not a production isolation boundary.
//!
//! Everything else fails closed: a missing launcher, a non-macOS platform, a
//! missing digest pin, transport drift, version drift, or a rejected
//! certificate degrade to typed `Unavailable`/`Error` evidence — never to PATH
//! discovery or unconfined execution. `Verified` remains reserved: the
//! residual trust assumptions (Lean's own kernel soundness and binary
//! authenticity, Seatbelt/OS trust without privilege separation, unsigned
//! certificates) are documented in
//! `docs/SCIENTIFIC-COMPUTING.md` and keep `lean.is_verified` false.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[cfg(test)]
use super::MODULE_FILE;
use super::{
    child_failure, evidence, exact_version, set_version_evidence, verified_fragment, CheckEvidence,
    LeanKernel, TempSource, ToolchainManifest, EXPECTED_VERSION, LEAN_LIMITS, MAX_SOURCE_BYTES,
    TOOLCHAIN_MANIFEST_SCHEMA,
};
use crate::pybridge::process_limits::{
    run_bounded, run_bounded_sandboxed, BoundedOutput, ChildError, ChildErrorKind, CommandLimits,
};
use crate::sandbox;

/// Versioned identity of the certificate wire format; replay rejects any
/// other value, so shape changes MUST bump this string.
const CERTIFICATE_SCHEMA: &str = "sema.lean-certificate/v3";
/// Versioned identity of the enforced source policy: the
/// [`verified_fragment`] scan (named-theorem-only, no axiom/sorry/import/
/// metaprogram/native-evaluation escape) with an EMPTY import allowlist —
/// every explicit `import`, known or unknown, fails closed.
pub(super) const FRAGMENT_POLICY_ID: &str = "sema.lean-fragment/v3";
pub(super) const CONFINED_MODULE_FILE: &str = "/dev/fd/0";
const SOURCE_TRANSPORT: &str = "bounded-stdin-pipe";
/// Upper bound on accepted certificate text during replay verification.
const MAX_CERTIFICATE_BYTES: usize = 64 * 1024;
/// Exact field set of a v3 certificate; replay fails closed on any
/// missing or unknown key instead of ignoring what it does not understand.
const CERTIFICATE_FIELDS: [&str; 39] = [
    "axioms_allowed",
    "check_exit_code",
    "expected_version",
    "import_allowlist",
    "kernel_path",
    "kernel_sha256",
    "launcher_path",
    "launcher_sha256",
    "module_file",
    "module_sha256",
    "network_policy",
    "platform",
    "policy_id",
    "profile",
    "profile_id",
    "profile_sha256",
    "schema",
    "source_bytes",
    "source_limit_bytes",
    "source_sha256",
    "source_transport",
    "stderr",
    "stderr_limit_bytes",
    "stdout",
    "stdout_limit_bytes",
    "toolchain_content_bytes",
    "toolchain_entries",
    "toolchain_files",
    "toolchain_manifest_bound",
    "toolchain_manifest_schema",
    "toolchain_manifest_sha256",
    "toolchain_path_bytes",
    "toolchain_root",
    "toolchain_write_policy",
    "version_exit_code",
    "version_output",
    "wall_time_limit_ms",
    "workdir",
    "workdir_write_policy",
];

/// The validated production confinement launcher: exact path plus the digest
/// recorded into certificates so replay can compare launcher identity.
#[derive(Debug)]
pub(super) struct ConfinedLauncher {
    path: PathBuf,
    sha256: String,
}

impl ConfinedLauncher {
    /// Locate and validate the platform launcher. A typed `Err` means the
    /// confined runner is unavailable on this host and callers MUST fail
    /// closed; there is no PATH discovery and no substitute launcher.
    pub(super) fn locate() -> Result<Self, String> {
        locate_launcher()
    }
}

/// Whether the prototype may execute from the public adapter.
pub(super) fn available() -> bool {
    // The current Seatbelt profile is allow-by-default for reads, process, and
    // IPC and has no memory/process/file quotas. Launcher presence alone is
    // not confinement evidence, so the prototype must remain unreachable.
    false
}

/// One wall-clock budget shared by source preparation, version probing,
/// checking, evidence construction, and replay. A command receives only the
/// time still available; completing the version probe never resets the clock.
pub(super) struct LeanDeadline {
    end: Instant,
}

impl LeanDeadline {
    pub(super) fn new(timeout: Duration) -> Self {
        let now = Instant::now();
        Self {
            end: now.checked_add(timeout).unwrap_or(now),
        }
    }

    pub(super) fn expired(&self) -> bool {
        Instant::now() >= self.end
    }

    fn remaining(&self) -> Option<Duration> {
        let remaining = self.end.saturating_duration_since(Instant::now());
        (!remaining.is_zero()).then_some(remaining)
    }
}

#[derive(Debug)]
pub(super) enum LeanRunError {
    Deadline,
    Child(ChildError),
}

fn run_sandboxed_command(
    command: &mut Command,
    label: &str,
    deadline: &LeanDeadline,
    scratch: Option<&Path>,
) -> Result<BoundedOutput, LeanRunError> {
    let timeout = deadline.remaining().ok_or(LeanRunError::Deadline)?;
    let limits = CommandLimits {
        stdout_bytes: LEAN_LIMITS.stdout_bytes,
        stderr_bytes: LEAN_LIMITS.stderr_bytes,
        timeout,
    };
    match scratch {
        Some(scratch) => run_bounded_sandboxed(command, label, limits, None, Some(scratch)),
        None => run_bounded(command, label, limits),
    }
    .map_err(LeanRunError::Child)
}

fn run_sandboxed_command_with_input(
    command: &mut Command,
    label: &str,
    input: Vec<u8>,
    deadline: &LeanDeadline,
    scratch: &Path,
) -> Result<BoundedOutput, LeanRunError> {
    let timeout = deadline.remaining().ok_or(LeanRunError::Deadline)?;
    run_bounded_sandboxed(
        command,
        label,
        CommandLimits {
            stdout_bytes: LEAN_LIMITS.stdout_bytes,
            stderr_bytes: LEAN_LIMITS.stderr_bytes,
            timeout,
        },
        Some(input),
        Some(scratch),
    )
    .map_err(LeanRunError::Child)
}

fn deadline_failure(digest: &str, source_bytes: usize) -> CheckEvidence {
    evidence(
        "Error",
        false,
        "lean-total-deadline-exceeded".into(),
        digest.to_string(),
        source_bytes,
    )
}

/// Run the development-only pair under one deadline. Even a digest-stable
/// executable that self-reports the expected version and exits successfully
/// produces only `CheckedUntrusted`: no independent proof artifact is replayed.
pub(super) fn untrusted_check(
    kernel: &LeanKernel,
    digest: &str,
    source_bytes: usize,
    mut version_command: Command,
    version_scratch: Option<&Path>,
    mut check_command: Command,
    check_scratch: Option<&Path>,
    deadline: &LeanDeadline,
) -> CheckEvidence {
    let version_output = match run_sandboxed_command(
        &mut version_command,
        "lean --version",
        deadline,
        version_scratch,
    ) {
        Ok(output) => output,
        Err(LeanRunError::Deadline) => return deadline_failure(digest, source_bytes),
        Err(LeanRunError::Child(error)) => {
            return child_failure(error, digest.to_string(), source_bytes, true)
        }
    };
    let version_code = version_output.status.code().unwrap_or(-1);
    let version = String::from_utf8_lossy(&version_output.stdout)
        .trim()
        .to_string();
    let version_stderr = String::from_utf8_lossy(&version_output.stderr).to_string();
    if !version_output.status.success() {
        let mut result = evidence(
            "Unavailable",
            false,
            "lean-version-command-failed".into(),
            digest.to_string(),
            source_bytes,
        );
        set_version_evidence(&mut result, version, version_code, version_stderr);
        return result;
    }
    if !exact_version(&version) {
        let mut result = evidence(
            "Unavailable",
            false,
            "lean-version-mismatch".into(),
            digest.to_string(),
            source_bytes,
        );
        set_version_evidence(&mut result, version, version_code, version_stderr);
        return result;
    }
    if !version_stderr.is_empty() {
        let mut result = evidence(
            "Unavailable",
            false,
            "lean-version-produced-diagnostics".into(),
            digest.to_string(),
            source_bytes,
        );
        set_version_evidence(&mut result, version, version_code, version_stderr);
        return result;
    }
    if deadline.expired() {
        let mut result = deadline_failure(digest, source_bytes);
        set_version_evidence(&mut result, version, version_code, version_stderr);
        return result;
    }
    if let Err(reason) = kernel.revalidate() {
        let mut result = evidence(
            "Error",
            false,
            format!("lean-provenance-changed-after-version: {reason}"),
            digest.to_string(),
            source_bytes,
        );
        set_version_evidence(&mut result, version, version_code, version_stderr);
        return result;
    }
    let checked = match run_sandboxed_command(
        &mut check_command,
        "lean kernel check",
        deadline,
        check_scratch,
    ) {
        Ok(output) => output,
        Err(LeanRunError::Deadline) => {
            let mut result = deadline_failure(digest, source_bytes);
            set_version_evidence(&mut result, version, version_code, version_stderr);
            return result;
        }
        Err(LeanRunError::Child(error)) => {
            let mut result = child_failure(error, digest.to_string(), source_bytes, false);
            set_version_evidence(&mut result, version, version_code, version_stderr);
            return result;
        }
    };
    let check_code = checked.status.code().unwrap_or(-1);
    if deadline.expired() {
        let mut result = deadline_failure(digest, source_bytes);
        result.version = Some(version);
        result.version_exit_code = Some(version_code);
        result.check_exit_code = Some(check_code);
        return result;
    }
    if let Err(reason) = kernel.revalidate() {
        let mut result = evidence(
            "Error",
            false,
            format!("lean-provenance-changed-after-check: {reason}"),
            digest.to_string(),
            source_bytes,
        );
        result.version = Some(version);
        result.version_exit_code = Some(version_code);
        result.check_exit_code = Some(check_code);
        result.stdout = String::from_utf8_lossy(&checked.stdout).to_string();
        result.stderr = String::from_utf8_lossy(&checked.stderr).to_string();
        return result;
    }
    let diagnostics_empty = checked.stdout.is_empty() && checked.stderr.is_empty();
    let process_clean = checked.status.success() && diagnostics_empty;
    let mut result = evidence(
        if process_clean {
            "CheckedUntrusted"
        } else {
            "Unknown"
        },
        false,
        if process_clean {
            "lean-process-clean-with-untrusted-input-and-provenance"
        } else if checked.status.success() {
            "lean-produced-diagnostics"
        } else {
            "lean-rejected-source"
        }
        .into(),
        digest.to_string(),
        source_bytes,
    );
    result.version = Some(version);
    result.version_exit_code = Some(version_code);
    result.check_exit_code = Some(check_code);
    result.process_exit_clean = process_clean;
    result.stdout = String::from_utf8_lossy(&checked.stdout).to_string();
    result.stderr = String::from_utf8_lossy(&checked.stderr).to_string();
    result
}

#[cfg(target_os = "macos")]
fn locate_launcher() -> Result<ConfinedLauncher, String> {
    locate_launcher_at(Path::new(sandbox::CONFINED_LAUNCHER))
}

#[cfg(not(target_os = "macos"))]
fn locate_launcher() -> Result<ConfinedLauncher, String> {
    Err("confined-lean-runner-unavailable-on-this-platform".into())
}

/// Validate a launcher candidate with the same discipline as the pinned
/// kernel path: present, absolute, canonical, symlink-free, root-owned,
/// non-writable, executable — then digest it so certificates can attest
/// exactly which launcher confined the run.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn locate_launcher_at(path: &Path) -> Result<ConfinedLauncher, String> {
    if !path.is_file() {
        return Err("confined-launcher-absent".into());
    }
    super::trusted_path(path).map_err(|reason| format!("confined-launcher-untrusted: {reason}"))?;
    let (canonical, identity) = super::kernel_identity(path)
        .map_err(|reason| format!("confined-launcher-invalid: {reason}"))?;
    if canonical != path {
        return Err("confined-launcher-path-must-be-canonical-and-symlink-free".into());
    }
    let sha256 = super::hash_kernel(&canonical, identity.len)
        .map_err(|reason| format!("confined-launcher-hash-failed: {reason}"))?;
    Ok(ConfinedLauncher {
        path: canonical,
        sha256,
    })
}

/// Confinement identity of commands that actually launched, for journaling.
pub(super) struct Attestation {
    pub launcher_path: String,
    pub profile_sha256: String,
}

/// Outcome of one confined check: fully-populated evidence plus, when a child
/// was actually launched under the profile, the confinement attestation.
pub(super) struct ConfinedRun {
    pub evidence: CheckEvidence,
    pub attestation: Option<Attestation>,
}

/// One confined pinned-kernel acceptance, replayable without re-trusting the
/// producer. [`Certificate::to_json`] emits the exact [`CERTIFICATE_FIELDS`]
/// set in alphabetical order; every derivable claim (digests, policy, profile,
/// bounds, clean exits) is re-derived by [`replay_verify`], and the identity
/// claims (kernel/launcher digests) are compared against the live capture.
pub(super) struct Certificate {
    pub check_exit_code: i32,
    pub kernel_path: String,
    pub kernel_sha256: String,
    pub launcher_path: String,
    pub launcher_sha256: String,
    pub module_sha256: String,
    pub profile: String,
    pub source_bytes: usize,
    pub source_sha256: String,
    pub stderr: String,
    pub stdout: String,
    pub toolchain_manifest: Option<ToolchainManifest>,
    pub toolchain_root: String,
    pub version_exit_code: i32,
    pub version_output: String,
    pub workdir: String,
}

impl Certificate {
    pub(super) fn to_json(&self) -> String {
        let mut writer = JsonWriter::new(2048 + self.profile.len() + self.version_output.len());
        writer.bool_field("axioms_allowed", false);
        writer.int_field("check_exit_code", i64::from(self.check_exit_code));
        writer.str_field("expected_version", EXPECTED_VERSION);
        writer.raw_field("import_allowlist", "[]");
        writer.str_field("kernel_path", &self.kernel_path);
        writer.str_field("kernel_sha256", &self.kernel_sha256);
        writer.str_field("launcher_path", &self.launcher_path);
        writer.str_field("launcher_sha256", &self.launcher_sha256);
        writer.str_field("module_file", CONFINED_MODULE_FILE);
        writer.str_field("module_sha256", &self.module_sha256);
        writer.str_field("network_policy", "deny-all");
        writer.str_field("platform", "macos-seatbelt");
        writer.str_field("policy_id", FRAGMENT_POLICY_ID);
        writer.str_field("profile", &self.profile);
        writer.str_field("profile_id", sandbox::CONFINED_PROFILE_ID);
        writer.str_field(
            "profile_sha256",
            &crate::util::sha256_hex(self.profile.as_bytes()),
        );
        writer.str_field("schema", CERTIFICATE_SCHEMA);
        writer.int_field("source_bytes", self.source_bytes as i64);
        writer.int_field("source_limit_bytes", MAX_SOURCE_BYTES as i64);
        writer.str_field("source_sha256", &self.source_sha256);
        writer.str_field("source_transport", SOURCE_TRANSPORT);
        writer.str_field("stderr", &self.stderr);
        writer.int_field("stderr_limit_bytes", LEAN_LIMITS.stderr_bytes as i64);
        writer.str_field("stdout", &self.stdout);
        writer.int_field("stdout_limit_bytes", LEAN_LIMITS.stdout_bytes as i64);
        let manifest = self.toolchain_manifest.as_ref();
        writer.int_field(
            "toolchain_content_bytes",
            manifest.map_or(0, |value| value.content_bytes as i64),
        );
        writer.int_field(
            "toolchain_entries",
            manifest.map_or(0, |value| value.entries as i64),
        );
        writer.int_field(
            "toolchain_files",
            manifest.map_or(0, |value| value.files as i64),
        );
        writer.bool_field("toolchain_manifest_bound", manifest.is_some());
        writer.str_field(
            "toolchain_manifest_schema",
            manifest.map_or("", |_| TOOLCHAIN_MANIFEST_SCHEMA),
        );
        writer.str_field(
            "toolchain_manifest_sha256",
            manifest.map_or("", |value| value.sha256.as_str()),
        );
        writer.int_field(
            "toolchain_path_bytes",
            manifest.map_or(0, |value| value.path_bytes as i64),
        );
        writer.str_field("toolchain_root", &self.toolchain_root);
        writer.str_field("toolchain_write_policy", "read-only");
        writer.int_field("version_exit_code", i64::from(self.version_exit_code));
        writer.str_field("version_output", &self.version_output);
        writer.int_field("wall_time_limit_ms", LEAN_LIMITS.timeout.as_millis() as i64);
        writer.str_field("workdir", &self.workdir);
        writer.str_field("workdir_write_policy", "workdir-only");
        writer.finish()
    }
}

/// Minimal deterministic JSON object writer: fixed caller-chosen key order,
/// canonical string escaping via [`crate::json::escape_into`], no floats.
struct JsonWriter {
    out: String,
    first: bool,
}

impl JsonWriter {
    fn new(capacity: usize) -> Self {
        let mut out = String::with_capacity(capacity);
        out.push('{');
        Self { out, first: true }
    }

    fn key(&mut self, key: &str) {
        if self.first {
            self.first = false;
        } else {
            self.out.push(',');
        }
        self.out.push('"');
        self.out.push_str(key);
        self.out.push_str("\":");
    }

    fn str_field(&mut self, key: &str, value: &str) {
        self.key(key);
        self.out.push('"');
        crate::json::escape_into(&mut self.out, value);
        self.out.push('"');
    }

    fn int_field(&mut self, key: &str, value: i64) {
        self.key(key);
        self.out.push_str(&value.to_string());
    }

    fn bool_field(&mut self, key: &str, value: bool) {
        self.key(key);
        self.out.push_str(if value { "true" } else { "false" });
    }

    fn raw_field(&mut self, key: &str, raw: &str) {
        self.key(key);
        self.out.push_str(raw);
    }

    fn finish(mut self) -> String {
        self.out.push('}');
        self.out
    }
}

/// Re-verify a certificate without re-trusting its producer. The text is
/// parsed with the bounded JSON parser, the field set must match exactly, and
/// then every re-derivable claim is re-derived: source and module digests from
/// the actual source bytes, the fragment policy by re-running the scan, the
/// confinement profile by re-rendering it from its recorded inputs and
/// comparing byte-for-byte, exit/output cleanliness, and the compiled-in
/// bounds. Identity claims (pinned kernel digest, launcher digest) are
/// compared against the LIVE capture handed in by the consumer, not against
/// anything the certificate says about itself. Any mismatch is a typed
/// rejection; nothing is repaired or defaulted.
pub(super) fn replay_verify(
    certificate: &str,
    source: &str,
    kernel_path: &str,
    kernel_sha256: &str,
    toolchain_root: &str,
    toolchain_manifest: Option<&ToolchainManifest>,
    launcher: &ConfinedLauncher,
) -> Result<(), String> {
    if certificate.len() > MAX_CERTIFICATE_BYTES {
        return Err("certificate-too-large".into());
    }
    let fields = crate::json::parse_object_with_limits(certificate, crate::json::DEFAULT_LIMITS)
        .map_err(|error| format!("certificate-not-valid-json: {error}"))?;
    if fields.len() != CERTIFICATE_FIELDS.len()
        || !CERTIFICATE_FIELDS
            .iter()
            .all(|field| fields.contains_key(*field))
    {
        return Err("certificate-field-set-mismatch".into());
    }
    let text = |key: &str| -> Result<&str, String> {
        match fields.get(key) {
            Some(crate::value::Value::Str(value)) => Ok(value.as_str()),
            _ => Err(format!("certificate-field-not-a-string: {key}")),
        }
    };
    let integer = |key: &str| -> Result<i64, String> {
        match fields.get(key) {
            Some(crate::value::Value::Int(value)) => Ok(*value),
            _ => Err(format!("certificate-field-not-an-integer: {key}")),
        }
    };
    let boolean = |key: &str| -> Result<bool, String> {
        match fields.get(key) {
            Some(crate::value::Value::Bool(value)) => Ok(*value),
            _ => Err(format!("certificate-field-not-a-boolean: {key}")),
        }
    };
    if text("schema")? != CERTIFICATE_SCHEMA {
        return Err("certificate-schema-mismatch".into());
    }
    match fields.get("axioms_allowed") {
        Some(crate::value::Value::Bool(false)) => {}
        _ => return Err("certificate-axiom-policy-invalid".into()),
    }
    match fields.get("import_allowlist") {
        Some(crate::value::Value::List(items)) if items.borrow().is_empty() => {}
        _ => return Err("certificate-import-policy-invalid".into()),
    }
    if text("policy_id")? != FRAGMENT_POLICY_ID {
        return Err("certificate-policy-id-mismatch".into());
    }
    if let Err(reason) = verified_fragment(source) {
        return Err(format!("certificate-source-outside-fragment: {reason}"));
    }
    if integer("source_bytes")? != source.len() as i64 || source.len() > MAX_SOURCE_BYTES {
        return Err("certificate-source-bounds-mismatch".into());
    }
    if integer("source_limit_bytes")? != MAX_SOURCE_BYTES as i64
        || integer("stdout_limit_bytes")? != LEAN_LIMITS.stdout_bytes as i64
        || integer("stderr_limit_bytes")? != LEAN_LIMITS.stderr_bytes as i64
        || integer("wall_time_limit_ms")? != LEAN_LIMITS.timeout.as_millis() as i64
    {
        return Err("certificate-bounds-mismatch".into());
    }
    if text("source_sha256")? != crate::util::sha256_hex(source.as_bytes()) {
        return Err("certificate-source-digest-mismatch".into());
    }
    if text("module_file")? != CONFINED_MODULE_FILE {
        return Err("certificate-module-file-mismatch".into());
    }
    if text("source_transport")? != SOURCE_TRANSPORT {
        return Err("certificate-source-transport-mismatch".into());
    }
    if text("module_sha256")? != text("source_sha256")? {
        return Err("certificate-transport-identity-mismatch".into());
    }
    if text("expected_version")? != EXPECTED_VERSION || !exact_version(text("version_output")?) {
        return Err("certificate-version-invalid".into());
    }
    if integer("version_exit_code")? != 0 || integer("check_exit_code")? != 0 {
        return Err("certificate-exit-code-not-clean".into());
    }
    if !text("stdout")?.is_empty() || !text("stderr")?.is_empty() {
        return Err("certificate-output-not-clean".into());
    }
    if text("network_policy")? != "deny-all"
        || text("platform")? != "macos-seatbelt"
        || text("toolchain_write_policy")? != "read-only"
        || text("workdir_write_policy")? != "workdir-only"
    {
        return Err("certificate-confinement-policy-mismatch".into());
    }
    if text("profile_id")? != sandbox::CONFINED_PROFILE_ID {
        return Err("certificate-profile-id-mismatch".into());
    }
    let profile = text("profile")?;
    let rendered =
        sandbox::render_confined_profile(text("workdir")?, &[text("toolchain_root")?.to_string()]);
    if profile != rendered {
        return Err("certificate-profile-render-mismatch".into());
    }
    if text("profile_sha256")? != crate::util::sha256_hex(profile.as_bytes()) {
        return Err("certificate-profile-digest-mismatch".into());
    }
    if !profile.contains("(deny network*)") || !profile.contains("(deny file-write*)") {
        return Err("certificate-profile-invariant-missing".into());
    }
    if text("kernel_path")? != kernel_path || text("kernel_sha256")? != kernel_sha256 {
        return Err("certificate-kernel-identity-mismatch".into());
    }
    if text("toolchain_root")? != toolchain_root {
        return Err("certificate-toolchain-root-mismatch".into());
    }
    match toolchain_manifest {
        Some(manifest)
            if boolean("toolchain_manifest_bound")?
                && text("toolchain_manifest_schema")? == TOOLCHAIN_MANIFEST_SCHEMA
                && text("toolchain_manifest_sha256")? == manifest.sha256
                && integer("toolchain_entries")? == manifest.entries as i64
                && integer("toolchain_files")? == manifest.files as i64
                && integer("toolchain_content_bytes")? == manifest.content_bytes as i64
                && integer("toolchain_path_bytes")? == manifest.path_bytes as i64
                && manifest.root.as_path() == Path::new(toolchain_root) => {}
        Some(_) => return Err("certificate-toolchain-manifest-mismatch".into()),
        None if !boolean("toolchain_manifest_bound")?
            && text("toolchain_manifest_schema")?.is_empty()
            && text("toolchain_manifest_sha256")?.is_empty()
            && integer("toolchain_entries")? == 0
            && integer("toolchain_files")? == 0
            && integer("toolchain_content_bytes")? == 0
            && integer("toolchain_path_bytes")? == 0 => {}
        None => return Err("certificate-unbound-toolchain-manifest-invalid".into()),
    }
    if Path::new(text("launcher_path")?) != launcher.path
        || text("launcher_sha256")? != launcher.sha256
    {
        return Err("certificate-launcher-identity-mismatch".into());
    }
    Ok(())
}

/// Execute one confined check of `source` with the pinned kernel. `digest` is
/// the SHA-256 of `source` computed by the caller. The pipeline fails closed
/// at every step and never launches anything outside the confinement profile.
pub(super) fn confined_check(
    kernel: &LeanKernel,
    source: &str,
    digest: &str,
    deadline: &LeanDeadline,
) -> ConfinedRun {
    let source_bytes = source.len();
    let fail = |status: &'static str, reason: String| ConfinedRun {
        evidence: evidence(status, false, reason, digest.to_string(), source_bytes),
        attestation: None,
    };

    if source_bytes > MAX_SOURCE_BYTES {
        return fail("Error", "source-too-large".into());
    }
    if digest != crate::util::sha256_hex(source.as_bytes()) {
        return fail("Error", "source-digest-mismatch-before-launch".into());
    }
    if let Err(reason) = verified_fragment(source) {
        return fail(
            "Unknown",
            format!("source-outside-verified-fragment: {reason}"),
        );
    }
    if deadline.expired() {
        return fail("Error", "lean-total-deadline-exceeded".into());
    }

    // Preconditions, all fail-closed before any process work: the production
    // launcher, a digest pin (structural no-PATH-fallback: development kernels
    // carry no digest and can never enter this runner), the immutable
    // toolchain root, and UTF-8 identities.
    let Some(kernel_path) = kernel.path.as_deref().and_then(Path::to_str) else {
        return fail(
            "Unavailable",
            "confined-runner-requires-pinned-kernel-path".into(),
        );
    };
    let Some(kernel_sha256) = kernel.sha256.as_deref() else {
        return fail(
            "Unavailable",
            "confined-runner-requires-digest-pinned-kernel".into(),
        );
    };
    let Some(toolchain_root) = kernel.root.as_deref().and_then(Path::to_str) else {
        return fail(
            "Unavailable",
            "confined-runner-requires-immutable-toolchain-root".into(),
        );
    };
    if kernel.trusted && kernel.toolchain_manifest.is_none() {
        return fail(
            "Unavailable",
            "confined-runner-requires-toolchain-manifest".into(),
        );
    }
    if let Err(reason) = kernel.revalidate_toolchain(deadline) {
        return fail(
            "Unavailable",
            format!("lean-toolchain-changed-after-approval: {reason}"),
        );
    }
    let launcher = match ConfinedLauncher::locate() {
        Ok(launcher) => launcher,
        Err(reason) => {
            return fail(
                "Unavailable",
                format!("confined-runner-unavailable: {reason}"),
            )
        }
    };
    let Some(launcher_path) = launcher.path.to_str().map(str::to_owned) else {
        return fail("Unavailable", "confined-launcher-path-is-not-utf8".into());
    };

    // The work directory carries no source pathname. The exact bounded source
    // bytes are written once to the child's stdin pipe and Lean opens
    // `/dev/fd/0`, eliminating same-UID swap-and-restore races.
    let temp = match TempSource::create_empty() {
        Ok(temp) => temp,
        Err(reason) => return fail("Error", reason),
    };
    let workdir = match fs::canonicalize(temp.root()) {
        Ok(workdir) => workdir,
        Err(error) => {
            return fail(
                "Error",
                format!("confined-workdir-canonicalize-failed: {error}"),
            )
        }
    };
    let Some(workdir_text) = workdir.to_str().map(str::to_owned) else {
        return fail("Error", "confined-workdir-path-is-not-utf8".into());
    };
    let module_sha256 = digest.to_string();
    if deadline.expired() {
        return fail("Error", "lean-total-deadline-exceeded".into());
    }

    let readonly_roots = vec![toolchain_root.to_string()];
    let version_argv = vec!["--version".to_string()];
    let Some(version_command) =
        sandbox::confined_wrap(kernel_path, &version_argv, &workdir_text, &readonly_roots)
    else {
        return fail("Unavailable", "confined-launcher-absent".into());
    };
    if version_command.launcher != launcher_path {
        return fail("Error", "confined-launcher-selection-drifted".into());
    }
    let attestation = Attestation {
        launcher_path: launcher_path.clone(),
        profile_sha256: crate::util::sha256_hex(version_command.profile.as_bytes()),
    };
    let attested = |evidence: CheckEvidence| ConfinedRun {
        evidence,
        attestation: Some(Attestation {
            launcher_path: attestation.launcher_path.clone(),
            profile_sha256: attestation.profile_sha256.clone(),
        }),
    };

    // Version handshake inside the same confinement profile, with the pinned
    // kernel revalidated before, between, and after the child launches.
    if let Err(reason) = kernel.revalidate() {
        return fail("Unavailable", format!("lean-provenance-invalid: {reason}"));
    }
    let mut command = Command::new(&version_command.launcher);
    command
        .env_clear()
        .args(&version_command.argv)
        .current_dir(&workdir);
    let version_output = match run_sandboxed_command(
        &mut command,
        "confined lean --version",
        deadline,
        Some(&workdir),
    ) {
        Ok(output) => output,
        Err(LeanRunError::Deadline) => return attested(deadline_failure(digest, source_bytes)),
        Err(LeanRunError::Child(error)) => {
            let spawned = error.kind != ChildErrorKind::Spawn;
            let evidence = child_failure(error, digest.to_string(), source_bytes, true);
            return if spawned {
                attested(evidence)
            } else {
                ConfinedRun {
                    evidence,
                    attestation: None,
                }
            };
        }
    };
    let version_code = version_output.status.code().unwrap_or(-1);
    let version = String::from_utf8_lossy(&version_output.stdout)
        .trim()
        .to_string();
    let version_stderr = String::from_utf8_lossy(&version_output.stderr).to_string();
    if !version_output.status.success() {
        let mut result = evidence(
            "Unavailable",
            false,
            "lean-version-command-failed".into(),
            digest.to_string(),
            source_bytes,
        );
        set_version_evidence(&mut result, version, version_code, version_stderr);
        return attested(result);
    }
    if !exact_version(&version) {
        let mut result = evidence(
            "Unavailable",
            false,
            "lean-version-mismatch".into(),
            digest.to_string(),
            source_bytes,
        );
        set_version_evidence(&mut result, version, version_code, version_stderr);
        return attested(result);
    }
    if !version_stderr.is_empty() {
        let mut result = evidence(
            "Unavailable",
            false,
            "lean-version-produced-diagnostics".into(),
            digest.to_string(),
            source_bytes,
        );
        set_version_evidence(&mut result, version, version_code, version_stderr);
        return attested(result);
    }
    if let Err(reason) = kernel.revalidate() {
        let mut result = evidence(
            "Error",
            false,
            format!("lean-provenance-changed-after-version: {reason}"),
            digest.to_string(),
            source_bytes,
        );
        set_version_evidence(&mut result, version, version_code, version_stderr);
        return attested(result);
    }
    if deadline.expired() {
        let mut result = deadline_failure(digest, source_bytes);
        set_version_evidence(&mut result, version, version_code, version_stderr);
        return attested(result);
    }

    // Kernel check inside the identical profile.
    let check_argv = vec![
        "-DwarningAsError=true".to_string(),
        CONFINED_MODULE_FILE.to_string(),
    ];
    let Some(check_command) =
        sandbox::confined_wrap(kernel_path, &check_argv, &workdir_text, &readonly_roots)
    else {
        return attested(evidence(
            "Unavailable",
            false,
            "confined-launcher-absent".into(),
            digest.to_string(),
            source_bytes,
        ));
    };
    if check_command.profile != version_command.profile {
        return attested(evidence(
            "Error",
            false,
            "confined-profile-drifted-between-commands".into(),
            digest.to_string(),
            source_bytes,
        ));
    }
    let mut command = Command::new(&check_command.launcher);
    command
        .env_clear()
        .args(&check_command.argv)
        .current_dir(&workdir);
    let checked = match run_sandboxed_command_with_input(
        &mut command,
        "confined lean kernel check",
        source.as_bytes().to_vec(),
        deadline,
        &workdir,
    ) {
        Ok(output) => output,
        Err(LeanRunError::Deadline) => {
            let mut result = deadline_failure(digest, source_bytes);
            set_version_evidence(&mut result, version, version_code, version_stderr);
            return attested(result);
        }
        Err(LeanRunError::Child(error)) => {
            let spawned = error.kind != ChildErrorKind::Spawn;
            let mut result = child_failure(error, digest.to_string(), source_bytes, false);
            set_version_evidence(&mut result, version, version_code, version_stderr);
            return if spawned {
                attested(result)
            } else {
                ConfinedRun {
                    evidence: result,
                    attestation: None,
                }
            };
        }
    };
    let check_code = checked.status.code().unwrap_or(-1);
    if deadline.expired() {
        let mut result = deadline_failure(digest, source_bytes);
        result.version = Some(version);
        result.version_exit_code = Some(version_code);
        result.check_exit_code = Some(check_code);
        result.execution_confined = true;
        return attested(result);
    }
    if let Err(reason) = kernel.revalidate() {
        let mut result = evidence(
            "Error",
            false,
            format!("lean-provenance-changed-after-check: {reason}"),
            digest.to_string(),
            source_bytes,
        );
        result.version = Some(version);
        result.version_exit_code = Some(version_code);
        result.check_exit_code = Some(check_code);
        result.stdout = String::from_utf8_lossy(&checked.stdout).to_string();
        result.stderr = String::from_utf8_lossy(&checked.stderr).to_string();
        return attested(result);
    }
    let final_manifest = match kernel.revalidate_toolchain(deadline) {
        Ok(manifest) => manifest,
        Err(reason) => {
            let mut result = evidence(
                "Error",
                false,
                format!("lean-toolchain-changed-after-check: {reason}"),
                digest.to_string(),
                source_bytes,
            );
            result.version = Some(version);
            result.version_exit_code = Some(version_code);
            result.check_exit_code = Some(check_code);
            result.execution_confined = true;
            return attested(result);
        }
    };
    let stdout_text = String::from_utf8_lossy(&checked.stdout).to_string();
    let stderr_text = String::from_utf8_lossy(&checked.stderr).to_string();
    let process_clean =
        checked.status.success() && checked.stdout.is_empty() && checked.stderr.is_empty();
    if !process_clean {
        // The kernel ran confined but did not cleanly accept: honest `Unknown`
        // with full diagnostics; rejections are never certified.
        let mut result = evidence(
            "Unknown",
            false,
            if checked.status.success() {
                "lean-produced-diagnostics"
            } else {
                "lean-rejected-source"
            }
            .into(),
            digest.to_string(),
            source_bytes,
        );
        result.version = Some(version);
        result.version_exit_code = Some(version_code);
        result.check_exit_code = Some(check_code);
        result.execution_confined = true;
        result.stdout = stdout_text;
        result.stderr = stderr_text;
        return attested(result);
    }

    // Certificate construction, then consumer-side replay verification. A
    // certificate this process cannot re-verify is treated as a failure of
    // the run, not silently downgraded evidence.
    let certificate = Certificate {
        check_exit_code: check_code,
        kernel_path: kernel_path.to_string(),
        kernel_sha256: kernel_sha256.to_string(),
        launcher_path: launcher_path.clone(),
        launcher_sha256: launcher.sha256.clone(),
        module_sha256,
        profile: check_command.profile.clone(),
        source_bytes,
        source_sha256: digest.to_string(),
        stderr: stderr_text,
        stdout: stdout_text,
        toolchain_manifest: final_manifest.clone(),
        toolchain_root: toolchain_root.to_string(),
        version_exit_code: version_code,
        version_output: version.clone(),
        workdir: workdir_text,
    };
    let certificate_text = certificate.to_json();
    if let Err(reason) = replay_verify(
        &certificate_text,
        source,
        kernel_path,
        kernel_sha256,
        toolchain_root,
        final_manifest.as_ref(),
        &launcher,
    ) {
        let mut result = evidence(
            "Error",
            false,
            format!("lean-certificate-replay-rejected: {reason}"),
            digest.to_string(),
            source_bytes,
        );
        result.version = Some(version);
        result.version_exit_code = Some(version_code);
        result.check_exit_code = Some(check_code);
        result.execution_confined = true;
        return attested(result);
    }
    if deadline.expired() {
        let mut result = deadline_failure(digest, source_bytes);
        result.version = Some(version);
        result.version_exit_code = Some(version_code);
        result.check_exit_code = Some(check_code);
        result.execution_confined = true;
        return attested(result);
    }

    // A clean confined exit is still not a proof. The executable supplied the
    // version string and acceptance signal, while this certificate replays
    // only invocation/provenance facts. Until an independently checked Lean
    // proof artifact exists, every clean run retains the `CheckedUntrusted`
    // ceiling even for an operator-pinned toolchain.
    let mut result = evidence(
        "CheckedUntrusted",
        false,
        "lean-process-clean-confined-without-independent-proof-replay".into(),
        digest.to_string(),
        source_bytes,
    );
    result.version = Some(version);
    result.version_exit_code = Some(version_code);
    result.check_exit_code = Some(check_code);
    result.process_exit_clean = true;
    result.execution_confined = true;
    result.origin_authenticated = false;
    result.certificate_replayed = true;
    result.certificate = Some(certificate_text);
    attested(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_SOURCE: &str = "theorem replay_ok : True := True.intro";
    const SAMPLE_VERSION: &str =
        "Lean (version 4.10.0, arm64-apple-darwin23.5.0, commit c375e19f6b65, Release)";
    const SAMPLE_KERNEL_PATH: &str = "/synthetic/toolchain/bin/lean";
    const SAMPLE_WORKDIR: &str = "/private/tmp/sema-lean-replay-test";
    const SAMPLE_ROOT: &str = "/synthetic/toolchain";
    // Leave enough headroom for process scheduling while the full runtime suite
    // exercises other bounded workers in parallel.
    const FAKE_WORKER_TIMEOUT: Duration = Duration::from_secs(10);
    const FAKE_WORKER_ELAPSED_LIMIT: Duration = Duration::from_secs(11);

    #[cfg(unix)]
    fn fake_worker(script: &str, timeout: Duration) -> (TempSource, CheckEvidence) {
        use std::os::unix::fs::PermissionsExt;

        let temp = TempSource::create("example : 1 = 2 := by rfl").unwrap();
        let executable = temp.root().join("fake-lean");
        fs::write(&executable, script).unwrap();
        let mut permissions = fs::metadata(&executable).unwrap().permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&executable, permissions).unwrap();
        let (path, identity, sha256) = super::super::inspect_kernel(&executable).unwrap();
        let kernel = LeanKernel {
            path: Some(path.clone()),
            root: None,
            sha256: Some(sha256),
            identity: Some(identity),
            toolchain_manifest: None,
            runnable: true,
            trusted: false,
            provenance: "test-fake-worker".into(),
        };
        let mut version = Command::new(&path);
        version.arg("--version").current_dir(temp.root());
        let mut check = Command::new(&path);
        check.arg(MODULE_FILE).current_dir(temp.root());
        let source = "example : 1 = 2 := by rfl";
        let digest = crate::util::sha256_hex(source.as_bytes());
        let result = untrusted_check(
            &kernel,
            &digest,
            source.len(),
            version,
            None,
            check,
            None,
            &LeanDeadline::new(timeout),
        );
        (temp, result)
    }

    fn synthetic_launcher() -> ConfinedLauncher {
        ConfinedLauncher {
            path: PathBuf::from("/synthetic/sandbox-launcher"),
            sha256: "ab".repeat(32),
        }
    }

    fn sample_kernel_sha256() -> String {
        "cd".repeat(32)
    }

    fn sample_manifest() -> ToolchainManifest {
        ToolchainManifest {
            root: PathBuf::from(SAMPLE_ROOT),
            sha256: "ef".repeat(32),
            kernel_sha256: Some(sample_kernel_sha256()),
            entries: 7,
            files: 4,
            content_bytes: 4096,
            path_bytes: 83,
        }
    }

    fn sample_certificate(source: &str, launcher: &ConfinedLauncher) -> Certificate {
        let digest = crate::util::sha256_hex(source.as_bytes());
        Certificate {
            check_exit_code: 0,
            kernel_path: SAMPLE_KERNEL_PATH.into(),
            kernel_sha256: sample_kernel_sha256(),
            launcher_path: launcher.path.to_str().unwrap().into(),
            launcher_sha256: launcher.sha256.clone(),
            module_sha256: digest.clone(),
            profile: sandbox::render_confined_profile(SAMPLE_WORKDIR, &[SAMPLE_ROOT.to_string()]),
            source_bytes: source.len(),
            source_sha256: digest,
            stderr: String::new(),
            stdout: String::new(),
            toolchain_manifest: None,
            toolchain_root: SAMPLE_ROOT.into(),
            version_exit_code: 0,
            version_output: SAMPLE_VERSION.into(),
            workdir: SAMPLE_WORKDIR.into(),
        }
    }

    fn replay(certificate: &str, source: &str, launcher: &ConfinedLauncher) -> Result<(), String> {
        replay_verify(
            certificate,
            source,
            SAMPLE_KERNEL_PATH,
            &sample_kernel_sha256(),
            SAMPLE_ROOT,
            None,
            launcher,
        )
    }

    #[test]
    fn certificate_replay_accepts_authentic_certificate() {
        let launcher = synthetic_launcher();
        let certificate = sample_certificate(SAMPLE_SOURCE, &launcher).to_json();
        replay(&certificate, SAMPLE_SOURCE, &launcher).unwrap();
    }

    #[test]
    fn certificate_replay_binds_live_toolchain_manifest() {
        let launcher = synthetic_launcher();
        let manifest = sample_manifest();
        let mut certificate = sample_certificate(SAMPLE_SOURCE, &launcher);
        certificate.toolchain_manifest = Some(manifest.clone());
        let authentic = certificate.to_json();
        replay_verify(
            &authentic,
            SAMPLE_SOURCE,
            SAMPLE_KERNEL_PATH,
            &sample_kernel_sha256(),
            SAMPLE_ROOT,
            Some(&manifest),
            &launcher,
        )
        .unwrap();
        let corrupted = authentic.replace(&manifest.sha256, &"00".repeat(32));
        assert_eq!(
            replay_verify(
                &corrupted,
                SAMPLE_SOURCE,
                SAMPLE_KERNEL_PATH,
                &sample_kernel_sha256(),
                SAMPLE_ROOT,
                Some(&manifest),
                &launcher,
            )
            .unwrap_err(),
            "certificate-toolchain-manifest-mismatch"
        );
        assert_eq!(
            replay_verify(
                &authentic,
                SAMPLE_SOURCE,
                SAMPLE_KERNEL_PATH,
                &sample_kernel_sha256(),
                SAMPLE_ROOT,
                None,
                &launcher,
            )
            .unwrap_err(),
            "certificate-unbound-toolchain-manifest-invalid"
        );
    }

    #[test]
    fn certificate_replay_rejects_every_corruption() {
        let launcher = synthetic_launcher();
        let authentic = sample_certificate(SAMPLE_SOURCE, &launcher).to_json();
        let digest = crate::util::sha256_hex(SAMPLE_SOURCE.as_bytes());
        let text_corruptions: [(&str, String, &str); 8] = [
            (
                "nonzero check exit",
                authentic.replace("\"check_exit_code\":0", "\"check_exit_code\":1"),
                "certificate-exit-code-not-clean",
            ),
            (
                "schema drift",
                authentic.replace("sema.lean-certificate/v3", "sema.lean-certificate/v9"),
                "certificate-schema-mismatch",
            ),
            (
                "missing field",
                authentic.replace("\"axioms_allowed\":false,", ""),
                "certificate-field-set-mismatch",
            ),
            (
                "axiom policy flipped",
                authentic.replace("\"axioms_allowed\":false", "\"axioms_allowed\":true"),
                "certificate-axiom-policy-invalid",
            ),
            (
                "import allowlist widened",
                authentic.replace(
                    "\"import_allowlist\":[]",
                    "\"import_allowlist\":[\"Mathlib\"]",
                ),
                "certificate-import-policy-invalid",
            ),
            (
                "module digest drift",
                authentic.replace(
                    &format!("\"module_sha256\":\"{digest}\""),
                    &format!("\"module_sha256\":\"{}\"", "0".repeat(64)),
                ),
                "certificate-transport-identity-mismatch",
            ),
            (
                "diagnostic output smuggled",
                authentic.replace("\"stdout\":\"\"", "\"stdout\":\"diag\""),
                "certificate-output-not-clean",
            ),
            (
                "wall-clock bound drift",
                authentic.replace(
                    "\"wall_time_limit_ms\":15000",
                    "\"wall_time_limit_ms\":60000",
                ),
                "certificate-bounds-mismatch",
            ),
        ];
        for (label, corrupted, expected) in text_corruptions {
            assert_ne!(corrupted, authentic, "corruption not applied: {label}");
            assert_eq!(
                replay(&corrupted, SAMPLE_SOURCE, &launcher).unwrap_err(),
                expected,
                "{label}"
            );
        }

        // Version drift inside the reported version line.
        let version_drift = authentic.replace("4.10.0, arm64", "4.11.0, arm64");
        assert_eq!(
            replay(&version_drift, SAMPLE_SOURCE, &launcher).unwrap_err(),
            "certificate-version-invalid"
        );

        // Tampered profile no longer re-renders from its recorded inputs.
        let mut weakened = sample_certificate(SAMPLE_SOURCE, &launcher);
        weakened.profile = weakened.profile.replace("(deny network*)\n", "");
        assert_eq!(
            replay(&weakened.to_json(), SAMPLE_SOURCE, &launcher).unwrap_err(),
            "certificate-profile-render-mismatch"
        );

        // Live-identity mismatches: the certificate is checked against the
        // CURRENT capture, not against its own claims.
        assert_eq!(
            replay_verify(
                &authentic,
                SAMPLE_SOURCE,
                SAMPLE_KERNEL_PATH,
                &"ee".repeat(32),
                SAMPLE_ROOT,
                None,
                &launcher,
            )
            .unwrap_err(),
            "certificate-kernel-identity-mismatch"
        );
        let other_launcher = ConfinedLauncher {
            path: PathBuf::from("/synthetic/sandbox-launcher"),
            sha256: "ff".repeat(32),
        };
        assert_eq!(
            replay(&authentic, SAMPLE_SOURCE, &other_launcher).unwrap_err(),
            "certificate-launcher-identity-mismatch"
        );

        let transport_drift = authentic.replace("bounded-stdin-pipe", "same-uid-pathname");
        assert_eq!(
            replay(&transport_drift, SAMPLE_SOURCE, &launcher).unwrap_err(),
            "certificate-source-transport-mismatch"
        );

        // Source substitution: same length flips the digest, different length
        // flips the bounds; both fail closed.
        assert_eq!(
            replay(
                &authentic,
                "theorem replay_oK : True := True.intro",
                &launcher
            )
            .unwrap_err(),
            "certificate-source-digest-mismatch"
        );
        assert_eq!(
            replay(
                &authentic,
                "theorem replay_okay : True := True.intro",
                &launcher
            )
            .unwrap_err(),
            "certificate-source-bounds-mismatch"
        );
    }

    #[test]
    fn certificate_replay_fails_closed_on_bounds_parse_and_policy() {
        let launcher = synthetic_launcher();
        assert_eq!(
            replay(
                &"x".repeat(MAX_CERTIFICATE_BYTES + 1),
                SAMPLE_SOURCE,
                &launcher
            )
            .unwrap_err(),
            "certificate-too-large"
        );
        assert!(replay("{", SAMPLE_SOURCE, &launcher)
            .unwrap_err()
            .starts_with("certificate-not-valid-json:"));
        // A certificate over policy-violating source is rejected by re-running
        // the fragment scan — every import, known or unknown, fails closed.
        for forbidden in [
            "axiom evil : False",
            "import Mathlib\ntheorem t : True := True.intro",
        ] {
            let certificate = sample_certificate(forbidden, &launcher).to_json();
            assert!(
                replay(&certificate, forbidden, &launcher)
                    .unwrap_err()
                    .starts_with("certificate-source-outside-fragment:"),
                "{forbidden}"
            );
        }
    }

    #[test]
    fn confined_profile_orders_denials_and_escapes_literals() {
        let profile = sandbox::render_confined_profile(
            "/private/tmp/work\"dir",
            &["/opt/sema/lean".to_string()],
        );
        assert!(profile
            .starts_with("(version 1)\n(allow default)\n(deny network*)\n(deny file-write*)\n"));
        assert!(profile.contains("(allow file-write* (subpath \"/private/tmp/work\\\"dir\"))"));
        assert!(profile.ends_with("(deny file-write* (subpath \"/opt/sema/lean\"))\n"));
        let deny_all_writes = profile.find("(deny file-write*)\n").unwrap();
        let allow_workdir = profile.find("(allow file-write* (subpath").unwrap();
        let deny_toolchain = profile.rfind("(deny file-write* (subpath").unwrap();
        assert!(deny_all_writes < allow_workdir && allow_workdir < deny_toolchain);
    }

    #[test]
    fn launcher_locate_fails_closed_when_absent_or_untrusted() {
        let missing = std::env::temp_dir().join("sema-missing-launcher-probe");
        let _ = fs::remove_file(&missing);
        assert_eq!(
            locate_launcher_at(&missing).unwrap_err(),
            "confined-launcher-absent"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;

            let temp = TempSource::create("#!/bin/sh\n").unwrap();
            if fs::metadata(temp.root()).unwrap().uid() != 0 {
                let candidate = fs::canonicalize(temp.root().join(MODULE_FILE)).unwrap();
                let error = locate_launcher_at(&candidate).unwrap_err();
                assert!(error.starts_with("confined-launcher-untrusted:"), "{error}");
            } else {
                eprintln!("skipping untrusted-launcher assertion: running as root");
            }
        }
        #[cfg(target_os = "macos")]
        assert!(
            ConfinedLauncher::locate().is_ok(),
            "macOS ships {}",
            sandbox::CONFINED_LAUNCHER
        );
        #[cfg(not(target_os = "macos"))]
        assert!(ConfinedLauncher::locate().is_err());
    }

    #[test]
    fn confined_check_requires_digest_pinned_kernel() {
        // A development-shaped kernel (no digest) can never enter the runner,
        // regardless of platform: structural no-PATH-fallback.
        let temp = TempSource::create("not a kernel").unwrap();
        let path = fs::canonicalize(temp.root().join(MODULE_FILE)).unwrap();
        let kernel = LeanKernel {
            path: Some(path),
            root: None,
            sha256: None,
            identity: None,
            toolchain_manifest: None,
            runnable: true,
            trusted: false,
            provenance: "test-development-kernel".into(),
        };
        let source = "theorem t : True := True.intro";
        let digest = crate::util::sha256_hex(source.as_bytes());
        let run = confined_check(
            &kernel,
            source,
            &digest,
            &LeanDeadline::new(LEAN_LIMITS.timeout),
        );
        assert_eq!(run.evidence.status, "Unavailable");
        assert!(
            run.evidence
                .reason
                .starts_with("confined-runner-requires-digest-pinned-kernel")
                || run
                    .evidence
                    .reason
                    .starts_with("confined-runner-unavailable:"),
            "{}",
            run.evidence.reason
        );
        assert!(run.attestation.is_none());
        assert!(!run.evidence.execution_confined);
        assert!(run.evidence.certificate.is_none());
    }

    #[test]
    fn confined_check_rejects_non_persisted_examples_before_launcher_lookup() {
        let kernel = LeanKernel {
            path: None,
            root: None,
            sha256: None,
            identity: None,
            toolchain_manifest: None,
            runnable: false,
            trusted: false,
            provenance: "test-unresolved-kernel".into(),
        };
        for (source, reason) in [
            (
                "example : True := True.intro",
                "source-outside-verified-fragment: only named top-level theorem declarations are allowed",
            ),
            (
                "theorem seed : True := True.intro example : True := True.intro",
                "source-outside-verified-fragment: forbidden Lean feature `example`",
            ),
        ] {
            let digest = crate::util::sha256_hex(source.as_bytes());
            let run = confined_check(
                &kernel,
                source,
                &digest,
                &LeanDeadline::new(LEAN_LIMITS.timeout),
            );
            assert_eq!(run.evidence.status, "Unknown");
            assert_eq!(run.evidence.reason, reason);
            assert!(run.attestation.is_none());
            assert!(!run.evidence.execution_confined);
        }
    }

    #[test]
    fn confined_check_rejects_source_digest_drift_before_launcher_lookup() {
        let kernel = LeanKernel {
            path: None,
            root: None,
            sha256: None,
            identity: None,
            toolchain_manifest: None,
            runnable: false,
            trusted: false,
            provenance: "test-unresolved-kernel".into(),
        };
        let source = "theorem digest_bound : True := True.intro";
        let run = confined_check(
            &kernel,
            source,
            &"00".repeat(32),
            &LeanDeadline::new(LEAN_LIMITS.timeout),
        );
        assert_eq!(run.evidence.status, "Error");
        assert_eq!(run.evidence.reason, "source-digest-mismatch-before-launch");
        assert!(run.attestation.is_none());
        assert!(!run.evidence.execution_confined);
    }

    #[cfg(target_os = "macos")]
    fn physical_lean_binary() -> Option<PathBuf> {
        let mut candidates = Vec::new();
        if let Some(path) = std::env::var_os("SEMA_LEAN_TEST_BINARY") {
            candidates.push(PathBuf::from(path));
        }
        if let Some(home) = std::env::var_os("HOME") {
            let toolchains = Path::new(&home).join(".elan/toolchains");
            if let Ok(entries) = fs::read_dir(toolchains) {
                for entry in entries.flatten() {
                    candidates.push(entry.path().join("bin/lean"));
                }
            }
        }
        for candidate in candidates {
            let Ok(canonical) = fs::canonicalize(&candidate) else {
                continue;
            };
            let Ok(output) = Command::new(&canonical).arg("--version").output() else {
                continue;
            };
            let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if output.status.success() && exact_version(&version) {
                return Some(canonical);
            }
        }
        None
    }

    /// Physical coverage of the confined execution/certificate mechanics with
    /// the REAL Lean 4.10.0 binary under the REAL launcher. The kernel here is
    /// digest-pinned by the test itself and NOT operator-trusted, so the
    /// in-runner promotion gate must hold the result at `CheckedUntrusted`
    /// while attesting genuine confinement and a replayable certificate.
    /// Production trust (root-owned immutable toolchain) is enforced by
    /// `capture_pinned_core` and the promotion gate, tested separately.
    #[cfg(target_os = "macos")]
    #[test]
    fn confined_runner_mechanics_certify_real_lean_check() {
        let Some(lean) = physical_lean_binary() else {
            eprintln!(
                "skipping confined_runner_mechanics_certify_real_lean_check: no Lean 4.10.0 \
                 toolchain binary found (set SEMA_LEAN_TEST_BINARY to a toolchain's bin/lean)"
            );
            return;
        };
        let (canonical, identity, sha256) = super::super::inspect_kernel(&lean).unwrap();
        let root = canonical.parent().unwrap().parent().unwrap().to_path_buf();
        let kernel = LeanKernel {
            path: Some(canonical.clone()),
            root: Some(root.clone()),
            sha256: Some(sha256.clone()),
            identity: Some(identity),
            toolchain_manifest: None,
            runnable: true,
            trusted: false,
            provenance: "test-digest-pinned-development-binary".into(),
        };
        let source = "theorem sema_confined_mechanics : True := True.intro\ntheorem sema_confined_add_comm (a b : Nat) : a + b = b + a := Nat.add_comm a b";
        let digest = crate::util::sha256_hex(source.as_bytes());
        let run = confined_check(
            &kernel,
            source,
            &digest,
            &LeanDeadline::new(LEAN_LIMITS.timeout),
        );
        assert_eq!(
            run.evidence.status, "CheckedUntrusted",
            "reason: {}",
            run.evidence.reason
        );
        assert_eq!(
            run.evidence.reason,
            "lean-process-clean-confined-without-independent-proof-replay"
        );
        assert!(run.evidence.execution_confined);
        assert!(run.evidence.process_exit_clean);
        assert!(run.evidence.certificate_replayed);
        assert!(
            !run.evidence.origin_authenticated,
            "test-pinned kernels must never authenticate"
        );
        assert!(!run.evidence.accepted);
        assert_eq!(run.evidence.version_exit_code, Some(0));
        assert_eq!(run.evidence.check_exit_code, Some(0));
        let attestation = run.attestation.expect("confined launches must attest");
        assert_eq!(attestation.launcher_path, sandbox::CONFINED_LAUNCHER);
        let certificate = run
            .evidence
            .certificate
            .expect("clean confined acceptance must carry a certificate");
        let launcher = ConfinedLauncher::locate().unwrap();
        replay_verify(
            &certificate,
            source,
            canonical.to_str().unwrap(),
            &sha256,
            root.to_str().unwrap(),
            None,
            &launcher,
        )
        .unwrap();
        let corrupted = certificate.replace("\"check_exit_code\":0", "\"check_exit_code\":1");
        assert_eq!(
            replay_verify(
                &corrupted,
                source,
                canonical.to_str().unwrap(),
                &sha256,
                root.to_str().unwrap(),
                None,
                &launcher,
            )
            .unwrap_err(),
            "certificate-exit-code-not-clean"
        );

        // A false claim runs confined but is honestly `Unknown`, never
        // certified.
        let rejected_source = "theorem sema_false_claim : 1 + 1 = 3 := rfl";
        let rejected_digest = crate::util::sha256_hex(rejected_source.as_bytes());
        let rejected = confined_check(
            &kernel,
            rejected_source,
            &rejected_digest,
            &LeanDeadline::new(LEAN_LIMITS.timeout),
        );
        assert_eq!(rejected.evidence.status, "Unknown");
        assert_eq!(rejected.evidence.reason, "lean-rejected-source");
        assert!(rejected.evidence.execution_confined);
        assert!(!rejected.evidence.origin_authenticated);
        assert!(rejected.evidence.certificate.is_none());
        assert!(rejected.attestation.is_some());
    }

    /// Direct prototype mechanics with an operator-provisioned root-owned
    /// immutable Lean 4.10.0 toolchain. Public capture remains non-runnable;
    /// this private test calls the disabled prototype explicitly.
    #[cfg(target_os = "macos")]
    #[test]
    fn pinned_confined_prototype_mechanics_with_operator_toolchain() {
        let Some(binary) = std::env::var_os("SEMA_LEAN_TEST_PINNED_BINARY") else {
            eprintln!(
                "skipping pinned_confined_prototype_mechanics_with_operator_toolchain: \
                 SEMA_LEAN_TEST_PINNED_BINARY is unset (requires a root-owned immutable \
                 Lean 4.10.0 toolchain)"
            );
            return;
        };
        let Some(toolchain_sha256) = std::env::var_os("SEMA_LEAN_TEST_PINNED_TOOLCHAIN_SHA256")
        else {
            eprintln!(
                "skipping pinned_confined_prototype_mechanics_with_operator_toolchain: \
                 SEMA_LEAN_TEST_PINNED_TOOLCHAIN_SHA256 is unset"
            );
            return;
        };
        let Some(toolchain_sha256) = toolchain_sha256.to_str() else {
            panic!("SEMA_LEAN_TEST_PINNED_TOOLCHAIN_SHA256 must be UTF-8");
        };
        let path = PathBuf::from(binary);
        let (canonical, _, sha256) = super::super::inspect_kernel(&path).unwrap();
        let deadline = LeanDeadline::new(LEAN_LIMITS.timeout);
        let kernel =
            LeanKernel::capture_pinned_core(canonical, &sha256, toolchain_sha256, &deadline);
        assert!(kernel.trusted, "provenance: {}", kernel.provenance);
        assert!(!kernel.runnable, "the public runner must remain disabled");
        let source = "theorem sema_pinned_confined : True := True.intro";
        let digest = crate::util::sha256_hex(source.as_bytes());
        let run = confined_check(
            &kernel,
            source,
            &digest,
            &LeanDeadline::new(LEAN_LIMITS.timeout),
        );
        assert_eq!(
            run.evidence.status, "CheckedUntrusted",
            "reason: {}",
            run.evidence.reason
        );
        assert_eq!(
            run.evidence.reason,
            "lean-process-clean-confined-without-independent-proof-replay"
        );
        assert!(!run.evidence.origin_authenticated);
        assert!(run.evidence.certificate_replayed);
        assert!(
            !run.evidence.accepted,
            "accepted stays reserved for Verified"
        );
        assert!(run.evidence.certificate.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn arbitrary_self_identifying_worker_never_produces_proof_status() {
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  printf '%s\\n' '{}'\nfi\nexit 0\n",
            SAMPLE_VERSION
        );
        let (_temp, result) = fake_worker(&script, FAKE_WORKER_TIMEOUT);
        assert_eq!(result.status, "CheckedUntrusted", "{}", result.reason);
        assert_eq!(
            result.reason,
            "lean-process-clean-with-untrusted-input-and-provenance"
        );
        assert!(result.process_exit_clean);
        assert!(!result.accepted);
        assert!(!result.origin_authenticated);
        assert!(!result.certificate_replayed);
        assert!(result.certificate.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn fake_worker_hangs_before_or_after_output_hit_the_same_deadline() {
        let before = "#!/bin/sh\nsleep 5\n";
        let (_temp, result) = fake_worker(before, Duration::from_millis(100));
        assert!(
            result.reason.starts_with("lean-timeout:"),
            "{}",
            result.reason
        );

        let after = format!("#!/bin/sh\nprintf '%s\\n' '{}'\nsleep 5\n", SAMPLE_VERSION);
        let (_temp, result) = fake_worker(&after, Duration::from_millis(100));
        assert!(
            result.reason.starts_with("lean-timeout:"),
            "{}",
            result.reason
        );
    }

    #[cfg(unix)]
    #[test]
    fn version_and_check_share_one_wall_clock_budget() {
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  sleep 0.05\n  printf '%s\\n' '{}'\n  exit 0\nfi\nsleep 30\n",
            SAMPLE_VERSION
        );
        let started = Instant::now();
        let (_temp, result) = fake_worker(&script, FAKE_WORKER_TIMEOUT);
        assert!(
            result.reason.starts_with("lean-timeout:"),
            "{}",
            result.reason
        );
        assert_eq!(result.version_exit_code, Some(0));
        assert!(started.elapsed() < FAKE_WORKER_ELAPSED_LIMIT);
    }

    #[cfg(unix)]
    #[test]
    fn fake_worker_stdout_and_stderr_floods_fail_typed_and_clean_up() {
        for (redirect, expected) in [
            ("", "lean-stdout-too-large:"),
            (" 1>&2 2>/dev/null", "lean-stderr-too-large:"),
        ] {
            let script = format!(
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  printf '%s\\n' '{}'\n  exit 0\nfi\ndd if=/dev/zero bs=300000 count=1{}\n",
                SAMPLE_VERSION, redirect
            );
            let started = Instant::now();
            let (_temp, result) = fake_worker(&script, FAKE_WORKER_TIMEOUT);
            assert!(result.reason.starts_with(expected), "{}", result.reason);
            assert!(started.elapsed() < FAKE_WORKER_ELAPSED_LIMIT);
        }
    }

    #[cfg(unix)]
    #[test]
    fn malformed_version_and_early_exit_fail_closed() {
        let malformed = "#!/bin/sh\nprintf 'Lean (version 4.10.0, fake)\\nspoof\\n'\nexit 0\n";
        let (_temp, result) = fake_worker(malformed, FAKE_WORKER_TIMEOUT);
        assert_eq!(result.status, "Unavailable", "{}", result.reason);
        assert_eq!(result.reason, "lean-version-mismatch");

        let rejected = format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  printf '%s\\n' '{}'\n  exit 0\nfi\nexit 7\n",
            SAMPLE_VERSION
        );
        let (_temp, result) = fake_worker(&rejected, FAKE_WORKER_TIMEOUT);
        assert_eq!(result.status, "Unknown");
        assert_eq!(result.reason, "lean-rejected-source");
        assert_eq!(result.check_exit_code, Some(7));
        assert!(!result.accepted);
    }

    #[cfg(unix)]
    #[test]
    fn timed_out_fake_worker_background_child_cannot_hold_pipes_open() {
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  printf '%s\\n' '{}'\n  exit 0\nfi\nsleep 5 &\nwait\n",
            SAMPLE_VERSION
        );
        let started = Instant::now();
        let (_temp, result) = fake_worker(&script, Duration::from_millis(100));
        assert!(
            result.reason.starts_with("lean-timeout:"),
            "{}",
            result.reason
        );
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    /// Physical probe of the prototype's named network/write denials and
    /// output/wall-clock bounds. This does not qualify its allow-default
    /// read/process/IPC policy as production confinement.
    #[cfg(target_os = "macos")]
    #[test]
    fn confined_profile_probe_denies_named_operations_and_enforces_bounds() {
        use std::time::Duration;

        use crate::pybridge::process_limits::{ChildErrorKind, CommandLimits, OutputStream};

        const PROBE_LIMITS: CommandLimits = CommandLimits {
            stdout_bytes: 64 * 1024,
            stderr_bytes: 64 * 1024,
            timeout: Duration::from_secs(10),
        };
        let inside = TempSource::create("-- probe workdir").unwrap();
        let workdir = fs::canonicalize(inside.root()).unwrap();
        let workdir_text = workdir.to_str().unwrap().to_string();
        let outside = TempSource::create("-- outside dir").unwrap();
        let outside_dir = fs::canonicalize(outside.root()).unwrap();
        let confined = |program: &str, argv: &[String], limits: CommandLimits| {
            let command = sandbox::confined_wrap(program, argv, &workdir_text, &[])
                .expect("macOS ships the production launcher");
            let mut child = Command::new(&command.launcher);
            child.env_clear().args(&command.argv).current_dir(&workdir);
            run_bounded(&mut child, "confinement probe", limits)
        };

        // Writes inside the private workdir succeed; writes outside are denied.
        let inside_target = workdir.join("allowed.txt");
        let inside_write = confined(
            "/usr/bin/touch",
            &[inside_target.to_str().unwrap().to_string()],
            PROBE_LIMITS,
        )
        .unwrap();
        assert!(
            inside_write.status.success(),
            "workdir write must be allowed: {}",
            String::from_utf8_lossy(&inside_write.stderr)
        );
        assert!(inside_target.exists());
        let outside_target = outside_dir.join("blocked.txt");
        let outside_write = confined(
            "/usr/bin/touch",
            &[outside_target.to_str().unwrap().to_string()],
            PROBE_LIMITS,
        )
        .unwrap();
        assert!(
            !outside_write.status.success(),
            "write outside the workdir must be denied"
        );
        assert!(!outside_target.exists());

        // Network egress is denied: the identical connect succeeds unconfined
        // (kernel backlog completes the handshake without an accept loop) and
        // fails under the profile.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let script = format!("exec 3<>/dev/tcp/127.0.0.1/{port}");
        let mut baseline = Command::new("/bin/bash");
        baseline
            .env_clear()
            .args(["-c", &script])
            .current_dir(&workdir);
        let baseline = run_bounded(&mut baseline, "network baseline", PROBE_LIMITS).unwrap();
        assert!(
            baseline.status.success(),
            "unconfined baseline connect must succeed: {}",
            String::from_utf8_lossy(&baseline.stderr)
        );
        let denied = confined("/bin/bash", &["-c".to_string(), script], PROBE_LIMITS).unwrap();
        assert!(!denied.status.success(), "confined connect must be denied");

        // Output and wall-clock ceilings hold inside the confinement profile.
        let overflow = confined(
            "/usr/bin/yes",
            &[],
            CommandLimits {
                stdout_bytes: 1024,
                stderr_bytes: 1024,
                timeout: Duration::from_secs(5),
            },
        )
        .unwrap_err();
        assert_eq!(
            overflow.kind,
            ChildErrorKind::OutputTooLarge(OutputStream::Stdout)
        );
        let timeout = confined(
            "/bin/sleep",
            &["5".to_string()],
            CommandLimits {
                stdout_bytes: 1024,
                stderr_bytes: 1024,
                timeout: Duration::from_millis(500),
            },
        )
        .unwrap_err();
        assert_eq!(timeout.kind, ChildErrorKind::Timeout);
    }
}
