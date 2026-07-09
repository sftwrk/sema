//! Durable patch ledger (§5.11) — the versioned-overlay that persists self-heal
//! patches across process restarts. The base source on disk is never rewritten;
//! instead, each accepted **live** patch (in `persistent` mode) is appended to
//! an ordered, tamper-evident ledger under `<project>/.sema/patches/`:
//!
//! - `ledger.jsonl` — append-only, hash-chained index (one metadata record per
//!   patch or revert marker).
//! - `<id>.sema`    — the patch source for each entry.
//!
//! At load, `replay_patches` re-installs every *active* patch (those after the
//! last revert) in order, so the running program is `base + patch overlay`. A
//! `revert` marker deactivates the overlay durably (the next load runs base).
//!
//! Only `persistent` mode touches the ledger — `live` is in-process/ephemeral
//! and `staged`/off never patch at all, so tests and ordinary runs are never
//! perturbed by a stray ledger.

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use crate::interp::Interp;
use crate::journal::{fnv1a, iso8601, now_epoch};

const CHAIN_SEED: u64 = 0xcbf2_9ce4_8422_2325;

/// A live active patch to replay: its source module and source text.
struct ActivePatch {
    id: String,
    module: String,
}

impl Interp {
    fn patches_dir(&self) -> PathBuf {
        self.root.join(".sema/patches")
    }
    fn ledger_index(&self) -> PathBuf {
        self.patches_dir().join("ledger.jsonl")
    }

    /// Read the ledger tail state: (next seq, previous chain hash).
    fn ledger_tail(&self) -> (u64, u64) {
        let mut seq = 0u64;
        let mut prev = CHAIN_SEED;
        if let Ok(text) = fs::read_to_string(self.ledger_index()) {
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                seq += 1;
                if let Some(h) = field(line, "hash") {
                    if let Ok(v) = u64::from_str_radix(&h, 16) {
                        prev = v;
                    }
                }
            }
        }
        (seq + 1, prev)
    }

    /// Append one hash-chained metadata record to the ledger index.
    fn ledger_append(&self, seq: u64, prev: u64, body: &str) -> u64 {
        let full = format!("\"seq\":{seq},\"ts\":{:.3},\"time\":\"{}\",{body}", now_epoch(), iso8601(now_epoch()));
        let hash = fnv1a(prev, &full);
        let line = format!("{{{full},\"prev\":\"{prev:016x}\",\"hash\":\"{hash:016x}\"}}");
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(self.ledger_index()) {
            let _ = writeln!(f, "{line}");
        }
        hash
    }

    /// Persist an accepted live patch so it survives process restarts. Writes the
    /// source to `<id>.sema` and appends a hash-chained index record. Returns the
    /// patch id.
    pub(crate) fn persist_patch(&mut self, module: &str, functions: &[String], source: &str, reason: &str) -> Option<String> {
        let dir = self.patches_dir();
        fs::create_dir_all(&dir).ok()?;
        let (seq, prev) = self.ledger_tail();
        let id = format!("p{seq:04}-{:08x}", fnv1a(0, source) as u32);
        fs::write(dir.join(format!("{id}.sema")), source).ok()?;
        let run_id = self.journal.run_id().to_string();
        let body = format!(
            "\"kind\":\"patch\",\"id\":\"{}\",\"module\":\"{}\",\"functions\":\"{}\",\"reason\":\"{}\",\"run_id\":\"{}\",\"status\":\"active\"",
            esc(&id),
            esc(module),
            esc(&functions.join(",")),
            esc(reason),
            esc(&run_id),
        );
        self.ledger_append(seq, prev, &body);
        // Mirror the durable record into the run journal for one narrative trail.
        self.journal.modification(
            "patch.persisted",
            &[("id", id.clone()), ("module", module.to_string()), ("functions", functions.join(",")), ("reason", reason.to_string())],
        );
        Some(id)
    }

    /// The active patches (those appended after the last `revert` marker), in
    /// application order.
    fn active_patches(&self) -> Vec<ActivePatch> {
        let mut active: Vec<ActivePatch> = Vec::new();
        if let Ok(text) = fs::read_to_string(self.ledger_index()) {
            for line in text.lines() {
                match field(line, "kind").as_deref() {
                    Some("revert") => active.clear(),
                    Some("patch") => {
                        if let (Some(id), Some(module)) = (field(line, "id"), field(line, "module")) {
                            active.push(ActivePatch { id, module });
                        }
                    }
                    _ => {}
                }
            }
        }
        active
    }

    /// Re-install every active ledger patch into the freshly-loaded program, so
    /// persisted self-heal fixes are in force from the first call (the durable
    /// overlay). Only runs in `persistent` mode; tolerant of stale patches.
    pub(crate) fn replay_patches(&mut self) {
        if !self.persist_enabled() {
            return;
        }
        let active = self.active_patches();
        if active.is_empty() {
            return;
        }
        let dir = self.patches_dir();
        let mut applied = 0;
        for p in &active {
            let Ok(source) = fs::read_to_string(dir.join(format!("{}.sema", p.id))) else {
                continue;
            };
            match self.install_patch_source(&p.module, &source) {
                Ok(names) if !names.is_empty() => {
                    applied += 1;
                    self.journal.decision(
                        "patch.replay",
                        &[("id", p.id.clone()), ("module", p.module.clone()), ("functions", names.join(","))],
                    );
                }
                _ => self.journal.decision(
                    "patch.replay",
                    &[("id", p.id.clone()), ("module", p.module.clone()), ("status", "skipped".to_string())],
                ),
            }
        }
        if applied > 0 {
            self.journal.record("patch.overlay", &[("active", applied.to_string())]);
        }
    }

    /// Durably revert the overlay: append a `revert` marker so the next load runs
    /// the base source. In-process functions already swapped this session are not
    /// un-swapped (that needs a reload). Returns the number of patches deactivated.
    pub(crate) fn revert_patches(&mut self) -> i64 {
        let n = self.active_patches().len() as i64;
        if n == 0 {
            return 0;
        }
        let (seq, prev) = self.ledger_tail();
        let run_id = self.journal.run_id().to_string();
        let body = format!("\"kind\":\"revert\",\"reverted\":{n},\"run_id\":\"{}\"", esc(&run_id));
        self.ledger_append(seq, prev, &body);
        self.journal.modification("patch.revert", &[("reverted", n.to_string())]);
        n
    }

    /// The active patch ids (for `code.patches()` inspection).
    pub(crate) fn active_patch_ids(&self) -> Vec<String> {
        self.active_patches().into_iter().map(|p| p.id).collect()
    }
}

/// Extract a `"key":"value"` string field from a ledger index line (metadata
/// fields are simple identifiers/short strings — no embedded quotes).
fn field(line: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let i = line.find(&needle)? + needle.len();
    let rest = &line[i..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn esc(s: &str) -> String {
    crate::json::escape(s)
}
