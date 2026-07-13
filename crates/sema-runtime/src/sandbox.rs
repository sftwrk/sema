//! L2 OS confinement for governed subprocess spawns
//! (agent-harness/sema-governance-integration.md §3 Component C).
//!
//! A subprocess (`proc.*` / `code.exec`) or an FFI worker is a T6 blind spot:
//! opaque to the effect system, it could do anything the Sema type system cannot
//! see. The current `sandbox-exec` / `bwrap` wrappers are development-only
//! defense in depth, not a production confinement boundary. Governed runs
//! therefore deny every subprocess-backed path until a separately isolated,
//! production-confined runner is available; an admin posture does not bypass
//! that boundary. The pinned Lean adapter contains an unqualified prototype
//! built on [`confined_wrap`], but it remains unavailable until read/process/
//! IPC isolation and complete resource quotas are deny-by-default and tested.
//!
//! External-binary based (no new crate dependencies), matching Cortex's
//! `cortex_cli.code.sandbox`. Ungoverned development runs retain the existing,
//! explicitly journaled best-effort wrapper/fallback so ordinary interop remains
//! usable on unsupported hosts.

use std::path::PathBuf;

use crate::interp::Interp;

pub struct SandboxSpec {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub root: PathBuf,
    pub allow_net: bool,
    pub allow_fs_write: bool,
    pub protected_paths: Vec<PathBuf>,
}

impl Interp {
    /// Prepare an ungoverned development subprocess. Governed subprocesses fail
    /// closed until a production-confined runner replaces these host wrappers.
    pub(crate) fn sandbox_command(
        &mut self,
        program: String,
        argv: Vec<String>,
    ) -> Result<(String, Vec<String>), String> {
        if self.governed() {
            let reason = "governed subprocess denied: no production-confined runner is available";
            self.journal.record(
                "sandbox",
                &[
                    ("status", "denied".to_string()),
                    ("reason", reason.to_string()),
                ],
            );
            return Err(reason.to_string());
        }
        let spec = SandboxSpec {
            root: self.root.clone(),
            allow_net: true,
            allow_fs_write: true,
            protected_paths: protected_paths(&self.root),
        };
        match wrap(&program, &argv, &spec) {
            Some((launcher, wrapped)) => {
                self.journal.record(
                    "sandbox",
                    &[
                        ("launcher", launcher.clone()),
                        ("net", spec.allow_net.to_string()),
                        ("fs_write", spec.allow_fs_write.to_string()),
                    ],
                );
                Ok((launcher, wrapped))
            }
            None => {
                self.journal.record(
                    "sandbox",
                    &[
                        ("status", "unavailable".to_string()),
                        (
                            "note",
                            "no OS sandbox launcher; child runs unconfined (best-effort)"
                                .to_string(),
                        ),
                    ],
                );
                Ok((program, argv))
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub fn wrap(program: &str, argv: &[String], spec: &SandboxSpec) -> Option<(String, Vec<String>)> {
    let launcher = "/usr/bin/sandbox-exec";
    if !std::path::Path::new(launcher).exists() {
        return None;
    }
    // Seatbelt evaluates rules in order (last match wins): start permissive, then
    // deny the classes the posture withholds, re-allowing only scratch/devices.
    let mut profile = String::from("(version 1)\n(allow default)\n");
    if !spec.allow_net {
        profile.push_str("(deny network*)\n");
    }
    if !spec.allow_fs_write {
        profile.push_str("(deny file-write*)\n");
        profile.push_str("(allow file-write* (subpath \"/private/tmp\"))\n");
        profile.push_str("(allow file-write* (subpath \"/private/var/folders\"))\n");
        profile.push_str("(allow file-write* (literal \"/dev/null\"))\n");
        profile.push_str("(allow file-write* (literal \"/dev/stdout\"))\n");
        profile.push_str("(allow file-write* (literal \"/dev/stderr\"))\n");
    }
    for path in &spec.protected_paths {
        let path = seatbelt_literal(&path.to_string_lossy());
        profile.push_str(&format!("(deny file-write* (literal \"{path}\"))\n"));
        profile.push_str(&format!("(deny file-write* (subpath \"{path}\"))\n"));
    }
    let mut a = vec!["-p".to_string(), profile, program.to_string()];
    a.extend(argv.iter().cloned());
    Some((launcher.to_string(), a))
}

#[cfg(target_os = "linux")]
pub fn wrap(program: &str, argv: &[String], spec: &SandboxSpec) -> Option<(String, Vec<String>)> {
    let launcher = which("bwrap")?;
    let root = spec
        .root
        .canonicalize()
        .unwrap_or_else(|_| spec.root.clone());
    let root = root.to_string_lossy().to_string();
    let mut a: Vec<String> = Vec::new();
    if spec.allow_fs_write {
        a.extend(["--bind".to_string(), "/".to_string(), "/".to_string()]);
    } else {
        a.extend(["--ro-bind".to_string(), "/".to_string(), "/".to_string()]);
        a.extend(["--ro-bind".to_string(), root.clone(), root]);
        a.extend(["--bind".to_string(), "/tmp".to_string(), "/tmp".to_string()]);
    }
    for path in &spec.protected_paths {
        if path.exists() {
            let path = path.to_string_lossy().to_string();
            a.extend(["--ro-bind".to_string(), path.clone(), path]);
        }
    }
    a.extend(["--dev".to_string(), "/dev".to_string()]);
    a.extend(["--proc".to_string(), "/proc".to_string()]);
    if !spec.allow_net {
        a.push("--unshare-net".to_string());
    }
    a.push("--".to_string());
    a.push(program.to_string());
    a.extend(argv.iter().cloned());
    Some((launcher, a))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn wrap(
    _program: &str,
    _argv: &[String],
    _spec: &SandboxSpec,
) -> Option<(String, Vec<String>)> {
    None
}

#[cfg(target_os = "linux")]
fn which(bin: &str) -> Option<String> {
    let path = std::env::var("PATH").ok()?;
    for dir in path.split(':') {
        let candidate = std::path::Path::new(dir).join(bin);
        if candidate.exists() {
            return Some(candidate.to_string_lossy().to_string());
        }
    }
    None
}

fn protected_paths(root: &std::path::Path) -> Vec<PathBuf> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    [".git", ".agents", ".codex", ".claude", ".sema", "sema.toml"]
        .into_iter()
        .map(|path| root.join(path))
        .collect()
}

fn seatbelt_literal(path: &str) -> String {
    path.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Stable identity of the confinement-profile family rendered by
/// [`render_confined_profile`]. It is recorded inside Lean certificates and
/// re-rendered byte-for-byte during replay verification, so ANY change to the
/// rendered profile text MUST bump this version.
pub const CONFINED_PROFILE_ID: &str = "sema.confined-workdir-seatbelt/v1";

/// The macOS production confinement launcher. The confined runner revalidates
/// this exact path (symlink-free, root-owned, non-writable, executable) and
/// digests it before every use; there is no PATH discovery and no fallback.
#[cfg(target_os = "macos")]
pub const CONFINED_LAUNCHER: &str = "/usr/bin/sandbox-exec";

/// A prototype confined launcher invocation prepared by [`confined_wrap`].
/// The exact profile text is retained so callers can journal and certify the
/// confinement identity (`sha256(profile)`) that actually executed.
pub struct ConfinedCommand {
    pub launcher: String,
    pub argv: Vec<String>,
    pub profile: String,
}

/// Deterministically render the deny-ordered Seatbelt profile that confines a
/// production child to `workdir`: reads keep the permissive base (the pinned
/// program must load system libraries and its own toolchain), the network is
/// denied unconditionally, filesystem writes are denied everywhere except
/// `workdir` plus the stdio/null devices, and every `readonly_roots` entry is
/// write-denied *last* — Seatbelt evaluates rules in order with last match
/// winning (see [`wrap`]) — so no write allowance can shadow toolchain
/// immutability. Pure text: identical inputs render identical bytes on every
/// platform, which is what lets certificate replay re-render and hash-compare
/// the profile instead of trusting the producer's copy.
pub fn render_confined_profile(workdir: &str, readonly_roots: &[String]) -> String {
    let mut profile =
        String::from("(version 1)\n(allow default)\n(deny network*)\n(deny file-write*)\n");
    profile.push_str(&format!(
        "(allow file-write* (subpath \"{}\"))\n",
        seatbelt_literal(workdir)
    ));
    profile.push_str("(allow file-write* (literal \"/dev/null\"))\n");
    profile.push_str("(allow file-write* (literal \"/dev/stdout\"))\n");
    profile.push_str("(allow file-write* (literal \"/dev/stderr\"))\n");
    for root in readonly_roots {
        let root = seatbelt_literal(root);
        profile.push_str(&format!("(deny file-write* (literal \"{root}\"))\n"));
        profile.push_str(&format!("(deny file-write* (subpath \"{root}\"))\n"));
    }
    profile
}

/// Prepare a prototype confined command for the pinned `program`. Returns
/// `None` when the platform has no production launcher; callers MUST fail
/// closed (`Unavailable`) — never fall back to PATH discovery or unconfined
/// execution. This is the opposite contract from the best-effort
/// [`Interp::sandbox_command`] development wrapper above.
#[cfg(target_os = "macos")]
pub fn confined_wrap(
    program: &str,
    argv: &[String],
    workdir: &str,
    readonly_roots: &[String],
) -> Option<ConfinedCommand> {
    if !std::path::Path::new(CONFINED_LAUNCHER).is_file() {
        return None;
    }
    let profile = render_confined_profile(workdir, readonly_roots);
    let mut wrapped = Vec::with_capacity(argv.len() + 3);
    wrapped.push("-p".to_string());
    wrapped.push(profile.clone());
    wrapped.push(program.to_string());
    wrapped.extend(argv.iter().cloned());
    Some(ConfinedCommand {
        launcher: CONFINED_LAUNCHER.to_string(),
        argv: wrapped,
        profile,
    })
}

#[cfg(not(target_os = "macos"))]
pub fn confined_wrap(
    _program: &str,
    _argv: &[String],
    _workdir: &str,
    _readonly_roots: &[String],
) -> Option<ConfinedCommand> {
    None
}
