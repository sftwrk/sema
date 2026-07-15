//! L2 OS confinement for governed subprocess spawns
//! (agent-harness/sema-governance-integration.md §3 Component C).
//!
//! Subprocesses are opaque to the Sema effect system. Governed execution
//! therefore resolves an absolute executable, clears the environment, denies
//! network access, exposes the project read-only and one quota-monitored scratch
//! directory read-write, and applies the shared CPU/memory/PID/FD/output/deadline
//! limits. macOS uses a deny-default Seatbelt profile; Linux constructs an empty
//! bubblewrap namespace from explicit runtime mounts. Missing launchers and
//! unsupported platforms fail closed.
//!
//! This bounded native worker is not the qualified Lean proof worker: Lean
//! `Verified` still requires immutable transitive toolchain closure, same-kernel
//! replay, axiom audit, and independently authenticated evidence. Ungoverned
//! development runs retain the explicitly journaled best-effort wrapper/fallback
//! so ordinary interop remains usable on unsupported hosts.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::interp::Interp;

pub struct SandboxSpec {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub root: PathBuf,
    pub allow_net: bool,
    pub allow_fs_write: bool,
    pub protected_paths: Vec<PathBuf>,
}

/// Fully prepared child invocation. Governed commands retain the only writable
/// directory so the shared process monitor can enforce its aggregate quota.
pub(crate) struct SandboxCommand {
    pub program: String,
    pub argv: Vec<String>,
    pub scratch: Option<PathBuf>,
}

/// Run-owned writable directory retained until the interpreter and all of its
/// persistent workers have closed.
pub(crate) struct SandboxScratch {
    path: PathBuf,
}

impl SandboxScratch {
    fn create(root: &Path) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(1);

        let root = root
            .canonicalize()
            .map_err(|error| format!("sandbox root cannot be canonicalized: {error}"))?;
        let state = ensure_private_directory(&root, ".sema")?;
        let parent = ensure_private_directory(&state, "sandbox")?;
        for _ in 0..32 {
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("{}-{sequence:016x}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => {
                    set_private_permissions(&path)?;
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    return Err(format!(
                        "cannot create sandbox scratch `{}`: {error}",
                        path.display()
                    ))
                }
            }
        }
        Err("cannot allocate a unique sandbox scratch directory".into())
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SandboxScratch {
    fn drop(&mut self) {
        match fs::symlink_metadata(&self.path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                let _ = fs::remove_file(&self.path);
            }
            Ok(metadata) if metadata.is_dir() => {
                let _ = fs::remove_dir_all(&self.path);
            }
            _ => {}
        }
    }
}

fn ensure_private_directory(parent: &Path, child: &str) -> Result<PathBuf, String> {
    let path = parent.join(child);
    match fs::symlink_metadata(&path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(format!(
                    "sandbox state path `{}` is not a real directory",
                    path.display()
                ));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(&path).map_err(|error| {
                format!(
                    "cannot create sandbox state directory `{}`: {error}",
                    path.display()
                )
            })?;
        }
        Err(error) => {
            return Err(format!(
                "cannot inspect sandbox state directory `{}`: {error}",
                path.display()
            ))
        }
    }
    let canonical = path
        .canonicalize()
        .map_err(|error| format!("cannot canonicalize `{}`: {error}", path.display()))?;
    if !canonical.starts_with(parent) {
        return Err(format!(
            "sandbox state directory `{}` escapes its parent",
            path.display()
        ));
    }
    set_private_permissions(&canonical)?;
    Ok(canonical)
}

#[cfg(unix)]
fn set_private_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("cannot restrict `{}` permissions: {error}", path.display()))
}

#[cfg(not(unix))]
fn set_private_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

impl Interp {
    /// Prepare one subprocess. Governed runs require an absolute, canonical
    /// executable plus a production OS launcher and fail closed otherwise.
    pub(crate) fn sandbox_command(
        &mut self,
        program: String,
        argv: Vec<String>,
    ) -> Result<SandboxCommand, String> {
        if self.governed() {
            let executable = resolve_governed_program(&self.root, &program)?;
            let scratch = SandboxScratch::create(&self.root)?;
            let scratch_path = scratch.path().to_path_buf();
            let (launcher, wrapped) = governed_wrap(&executable, &argv, &self.root, &scratch_path)
                .ok_or_else(|| {
                    "governed subprocess denied: production OS sandbox launcher unavailable"
                        .to_string()
                })?;
            self.journal.record(
                "sandbox",
                &[
                    ("status", "confined".to_string()),
                    ("launcher", launcher.clone()),
                    ("executable", executable.clone()),
                    ("network", "denied".to_string()),
                    ("filesystem", "project-read-only,scratch-write".to_string()),
                    ("environment", "cleared".to_string()),
                    (
                        "scratch_limit_bytes",
                        crate::pybridge::process_limits::SANDBOX_SCRATCH_BYTES.to_string(),
                    ),
                ],
            );
            self.sandbox_scratch.push(scratch);
            return Ok(SandboxCommand {
                program: launcher,
                argv: wrapped,
                scratch: Some(scratch_path),
            });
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
                Ok(SandboxCommand {
                    program: launcher,
                    argv: wrapped,
                    scratch: None,
                })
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
                Ok(SandboxCommand {
                    program,
                    argv,
                    scratch: None,
                })
            }
        }
    }
    /// Release a completed one-shot command's scratch directory immediately.
    /// Persistent workers keep their entry until their interpreter closes.
    pub(crate) fn release_sandbox_scratch(&mut self, scratch: Option<&Path>) {
        let Some(scratch) = scratch else {
            return;
        };
        if let Some(index) = self
            .sandbox_scratch
            .iter()
            .position(|owner| owner.path() == scratch)
        {
            self.sandbox_scratch.swap_remove(index);
        }
    }
}
fn resolve_governed_program(root: &Path, program: &str) -> Result<String, String> {
    let requested = Path::new(program);
    if !requested.is_absolute() {
        return Err(format!(
            "governed subprocess requires an absolute executable path, got `{program}`"
        ));
    }
    let executable = requested
        .canonicalize()
        .map_err(|error| format!("cannot canonicalize executable `{program}`: {error}"))?;
    let metadata = fs::metadata(&executable).map_err(|error| {
        format!(
            "cannot inspect executable `{}`: {error}",
            executable.display()
        )
    })?;
    if !metadata.is_file() {
        return Err(format!(
            "governed executable `{}` is not a regular file",
            executable.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(format!(
                "governed executable `{}` is not executable",
                executable.display()
            ));
        }
    }
    let root = root
        .canonicalize()
        .map_err(|error| format!("cannot canonicalize sandbox root: {error}"))?;
    if let Some(home) =
        std::env::var_os("HOME").and_then(|home| PathBuf::from(home).canonicalize().ok())
    {
        if executable.starts_with(&home) && !executable.starts_with(&root) {
            return Err(format!(
                "governed executable `{}` is inside HOME but outside the project root",
                executable.display()
            ));
        }
    }
    Ok(executable.to_string_lossy().into_owned())
}

#[cfg(target_os = "macos")]
fn governed_wrap(
    program: &str,
    argv: &[String],
    root: &Path,
    scratch: &Path,
) -> Option<(String, Vec<String>)> {
    const LAUNCHER: &str = "/usr/bin/sandbox-exec";
    if !Path::new(LAUNCHER).is_file() {
        return None;
    }
    let root = root.canonicalize().ok()?;
    let scratch = scratch.canonicalize().ok()?;
    let program_path = Path::new(program);
    let runtime_root = [
        Path::new("/System"),
        Path::new("/usr"),
        Path::new("/bin"),
        Path::new("/sbin"),
        Path::new("/Library/Apple"),
        Path::new("/opt/homebrew"),
        Path::new("/opt/local"),
        Path::new("/nix/store"),
    ]
    .into_iter()
    .find(|candidate| program_path.starts_with(candidate));
    if !program_path.starts_with(&root) && runtime_root.is_none() {
        return None;
    }

    let root_text = seatbelt_literal(&root.to_string_lossy());
    let scratch_path_text = scratch.to_string_lossy().into_owned();
    let scratch_text = seatbelt_literal(&scratch_path_text);
    let program_text = seatbelt_literal(program);
    let mut profile = String::from(
        "(version 1)\n(deny default)\n(import \"dyld-support.sb\")\n\
         (allow process*)\n(allow syscall*)\n(allow mach-bootstrap)\n(allow sysctl-read)\n\
         (deny network*)\n\
         (allow file-read* file-test-existence file-map-executable\n\
             (subpath \"/System\")\n\
             (subpath \"/usr/lib\")\n\
             (subpath \"/usr/bin\")\n\
             (subpath \"/bin\")\n\
             (subpath \"/sbin\")\n\
             (subpath \"/Library/Apple\")\n\
             (literal \"/\"))\n\
         (allow file-read* file-test-existence (literal \"/dev/random\") (literal \"/dev/urandom\"))\n\
         (allow file-read-data file-test-existence file-write-data (subpath \"/dev/fd\"))\n\
         (allow file-read* file-test-existence file-write-data (literal \"/dev/null\") (literal \"/dev/zero\"))\n\
         (allow file-write* (literal \"/dev/stdout\") (literal \"/dev/stderr\"))\n",
    );
    if let Some(runtime_root) = runtime_root.filter(|candidate| {
        !matches!(
            candidate.to_string_lossy().as_ref(),
            "/System" | "/usr" | "/bin" | "/sbin" | "/Library/Apple"
        )
    }) {
        let runtime_root = seatbelt_literal(&runtime_root.to_string_lossy());
        profile.push_str(&format!(
            "(allow file-read* file-test-existence file-map-executable (literal \"{runtime_root}\") (subpath \"{runtime_root}\"))\n"
        ));
    }
    profile.push_str(&format!(
        "(allow file-read-metadata file-test-existence (path-ancestors \"{root_text}\"))\n\
         (allow file-read* file-test-existence file-map-executable (literal \"{root_text}\") (subpath \"{root_text}\"))\n\
         (allow file-read* file-test-existence file-map-executable (literal \"{program_text}\"))\n\
         (allow file-read* file-test-existence (literal \"{scratch_text}\") (subpath \"{scratch_text}\"))\n\
         (allow file-write* (literal \"{scratch_text}\") (subpath \"{scratch_text}\"))\n"
    ));
    let mut wrapped = vec![
        "-p".to_string(),
        profile,
        "/usr/bin/env".to_string(),
        "-i".to_string(),
        format!("HOME={scratch_path_text}"),
        format!("TMPDIR={scratch_path_text}"),
        format!("TEMP={scratch_path_text}"),
        format!("TMP={scratch_path_text}"),
        "PATH=/usr/bin:/bin".to_string(),
        program.to_string(),
    ];
    wrapped.extend(argv.iter().cloned());
    Some((LAUNCHER.to_string(), wrapped))
}

#[cfg(target_os = "linux")]
fn push_bwrap_mountpoint(
    argv: &mut Vec<String>,
    created: &mut std::collections::BTreeSet<PathBuf>,
    destination: &Path,
    destination_is_directory: bool,
) {
    let target = if destination_is_directory {
        destination
    } else {
        destination.parent().unwrap_or(Path::new("/"))
    };
    let mut current = PathBuf::from("/");
    for component in target.components() {
        if matches!(component, std::path::Component::RootDir) {
            continue;
        }
        current.push(component);
        if created.insert(current.clone()) {
            argv.extend(["--dir".to_string(), current.to_string_lossy().into_owned()]);
        }
    }
}

#[cfg(target_os = "linux")]
fn governed_wrap(
    program: &str,
    argv: &[String],
    root: &Path,
    scratch: &Path,
) -> Option<(String, Vec<String>)> {
    const LAUNCHER: &str = "/usr/bin/bwrap";
    if !Path::new(LAUNCHER).is_file() {
        return None;
    }
    let root = root.canonicalize().ok()?;
    let scratch = scratch.canonicalize().ok()?;
    let runtime_roots = [
        Path::new("/usr"),
        Path::new("/bin"),
        Path::new("/sbin"),
        Path::new("/lib"),
        Path::new("/lib64"),
        Path::new("/opt/homebrew"),
        Path::new("/opt/local"),
        Path::new("/nix/store"),
    ];
    let program_path = Path::new(program);
    let selected_runtime = runtime_roots
        .iter()
        .copied()
        .find(|candidate| program_path.starts_with(candidate));
    if !program_path.starts_with(&root) && selected_runtime.is_none() {
        return None;
    }

    let root_text = root.to_string_lossy().into_owned();
    let scratch_text = scratch.to_string_lossy().into_owned();
    let mut created = std::collections::BTreeSet::new();
    let mut wrapped = vec![
        "--die-with-parent".to_string(),
        "--new-session".to_string(),
        "--unshare-all".to_string(),
        "--tmpfs".to_string(),
        "/".to_string(),
    ];
    for runtime_root in runtime_roots
        .into_iter()
        .filter(|candidate| {
            matches!(
                candidate.to_string_lossy().as_ref(),
                "/usr" | "/bin" | "/sbin" | "/lib" | "/lib64"
            ) || selected_runtime == Some(*candidate)
        })
        .filter(|candidate| candidate.exists())
    {
        push_bwrap_mountpoint(&mut wrapped, &mut created, runtime_root, true);
        let path = runtime_root.to_string_lossy().into_owned();
        wrapped.extend(["--ro-bind".to_string(), path.clone(), path]);
    }
    for runtime_file in [
        Path::new("/etc/ld.so.cache"),
        Path::new("/etc/ssl"),
        Path::new("/etc/pki"),
        Path::new("/etc/ca-certificates"),
    ]
    .into_iter()
    .filter(|candidate| candidate.exists())
    {
        push_bwrap_mountpoint(
            &mut wrapped,
            &mut created,
            runtime_file,
            runtime_file.is_dir(),
        );
        let path = runtime_file.to_string_lossy().into_owned();
        wrapped.extend(["--ro-bind".to_string(), path.clone(), path]);
    }
    push_bwrap_mountpoint(&mut wrapped, &mut created, &root, true);
    push_bwrap_mountpoint(&mut wrapped, &mut created, &scratch, true);
    wrapped.extend([
        "--ro-bind".to_string(),
        root_text.clone(),
        root_text.clone(),
        "--bind".to_string(),
        scratch_text.clone(),
        scratch_text.clone(),
    ]);
    for directory in [Path::new("/dev"), Path::new("/proc")] {
        push_bwrap_mountpoint(&mut wrapped, &mut created, directory, true);
    }
    wrapped.extend([
        "--dev".to_string(),
        "/dev".to_string(),
        "--proc".to_string(),
        "/proc".to_string(),
        "--clearenv".to_string(),
        "--setenv".to_string(),
        "HOME".to_string(),
        scratch_text.clone(),
        "--setenv".to_string(),
        "TMPDIR".to_string(),
        scratch_text.clone(),
        "--setenv".to_string(),
        "TEMP".to_string(),
        scratch_text.clone(),
        "--setenv".to_string(),
        "TMP".to_string(),
        scratch_text,
        "--setenv".to_string(),
        "PATH".to_string(),
        "/usr/bin:/bin".to_string(),
        "--chdir".to_string(),
        root_text,
        "--".to_string(),
        program.to_string(),
    ]);
    wrapped.extend(argv.iter().cloned());
    Some((LAUNCHER.to_string(), wrapped))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn governed_wrap(
    _program: &str,
    _argv: &[String],
    _root: &Path,
    _scratch: &Path,
) -> Option<(String, Vec<String>)> {
    None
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

#[cfg(all(test, target_os = "macos"))]
mod governed_tests {
    use std::process::Command;

    use super::governed_wrap;

    #[test]
    fn governed_profile_exposes_only_project_reads_and_scratch_writes() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("project");
        let scratch = root.join(".sema/sandbox/test");
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::write(root.join("input.txt"), "project").unwrap();
        let script = concat!(
            "set -eu; ",
            "test \"$(cat input.txt)\" = project; ",
            "printf scratch > \"$TMPDIR/output.txt\"; ",
            "test \"$(cat \"$TMPDIR/output.txt\")\" = scratch; ",
            "if cat /etc/passwd >/dev/null 2>&1; then exit 90; fi; ",
            "if cat /private/etc/passwd >/dev/null 2>&1; then exit 91; fi; ",
            "if printf escaped > blocked.txt 2>/dev/null; then exit 92; fi; ",
            "printf ok"
        );
        let (launcher, argv) = governed_wrap(
            "/bin/sh",
            &["-c".to_string(), script.to_string()],
            &root,
            &scratch,
        )
        .unwrap();
        let output = Command::new(launcher)
            .args(argv)
            .current_dir(&root)
            .output()
            .unwrap();

        assert!(
            output.status.success(),
            "status={:?}, stdout={}, stderr={}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"ok");
        assert_eq!(
            std::fs::read(scratch.join("output.txt")).unwrap(),
            b"scratch"
        );
        assert!(!root.join("blocked.txt").exists());
    }
}
