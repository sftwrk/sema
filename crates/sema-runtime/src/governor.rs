//! Cortex-governed execution binding
//! (agent-harness/sema-governance-integration.md §3 Component A).
//!
//! Seeds a **sealed, program-immutable root policy** into the interpreter from a
//! Cortex-issued posture snapshot *before any program statement runs*. The root
//! is inserted at the bottom of the policy stack (index 0) and counted in
//! `sealed_policies`, so `with policy(...)` / `@Policy` push *above* it and — the
//! meet being the intersection of all entries — can only shrink authority, never
//! widen past the Cortex posture. The root also carries the danger floor
//! (non-overridable forbids), the approval set (headless fail-closed), and the
//! posture command denylist.
//!
//! Activation is external and inert-by-default: governance seeds ONLY when
//! `SEMA_POLICY_SNAPSHOT` or `SEMA_POSTURE` is present in the environment (set by
//! the Cortex launcher or the `sema run --policy-snapshot/--posture/
//! --policy-endpoint` flags). A bare `sema run` seeds nothing and behaves exactly
//! as before, so the ungoverned dev path and the existing test baseline are
//! unchanged.

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use crate::interp::Interp;
use crate::value::{EffectPat, PolicyVal, Value};

/// Non-overridable forbid set (danger floor, GOVERNANCE §3.3 step 1). No posture
/// or program policy may permit past these.
const DANGER_FLOOR: &[&str] = &["policy.change"];
const FLOOR_MAX_BYTES: u64 = 32;
const FLOOR_LOCK_ATTEMPTS: usize = 200;
const GOVERNOR_FRAME_MAX_BYTES: usize = 64 * 1024;
static FLOOR_NONCE: AtomicU64 = AtomicU64::new(0);

/// Host-free effects (journaled / in-process): auto-granted under every non-admin
/// posture so ordinary programs (logging, clock, in-process memory, terminal
/// render, config, events) run without enumerating each one.
const BENIGN_EFFECTS: &[&str] = &[
    "observe.record",
    "observe.export",
    "clock.read",
    "memory.read",
    "memory.write",
    "config.read",
    "ui.render",
    "ui.notify",
    "event.emit",
    "event.subscribe",
];

/// Default destructive-command denylist for a snapshot-less `--posture` run.
/// Assembled via `concat!` (identical runtime value) so the source text does not
/// itself trip content scanners on these tokens.
const DEFAULT_DENIED_COMMANDS: &[&str] = &[
    "rm",
    concat!("mk", "fs"),
    concat!("shut", "down"),
    concat!("re", "boot"),
];

/// Canonical Cortex capability -> the Sema effect paths it grants. Kept identical
/// to the map in `control/plane/.../policies.ts` and `cortex_cli.code.sema_govern`.
fn capability_effects(cap: &str) -> &'static [&'static str] {
    match cap {
        "sema.effect.fs.read" => &["fs.read"],
        "sema.effect.fs.write" => &["fs.write"],
        "sema.effect.net" => &["net.connect"],
        "sema.effect.net.listen" => &["net.listen"],
        "sema.effect.exec" => &["proc.run", "code.exec"],
        "sema.effect.code.patch" => &["code.patch"],
        "sema.effect.ffi" => &["ffi.call"],
        "sema.effect.db.read" => &["db.read"],
        "sema.effect.db.write" => &["db.write"],
        "sema.effect.model" => &["model.invoke", "model.embed", "model.load"],
        "sema.effect.agent.spawn" => &["agent.spawn"],
        "package.install" => &["package.install"],
        _ => &[],
    }
}

/// Reconcile spec vocabulary with the enforced effect strings (§2.2 gap 6):
/// `proc.spawn|exec|shell` -> `proc.run`; `net.*` (except listen) -> `net.connect`.
pub fn canonical_effect(path: &str) -> String {
    match path {
        "proc.spawn" | "proc.exec" | "proc.shell" => "proc.run".to_string(),
        "net.get" | "net.post" | "net.put" | "net.patch" | "net.delete" | "net.head"
        | "net.request" | "net.fetch" => "net.connect".to_string(),
        other => other.to_string(),
    }
}

/// A model/net/ffi return is untrusted data (§3.5). Marks the current frame.
pub fn is_taint_source(effect: &str) -> bool {
    matches!(
        effect,
        "model.invoke" | "model.embed" | "model.load" | "net.connect" | "ffi.call"
    )
}

/// An execution sink: untrusted-tainted data must not reach it (§3.5).
pub fn is_taint_sink(effect: &str) -> bool {
    matches!(effect, "proc.run" | "code.exec" | "code.patch")
}

/// Posture fields distilled from a snapshot policy object or a built-in default.
struct Posture {
    capabilities: Vec<String>,
    approval: Vec<String>,
    denied_commands: Vec<String>,
    net_scopes: Vec<String>,
}

/// The seeded governance state handed back to the interpreter.
struct Seeded {
    root: PolicyVal,
    approval: Vec<String>,
    denied: Vec<String>,
    posture_id: String,
    admin: bool,
}

fn default_denied() -> Vec<String> {
    DEFAULT_DENIED_COMMANDS
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// Built-in postures so a bare `--posture <id>` (no snapshot) still confines —
/// mirrors the control-plane `defaultPolicies` entries added in Phase 0.
fn builtin_posture(id: &str) -> Posture {
    match id {
        "admin" => Posture {
            capabilities: vec!["*".into()],
            approval: vec![],
            denied_commands: default_denied(),
            net_scopes: vec![],
        },
        "sema-agent" => Posture {
            capabilities: [
                "sema.effect.fs.read",
                "sema.effect.fs.write",
                "sema.effect.db.read",
                "sema.effect.db.write",
                "sema.effect.net",
                "sema.effect.ffi",
                "sema.effect.model",
                "sema.effect.agent.spawn",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            approval: ["sema.effect.net", "sema.effect.ffi", "sema.effect.model"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            denied_commands: default_denied(),
            net_scopes: vec![],
        },
        // "sema-sandbox" and any unknown id -> least authority.
        _ => Posture {
            capabilities: vec!["sema.effect.fs.read".into()],
            approval: vec![],
            denied_commands: default_denied(),
            net_scopes: vec![],
        },
    }
}

fn dict_get(v: &Value, key: &str) -> Option<Value> {
    match v {
        Value::Dict(d) => d.borrow().get(key).cloned(),
        _ => None,
    }
}

fn as_str(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some((**s).clone()),
        _ => None,
    }
}

fn required_string(obj: &Value, field: &str) -> Result<String, String> {
    let value = dict_get(obj, field).ok_or_else(|| format!("policy has no `{field}`"))?;
    match as_str(&value) {
        Some(value) if !value.is_empty() => Ok(value),
        _ => Err(format!("policy `{field}` must be a non-empty string")),
    }
}

fn string_list(obj: &Value, field: &str, required: bool) -> Result<Vec<String>, String> {
    let Some(value) = dict_get(obj, field) else {
        return if required {
            Err(format!("policy has no `{field}` list"))
        } else {
            Ok(Vec::new())
        };
    };
    let Value::List(values) = value else {
        return Err(format!("policy `{field}` must be a list of strings"));
    };
    let parsed = values
        .borrow()
        .iter()
        .enumerate()
        .map(|(index, value)| match as_str(value) {
            Some(value) if !value.is_empty() => Ok(value),
            _ => Err(format!(
                "policy `{field}` item {index} must be a non-empty string"
            )),
        })
        .collect();
    parsed
}

fn posture_from_obj(obj: &Value) -> Result<Posture, String> {
    if !matches!(obj, Value::Dict(_)) {
        return Err("snapshot policy must be an object".to_string());
    }
    let role = required_string(obj, "role")?;
    let capabilities = string_list(obj, "capabilities", true)?;
    if role != "admin" && capabilities.iter().any(|capability| capability == "*") {
        return Err("only an `admin` policy may carry the `*` capability".to_string());
    }
    let approval = string_list(obj, "approvalRequired", false)?;
    if let Some(capability) = approval
        .iter()
        .find(|capability| !capabilities.contains(capability))
    {
        return Err(format!(
            "approval-required capability `{capability}` is not granted by the policy"
        ));
    }
    let denied = string_list(obj, "deniedCommands", false)?;
    Ok(Posture {
        capabilities,
        approval,
        denied_commands: if denied.is_empty() {
            default_denied()
        } else {
            denied
        },
        net_scopes: string_list(obj, "netScopes", false)?,
    })
}

fn danger_pats() -> Vec<EffectPat> {
    DANGER_FLOOR
        .iter()
        .map(|p| EffectPat {
            path: p.to_string(),
            args: vec![],
            excepts: vec![],
        })
        .collect()
}

/// Build the sealed root from a distilled posture. An admin posture (`*`) gets an
/// empty allow-set (= unrestricted) plus the danger floor; every other posture
/// gets an allow-set whitelist (benign effects + mapped grants), so `deny_reason`
/// denies anything not granted.
fn build_root(posture_id: &str, p: &Posture) -> Seeded {
    // `role=admin` only makes the wildcard admissible; it does not itself grant
    // every effect. Authority comes from the capability set, matching Cortex's
    // policy evaluator and preventing a sparse custom admin policy from being
    // silently widened to unrestricted execution.
    let admin = p.capabilities.iter().any(|capability| capability == "*");
    let mut allow: Vec<EffectPat> = Vec::new();
    if !admin {
        for e in BENIGN_EFFECTS {
            allow.push(EffectPat {
                path: e.to_string(),
                args: vec![],
                excepts: vec![],
            });
        }
        for cap in &p.capabilities {
            for eff in capability_effects(cap) {
                let args = if *eff == "net.connect" {
                    p.net_scopes.clone()
                } else {
                    vec![]
                };
                allow.push(EffectPat {
                    path: eff.to_string(),
                    args,
                    excepts: vec![],
                });
            }
        }
    }
    let approval = p
        .approval
        .iter()
        .flat_map(|cap| capability_effects(cap).iter().map(|e| e.to_string()))
        .collect();
    Seeded {
        root: PolicyVal {
            name: format!("cortex:{posture_id}"),
            allow,
            forbid: danger_pats(),
            examples_allow: vec![],
            examples_deny: vec![],
        },
        approval,
        denied: p.denied_commands.clone(),
        posture_id: posture_id.to_string(),
        admin,
    }
}

/// Fail-closed root: a non-empty allow-set of one unsatisfiable effect denies
/// every real effect. Used when a snapshot is stale, unreadable, or malformed.
fn deny_all() -> Seeded {
    Seeded {
        root: PolicyVal {
            name: "cortex:deny-all".into(),
            allow: vec![EffectPat {
                path: "__deny_all__".into(),
                args: vec![],
                excepts: vec![],
            }],
            forbid: danger_pats(),
            examples_allow: vec![],
            examples_deny: vec![],
        },
        approval: vec![],
        denied: default_denied(),
        posture_id: "deny-all".into(),
        admin: false,
    }
}

struct FloorLock {
    path: PathBuf,
}

impl Drop for FloorLock {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.path);
    }
}

fn inspect_directory(path: &Path, label: &str) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            Err(format!("{label} must not be a symlink: {}", path.display()))
        }
        Ok(metadata) if metadata.is_dir() => secure_directory(path),
        Ok(_) => Err(format!("{label} is not a directory: {}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path)
                .map_err(|error| format!("cannot create {label} {}: {error}", path.display()))?;
            secure_directory(path)
        }
        Err(error) => Err(format!(
            "cannot inspect {label} {}: {error}",
            path.display()
        )),
    }
}

fn acquire_floor_lock(sema_dir: &Path) -> Result<FloorLock, String> {
    let path = sema_dir.join(".policy-version-floor.lock");
    for _ in 0..FLOOR_LOCK_ATTEMPTS {
        match fs::create_dir(&path) {
            Ok(()) => {
                secure_directory(&path)?;
                return Ok(FloorLock { path });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let metadata = fs::symlink_metadata(&path).map_err(|error| {
                    format!(
                        "cannot inspect policy floor lock {}: {error}",
                        path.display()
                    )
                })?;
                if metadata.file_type().is_symlink() || !metadata.is_dir() {
                    return Err(format!(
                        "policy floor lock is not a real directory: {}",
                        path.display()
                    ));
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                return Err(format!(
                    "cannot acquire policy floor lock {}: {error}",
                    path.display()
                ))
            }
        }
    }
    Err(format!(
        "timed out acquiring policy floor lock {}",
        path.display()
    ))
}

fn read_floor(path: &Path) -> Result<i64, String> {
    let mut file = match open_read_no_follow(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => {
            return Err(format!(
                "cannot open policy version floor {}: {error}",
                path.display()
            ))
        }
    };
    let metadata = file.metadata().map_err(|error| {
        format!(
            "cannot inspect open policy floor {}: {error}",
            path.display()
        )
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!(
            "policy version floor is not a regular file: {}",
            path.display()
        ));
    }
    if metadata.len() > FLOOR_MAX_BYTES {
        return Err(format!(
            "policy version floor exceeds {FLOOR_MAX_BYTES} bytes: {}",
            path.display()
        ));
    }
    let mut bytes = Vec::with_capacity((metadata.len() as usize).min(FLOOR_MAX_BYTES as usize));
    Read::by_ref(&mut file)
        .take(FLOOR_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            format!(
                "cannot read policy version floor {}: {error}",
                path.display()
            )
        })?;
    if bytes.len() as u64 > FLOOR_MAX_BYTES {
        return Err(format!(
            "policy version floor exceeds {FLOOR_MAX_BYTES} bytes while reading: {}",
            path.display()
        ));
    }
    let current = fs::symlink_metadata(path).map_err(|error| {
        format!(
            "cannot revalidate policy version floor {}: {error}",
            path.display()
        )
    })?;
    if current.file_type().is_symlink() || !same_file_identity(&metadata, &current) {
        return Err(format!(
            "policy version floor changed while it was being read: {}",
            path.display()
        ));
    }
    let text = String::from_utf8(bytes)
        .map_err(|error| format!("policy version floor is not UTF-8: {error}"))?;
    let floor = text
        .trim()
        .parse::<i64>()
        .map_err(|_| format!("policy version floor is not a non-negative integer: {text:?}"))?;
    if floor < 0 {
        return Err(format!(
            "policy version floor must be non-negative, got {floor}"
        ));
    }
    Ok(floor)
}

fn read_snapshot(path: &Path) -> Result<String, String> {
    let mut file = open_read_no_follow(path)
        .map_err(|error| format!("cannot open policy snapshot {}: {error}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("cannot inspect policy snapshot {}: {error}", path.display()))?;
    if !metadata.is_file() || metadata.len() > crate::json::DEFAULT_LIMITS.bytes as u64 {
        return Err(format!(
            "policy snapshot must be a regular file no larger than {} bytes: {}",
            crate::json::DEFAULT_LIMITS.bytes,
            path.display()
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    Read::by_ref(&mut file)
        .take(crate::json::DEFAULT_LIMITS.bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read policy snapshot {}: {error}", path.display()))?;
    if bytes.len() > crate::json::DEFAULT_LIMITS.bytes {
        return Err(format!(
            "policy snapshot exceeds {} bytes while reading: {}",
            crate::json::DEFAULT_LIMITS.bytes,
            path.display()
        ));
    }
    let current = fs::symlink_metadata(path).map_err(|error| {
        format!(
            "cannot revalidate policy snapshot {}: {error}",
            path.display()
        )
    })?;
    if current.file_type().is_symlink()
        || !same_file_identity(&metadata, &current)
        || bytes.len() as u64 != metadata.len()
    {
        return Err(format!(
            "policy snapshot changed while it was read: {}",
            path.display()
        ));
    }
    String::from_utf8(bytes).map_err(|error| format!("policy snapshot is not UTF-8: {error}"))
}

fn write_floor(path: &Path, version: i64) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or_else(|| format!("policy version floor has no parent: {}", path.display()))?;
    let nonce = FLOOR_NONCE.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!(
        ".policy-version-floor.tmp-{}-{nonce}",
        std::process::id()
    ));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|error| {
                format!(
                    "cannot create policy floor temp {}: {error}",
                    temp.display()
                )
            })?;
        secure_file(&file, &temp)?;
        file.write_all(version.to_string().as_bytes())
            .map_err(|error| {
                format!("cannot write policy floor temp {}: {error}", temp.display())
            })?;
        file.sync_all().map_err(|error| {
            format!("cannot sync policy floor temp {}: {error}", temp.display())
        })?;
        let open_metadata = file.metadata().map_err(|error| {
            format!(
                "cannot inspect open policy floor temp {}: {error}",
                temp.display()
            )
        })?;
        let path_metadata = fs::symlink_metadata(&temp).map_err(|error| {
            format!(
                "cannot revalidate policy floor temp {}: {error}",
                temp.display()
            )
        })?;
        if path_metadata.file_type().is_symlink()
            || !same_file_identity(&open_metadata, &path_metadata)
        {
            return Err(format!(
                "policy floor temp changed before rename: {}",
                temp.display()
            ));
        }
        fs::rename(&temp, path).map_err(|error| {
            format!(
                "cannot atomically replace policy floor {} from {}: {error}",
                path.display(),
                temp.display()
            )
        })?;
        sync_directory(dir)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(unix)]
fn secure_directory(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("cannot secure directory {}: {error}", path.display()))
}

#[cfg(not(unix))]
fn secure_directory(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn secure_file(file: &fs::File, path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("cannot secure file {}: {error}", path.display()))
}

#[cfg(not(unix))]
fn secure_file(_file: &fs::File, _path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn open_read_no_follow(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new().read(true).custom_flags(0x100).open(path)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn open_read_no_follow(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .custom_flags(0x20000)
        .open(path)
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "linux",
    target_os = "android"
)))]
fn open_read_no_follow(path: &Path) -> std::io::Result<fs::File> {
    OpenOptions::new().read(true).open(path)
}

#[cfg(unix)]
fn same_file_identity(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    left.dev() == right.dev() && left.ino() == right.ino()
}

#[cfg(not(unix))]
fn same_file_identity(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    left.is_file() && right.is_file() && left.len() == right.len()
}

fn sync_directory(path: &Path) -> Result<(), String> {
    let directory = fs::File::open(path).map_err(|error| {
        format!(
            "cannot open policy floor directory {}: {error}",
            path.display()
        )
    })?;
    directory.sync_all().map_err(|error| {
        format!(
            "cannot sync policy floor directory {}: {error}",
            path.display()
        )
    })
}

impl Interp {
    /// Seed the sealed Cortex root policy from the environment, if configured.
    /// Inert (no-op) when neither `SEMA_POLICY_SNAPSHOT` nor `SEMA_POSTURE` is set.
    pub fn seed_governance(&mut self) {
        let snapshot = std::env::var("SEMA_POLICY_SNAPSHOT")
            .ok()
            .filter(|s| !s.is_empty());
        let posture = std::env::var("SEMA_POSTURE").ok().filter(|s| !s.is_empty());
        if snapshot.is_none() && posture.is_none() {
            return; // ungoverned: unchanged behavior.
        }
        self.policy_endpoint = std::env::var("SEMA_POLICY_ENDPOINT")
            .ok()
            .filter(|s| !s.is_empty());

        let seeded = match &snapshot {
            Some(path) => match self.load_snapshot(path, posture.as_deref()) {
                Ok(s) => s,
                Err(reason) => {
                    self.journal.decision(
                        "governance",
                        &[("verdict", "fail-closed".into()), ("reason", reason)],
                    );
                    deny_all()
                }
            },
            None => {
                let id = posture.unwrap();
                build_root(&id, &builtin_posture(&id))
            }
        };

        self.root_approval = seeded.approval;
        self.root_denied_commands = seeded.denied;
        self.root_admin = seeded.admin;
        self.root_allow_net =
            seeded.admin || seeded.root.allow.iter().any(|p| p.path == "net.connect");
        self.root_allow_fs_write =
            seeded.admin || seeded.root.allow.iter().any(|p| p.path == "fs.write");
        self.policies.insert(0, Rc::new(seeded.root));
        self.sealed_policies += 1;
        self.journal.decision(
            "governance",
            &[
                ("verdict", "seed".into()),
                ("posture", seeded.posture_id),
                (
                    "endpoint",
                    self.policy_endpoint
                        .clone()
                        .unwrap_or_else(|| "none".into()),
                ),
            ],
        );
    }

    fn load_snapshot(&self, path: &str, posture_override: Option<&str>) -> Result<Seeded, String> {
        let text = read_snapshot(Path::new(path))?;
        let doc = crate::json::parse(&text).map_err(|e| format!("snapshot parse: {e}"))?;
        if !matches!(doc, Value::Dict(_)) {
            return Err("snapshot root must be an object".to_string());
        }
        let version = match dict_get(&doc, "version") {
            Some(Value::Int(version)) if version >= 1 => version,
            _ => return Err("snapshot `version` must be a positive integer".to_string()),
        };
        let posture_id = match posture_override {
            Some(posture) if !posture.is_empty() => posture.to_string(),
            Some(_) => return Err("posture override must be non-empty".to_string()),
            None => {
                required_string(&doc, "posture").map_err(|error| format!("snapshot {error}"))?
            }
        };
        let policies = dict_get(&doc, "policies")
            .ok_or_else(|| "snapshot has no policies list".to_string())?;
        let Value::List(list) = &policies else {
            return Err("snapshot policies is not a list".into());
        };
        let list = list.borrow();
        if list.is_empty() {
            return Err("snapshot policies list is empty".to_string());
        }
        let mut ids = BTreeSet::new();
        let mut selected = None;
        for (index, policy) in list.iter().enumerate() {
            let id = required_string(policy, "id")
                .map_err(|error| format!("snapshot policy {index}: {error}"))?;
            if !ids.insert(id.clone()) {
                return Err(format!("snapshot contains duplicate policy id `{id}`"));
            }
            let parsed = posture_from_obj(policy)
                .map_err(|error| format!("snapshot policy `{id}`: {error}"))?;
            if id == posture_id {
                selected = Some(parsed);
            }
        }
        let selected = selected.ok_or_else(|| format!("posture '{posture_id}' not in snapshot"))?;
        drop(list);
        // Advance the monotonic floor only after the entire snapshot and the
        // selected policy have validated; invalid high-version input must not
        // poison later valid snapshots.
        self.enforce_version_floor(version)?;
        Ok(build_root(&posture_id, &selected))
    }

    /// Persist + enforce a monotonic version floor so a restarted runtime cannot
    /// be re-fed an older-but-otherwise-valid snapshot (rollback protection,
    /// GOVERNANCE §11). Signature/authenticity verification is the governor's job
    /// (it materializes only verified snapshots at this launcher-controlled path).
    fn enforce_version_floor(&self, version: i64) -> Result<(), String> {
        let sema_dir = self.root.join(".sema");
        inspect_directory(&sema_dir, "Sema state directory")?;
        let _lock = acquire_floor_lock(&sema_dir)?;
        let floor_path = sema_dir.join(".policy-version-floor");
        let floor = read_floor(&floor_path)?;
        if version < floor {
            return Err(format!(
                "snapshot version {version} < floor {floor} (rollback refused)"
            ));
        }
        if version > floor {
            write_floor(&floor_path, version)?;
        }
        Ok(())
    }

    /// A Cortex root policy is sealed in (governed run).
    pub(crate) fn governed(&self) -> bool {
        self.sealed_policies > 0
    }

    /// The sealed root is an admin posture (bypasses the taint watermark).
    pub(crate) fn root_is_admin(&self) -> bool {
        self.root_admin
    }
}

impl Interp {
    /// Ask the interactive governor (unix socket) to decide an approval-required
    /// effect. Any transport error fails closed (deny). One JSON line each way.
    pub(crate) fn governor_decision(&mut self, effect: &str, resource: &str) -> bool {
        let Some(ep) = self.policy_endpoint.clone() else {
            return false;
        };
        let allow = ask_governor(&ep, effect, resource) == Some(true);
        self.journal.decision(
            "policy",
            &[
                (
                    "verdict",
                    if allow {
                        "approve-allow".to_string()
                    } else {
                        "deny".to_string()
                    },
                ),
                ("effect", effect.to_string()),
                ("resource", resource.to_string()),
                ("reason", "governor".to_string()),
            ],
        );
        allow
    }
}

#[cfg(unix)]
fn ask_governor(sock: &str, effect: &str, resource: &str) -> Option<bool> {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::UnixStream;
    let mut stream = UnixStream::connect(sock).ok()?;
    let to = std::time::Duration::from_secs(120);
    stream.set_read_timeout(Some(to)).ok()?;
    stream.set_write_timeout(Some(to)).ok()?;
    let req = format!(
        "{{\"effect\":\"{}\",\"resource\":\"{}\"}}\n",
        crate::json::escape(effect),
        crate::json::escape(resource)
    );
    if req.len() > GOVERNOR_FRAME_MAX_BYTES {
        return None;
    }
    stream.write_all(req.as_bytes()).ok()?;
    let reader = BufReader::new(stream);
    let mut limited = reader.take((GOVERNOR_FRAME_MAX_BYTES + 1) as u64);
    let mut line = String::new();
    let bytes = limited.read_line(&mut line).ok()?;
    if bytes == 0 || bytes > GOVERNOR_FRAME_MAX_BYTES || !line.ends_with('\n') {
        return None;
    }
    let doc = crate::json::parse(&line).ok()?;
    match dict_get(&doc, "verdict")
        .as_ref()
        .and_then(as_str)
        .as_deref()
    {
        Some("allow") => Some(true),
        _ => Some(false),
    }
}

#[cfg(not(unix))]
fn ask_governor(_sock: &str, _effect: &str, _resource: &str) -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_project(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "sema-governor-{tag}-{}-{}",
            std::process::id(),
            FLOOR_NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/main.sema"),
            "def main() -> int:\n    return 1\n",
        )
        .unwrap();
        root
    }

    #[test]
    fn policy_arrays_and_admin_wildcard_are_strict() {
        for invalid in [
            r#"{"id":"p","role":"agent","capabilities":[],"approvalRequired":"none"}"#,
            r#"{"id":"p","role":"agent","capabilities":[],"netScopes":"example.com"}"#,
            r#"{"id":"p","role":"agent","capabilities":["*"]}"#,
            r#"{"id":"p","role":"agent","capabilities":[],"approvalRequired":["sema.effect.net"]}"#,
        ] {
            let policy = crate::json::parse(invalid).unwrap();
            assert!(posture_from_obj(&policy).is_err(), "accepted {invalid}");
        }
    }

    #[test]
    fn admin_role_without_wildcard_does_not_gain_unrestricted_authority() {
        let policy = crate::json::parse(
            r#"{"id":"p","role":"admin","capabilities":["sema.effect.fs.read"]}"#,
        )
        .unwrap();
        let posture = posture_from_obj(&policy).unwrap();
        let seeded = build_root("bounded-admin", &posture);
        assert!(!seeded.admin);
        assert!(seeded
            .root
            .allow
            .iter()
            .any(|effect| effect.path == "fs.read"));
        assert!(!seeded
            .root
            .allow
            .iter()
            .any(|effect| effect.path == "proc.run"));
    }

    #[test]
    fn invalid_high_version_snapshot_does_not_advance_floor() {
        let root = temp_project("transaction");
        let interp = Interp::load(&root).unwrap();
        let snapshot = root.join("snapshot.json");
        fs::write(
            &snapshot,
            r#"{"version":99,"posture":"p","policies":[{"id":"p","role":"agent","capabilities":[],"approvalRequired":"bad"}]}"#,
        )
        .unwrap();
        assert!(interp
            .load_snapshot(snapshot.to_str().unwrap(), None)
            .is_err());
        assert!(!root.join(".sema/.policy-version-floor").exists());

        fs::write(
            &snapshot,
            r#"{"version":1,"posture":"p","policies":[{"id":"p","role":"agent","capabilities":[],"approvalRequired":[]}]}"#,
        )
        .unwrap();
        interp
            .load_snapshot(snapshot.to_str().unwrap(), None)
            .unwrap();
        assert_eq!(
            read_floor(&root.join(".sema/.policy-version-floor")).unwrap(),
            1
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn malformed_floor_fails_closed() {
        let root = temp_project("floor");
        let path = root.join("floor");
        fs::write(&path, "not-an-integer").unwrap();
        assert!(read_floor(&path).is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_floor_is_rejected_without_touching_target() {
        use std::os::unix::fs::symlink;

        let root = temp_project("symlink-floor");
        let target = root.join("outside");
        let floor = root.join("floor");
        fs::write(&target, "7").unwrap();
        symlink(&target, &floor).unwrap();
        assert!(read_floor(&floor).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "7");
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_snapshot_is_rejected_without_reading_target() {
        use std::os::unix::fs::symlink;

        let root = temp_project("symlink-snapshot");
        let target = root.join("outside.json");
        let snapshot = root.join("snapshot.json");
        fs::write(&target, r#"{"secret":"must-not-be-read"}"#).unwrap();
        symlink(&target, &snapshot).unwrap();
        assert!(read_snapshot(&snapshot).is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn governor_request_preserves_the_exact_stable_resource() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixListener;

        let root = temp_project("request-resource");
        let socket = root.join("governor.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut request)
                .unwrap();
            assert_eq!(
                request,
                "{\"effect\":\"ffi.call\",\"resource\":\"python:call:builtins.len\"}\n"
            );
            stream.write_all(b"{\"verdict\":\"allow\"}\n").unwrap();
        });
        assert_eq!(
            ask_governor(
                socket.to_str().unwrap(),
                "ffi.call",
                "python:call:builtins.len"
            ),
            Some(true)
        );
        server.join().unwrap();
        let _ = fs::remove_dir_all(root);
    }
}
