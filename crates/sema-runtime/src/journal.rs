//! Run journal: an append-only JSONL audit trail under
//! `<project>/.sema/journal.jsonl` — a hidden artifact dir (like `.git`) so it
//! stays out of the project listing. Journal timestamps are the only wall-clock
//! output allowed in a run.
//!
//! # Audit levels (§6.5) — configurable, performant by default
//!
//! The journal is graded so the common path stays cheap and full compliance is
//! opt-in (`[journal] level = "..."` in `sema.toml`):
//!
//! - `off`      — nothing is written.
//! - `minimal`  — the base event trail (effects, errors, logs) with a monotonic
//!                `seq` + epoch `ts`. Lowest overhead.
//! - `standard` — **default**. Adds structured *decision* records (model calls,
//!                policy verdicts, degrade, supervision/heal) with ISO-8601 UTC
//!                timestamps, and run-boundary records (period of use). This is
//!                the level at which an AI-assisted decision can be reconstructed
//!                post-hoc.
//! - `audit`    — everything, plus a tamper-evident hash chain over every record,
//!                full input/output values, and an EU-AI-Act-aligned run header
//!                (retention, run id, version). For high-risk / regulated use.
//!
//! The levels map onto the EU AI Act's record-keeping obligations (Art. 12): the
//! automatic logging of events over the system lifetime that lets an operator
//! (a) identify risk situations and **substantial modifications** (a self-`heal`
//! patch is exactly this), (b) support post-market monitoring, and (c) monitor
//! operation — with logs retained >= 6 months (Art. 26(6)).

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::json;
use crate::value::Value;

/// EU AI Act Art. 26(6): automatically-generated logs are retained >= 6 months.
pub const DEFAULT_RETENTION_DAYS: u32 = 186;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum JournalLevel {
    Off,
    Minimal,
    Standard,
    Audit,
}

impl JournalLevel {
    /// Parse a configured level; unknown/empty -> the `standard` default.
    /// `compliance` is an alias for `audit`.
    pub fn parse(s: &str) -> JournalLevel {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "none" => JournalLevel::Off,
            "minimal" | "min" => JournalLevel::Minimal,
            "audit" | "compliance" | "full" => JournalLevel::Audit,
            _ => JournalLevel::Standard,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            JournalLevel::Off => "off",
            JournalLevel::Minimal => "minimal",
            JournalLevel::Standard => "standard",
            JournalLevel::Audit => "audit",
        }
    }
}

pub struct Journal {
    file: Option<File>,
    pub path: PathBuf,
    level: JournalLevel,
    /// Monotonic per-run record counter — gives every event a stable order and
    /// makes gaps/tampering detectable even without the hash chain.
    seq: u64,
    /// Stable identifier for this run (the "use" in EU-AI-Act period-of-use).
    run_id: String,
    /// Rolling hash of the prior record (audit tamper-evidence).
    prev_hash: u64,
    retention_days: u32,
}

impl Journal {
    pub fn new(project_root: &Path) -> Journal {
        let out_dir = project_root.join(".sema");
        let _ = fs::create_dir_all(&out_dir);
        let path = out_dir.join("journal.jsonl");
        let file = File::create(&path).ok();
        let start = Self::ts();
        Journal {
            file,
            path,
            level: JournalLevel::Standard,
            seq: 0,
            run_id: format!("run-{:016x}", (start * 1000.0) as u64),
            prev_hash: 0xcbf2_9ce4_8422_2325,
            retention_days: DEFAULT_RETENTION_DAYS,
        }
    }

    pub fn set_level(&mut self, level: JournalLevel) {
        self.level = level;
    }
    pub fn set_retention_days(&mut self, days: u32) {
        self.retention_days = days;
    }

    fn ts() -> f64 {
        now_epoch()
    }

    /// This run's stable identifier (the "use" in EU-AI-Act period-of-use).
    pub(crate) fn run_id(&self) -> &str {
        &self.run_id
    }

    // ------------------------------------------------------------------
    // Base event trail (minimal+). Cheap: `seq` + epoch `ts` only.
    // ------------------------------------------------------------------

    /// Append one base event: `{seq, ts, kind, ...fields}`. Emitted at every
    /// level except `off`. Hot-path friendly — no ISO conversion.
    pub fn record(&mut self, kind: &str, fields: &[(&str, String)]) {
        if self.level == JournalLevel::Off {
            return;
        }
        let mut body = format!("\"kind\":\"{}\"", json::escape(kind));
        for (k, v) in fields {
            body.push_str(&format!(",\"{}\":\"{}\"", json::escape(k), json::escape(v)));
        }
        self.write(&body);
    }

    pub fn record_value(&mut self, kind: &str, name: &str, value: &Value) {
        if self.level == JournalLevel::Off {
            return;
        }
        let body = format!(
            "\"kind\":\"{}\",\"name\":\"{}\",\"value\":{}",
            json::escape(kind),
            json::escape(name),
            json::to_json(value)
        );
        self.write(&body);
    }

    // ------------------------------------------------------------------
    // Decision & lifecycle records (standard+). Carry an ISO-8601 timestamp so
    // an individual AI-assisted decision is reconstructable post-hoc (Art. 12).
    // ------------------------------------------------------------------

    /// A governed decision the system took (`model.invoke`, `policy`, `degrade`,
    /// supervision `restart`/`fallback`/`heal`). The `decision` label plus fields
    /// are the reconstructable rationale that led to an outcome.
    pub fn decision(&mut self, decision: &str, fields: &[(&str, String)]) {
        if self.level < JournalLevel::Standard {
            return;
        }
        let mut body = format!(
            "\"kind\":\"decision\",\"decision\":\"{}\",\"time\":\"{}\"",
            json::escape(decision),
            iso8601(Self::ts())
        );
        for (k, v) in fields {
            body.push_str(&format!(",\"{}\":\"{}\"", json::escape(k), json::escape(v)));
        }
        self.write(&body);
    }

    /// A **substantial modification** to the running system (EU AI Act Art. 12(a))
    /// — e.g. an accepted self-`heal` patch. Always carries ISO time.
    pub fn modification(&mut self, what: &str, fields: &[(&str, String)]) {
        if self.level < JournalLevel::Standard {
            return;
        }
        let mut body = format!(
            "\"kind\":\"modification\",\"what\":\"{}\",\"time\":\"{}\"",
            json::escape(what),
            iso8601(Self::ts())
        );
        for (k, v) in fields {
            body.push_str(&format!(",\"{}\":\"{}\"", json::escape(k), json::escape(v)));
        }
        self.write(&body);
    }

    /// Start-of-run marker (period-of-use start). In `audit` this doubles as the
    /// compliance header: run id, retention, level, and toolchain version.
    pub fn run_start(&mut self, project: &str, version: &str) {
        if self.level < JournalLevel::Standard {
            return;
        }
        let body = format!(
            "\"kind\":\"run.start\",\"time\":\"{}\",\"run_id\":\"{}\",\"project\":\"{}\",\"level\":\"{}\",\"sema_version\":\"{}\",\"retention_days\":{}",
            iso8601(Self::ts()),
            json::escape(&self.run_id),
            json::escape(project),
            self.level.label(),
            json::escape(version),
            self.retention_days,
        );
        self.write(&body);
    }

    /// End-of-run marker (period-of-use end) with the outcome and final seq.
    pub fn run_end(&mut self, outcome: &str) {
        if self.level < JournalLevel::Standard {
            return;
        }
        let body = format!(
            "\"kind\":\"run.end\",\"time\":\"{}\",\"run_id\":\"{}\",\"outcome\":\"{}\",\"events\":{}",
            iso8601(Self::ts()),
            json::escape(&self.run_id),
            json::escape(outcome),
            self.seq,
        );
        self.write(&body);
    }

    // ------------------------------------------------------------------
    // Writer: prepends seq+ts, appends the audit hash chain when enabled.
    // ------------------------------------------------------------------

    fn write(&mut self, body: &str) {
        self.seq += 1;
        let mut line = format!("{{\"seq\":{},\"ts\":{:.3},{}", self.seq, Self::ts(), body);
        if self.level == JournalLevel::Audit {
            // Tamper-evident chain: hash = fnv1a(prev_hash, line-so-far). Any
            // edit/removal breaks the chain from that point forward.
            let h = fnv1a(self.prev_hash, &line);
            line.push_str(&format!(",\"prev\":\"{:016x}\",\"hash\":\"{:016x}\"", self.prev_hash, h));
            self.prev_hash = h;
        }
        line.push('}');
        if let Some(f) = self.file.as_mut() {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Current Unix epoch time in seconds (the journal + patch ledger's wall clock).
pub(crate) fn now_epoch() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// FNV-1a 64-bit, seeded with the previous hash — the tamper-evident chain link
/// shared by the journal and the durable patch ledger. Deterministic, dep-free.
pub(crate) fn fnv1a(seed: u64, s: &str) -> u64 {
    let mut h = seed;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Convert a Unix epoch time (seconds) to an ISO-8601 UTC string with millis
/// (`2026-07-09T12:34:56.789Z`). Uses Hinnant's civil-from-days algorithm —
/// std-only, no `chrono` dependency.
pub fn iso8601(epoch_secs: f64) -> String {
    let secs = epoch_secs.floor() as i64;
    let millis = (((epoch_secs - secs as f64) * 1000.0).round() as i64).clamp(0, 999);
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (hh, mm, ss) = (tod / 3600, (tod % 3600) / 60, tod % 60);

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{millis:03}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso8601_known_epochs() {
        assert_eq!(iso8601(0.0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso8601(1_609_459_200.0), "2021-01-01T00:00:00.000Z");
        // Leap day 2020-02-29 (and the day after, to pin the boundary).
        assert_eq!(iso8601(1_582_934_400.5), "2020-02-29T00:00:00.500Z");
        assert_eq!(iso8601(1_583_020_800.0), "2020-03-01T00:00:00.000Z");
        assert_eq!(iso8601(1_783_595_518.892), "2026-07-09T11:11:58.892Z");
    }

    #[test]
    fn level_parse_aliases_and_default() {
        assert_eq!(JournalLevel::parse("off"), JournalLevel::Off);
        assert_eq!(JournalLevel::parse("minimal"), JournalLevel::Minimal);
        assert_eq!(JournalLevel::parse("audit"), JournalLevel::Audit);
        assert_eq!(JournalLevel::parse("compliance"), JournalLevel::Audit);
        assert_eq!(JournalLevel::parse("nonsense"), JournalLevel::Standard);
        assert!(JournalLevel::Audit > JournalLevel::Standard);
    }

    #[test]
    fn hash_chain_is_deterministic_and_order_sensitive() {
        // Same content, same chain; a reorder produces a different hash.
        let a = fnv1a(0x1234, "one");
        let b = fnv1a(a, "two");
        let a2 = fnv1a(0x1234, "two");
        let b2 = fnv1a(a2, "one");
        assert_ne!(b, b2, "chain is order-sensitive (tamper-evident)");
        assert_eq!(b, fnv1a(fnv1a(0x1234, "one"), "two"), "deterministic");
    }
}
