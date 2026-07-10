//! Run journal: an append-only JSONL audit trail under
//! `<project>/.sema/runs/<run-id>/journal.jsonl`. Every interpreter owns one
//! exclusive run directory; the retired `.sema/journal.jsonl` path is never
//! created or truncated. Journal timestamps are the only wall-clock output
//! allowed in a run.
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
//! - `audit`    — everything, including full input/output values and an
//!                EU-AI-Act-aligned run header (retention, run id, version). For
//!                high-risk / regulated use.
//!
//! Every non-off level uses the same mandatory SHA-256 record chain. The
//! create-only run manifest pins that integrity contract independently of the
//! mutable event stream, so changing a `run.start` field cannot downgrade it.
//!
//! The levels map onto the EU AI Act's record-keeping obligations (Art. 12): the
//! automatic logging of events over the system lifetime that lets an operator
//! (a) identify risk situations and **substantial modifications** (a self-`heal`
//! patch is exactly this), (b) support post-market monitoring, and (c) monitor
//! operation — with logs retained >= 6 months (Art. 26(6)).

use std::fmt::Write as FmtWrite;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

#[cfg(test)]
use crate::debug_snapshot::PatchMode;
use crate::debug_snapshot::{
    write_source_snapshot_with_provenance, SourceSnapshotPin, SourceSnapshotRequest,
    SOURCE_INDEX_PATH, SOURCE_SNAPSHOT_SCHEMA,
};
use crate::json;
use crate::value::Value;

/// EU AI Act Art. 26(6): automatically-generated logs are retained >= 6 months.
pub const DEFAULT_RETENTION_DAYS: u32 = 186;
const RUN_MANIFEST_SCHEMA: &str = "sema.run-manifest/v1";
const EVENT_SCHEMA: &str = "sema.journal-event/v0";
pub(crate) const JOURNAL_INTEGRITY_SCHEMA: &str = "sema.journal-integrity/v1";
pub(crate) const JOURNAL_CHAIN_DOMAIN: &str = "sema.journal-chain/v1";
pub(crate) const MAX_EVENT_BODY_BYTES: usize = 256 * 1024;
/// The viewer consumes serialized records, not producer bodies. Keep room for
/// the sequence/timestamp envelope and the two SHA-256 chain fields, and enforce
/// this same ceiling at the writer boundary.
pub(crate) const MAX_EVENT_LINE_BYTES: usize = MAX_EVENT_BODY_BYTES + 512;
const MAX_JOURNAL_BYTES: u64 = 512 * 1024 * 1024;
const MAX_RUN_MANIFEST_BYTES: usize = 64 * 1024;
const TERMINAL_RESERVE_BYTES: u64 = 4 * 1024;
const WRITE_BUFFER_BYTES: usize = 64 * 1024;
static NEXT_RUN_NONCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Default)]
pub(crate) struct RunContext {
    parent_run_id: Option<String>,
    track_id: Option<String>,
}

impl RunContext {
    pub(crate) fn child(parent_run_id: &str, track_id: &str) -> RunContext {
        RunContext {
            parent_run_id: Some(parent_run_id.to_string()),
            track_id: Some(track_id.to_string()),
        }
    }

    pub(crate) fn is_child(&self) -> bool {
        self.parent_run_id.is_some()
    }
}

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
    staging_dir: Option<PathBuf>,
    final_dir: PathBuf,
    runs_dir: PathBuf,
    project: String,
    started_at: f64,
    context: RunContext,
    published: bool,
    level: JournalLevel,
    /// Monotonic per-run record counter — gives every event a stable order and
    /// makes gaps/tampering detectable even without the hash chain.
    seq: u64,
    /// Stable identifier for this run (the "use" in EU-AI-Act period-of-use).
    run_id: String,
    /// Rolling SHA-256 of the prior record (mandatory tamper-evidence).
    prev_hash: [u8; 32],
    prev_hash_hex: [u8; 64],
    retention_days: u32,
    write_error: Option<String>,
    sink_failed: bool,
    ended: bool,
    finalized: bool,
    final_error: Option<String>,
    bytes_written: u64,
    max_bytes: u64,
    quota_exceeded: bool,
    /// Reusable per-record line scratch — avoids one allocation per event on
    /// the hot append path.
    line_scratch: String,
    /// SHA-256 of the exact bytes successfully appended through this handle.
    /// Re-reading at finalization catches same-length in-place mutation while
    /// the trusted process still holds this expected digest in memory.
    content_digest: Sha256,
    /// Ordinary observations are batched to amortize syscalls. The buffer is
    /// bounded, and lifecycle/decision/error records force a file write so
    /// live debuggers do not wait behind a hot observation stream.
    pending: Vec<u8>,
    #[cfg(test)]
    full_readbacks: u64,
    #[cfg(test)]
    full_readback_bytes: u64,
}

impl Journal {
    #[cfg(test)]
    pub fn new(project_root: &Path, project: &str, context: RunContext) -> Result<Journal, String> {
        let mut journal = Self::new_pending(project_root, project, context)?;
        journal.publish(None)?;
        Ok(journal)
    }

    #[cfg(test)]
    pub(crate) fn new_with_sources(
        project_root: &Path,
        project: &str,
        context: RunContext,
        sources: &[(String, String, sema_core::ast::Module)],
    ) -> Result<Journal, String> {
        let mut complete = sources.to_vec();
        let mut embedded = Vec::new();
        let mut shadowed = Vec::new();
        for (module_id, source) in crate::stdlib::STDLIB {
            if let Some((_, existing, _)) = complete
                .iter()
                .find(|(existing_id, _, _)| existing_id == module_id)
            {
                if existing == source {
                    embedded.push((*module_id).to_string());
                } else {
                    shadowed.push((*module_id).to_string());
                }
            } else {
                embedded.push((*module_id).to_string());
                complete.push((
                    (*module_id).to_string(),
                    (*source).to_string(),
                    sema_core::parser::parse(source)
                        .map_err(|error| format!("test stdlib parse failed: {}", error.message))?,
                ));
            }
        }
        let entries = complete
            .iter()
            .map(
                |(module_id, source, module)| crate::debug_snapshot::SnapshotModule {
                    module_id,
                    source,
                    module,
                    origin: if embedded.iter().any(|name| name == module_id) {
                        crate::debug_snapshot::SourceOrigin::Stdlib
                    } else {
                        crate::debug_snapshot::SourceOrigin::File
                    },
                },
            )
            .collect::<Vec<_>>();
        let mut journal = Self::new_pending(project_root, project, context)?;
        journal.publish(Some(&SourceSnapshotRequest {
            modules: &entries,
            embedded_stdlib: &embedded,
            shadowed_stdlib: &shadowed,
            active_patch_ids: &[],
            patch_mode: PatchMode::Staged,
        }))?;
        Ok(journal)
    }

    pub(crate) fn new_pending(
        project_root: &Path,
        project: &str,
        context: RunContext,
    ) -> Result<Journal, String> {
        let start = Self::ts();
        let placement = create_run_stage(project_root)?;
        let path = placement.staging_dir.join("journal.jsonl");
        let file = match create_private_file(&path, "run journal") {
            Ok(file) => file,
            Err(error) => return cleanup_failed_stage(&placement.staging_dir, error),
        };
        let prev_hash = journal_chain_seed();
        Ok(Journal {
            file: Some(file),
            path,
            staging_dir: Some(placement.staging_dir),
            final_dir: placement.final_dir,
            runs_dir: placement.runs_dir,
            project: project.to_string(),
            started_at: start,
            context,
            published: false,
            level: JournalLevel::Standard,
            seq: 0,
            run_id: placement.run_id,
            prev_hash,
            prev_hash_hex: hash_hex_bytes(&prev_hash),
            retention_days: DEFAULT_RETENTION_DAYS,
            write_error: None,
            sink_failed: false,
            ended: false,
            finalized: false,
            final_error: None,
            bytes_written: 0,
            max_bytes: MAX_JOURNAL_BYTES,
            quota_exceeded: false,
            content_digest: Sha256::new(),
            pending: Vec::with_capacity(WRITE_BUFFER_BYTES),
            line_scratch: String::with_capacity(512),
            #[cfg(test)]
            full_readbacks: 0,
            #[cfg(test)]
            full_readback_bytes: 0,
        })
    }

    pub(crate) fn publish(
        &mut self,
        snapshot_request: Option<&SourceSnapshotRequest<'_>>,
    ) -> Result<(), String> {
        if self.published {
            return Err("run journal was already published".into());
        }
        let staging_dir = self
            .staging_dir
            .clone()
            .ok_or_else(|| "run journal has no unpublished staging directory".to_string())?;
        self.check()?;
        let snapshot = snapshot_request
            .map(|request| {
                write_source_snapshot_with_provenance(&staging_dir, &self.run_id, request)
            })
            .transpose()?;
        write_manifest(
            &staging_dir,
            &self.run_id,
            &self.project,
            self.started_at,
            &self.context,
            snapshot.as_ref(),
        )?;
        sync_directory(&staging_dir, "staged run directory")?;

        let expected = self
            .file
            .as_ref()
            .ok_or_else(|| "run journal handle is unavailable before publication".to_string())?
            .metadata()
            .map_err(|error| format!("cannot inspect staged run journal: {error}"))?;
        self.file.take();
        match fs::symlink_metadata(&self.final_dir) {
            Ok(_) => {
                return Err(format!(
                    "final run directory already exists: {}",
                    self.final_dir.display()
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "cannot inspect final run directory {}: {error}",
                    self.final_dir.display()
                ));
            }
        }
        fs::rename(&staging_dir, &self.final_dir).map_err(|error| {
            format!(
                "cannot atomically publish run {}: {error}",
                self.final_dir.display()
            )
        })?;
        self.staging_dir = Some(self.final_dir.clone());
        if let Err(error) = sync_directory(&self.runs_dir, "run store") {
            let cleanup = cleanup_failed_stage(&self.final_dir, error);
            self.staging_dir = None;
            return cleanup;
        }
        let final_path = self.final_dir.join("journal.jsonl");
        let file = open_published_journal(&final_path, &expected, self.bytes_written)?;
        self.file = Some(file);
        self.path = final_path;
        self.staging_dir = None;
        self.published = true;
        Ok(())
    }

    pub(crate) fn publish_load_failure(&mut self, stage: &str, error: &str) -> Result<(), String> {
        let stage = bounded_failure_text(stage, 256);
        let error = bounded_failure_text(error, 4 * 1024);
        self.record(
            "load.error",
            &[
                ("stage", stage),
                ("error", error),
                ("status", "failed".to_string()),
            ],
        );
        if !self.published {
            self.publish(None)?;
        }
        self.finish("load.error")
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
        let mut body = String::with_capacity(kind.len() + fields.len() * 32 + 9);
        body.push_str("\"kind\":\"");
        json::escape_into(&mut body, kind);
        body.push('"');
        for (k, v) in fields {
            body.push_str(",\"");
            json::escape_into(&mut body, k);
            body.push_str("\":\"");
            json::escape_into(&mut body, v);
            body.push('"');
        }
        self.write(&body, record_needs_live_flush(kind, fields));
    }

    pub fn record_value(&mut self, kind: &str, name: &str, value: &Value) {
        if self.level == JournalLevel::Off {
            return;
        }
        let body = match json::try_to_json(value) {
            Ok(encoded) => format!(
                "\"kind\":\"{}\",\"name\":\"{}\",\"value\":{}",
                json::escape(kind),
                json::escape(name),
                encoded
            ),
            Err(error) => format!(
                "\"kind\":\"{}\",\"name\":\"{}\",\"serialization_error\":\"{}\"",
                json::escape(kind),
                json::escape(name),
                json::escape(&error.to_string())
            ),
        };
        self.write(&body, record_kind_needs_live_flush(kind));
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
        self.write(&body, true);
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
        self.write(&body, true);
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
        self.write(&body, true);
    }

    /// End-of-run marker (period-of-use end) with the outcome and final seq.
    pub fn run_end(&mut self, outcome: &str) {
        if self.ended {
            return;
        }
        self.ended = true;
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
        self.write(&body, true);
    }

    pub(crate) fn check(&mut self) -> Result<(), String> {
        self.flush_pending();
        let mut first_error = self.write_error.clone();
        if let Some(file) = self.file.as_mut() {
            if let Err(error) = file.flush() {
                first_error.get_or_insert_with(|| {
                    format!("cannot flush run journal {}: {error}", self.path.display())
                });
            }
            if let Err(error) = file.sync_all() {
                first_error.get_or_insert_with(|| {
                    format!("cannot sync run journal {}: {error}", self.path.display())
                });
            }
            if let Err(error) = verify_open_file(file, &self.path, self.bytes_written) {
                first_error.get_or_insert(error);
            }
        } else {
            first_error.get_or_insert_with(|| "run journal handle is unavailable".to_string());
        }
        first_error.map_or(Ok(()), Err)
    }

    pub(crate) fn finish(&mut self, outcome: &str) -> Result<(), String> {
        if self.finalized {
            return self.final_error.clone().map_or(Ok(()), Err);
        }
        self.run_end(outcome);
        let mut first_error = self.check().err();
        #[cfg(test)]
        {
            self.full_readbacks += 1;
        }
        match verify_content_digest(&self.path, &self.content_digest) {
            Ok(_bytes) => {
                #[cfg(test)]
                {
                    self.full_readback_bytes += _bytes;
                }
            }
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
        self.finalized = true;
        self.final_error = first_error.clone();
        first_error.map_or(Ok(()), Err)
    }

    // ------------------------------------------------------------------
    // Writer: prepends seq+ts and appends the manifest-required hash chain.
    // ------------------------------------------------------------------

    fn write(&mut self, body: &str, live: bool) {
        if self.sink_failed {
            return;
        }
        let terminal = body.starts_with("\"kind\":\"run.end\"");
        if self.quota_exceeded && !terminal {
            return;
        }
        let oversized = body.len() > MAX_EVENT_BODY_BYTES;
        let oversized_body;
        let body = if oversized {
            self.write_error.get_or_insert_with(|| {
                format!(
                    "run journal event exceeded the {} byte producer limit",
                    MAX_EVENT_BODY_BYTES
                )
            });
            oversized_body = format!(
                "\"kind\":\"journal.gap\",\"reason\":\"event_too_large\",\"original_bytes\":{}",
                body.len()
            );
            oversized_body.as_str()
        } else {
            body
        };
        let next_seq = self.seq + 1;
        let mut line = std::mem::take(&mut self.line_scratch);
        line.clear();
        line.reserve(body.len() + 190);
        // Millisecond timestamp formatted from integers — measurably cheaper
        // than `{:.3}` float formatting on the per-event hot path.
        let ts_millis = (Self::ts() * 1000.0) as u64;
        write!(
            &mut line,
            "{{\"seq\":{next_seq},\"ts\":{}.{:03},{body}",
            ts_millis / 1000,
            ts_millis % 1000
        )
        .unwrap();
        // Tamper-evident chain: hash = sha256(prev_hash || line-so-far). Any
        // edit/removal breaks the chain from that point forward.
        let next_hash = journal_chain_hash(&self.prev_hash, &line);
        let next_hash_hex = hash_hex_bytes(&next_hash);
        append_hash_fields(&mut line, &self.prev_hash_hex, &next_hash_hex);
        line.push('}');
        let line_bytes = line.len() as u64 + 1;
        let limit = if terminal {
            self.max_bytes
        } else {
            self.max_bytes.saturating_sub(TERMINAL_RESERVE_BYTES)
        };
        if self.bytes_written.saturating_add(line_bytes) > limit {
            self.quota_exceeded = true;
            self.write_error.get_or_insert_with(|| {
                format!(
                    "run journal exceeded the {} byte producer quota",
                    self.max_bytes
                )
            });
            let mut gap = format!(
                "{{\"seq\":{next_seq},\"ts\":{:.3},\"kind\":\"journal.gap\",\"reason\":\"journal_quota_exceeded\",\"max_bytes\":{}",
                Self::ts(), self.max_bytes
            );
            let gap_hash = journal_chain_hash(&self.prev_hash, &gap);
            let gap_hash_hex = hash_hex_bytes(&gap_hash);
            append_hash_fields(&mut gap, &self.prev_hash_hex, &gap_hash_hex);
            gap.push('}');
            if self.bytes_written + gap.len() as u64 + 1 <= self.max_bytes {
                if self.append_line(&gap, true) {
                    self.prev_hash = gap_hash;
                    self.prev_hash_hex = gap_hash_hex;
                }
            }
            self.line_scratch = line;
            return;
        }
        if self.append_line(&line, live || oversized) {
            self.prev_hash = next_hash;
            self.prev_hash_hex = next_hash_hex;
        }
        self.line_scratch = line;
    }

    fn append_line(&mut self, line: &str, live: bool) -> bool {
        if line.len() > MAX_EVENT_LINE_BYTES {
            self.write_error = Some(format!(
                "run journal record exceeded the {MAX_EVENT_LINE_BYTES} byte serialized limit"
            ));
            self.sink_failed = true;
            return false;
        }
        let line_bytes = line.as_bytes();
        let record_bytes = line_bytes.len() + 1;
        if self.pending.len() + record_bytes > WRITE_BUFFER_BYTES && !self.flush_pending() {
            return false;
        }
        if record_bytes > WRITE_BUFFER_BYTES {
            let write = self.file.as_mut().map_or_else(
                || Err(std::io::Error::other("run journal handle is unavailable")),
                |file| {
                    file.write_all(line_bytes)
                        .and_then(|_| file.write_all(b"\n"))
                },
            );
            if let Err(error) = write {
                self.write_error = Some(format!(
                    "cannot append run journal {}: {error}",
                    self.path.display()
                ));
                self.sink_failed = true;
                return false;
            }
            self.content_digest.update(line_bytes);
            self.content_digest.update(b"\n");
        } else {
            self.pending.extend_from_slice(line_bytes);
            self.pending.push(b'\n');
        }
        self.seq += 1;
        self.bytes_written += record_bytes as u64;
        if live && !self.flush_pending() {
            return false;
        }
        true
    }

    fn flush_pending(&mut self) -> bool {
        if self.pending.is_empty() {
            return !self.sink_failed;
        }
        if self.sink_failed {
            return false;
        }
        let write = self.file.as_mut().map_or_else(
            || Err(std::io::Error::other("run journal handle is unavailable")),
            |file| file.write_all(&self.pending),
        );
        if let Err(error) = write {
            self.write_error = Some(format!(
                "cannot append run journal {}: {error}",
                self.path.display()
            ));
            self.sink_failed = true;
            false
        } else {
            self.content_digest.update(&self.pending);
            self.pending.clear();
            true
        }
    }
}

fn bounded_failure_text(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let mut end = max_bytes.saturating_sub(3).min(value.len());
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &value[..end])
}

impl Drop for Journal {
    fn drop(&mut self) {
        if !self.published {
            self.file.take();
            if let Some(path) = self.staging_dir.take() {
                if let Err(error) = fs::remove_dir_all(&path) {
                    eprintln!(
                        "[sema] incomplete run cleanup failed for {}: {error}",
                        path.display()
                    );
                }
            }
            return;
        }
        if !self.ended {
            if let Err(error) = self.finish("abandoned") {
                eprintln!("[sema] audit journal finalization failed: {error}");
            }
        }
    }
}

fn record_kind_needs_live_flush(kind: &str) -> bool {
    kind == "error"
        || kind == "journal.gap"
        || kind.starts_with("run.")
        || kind.contains("error")
        || kind.contains("violation")
        || kind.ends_with(".failed")
        || kind.ends_with(".failure")
        || kind.ends_with(".deny")
        || kind.ends_with(".denied")
        || kind.ends_with(".unavailable")
        || kind.ends_with(".recovered")
}

fn record_needs_live_flush(kind: &str, fields: &[(&str, String)]) -> bool {
    record_kind_needs_live_flush(kind)
        || fields.iter().any(|(name, value)| {
            *name == "error"
                || (*name == "op" && value == "observe.flush")
                || (*name == "status"
                    && matches!(value.as_str(), "denied" | "failed" | "unavailable"))
        })
}

struct RunPlacement {
    run_id: String,
    staging_dir: PathBuf,
    final_dir: PathBuf,
    runs_dir: PathBuf,
}

fn create_run_stage(project_root: &Path) -> Result<RunPlacement, String> {
    fs::create_dir_all(project_root).map_err(|error| {
        format!(
            "cannot create project root for run evidence {}: {error}",
            project_root.display()
        )
    })?;
    let project_root = project_root
        .canonicalize()
        .map_err(|error| format!("cannot resolve project root: {error}"))?;
    let sema_dir = project_root.join(".sema");
    create_private_directory(&sema_dir, "Sema state directory")?;
    let runs_dir = sema_dir.join("runs");
    create_private_directory(&runs_dir, "run store")?;
    let resolved_runs = runs_dir
        .canonicalize()
        .map_err(|error| format!("cannot resolve run store {}: {error}", runs_dir.display()))?;
    if !resolved_runs.starts_with(&project_root) {
        return Err(format!(
            "run store escapes the project root: {}",
            resolved_runs.display()
        ));
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for _ in 0..1024 {
        let nonce = NEXT_RUN_NONCE.fetch_add(1, Ordering::Relaxed);
        let run_id = format!("run-{nanos:032x}-{:08x}-{nonce:016x}", std::process::id());
        let staging_dir = runs_dir.join(format!(".staging-{run_id}"));
        let final_dir = runs_dir.join(&run_id);
        if final_dir.exists() {
            continue;
        }
        match create_new_private_directory(&staging_dir) {
            Ok(()) => {
                return Ok(RunPlacement {
                    run_id,
                    staging_dir,
                    final_dir,
                    runs_dir,
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!(
                    "cannot create staged run directory {}: {error}",
                    staging_dir.display()
                ))
            }
        }
    }
    Err(format!(
        "cannot allocate a unique run directory under {} after 1024 attempts",
        runs_dir.display()
    ))
}

fn create_private_directory(path: &Path, label: &str) -> Result<(), String> {
    match create_new_private_directory(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("cannot create {label} {}: {error}", path.display())),
    }
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect {label} {}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(format!(
            "{label} must be a real directory, not a symlink or file: {}",
            path.display()
        ));
    }
    secure_directory(path)
}

#[cfg(unix)]
pub(crate) fn create_new_private_directory(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;

    let mut builder = DirBuilder::new();
    builder.mode(0o700).create(path)
}

#[cfg(not(unix))]
pub(crate) fn create_new_private_directory(path: &Path) -> std::io::Result<()> {
    DirBuilder::new().create(path)
}

fn cleanup_failed_stage<T>(path: &Path, error: String) -> Result<T, String> {
    match fs::remove_dir_all(path) {
        Ok(()) => Err(error),
        Err(cleanup) if cleanup.kind() == std::io::ErrorKind::NotFound => Err(error),
        Err(cleanup) => Err(format!(
            "{error}; cannot remove incomplete run directory {}: {cleanup}",
            path.display()
        )),
    }
}

fn write_manifest(
    run_dir: &Path,
    run_id: &str,
    project: &str,
    started_at: f64,
    context: &RunContext,
    snapshot: Option<&SourceSnapshotPin>,
) -> Result<(), String> {
    let mut fields = vec![
        format!("\"schema\":\"{}\"", json::escape(RUN_MANIFEST_SCHEMA)),
        format!("\"event_schema\":\"{}\"", json::escape(EVENT_SCHEMA)),
        format!(
            "\"integrity\":{{\"schema\":\"{}\",\"algorithm\":\"sha256\",\"chain\":\"required\",\"seed\":\"{}\"}}",
            json::escape(JOURNAL_INTEGRITY_SCHEMA),
            json::escape(JOURNAL_CHAIN_DOMAIN),
        ),
        format!("\"run_id\":\"{}\"", json::escape(run_id)),
    ];
    if let Some(parent_run_id) = &context.parent_run_id {
        fields.push(format!(
            "\"parent_run_id\":\"{}\"",
            json::escape(parent_run_id)
        ));
    }
    if let Some(track_id) = &context.track_id {
        fields.push(format!("\"track_id\":\"{}\"", json::escape(track_id)));
    }
    if let Some(snapshot) = snapshot {
        fields.push(format!(
            "\"source_snapshot\":{{\"schema\":\"{}\",\"path\":\"{}\",\"sha256\":\"{}\",\"bytes\":{}}}",
            json::escape(SOURCE_SNAPSHOT_SCHEMA),
            json::escape(SOURCE_INDEX_PATH),
            snapshot.digest,
            snapshot.bytes,
        ));
        fields.push(format!(
            "\"execution_provenance\":{}",
            snapshot.execution_provenance
        ));
    }
    fields.extend([
        format!("\"project\":\"{}\"", json::escape(project)),
        format!("\"started_at\":\"{}\"", iso8601(started_at)),
        "\"journal_path\":\"journal.jsonl\"".to_string(),
    ]);
    let manifest = format!("{{{}}}\n", fields.join(","));
    if manifest.len() > MAX_RUN_MANIFEST_BYTES {
        return Err(format!(
            "run manifest exceeds the {MAX_RUN_MANIFEST_BYTES}-byte limit"
        ));
    }
    let manifest_path = run_dir.join("manifest.json");
    let mut file = create_private_file(&manifest_path, "run manifest")?;
    file.write_all(manifest.as_bytes())
        .and_then(|_| file.flush())
        .and_then(|_| file.sync_all())
        .map_err(|error| {
            format!(
                "cannot persist run manifest {}: {error}",
                manifest_path.display()
            )
        })
}

/// Verify — never widen or re-apply — the private mode a run directory was
/// created with. Permissions are set exclusively at creation time via
/// `DirBuilderExt::mode(0o700)`; any group/other access afterwards means the
/// directory is not the one this process created, so fail closed instead of
/// chmodding over it.
#[cfg(unix)]
pub(crate) fn secure_directory(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    let named = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot inspect run directory {}: {error}", path.display()))?;
    if named.file_type().is_symlink() || !named.is_dir() {
        return Err(format!(
            "run directory must be a real directory: {}",
            path.display()
        ));
    }
    let directory = File::open(path)
        .map_err(|error| format!("cannot open run directory {}: {error}", path.display()))?;
    let opened = directory
        .metadata()
        .map_err(|error| format!("cannot inspect open run directory: {error}"))?;
    if opened.dev() != named.dev() || opened.ino() != named.ino() {
        return Err(format!(
            "run directory changed while opening: {}",
            path.display()
        ));
    }
    if opened.mode() & 0o077 != 0 {
        return Err(format!(
            "run directory {} is not private (mode {:o}); it was not created with owner-only permissions",
            path.display(),
            opened.mode() & 0o777
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
pub(crate) fn secure_directory(_path: &Path) -> Result<(), String> {
    // Creation uses the platform's private-directory defaults. Rust exposes no
    // portable descriptor ACL operation for an already-existing directory.
    Ok(())
}

/// Verify — never re-apply — the private mode a run file was created with via
/// `OpenOptionsExt::mode(0o600)`. Uses the open descriptor, so there is no
/// pathname race between creation and verification.
#[cfg(unix)]
pub(crate) fn secure_file(file: &File, path: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    let metadata = file
        .metadata()
        .map_err(|error| format!("cannot inspect run file {}: {error}", path.display()))?;
    if metadata.mode() & 0o077 != 0 {
        return Err(format!(
            "run file {} is not private (mode {:o}); it was not created with owner-only permissions",
            path.display(),
            metadata.mode() & 0o777
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
pub(crate) fn secure_file(_file: &File, _path: &Path) -> Result<(), String> {
    Ok(())
}

fn create_private_file(path: &Path, label: &str) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        options.mode(0o600);
    }
    let file = options
        .open(path)
        .map_err(|error| format!("cannot create {label} {}: {error}", path.display()))?;
    secure_file(&file, path)?;
    Ok(file)
}

#[cfg(unix)]
fn sync_directory(path: &Path, label: &str) -> Result<(), String> {
    File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("cannot sync {label} {}: {error}", path.display()))
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path, _label: &str) -> Result<(), String> {
    // File contents are sync_all'd and every handle is closed before rename.
    // Rust has no portable directory fsync; rename atomicity is platform-owned.
    Ok(())
}

fn open_published_journal(
    path: &Path,
    expected: &Metadata,
    expected_bytes: u64,
) -> Result<File, String> {
    let named = fs::symlink_metadata(path).map_err(|error| {
        format!(
            "cannot inspect published run journal {}: {error}",
            path.display()
        )
    })?;
    if named.file_type().is_symlink() || !named.is_file() || named.len() != expected_bytes {
        return Err(format!(
            "published run journal is not the expected regular file: {}",
            path.display()
        ));
    }
    if !same_file_identity(expected, &named) {
        return Err(format!(
            "published run journal identity changed during rename: {}",
            path.display()
        ));
    }
    let file = open_append_no_follow(path).map_err(|error| {
        format!(
            "cannot reopen published run journal {}: {error}",
            path.display()
        )
    })?;
    let opened = file
        .metadata()
        .map_err(|error| format!("cannot inspect reopened run journal: {error}"))?;
    if !opened.is_file()
        || opened.len() != expected_bytes
        || !same_file_identity(expected, &opened)
        || !same_file_identity(&named, &opened)
    {
        return Err(format!(
            "published run journal changed while reopening: {}",
            path.display()
        ));
    }
    Ok(file)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn open_append_no_follow(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .read(true)
        .append(true)
        .custom_flags(0x100)
        .open(path)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn open_append_no_follow(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .read(true)
        .append(true)
        .custom_flags(0x20000)
        .open(path)
}

#[cfg(windows)]
fn open_append_no_follow(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    OpenOptions::new()
        .read(true)
        .append(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "linux",
    target_os = "android",
    windows
)))]
fn open_append_no_follow(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().read(true).append(true).open(path)
}

#[cfg(unix)]
fn same_file_identity(left: &Metadata, right: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    left.dev() == right.dev() && left.ino() == right.ino()
}

#[cfg(not(unix))]
fn same_file_identity(_left: &Metadata, _right: &Metadata) -> bool {
    // Windows reparse points are rejected and the handle is closed across the
    // directory rename. Stable file IDs are not exposed portably by std.
    true
}

fn verify_open_file(file: &File, path: &Path, expected_bytes: u64) -> Result<(), String> {
    let open = file
        .metadata()
        .map_err(|error| format!("cannot inspect open run journal: {error}"))?;
    let named = fs::symlink_metadata(path).map_err(|error| {
        format!(
            "run journal path {} is unavailable: {error}",
            path.display()
        )
    })?;
    if named.file_type().is_symlink() || !named.is_file() {
        return Err(format!(
            "run journal path {} is no longer a regular file",
            path.display()
        ));
    }
    if open.len() != expected_bytes || named.len() != expected_bytes {
        return Err(format!(
            "run journal length changed: expected {expected_bytes}, open={}, path={}",
            open.len(),
            named.len()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        if open.dev() != named.dev() || open.ino() != named.ino() {
            return Err(format!("run journal path {} was replaced", path.display()));
        }
    }
    Ok(())
}

fn verify_content_digest(path: &Path, expected: &Sha256) -> Result<u64, String> {
    let mut file = File::open(path)
        .map_err(|error| format!("cannot read back run journal {}: {error}", path.display()))?;
    let mut actual = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut bytes_read = 0_u64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("cannot hash run journal {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        bytes_read += read as u64;
        actual.update(&buffer[..read]);
    }
    if actual.finalize() != expected.clone().finalize() {
        return Err(format!(
            "run journal content changed while the run was active: {}",
            path.display()
        ));
    }
    Ok(bytes_read)
}

pub(crate) fn journal_chain_seed() -> [u8; 32] {
    Sha256::digest(JOURNAL_CHAIN_DOMAIN.as_bytes()).into()
}

pub(crate) fn journal_chain_hash(previous: &[u8; 32], line: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(previous);
    hash.update(line.as_bytes());
    hash.finalize().into()
}

fn hash_hex_bytes(hash: &[u8; 32]) -> [u8; 64] {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = [0; 64];
    for (index, byte) in hash.iter().enumerate() {
        encoded[index * 2] = HEX[(byte >> 4) as usize];
        encoded[index * 2 + 1] = HEX[(byte & 0x0f) as usize];
    }
    encoded
}

fn append_hash_fields(line: &mut String, previous: &[u8; 64], hash: &[u8; 64]) {
    line.push_str(",\"prev\":\"");
    line.push_str(std::str::from_utf8(previous).unwrap());
    line.push_str("\",\"hash\":\"");
    line.push_str(std::str::from_utf8(hash).unwrap());
    line.push('"');
}

/// Current Unix epoch time in seconds (the journal + patch ledger's wall clock).
pub(crate) fn now_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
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
    fn run_publication_is_atomic_and_snapshot_failure_cleans_staging() {
        let root =
            std::env::temp_dir().join(format!("sema-journal-transactional-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut journal = Journal::new_pending(&root, "test", RunContext::default()).unwrap();
        let staging = journal.path.parent().unwrap().to_path_buf();
        assert!(staging
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".staging-"));
        assert!(!staging.join("manifest.json").exists());
        assert!(latest_published_run(&root).is_none());

        let source = "x".repeat(crate::debug_snapshot::MAX_SNAPSHOT_SOURCE_BYTES as usize + 1);
        let module = sema_core::ast::Module { decls: Vec::new() };
        let entries = vec![crate::debug_snapshot::SnapshotModule {
            module_id: "main",
            source: &source,
            module: &module,
            origin: crate::debug_snapshot::SourceOrigin::File,
        }];
        let error = journal
            .publish(Some(&SourceSnapshotRequest {
                modules: &entries,
                embedded_stdlib: &[],
                shadowed_stdlib: &[],
                active_patch_ids: &[],
                patch_mode: PatchMode::Staged,
            }))
            .unwrap_err();
        assert!(error.contains("file limit"), "{error}");
        drop(journal);
        assert!(!staging.exists());
        assert!(latest_published_run(&root).is_none());

        let journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        assert!(journal
            .path
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("run-"));
        assert!(journal
            .path
            .parent()
            .unwrap()
            .join("manifest.json")
            .is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            assert_eq!(
                fs::metadata(journal.path.parent().unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            for path in [
                journal.path.clone(),
                journal.path.parent().unwrap().join("manifest.json"),
            ] {
                assert_eq!(
                    fs::metadata(path).unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
        }
        assert!(!fs::read_dir(root.join(".sema/runs"))
            .unwrap()
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().starts_with(".staging-")));
        drop(journal);
        fs::remove_dir_all(root).unwrap();
    }

    fn latest_published_run(root: &Path) -> Option<PathBuf> {
        fs::read_dir(root.join(".sema/runs"))
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("run-"))
            })
    }

    #[test]
    fn hash_chain_is_deterministic_and_order_sensitive() {
        // Same content, same chain; a reorder produces a different hash.
        let seed: [u8; 32] = Sha256::digest(b"test-chain").into();
        let a = journal_chain_hash(&seed, "one");
        let b = journal_chain_hash(&a, "two");
        let a2 = journal_chain_hash(&seed, "two");
        let b2 = journal_chain_hash(&a2, "one");
        assert_ne!(b, b2, "chain is order-sensitive (tamper-evident)");
        assert_eq!(
            b,
            journal_chain_hash(&journal_chain_hash(&seed, "one"), "two"),
            "deterministic"
        );
        assert_eq!(hash_hex_bytes(&b).len(), 64);
        assert!(hash_hex_bytes(&b).iter().all(u8::is_ascii_hexdigit));
    }

    #[test]
    fn bounded_buffer_preserves_every_record_at_check() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-buffered-records-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.set_level(JournalLevel::Audit);
        for index in 0..2_000 {
            journal.record("observation", &[("index", index.to_string())]);
            assert!(journal.pending.len() <= WRITE_BUFFER_BYTES);
        }
        journal.check().unwrap();
        let bytes = std::fs::read(&journal.path).unwrap();
        assert_eq!(bytes.iter().filter(|byte| **byte == b'\n').count(), 2_000);
        assert!(journal.pending.is_empty());
        journal.ended = true;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mandatory_chain_survives_buffered_writes() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-buffered-chain-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        for index in 0..500 {
            journal.record("observation", &[("index", index.to_string())]);
        }
        journal.check().unwrap();

        let content = std::fs::read_to_string(&journal.path).unwrap();
        let mut previous = journal_chain_seed();
        for line in content.lines() {
            let marker = line.find(",\"prev\":\"").unwrap();
            let prefix = &line[..marker];
            let previous_start = marker + ",\"prev\":\"".len();
            let previous_hex = hash_hex_bytes(&previous);
            assert_eq!(
                &line[previous_start..previous_start + previous_hex.len()],
                std::str::from_utf8(&previous_hex).unwrap()
            );
            let hash_marker = line.find(",\"hash\":\"").unwrap();
            let hash_start = hash_marker + ",\"hash\":\"".len();
            let hash = journal_chain_hash(&previous, prefix);
            let hash_hex = hash_hex_bytes(&hash);
            assert_eq!(
                &line[hash_start..hash_start + hash_hex.len()],
                std::str::from_utf8(&hash_hex).unwrap()
            );
            previous = hash;
        }
        assert_eq!(content.lines().count(), 500);
        journal.ended = true;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn decision_flushes_prior_observations_for_live_debuggers() {
        let root =
            std::env::temp_dir().join(format!("sema-journal-live-decision-{}", std::process::id()));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.record("observation", &[("value", "queued".into())]);
        assert_eq!(std::fs::metadata(&journal.path).unwrap().len(), 0);
        journal.decision("policy", &[("outcome", "allowed".into())]);
        let content = std::fs::read_to_string(&journal.path).unwrap();
        assert!(content.contains("\"kind\":\"observation\""));
        assert!(content.contains("\"kind\":\"decision\""));
        assert!(journal.pending.is_empty());
        journal.ended = true;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn drop_flushes_buffered_records_and_terminal_event() {
        let root =
            std::env::temp_dir().join(format!("sema-journal-buffered-drop-{}", std::process::id()));
        let path = {
            let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
            journal.record("observation", &[("value", "queued".into())]);
            journal.path.clone()
        };
        let content = std::fs::read_to_string(path).unwrap();
        assert!(content.contains("\"kind\":\"observation\""));
        assert!(content.contains("\"kind\":\"run.end\""));
        assert!(content.contains("\"outcome\":\"abandoned\""));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn append_failure_is_reported() {
        let root = std::env::temp_dir().join(format!("sema-journal-error-{}", std::process::id()));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.file = Some(File::open(&journal.path).unwrap());
        journal.record("will.fail", &[]);
        assert!(journal
            .check()
            .unwrap_err()
            .contains("cannot append run journal"));
        journal.ended = true;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn oversized_event_and_file_quota_emit_a_gap_and_fail_loudly() {
        let root = std::env::temp_dir().join(format!("sema-journal-bounds-{}", std::process::id()));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.record(
            "too.large",
            &[("payload", "x".repeat(MAX_EVENT_BODY_BYTES))],
        );
        assert!(journal.check().unwrap_err().contains("event exceeded"));
        assert!(std::fs::read_to_string(&journal.path)
            .unwrap()
            .contains("event_too_large"));

        journal.write_error = None;
        journal.max_bytes = journal.bytes_written + TERMINAL_RESERVE_BYTES + 100;
        journal.record("quota", &[("payload", "x".repeat(200))]);
        assert!(journal.check().unwrap_err().contains("producer quota"));
        assert!(std::fs::read_to_string(&journal.path)
            .unwrap()
            .contains("journal_quota_exceeded"));
        journal.ended = true;
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn same_length_in_place_mutation_is_detected() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-content-integrity-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        journal.record("stable", &[("payload", "before".into())]);
        journal.check().unwrap();
        let mut bytes = std::fs::read(&journal.path).unwrap();
        let offset = bytes
            .windows(b"before".len())
            .position(|window| window == b"before")
            .unwrap();
        bytes[offset..offset + b"before".len()].copy_from_slice(b"mutate");
        std::fs::write(&journal.path, bytes).unwrap();
        journal.check().unwrap();
        assert!(journal
            .finish("ok")
            .unwrap_err()
            .contains("content changed while the run was active"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn routine_checks_are_constant_io_and_finalization_reads_once() {
        let root = std::env::temp_dir().join(format!(
            "sema-journal-final-readback-scaling-{}",
            std::process::id()
        ));
        let mut journal = Journal::new(&root, "test", RunContext::default()).unwrap();
        let payload = "x".repeat(16 * 1024);
        for index in 0..256 {
            journal.record(
                "observation",
                &[("index", index.to_string()), ("payload", payload.clone())],
            );
        }
        for _ in 0..64 {
            journal.check().unwrap();
        }
        assert_eq!(journal.full_readbacks, 0);
        assert_eq!(journal.full_readback_bytes, 0);

        journal.finish("ok").unwrap();
        let final_bytes = std::fs::metadata(&journal.path).unwrap().len();
        assert_eq!(journal.full_readbacks, 1);
        assert_eq!(journal.full_readback_bytes, final_bytes);
        journal.finish("ignored-second-finalization").unwrap();
        assert_eq!(journal.full_readbacks, 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn run_store_rejects_symlinked_state_directories() {
        use std::os::unix::fs::symlink;

        let base =
            std::env::temp_dir().join(format!("sema-journal-symlink-store-{}", std::process::id()));
        let root = base.join("project");
        let outside = base.join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        symlink(&outside, root.join(".sema")).unwrap();
        let error = Journal::new(&root, "test", RunContext::default())
            .err()
            .expect("symlinked .sema must be rejected");
        assert!(error.contains("must be a real directory"), "{error}");
        assert!(!outside.join("runs").exists());

        std::fs::remove_file(root.join(".sema")).unwrap();
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(root.join(".sema"))
                .unwrap();
        }
        symlink(&outside, root.join(".sema/runs")).unwrap();
        let error = Journal::new(&root, "test", RunContext::default())
            .err()
            .expect("symlinked runs must be rejected");
        assert!(error.contains("must be a real directory"), "{error}");
        std::fs::remove_dir_all(base).unwrap();
    }
}
