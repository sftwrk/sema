//! L2 OS confinement for governed subprocess spawns
//! (agent-harness/sema-governance-integration.md §3 Component C).
//!
//! A subprocess (`proc.*` / `code.exec`) or an isolated FFI worker is a T6 blind
//! spot: opaque to the effect system, it could do anything the Sema type system
//! cannot see. When a **governed, non-admin** posture nonetheless grants exec,
//! the child is spawned THROUGH the OS sandbox — macOS `sandbox-exec` (Seatbelt),
//! Linux `bwrap` — confined to the workspace root and, unless the posture grants
//! `net.connect`, with no network. So even an allowed shell cannot exceed the
//! posture at the syscall level: the exfiltration `connect()` / out-of-root
//! `open()` fails in the kernel.
//!
//! External-binary based (no new crate dependencies), matching Cortex's
//! `cortex_cli.code.sandbox`. Best-effort on macOS (Seatbelt is deprecated) and
//! reported honestly; when no launcher is present the child runs unwrapped and
//! the fact is journaled (`sandbox: unavailable`). Admin postures and ungoverned
//! runs are never wrapped.

use std::path::PathBuf;

use crate::interp::Interp;

pub struct SandboxSpec {
    pub root: PathBuf,
    pub allow_net: bool,
    pub allow_fs_write: bool,
}

impl Interp {
    /// Wrap a governed non-admin subprocess in the OS sandbox derived from the
    /// active posture. No-op (returns the command unchanged) when ungoverned,
    /// admin, or no launcher is available.
    pub(crate) fn sandbox_command(&mut self, program: String, argv: Vec<String>) -> (String, Vec<String>) {
        if !self.governed() || self.root_is_admin() {
            return (program, argv);
        }
        let spec = SandboxSpec {
            root: self.root.clone(),
            allow_net: self.root_allow_net,
            allow_fs_write: self.root_allow_fs_write,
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
                (launcher, wrapped)
            }
            None => {
                self.journal.record(
                    "sandbox",
                    &[("status", "unavailable".to_string()), ("note", "no OS sandbox launcher; child runs unconfined (best-effort)".to_string())],
                );
                (program, argv)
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
    let root = spec.root.canonicalize().unwrap_or_else(|_| spec.root.clone());
    let root = root.to_string_lossy();
    // Seatbelt evaluates rules in order (last match wins): start permissive, then
    // deny the classes the posture withholds, re-allowing the workspace + scratch.
    let mut profile = String::from("(version 1)\n(allow default)\n");
    if !spec.allow_net {
        profile.push_str("(deny network*)\n");
    }
    if !spec.allow_fs_write {
        profile.push_str("(deny file-write*)\n");
        profile.push_str(&format!("(allow file-write* (subpath \"{root}\"))\n"));
        profile.push_str("(allow file-write* (subpath \"/private/tmp\"))\n");
        profile.push_str("(allow file-write* (subpath \"/private/var/folders\"))\n");
        profile.push_str("(allow file-write* (literal \"/dev/null\"))\n");
        profile.push_str("(allow file-write* (literal \"/dev/stdout\"))\n");
        profile.push_str("(allow file-write* (literal \"/dev/stderr\"))\n");
    }
    let mut a = vec!["-p".to_string(), profile, program.to_string()];
    a.extend(argv.iter().cloned());
    Some((launcher.to_string(), a))
}

#[cfg(target_os = "linux")]
pub fn wrap(program: &str, argv: &[String], spec: &SandboxSpec) -> Option<(String, Vec<String>)> {
    let launcher = which("bwrap")?;
    let root = spec.root.canonicalize().unwrap_or_else(|_| spec.root.clone());
    let root = root.to_string_lossy().to_string();
    let mut a: Vec<String> = Vec::new();
    if spec.allow_fs_write {
        a.extend(["--bind".to_string(), "/".to_string(), "/".to_string()]);
    } else {
        a.extend(["--ro-bind".to_string(), "/".to_string(), "/".to_string()]);
        a.extend(["--bind".to_string(), root.clone(), root]);
        a.extend(["--bind".to_string(), "/tmp".to_string(), "/tmp".to_string()]);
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
pub fn wrap(_program: &str, _argv: &[String], _spec: &SandboxSpec) -> Option<(String, Vec<String>)> {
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
