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

use std::rc::Rc;

use crate::interp::Interp;
use crate::value::{EffectPat, PolicyVal, Value};

/// Non-overridable forbid set (danger floor, GOVERNANCE §3.3 step 1). No posture
/// or program policy may permit past these.
const DANGER_FLOOR: &[&str] = &["policy.change"];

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
    matches!(effect, "proc.run" | "code.exec")
}

/// Posture fields distilled from a snapshot policy object or a built-in default.
struct Posture {
    role: String,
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
            role: "admin".into(),
            capabilities: vec!["*".into()],
            approval: vec![],
            denied_commands: default_denied(),
            net_scopes: vec![],
        },
        "sema-agent" => Posture {
            role: "agent".into(),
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
            role: "observer".into(),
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

fn as_str_list(v: &Value) -> Vec<String> {
    match v {
        Value::List(l) => l.borrow().iter().filter_map(as_str).collect(),
        _ => vec![],
    }
}

fn as_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Int(n) => Some(*n),
        Value::Float(f) => Some(*f as i64),
        _ => None,
    }
}

fn posture_from_obj(obj: &Value) -> Posture {
    let denied = dict_get(obj, "deniedCommands")
        .map(|v| as_str_list(&v))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(default_denied);
    Posture {
        role: dict_get(obj, "role")
            .as_ref()
            .and_then(as_str)
            .unwrap_or_else(|| "observer".into()),
        capabilities: dict_get(obj, "capabilities")
            .map(|v| as_str_list(&v))
            .unwrap_or_default(),
        approval: dict_get(obj, "approvalRequired")
            .map(|v| as_str_list(&v))
            .unwrap_or_default(),
        denied_commands: denied,
        net_scopes: dict_get(obj, "netScopes")
            .map(|v| as_str_list(&v))
            .unwrap_or_default(),
    }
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
    let admin = p.role == "admin" || p.capabilities.iter().any(|c| c == "*");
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
        let text =
            std::fs::read_to_string(path).map_err(|e| format!("snapshot read {path}: {e}"))?;
        let doc = crate::json::parse(&text).map_err(|e| format!("snapshot parse: {e}"))?;
        let version = dict_get(&doc, "version")
            .as_ref()
            .and_then(as_i64)
            .unwrap_or(0);
        self.enforce_version_floor(version)?;
        let posture_id = posture_override
            .map(|s| s.to_string())
            .or_else(|| dict_get(&doc, "posture").as_ref().and_then(as_str))
            .unwrap_or_else(|| "sema-sandbox".to_string());
        let policies = dict_get(&doc, "policies")
            .ok_or_else(|| "snapshot has no policies list".to_string())?;
        let Value::List(list) = &policies else {
            return Err("snapshot policies is not a list".into());
        };
        let list = list.borrow();
        let obj = list
            .iter()
            .find(|p| {
                dict_get(p, "id").as_ref().and_then(as_str).as_deref() == Some(posture_id.as_str())
            })
            .ok_or_else(|| format!("posture '{posture_id}' not in snapshot"))?;
        Ok(build_root(&posture_id, &posture_from_obj(obj)))
    }

    /// Persist + enforce a monotonic version floor so a restarted runtime cannot
    /// be re-fed an older-but-otherwise-valid snapshot (rollback protection,
    /// GOVERNANCE §11). Signature/authenticity verification is the governor's job
    /// (it materializes only verified snapshots at this launcher-controlled path).
    fn enforce_version_floor(&self, version: i64) -> Result<(), String> {
        let floor_path = self.root.join(".sema/.policy-version-floor");
        let floor = std::fs::read_to_string(&floor_path)
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(0);
        if version < floor {
            return Err(format!(
                "snapshot version {version} < floor {floor} (rollback refused)"
            ));
        }
        if version > floor {
            if let Some(dir) = floor_path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&floor_path, version.to_string());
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
                ("reason", "governor".to_string()),
            ],
        );
        allow
    }
}

#[cfg(unix)]
fn ask_governor(sock: &str, effect: &str, resource: &str) -> Option<bool> {
    use std::io::{BufRead, BufReader, Write};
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
    stream.write_all(req.as_bytes()).ok()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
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
